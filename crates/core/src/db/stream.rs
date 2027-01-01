//! Streaming table reader with bounded batches, deterministic sampling,
//! single/composite keyset pagination, and an honest LIMIT/OFFSET fallback.
//! Raw values are truncated before they leave this module.
use std::time::Duration;

use anyhow::{bail, Context as _, Result};
use serde::{Deserialize, Serialize};
use sqlx::any::AnyRow;
use sqlx::AnyPool;
use sqlx::Row as _;

use super::connection::DbKind;
use super::metadata::{qualified_name, ColumnInfo};

/// Cells longer than this are truncated for analysis (length is preserved).
pub const MAX_CELL_CHARS: usize = 4096;
pub const DEFAULT_QUERY_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone)]
pub struct ScanSource {
    pub kind: DbKind,
    pub schema: String,
    pub table: String,
    pub columns: Vec<ColumnInfo>,
    /// Legacy single-key option. Composite callers use
    /// [`TableReader::new_with_key_columns`] instead of changing this contract.
    pub key_column: Option<String>,
    pub batch_size: usize,
    /// 0 = unlimited. This limit counts rows fetched from the DB, not sampled rows.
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
    /// Raw key used only for sampling/fingerprinting. Composite keys are
    /// length-prefixed so different tuples cannot collide.
    pub row_key: String,
    pub cells: Vec<RawCell>,
}

#[derive(Debug, Clone)]
pub struct Batch {
    pub rows: Vec<RawRow>,
    /// Legacy first-key view; use `last_keys` for a composite cursor.
    pub last_key: Option<String>,
    pub last_keys: Vec<String>,
    pub exhausted: bool,
}

pub struct TableReader {
    pool: AnyPool,
    source: ScanSource,
    key_columns: Vec<String>,
    last_keys: Vec<String>,
    /// Number of rows actually fetched from the DB (including sampled-out rows).
    row_no: u64,
    /// Number of rows passing deterministic sampling.
    sampled: u64,
    offset: u64,
    done: bool,
    query_timeout: Duration,
}

impl TableReader {
    pub fn new(pool: AnyPool, source: ScanSource) -> Self {
        let key_columns = source.key_column.clone().into_iter().collect();
        Self::new_with_key_columns(pool, source, key_columns)
    }

    /// Construct a reader with an explicit PK order. An empty list selects the
    /// non-resumable OFFSET fallback.
    pub fn new_with_key_columns(
        pool: AnyPool,
        source: ScanSource,
        key_columns: Vec<String>,
    ) -> Self {
        Self {
            pool,
            source,
            key_columns,
            last_keys: Vec::new(),
            row_no: 0,
            sampled: 0,
            offset: 0,
            done: false,
            query_timeout: DEFAULT_QUERY_TIMEOUT,
        }
    }

    /// Primarily useful for bounded tests and embedders with a stricter policy.
    pub fn with_query_timeout(mut self, timeout: Duration) -> Self {
        self.query_timeout = timeout;
        self
    }

    /// Resume a single-key cursor. Persistent checkpoint/restore is intentionally
    /// not wired into the scan pipeline yet.
    pub fn resume_from_key(&mut self, key: String) {
        if self.key_columns.len() == 1 {
            self.last_keys = vec![key];
            self.done = false;
        }
    }

    /// Resume a composite cursor when the caller supplies every key in PK order.
    pub fn resume_from_keys(&mut self, keys: Vec<String>) {
        if keys.len() == self.key_columns.len() && !keys.is_empty() {
            self.last_keys = keys;
            self.done = false;
        }
    }

    pub fn columns(&self) -> &[ColumnInfo] {
        &self.source.columns
    }

    pub fn fetched_rows(&self) -> u64 {
        self.row_no
    }

    pub fn sampled_rows(&self) -> u64 {
        self.sampled
    }

    /// Privacy-safe checkpoint marker. Raw key values are used only to compute
    /// a salted fingerprint and are never returned to the persistent store.
    pub fn cursor_fingerprint(&self) -> Option<String> {
        if self.key_columns.is_empty() || self.last_keys.is_empty() {
            return None;
        }
        let mut material = String::new();
        for key in &self.last_keys {
            material.push_str(&format!("{}:{}:", key.len(), key));
        }
        Some(crate::privacy::fingerprint(&material))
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
            .enumerate()
            .map(|(index, c)| {
                let q = self.source.kind.quote_ident(&c.name);
                // Do not reuse the base column name as the cast alias: ORDER BY
                // would then sort the text alias instead of the typed key.
                let alias = self
                    .source
                    .kind
                    .quote_ident(&format!("__piiscan_col_{index}"));
                format!("{} AS {}", self.source.kind.cast_text(&q), alias)
            })
            .collect::<Vec<_>>()
            .join(", ")
    }

    fn validate_key_columns(&self) -> Result<()> {
        let mut seen = std::collections::HashSet::new();
        for key in &self.key_columns {
            self.source.kind.validate_ident(key)?;
            if !self.source.columns.iter().any(|c| &c.name == key) {
                bail!("key column {key:?} not found in table columns");
            }
            if !seen.insert(key) {
                bail!("duplicate key column {key:?}");
            }
        }
        Ok(())
    }

    fn order_sql(&self) -> Result<String> {
        self.validate_key_columns()?;
        if self.key_columns.is_empty() {
            // With no PK there is no unique cursor. Ordering every selected
            // column gives a repeatable static-table order, but is not a resume contract.
            Ok(self
                .source
                .columns
                .iter()
                .map(|c| self.source.kind.quote_ident(&c.name))
                .collect::<Vec<_>>()
                .join(", "))
        } else {
            Ok(self
                .key_columns
                .iter()
                .map(|key| self.source.kind.quote_ident(key))
                .collect::<Vec<_>>()
                .join(", "))
        }
    }

    /// First batch for either strategy. Keyset first batches deliberately do
    /// not filter NULL keys; extraction reports them instead of dropping rows.
    fn build_first_sql(&self) -> Result<String> {
        if self.source.columns.is_empty() {
            bail!("table has no columns");
        }
        let col_sql = self.select_cols();
        let qname = qualified_name(self.source.kind, &self.source.schema, &self.source.table);
        let order = self.order_sql()?;
        let limit = self.source.kind.placeholder(1);
        if self.key_columns.is_empty() {
            let offset = self.source.kind.placeholder(2);
            Ok(format!(
                "SELECT {col_sql} FROM {qname} ORDER BY {order} LIMIT {limit} OFFSET {offset}"
            ))
        } else {
            Ok(format!(
                "SELECT {col_sql} FROM {qname} ORDER BY {order} LIMIT {limit}"
            ))
        }
    }

    /// Lexicographic keyset predicate expanded into portable comparisons with
    /// native placeholders. Bindings are generated in exactly the same branch
    /// order by `cursor_bindings`.
    fn build_sql(&self) -> Result<String> {
        if self.key_columns.is_empty() {
            return self.build_first_sql();
        }
        let col_sql = self.select_cols();
        let qname = qualified_name(self.source.kind, &self.source.schema, &self.source.table);
        let keys = self
            .key_columns
            .iter()
            .map(|key| self.source.kind.quote_ident(key))
            .collect::<Vec<_>>();
        let order = keys.join(", ");
        let mut predicates = Vec::with_capacity(keys.len());
        let mut placeholder = 1usize;
        for i in 0..keys.len() {
            let mut parts = Vec::with_capacity(i + 1);
            for key in keys.iter().take(i) {
                let bind = self.source.kind.placeholder(placeholder);
                parts.push(format!("{key} = {bind}"));
                placeholder += 1;
            }
            let bind = self.source.kind.placeholder(placeholder);
            parts.push(format!("{} > {bind}", keys[i]));
            placeholder += 1;
            predicates.push(format!("({})", parts.join(" AND ")));
        }
        let limit = self.source.kind.placeholder(placeholder);
        Ok(format!(
            "SELECT {col_sql} FROM {qname} WHERE {} ORDER BY {order} LIMIT {limit}",
            predicates.join(" OR ")
        ))
    }

    fn bind_key_value(&self, key_index: usize, last: &str) -> Result<KeyBind> {
        let key = self
            .key_columns
            .get(key_index)
            .ok_or_else(|| anyhow::anyhow!("invalid key index {key_index}"))?;
        let col = self
            .source
            .columns
            .iter()
            .find(|c| &c.name == key)
            .ok_or_else(|| anyhow::anyhow!("key column {key:?} not found"))?;
        let t = col.data_type.to_lowercase();
        if t.contains("float")
            || t.contains("double")
            || t.contains("real")
            || t.contains("numeric")
            || t.contains("decimal")
        {
            Ok(KeyBind::Float(last.parse().with_context(|| {
                format!("key value {last:?} is not a float")
            })?))
        } else if t.contains("int") || t.contains("serial") || t.contains("bigint") {
            Ok(KeyBind::Int(last.parse().with_context(|| {
                format!("key value {last:?} is not an integer")
            })?))
        } else {
            Ok(KeyBind::Text(last.to_string()))
        }
    }

    fn cursor_bindings(&self, last_keys: &[String]) -> Result<Vec<KeyBind>> {
        if last_keys.len() != self.key_columns.len() {
            bail!("composite cursor has the wrong number of key values");
        }
        let mut bindings = Vec::new();
        for i in 0..self.key_columns.len() {
            for (j, last) in last_keys.iter().enumerate().take(i + 1) {
                bindings.push(self.bind_key_value(j, last)?);
            }
        }
        Ok(bindings)
    }

    async fn fetch_with_cancel<F>(
        &self,
        query: sqlx::query::Query<'_, sqlx::Any, sqlx::any::AnyArguments>,
        cancelled: F,
    ) -> Result<Vec<AnyRow>>
    where
        F: Fn() -> bool + Send + Sync,
    {
        let fetch = query.fetch_all(&self.pool);
        let cancel = async {
            while !cancelled() {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        };
        tokio::select! {
            rows = fetch => rows.context("database fetch failed"),
            _ = cancel => bail!("scan cancelled during database query"),
            _ = tokio::time::sleep(self.query_timeout) => {
                bail!("database query timed out after {:?}", self.query_timeout)
            }
        }
    }
}

enum KeyBind {
    Int(i64),
    Float(f64),
    Text(String),
}
impl TableReader {
    fn empty_batch() -> Batch {
        Batch {
            rows: Vec::new(),
            last_key: None,
            last_keys: Vec::new(),
            exhausted: true,
        }
    }

    /// Fetch the next batch of rows. Returns `exhausted: true` when the scan
    /// is complete (no more rows or `max_rows` reached).
    pub async fn next_batch(&mut self) -> Result<Batch> {
        self.next_batch_with_cancel(|| false).await
    }

    /// Cancellation is polled while the DB query is in flight. Dropping the
    /// query future is best-effort cancellation; the DB driver may still finish
    /// the server-side query, which is why callers must also check at batch boundaries.
    pub async fn next_batch_with_cancel<F>(&mut self, cancelled: F) -> Result<Batch>
    where
        F: Fn() -> bool + Send + Sync,
    {
        if self.done {
            return Ok(Self::empty_batch());
        }
        if cancelled() {
            bail!("scan cancelled");
        }
        let mut limit = i64::try_from(self.source.batch_size.max(1)).unwrap_or(i64::MAX);
        if self.source.max_rows > 0 {
            let remaining = self.source.max_rows.saturating_sub(self.row_no);
            if remaining == 0 {
                self.done = true;
                return Ok(Self::empty_batch());
            }
            limit = limit.min(i64::try_from(remaining).unwrap_or(i64::MAX));
        }

        let rows = if self.key_columns.is_empty() {
            let sql = self.build_first_sql()?;
            let query = sqlx::query(sqlx::AssertSqlSafe(sql))
                .bind(limit)
                .bind(i64::try_from(self.offset).unwrap_or(i64::MAX));
            self.fetch_with_cancel(query, &cancelled)
                .await
                .context("offset fetch failed")?
        } else if self.last_keys.is_empty() {
            let sql = self.build_first_sql()?;
            let query = sqlx::query(sqlx::AssertSqlSafe(sql)).bind(limit);
            self.fetch_with_cancel(query, &cancelled)
                .await
                .context("keyset fetch failed")?
        } else {
            let sql = self.build_sql()?;
            let bindings = self.cursor_bindings(&self.last_keys)?;
            let mut query = sqlx::query(sqlx::AssertSqlSafe(sql));
            for binding in bindings {
                query = match binding {
                    KeyBind::Int(value) => query.bind(value),
                    KeyBind::Float(value) => query.bind(value),
                    KeyBind::Text(value) => query.bind(value),
                };
            }
            query = query.bind(limit);
            self.fetch_with_cancel(query, &cancelled)
                .await
                .context("keyset fetch failed")?
        };

        let fetched = rows.len();
        self.row_no += fetched as u64;
        let first_row_no = self.row_no - fetched as u64 + 1;
        let mut next_last_keys = self.last_keys.clone();
        let mut out_rows = Vec::with_capacity(fetched);
        for (index, row) in rows.iter().enumerate() {
            let row_no = first_row_no + index as u64;
            let keys = if self.key_columns.is_empty() {
                Vec::new()
            } else {
                self.extract_keys(row)?
            };
            // Advance for every fetched row, even when sampling rejects it.
            if !keys.is_empty() {
                next_last_keys = keys.clone();
            }
            let row_key = make_row_key(&keys, row_no);
            if !sample_kept(&row_key, self.source.sample_rate) {
                continue;
            }
            self.sampled += 1;
            let mut cells = Vec::with_capacity(self.source.columns.len());
            for (i, col) in self.source.columns.iter().enumerate() {
                let (value, value_len) = cell_to_string_len(row, i);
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
            out_rows.push(RawRow {
                row_no,
                row_key,
                cells,
            });
        }

        let exhausted = fetched < limit as usize;
        if self.key_columns.is_empty() {
            self.offset += fetched as u64;
        } else {
            self.last_keys = next_last_keys;
        }
        if exhausted {
            self.done = true;
        }
        let last_keys = if exhausted {
            Vec::new()
        } else {
            self.last_keys.clone()
        };
        let last_key = if exhausted {
            None
        } else {
            last_keys.first().cloned()
        };
        Ok(Batch {
            rows: out_rows,
            last_key,
            last_keys,
            exhausted,
        })
    }

    fn extract_keys(&self, row: &AnyRow) -> Result<Vec<String>> {
        let mut keys = Vec::with_capacity(self.key_columns.len());
        for key in &self.key_columns {
            let index = self
                .source
                .columns
                .iter()
                .position(|column| &column.name == key)
                .ok_or_else(|| anyhow::anyhow!("key column {key:?} not found"))?;
            let value = cell_to_string(row, index).ok_or_else(|| {
                anyhow::anyhow!("key column {key:?} is NULL or cannot be decoded")
            })?;
            keys.push(value);
        }
        Ok(keys)
    }
}

/// Build an internal row key without ambiguous concatenation for composite PKs.
fn make_row_key(keys: &[String], row_no: u64) -> String {
    if keys.is_empty() {
        return format!("r{row_no}");
    }
    if keys.len() == 1 {
        return keys[0].clone();
    }
    let mut encoded = String::new();
    for (index, key) in keys.iter().enumerate() {
        if index > 0 {
            encoded.push('|');
        }
        // Byte length makes the encoding unambiguous even with Unicode.
        encoded.push_str(&format!("{}:{key}", key.len()));
    }
    encoded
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
        assert!(!sample_kept("x", 0.0));
        assert!(sample_kept("x", 1.0));
        assert_eq!(sample_kept("x", 0.5), sample_kept("x", 0.5));
    }
}
