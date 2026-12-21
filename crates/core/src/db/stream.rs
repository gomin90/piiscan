//! Streaming table reader: bounded-memory batch fetch with keyset pagination
//! (resumable) or LIMIT/OFFSET fallback, deterministic row sampling, and
//! cell-value normalization. Raw values never leave this module untruncated.
use anyhow::{bail, Context as _, Result};
use serde::{Deserialize, Serialize};
use sqlx::any::AnyRow;
use sqlx::AnyPool;
use sqlx::Row as _;

use super::connection::DbKind;
use super::metadata::{qualified_name, ColumnInfo};

/// Cells longer than this are truncated for analysis (length is preserved).
pub const MAX_CELL_CHARS: usize = 4096;

#[derive(Debug, Clone)]
pub struct ScanSource {
    pub kind: DbKind,
    pub schema: String,
    pub table: String,
    pub columns: Vec<ColumnInfo>,
    /// Single key column used for stable keyset pagination (recommended for
    /// large tables; enables resume). `None` → LIMIT/OFFSET fallback.
    pub key_column: Option<String>,
    pub batch_size: usize,
    /// 0 = unlimited.
    pub max_rows: u64,
    /// 1.0 = every row; otherwise deterministic hash sampling.
    pub sample_rate: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RawCell {
    pub column: String,
    pub column_type: Option<String>,
    /// Normalized string value, truncated to [`MAX_CELL_CHARS`].
    pub value: Option<String>,
    /// Length of the original value in characters (before truncation).
    pub value_len: usize,
    pub truncated: bool,
}

#[derive(Debug, Clone)]
pub struct RawRow {
    pub row_no: u64,
    /// Key column value when a key is configured, else `r<row_no>`.
    pub row_key: String,
    pub cells: Vec<RawCell>,
}

#[derive(Debug, Clone)]
pub struct Batch {
    pub rows: Vec<RawRow>,
    /// Last key of this batch (None when exhausted).
    pub last_key: Option<String>,
    pub exhausted: bool,
}

pub struct TableReader {
    pool: AnyPool,
    source: ScanSource,
    last_key: Option<String>,
    row_no: u64,
    offset: u64,
    done: bool,
}

impl TableReader {
    pub fn new(pool: AnyPool, source: ScanSource) -> Self {
        Self {
            pool,
            source,
            last_key: None,
            row_no: 0,
            offset: 0,
            done: false,
        }
    }

    /// Resume a keyset scan from a previously checkpointed key.
    pub fn resume_from_key(&mut self, key: String) {
        self.last_key = Some(key);
        self.done = false;
    }

    pub fn columns(&self) -> &[ColumnInfo] {
        &self.source.columns
    }

    /// Quoted, text-cast select list shared by both pagination strategies.
    /// The cast is required: the sqlx `Any` driver aborts row decoding on
    /// declared types it cannot map (e.g. SQLite DATETIME/TIMESTAMP →
    /// `Error::ColumnDecode`). Analysis consumes text regardless
    /// ([`crate::db::stream::cell_to_string` stringifies every value]).
    fn select_cols(&self) -> String {
        self.source
            .columns
            .iter()
            .map(|c| {
                let q = self.source.kind.quote_ident(&c.name);
                format!("{} AS {}", self.source.kind.cast_text(&q), q)
            })
            .collect::<Vec<_>>()
            .join(", ")
    }

    fn build_sql(&self, limit: i64) -> Result<String> {
        if self.source.columns.is_empty() {
            bail!("table has no columns");
        }
        let col_sql = self.select_cols();
        let qname = qualified_name(self.source.kind, &self.source.schema, &self.source.table);
        if let Some(key) = &self.source.key_column {
            self.source.kind.validate_ident(key)?;
            if !self.source.columns.iter().any(|c| &c.name == key) {
                bail!("key column {key:?} not found in table columns");
            }
            let kq = self.source.kind.quote_ident(key);
            Ok(format!(
                "SELECT {col_sql} FROM {qname} WHERE {kq} > $1 ORDER BY {kq} ASC LIMIT $2"
            ))
        } else {
            let _ = limit;
            Ok(format!(
                "SELECT {col_sql} FROM {qname} ORDER BY 1 LIMIT $1 OFFSET $2"
            ))
        }
    }

    /// First keyset batch: no lower bound (NULL keys are naturally skipped).
    fn build_first_sql(&self) -> Result<String> {
        let col_sql = self.select_cols();
        let qname = qualified_name(self.source.kind, &self.source.schema, &self.source.table);
        let key = self.source.key_column.as_deref().unwrap_or("");
        self.source.kind.validate_ident(key)?;
        let kq = self.source.kind.quote_ident(key);
        Ok(format!(
            "SELECT {col_sql} FROM {qname} WHERE {kq} IS NOT NULL ORDER BY {kq} ASC LIMIT $1"
        ))
    }

    /// Bind the keyset parameter with the SQL type matching the key column.
    fn bind_key_value(&self, last: &str) -> Result<KeyBind> {
        let key = self.source.key_column.as_deref().unwrap_or("");
        let col = self.source.columns.iter().find(|c| c.name == key);
        let t = col
            .map(|c| c.data_type.to_lowercase())
            .unwrap_or_default();
        if t.contains("float")
            || t.contains("double")
            || t.contains("real")
            || t.contains("numeric")
            || t.contains("decimal")
        {
            Ok(KeyBind::Float(
                last.parse()
                    .with_context(|| format!("key value {last:?} is not a float"))?,
            ))
        } else if t.contains("int") || t.contains("serial") || t.contains("bigint") {
            Ok(KeyBind::Int(
                last.parse()
                    .with_context(|| format!("key value {last:?} is not an integer"))?,
            ))
        } else {
            Ok(KeyBind::Text(last.to_string()))
        }
    }
}

enum KeyBind {
    Int(i64),
    Float(f64),
    Text(String),
}
impl TableReader {
    /// Fetch the next batch of rows. Returns `exhausted: true` when the scan
    /// is complete (no more rows or `max_rows` reached).
    pub async fn next_batch(&mut self) -> Result<Batch> {
        if self.done {
            return Ok(Batch {
                rows: Vec::new(),
                last_key: None,
                exhausted: true,
            });
        }
        let mut limit = self.source.batch_size.max(1) as i64;
        if self.source.max_rows > 0 {
            let remaining = self.source.max_rows.saturating_sub(self.row_no);
            if remaining == 0 {
                self.done = true;
                return Ok(Batch {
                    rows: Vec::new(),
                    last_key: None,
                    exhausted: true,
                });
            }
            limit = limit.min(remaining as i64);
        }
        let rows = if self.source.key_column.is_some() {
            match self.last_key.clone() {
                None => {
                    let sql = self.build_first_sql()?;
                    // SQL contains only validated + quoted identifiers.
                    sqlx::query(sqlx::AssertSqlSafe(sql))
                        .bind(limit)
                        .fetch_all(&self.pool)
                        .await
                        .context("keyset fetch failed")?
                }
                Some(last) => {
                    let sql = self.build_sql(limit)?;
                    let kb = self.bind_key_value(&last)?;
                    let mut q = sqlx::query(sqlx::AssertSqlSafe(sql));
                    q = match kb {
                        KeyBind::Int(v) => q.bind(v),
                        KeyBind::Float(v) => q.bind(v),
                        KeyBind::Text(v) => q.bind(v),
                    };
                    q.bind(limit)
                        .fetch_all(&self.pool)
                        .await
                        .context("keyset fetch failed")?
                }
            }
        } else {
            let sql = self.build_sql(limit)?;
            sqlx::query(sqlx::AssertSqlSafe(sql))
                .bind(limit)
                .bind(self.offset as i64)
                .fetch_all(&self.pool)
                .await
                .context("offset fetch failed")?
        };

        let mut out_rows = Vec::with_capacity(rows.len());
        let mut last_key = self.last_key.clone();
        for r in &rows {
            self.row_no += 1;
            let row_key = self
                .extract_key(r)
                .unwrap_or_else(|| format!("r{}", self.row_no));
            if !sample_kept(&row_key, self.source.sample_rate) {
                continue;
            }
            let mut cells = Vec::with_capacity(self.source.columns.len());
            for (i, col) in self.source.columns.iter().enumerate() {
                let (value, value_len) = cell_to_string_len(r, i);
                let (value, truncated) = match value {
                    Some(v) => {
                        let (t, tr) = crate::privacy::truncate_chars(&v, MAX_CELL_CHARS);
                        (Some(t), tr)
                    }
                    None => (None, false),
                };
                cells.push(RawCell {
                    column: col.name.clone(),
                    column_type: Some(col.data_type.clone()),
                    value,
                    value_len,
                    truncated,
                });
            }
            last_key = Some(row_key.clone());
            out_rows.push(RawRow {
                row_no: self.row_no,
                row_key,
                cells,
            });
        }

        let exhausted = (rows.len() as i64) < limit;
        if exhausted {
            self.done = true;
            Ok(Batch {
                rows: out_rows,
                last_key: None,
                exhausted: true,
            })
        } else {
            self.last_key = last_key;
            self.offset += rows.len() as u64;
            Ok(Batch {
                rows: out_rows,
                last_key: self.last_key.clone(),
                exhausted: false,
            })
        }
    }

    /// Key column value of a fetched row (None when no key or NULL key).
    fn extract_key(&self, row: &AnyRow) -> Option<String> {
        let key = self.source.key_column.as_ref()?;
        let idx = self.source.columns.iter().position(|c| &c.name == key)?;
        cell_to_string(row, idx)
    }
}
/// Normalized string value + original character length.
fn cell_to_string_len(row: &AnyRow, idx: usize) -> (Option<String>, usize) {
    match cell_to_string(row, idx) {
        Some(v) => {
            let n = v.chars().count();
            (Some(v), n)
        }
        None => (None, 0),
    }
}

/// Convert a column value of any supported type to its string form.
/// NULL → None. Binary → lossy UTF-8. The type cascade tries concrete types
/// before the JSON catch-all.
fn cell_to_string(row: &AnyRow, idx: usize) -> Option<String> {
    macro_rules! try_t {
        ($t:ty) => {
            if let Ok(Some(v)) = row.try_get::<Option<$t>, _>(idx) {
                return Some(v.to_string());
            }
        };
    }
    if let Ok(Some(v)) = row.try_get::<Option<String>, _>(idx) {
        return Some(v);
    }
    try_t!(i64);
    try_t!(i32);
    try_t!(i16);
    try_t!(f64);
    try_t!(f32);
    try_t!(bool);
    // NOTE: chrono/uuid/Json decodes are not available under sqlx's `Any`
    // driver; exotic types fall through to the Vec<u8> (lossy UTF-8) path.
    if let Ok(Some(v)) = row.try_get::<Option<Vec<u8>>, _>(idx) {
        return Some(String::from_utf8_lossy(&v).into_owned());
    }
    None
}

/// Deterministic row sampling: keep the row when `fnv1a(row_key) % 10000`
/// falls under `rate * 10000`. Stable across runs and resumable.
fn sample_kept(row_key: &str, rate: f64) -> bool {
    if rate >= 1.0 {
        return true;
    }
    if rate <= 0.0 {
        return false;
    }
    let h = fnv1a(row_key.as_bytes());
    (h % 10_000) < (rate * 10_000.0) as u64
}

fn fnv1a(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sampling_is_deterministic_and_bounded() {
        let mut kept = 0;
        for i in 0..10_000 {
            if sample_kept(&format!("key-{i}"), 0.5) {
                kept += 1;
            }
        }
        assert!(kept > 4_000 && kept < 6_000, "kept={kept}");
        assert_eq!(sample_kept("x", 0.0), false);
        assert_eq!(sample_kept("x", 1.0), true);
        assert_eq!(sample_kept("x", 0.5), sample_kept("x", 0.5));
    }
}