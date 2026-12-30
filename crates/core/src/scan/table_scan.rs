//! Function A — full scan: stream table cells through the rule engine with
//! bounded memory (keyset pagination + optional deterministic sampling).
use tracing::warn;

use crate::db::metadata::{list_columns, list_schemas, list_tables, TableInfo};
use crate::db::stream::{ScanSource, TableReader};
use crate::privacy::{fingerprint, mask_value};
use crate::rules::{CellContext, PiiType, MIN_CONFIDENCE};

use super::{LocatedFinding, RawExportRecord, ScanContext, ScanHandle, ScanTableResult};

/// Hard cap on findings kept per table (prevents memory blow-ups on dirty
/// large tables; row counting continues, a warning is logged).
const MAX_FINDINGS_PER_TABLE: usize = 100_000;

/// System schemas never scanned by default.
fn is_system_schema(kind: crate::db::DbKind, schema: &str) -> bool {
    match kind {
        crate::db::DbKind::Postgres => {
            matches!(schema, "information_schema" | "pg_catalog" | "pg_toast")
        }
        crate::db::DbKind::Mysql => matches!(
            schema,
            "information_schema" | "mysql" | "performance_schema" | "sys"
        ),
        crate::db::DbKind::Sqlite => schema.starts_with("sqlite_"),
    }
}

/// Binary columns are not textual PII evidence. In PostgreSQL, casting `bytea`
/// to text produces a long `\\x...` hex representation whose random digits can
/// trigger many unrelated checksum/shape rules and makes scans unnecessarily
/// expensive. Keep binary PKs for row identification, but never scan their values.
fn is_binary_data_type(data_type: &str) -> bool {
    let t = data_type.to_ascii_lowercase();
    [
        "bytea",
        "blob",
        "binary",
        "varbinary",
        "longblob",
        "mediumblob",
        "tinyblob",
        "image",
    ]
    .iter()
    .any(|kind| t.contains(kind))
}

/// Resolve the table list for a run (allowlist filtered, system excluded).
pub async fn select_tables(ctx: &ScanContext) -> Vec<TableInfo> {
    let mut out = Vec::new();
    let schemas = match list_schemas(ctx.kind, &ctx.pool).await {
        Ok(s) if !s.is_empty() => s,
        _ => vec![if ctx.kind == crate::db::DbKind::Sqlite {
            "main".to_string()
        } else {
            "public".to_string()
        }],
    };
    for schema in &schemas {
        if is_system_schema(ctx.kind, schema) {
            continue;
        }
        let tables = match list_tables(ctx.kind, &ctx.pool, schema).await {
            Ok(t) => t,
            Err(e) => {
                warn!(schema, error = %e, "list_tables failed, schema skipped");
                continue;
            }
        };
        for t in tables {
            if !ctx.options.tables.is_empty() {
                let full = format!("{}.{}", t.schema, t.name);
                let ok = ctx.options.tables.iter().any(|p| {
                    // "schema:*" — whole-schema target (UI schema-level + button)
                    (p.starts_with("schema:") && p.strip_prefix("schema:") == Some(&t.schema[..]))
                        || p == &full
                        || p == &t.name
                });
                if !ok {
                    continue;
                }
            }
            out.push(t);
        }
    }
    out
}

/// Metadata-only scan (Function B for a single table).
pub async fn scan_meta_only(ctx: &ScanContext, table: &TableInfo) -> ScanTableResult {
    let t0 = std::time::Instant::now();
    let (meta_risks, columns_scanned) = match super::meta_scan::analyze_table(ctx, table).await {
        Ok(r) => r,
        Err(e) => {
            return ScanTableResult {
                schema: table.schema.clone(),
                table: table.name.clone(),
                rows_scanned: 0,
                columns_scanned: 0,
                findings: Vec::new(),
                meta_risks: Vec::new(),
                error: Some(e.to_string()),
                duration_ms: t0.elapsed().as_millis() as u64,
                findings_truncated: false,
                row_analysis: Vec::new(),
                sensitive_review_required: false,
            };
        }
    };
    let sensitive_review_required = meta_risks.iter().any(|risk| risk.pii_type.is_sensitive());
    ScanTableResult {
        schema: table.schema.clone(),
        table: table.name.clone(),
        rows_scanned: 0,
        columns_scanned,
        findings: Vec::new(),
        meta_risks,
        error: None,
        duration_ms: t0.elapsed().as_millis() as u64,
        findings_truncated: false,
        row_analysis: Vec::new(),
        sensitive_review_required,
    }
}
/// Full scan of one table: stream batches, run the rule engine per cell.
pub async fn scan_full(
    ctx: &ScanContext,
    table: &TableInfo,
    handle: &ScanHandle,
) -> ScanTableResult {
    let t0 = std::time::Instant::now();
    let empty = |error: Option<String>| ScanTableResult {
        schema: table.schema.clone(),
        table: table.name.clone(),
        rows_scanned: 0,
        columns_scanned: 0,
        findings: Vec::new(),
        meta_risks: Vec::new(),
        error,
        duration_ms: t0.elapsed().as_millis() as u64,
        findings_truncated: false,
        row_analysis: Vec::new(),
        sensitive_review_required: false,
    };

    let cols = match list_columns(ctx.kind, &ctx.pool, &table.schema, &table.name).await {
        Ok(c) => c,
        Err(e) => return empty(Some(format!("list_columns: {e}"))),
    };
    if cols.is_empty() {
        return empty(Some("table has no columns".into()));
    }

    // Keep every PK column for row identification, while using the first
    // non-binary PK as the keyset key (stable, fast). Non-PK binary columns are
    // excluded from the SELECT entirely; binary PKs remain only for identification.
    let pk_columns: Vec<String> = cols
        .iter()
        .filter(|c| c.is_primary_key)
        .map(|c| c.name.clone())
        .collect();
    let source_columns = cols
        .iter()
        .filter(|c| !is_binary_data_type(&c.data_type) || c.is_primary_key)
        .cloned()
        .collect::<Vec<_>>();
    if source_columns.is_empty() {
        return empty(None);
    }
    let key_column = source_columns
        .iter()
        .find(|c| c.is_primary_key && !is_binary_data_type(&c.data_type))
        .map(|c| c.name.clone());

    let source = ScanSource {
        kind: ctx.kind,
        schema: table.schema.clone(),
        table: table.name.clone(),
        columns: source_columns.clone(),
        key_column,
        batch_size: ctx.options.batch_size.max(1),
        max_rows: ctx.options.max_rows,
        sample_rate: ctx.options.sample_rate.clamp(0.0, 1.0),
    };
    let mut reader = TableReader::new(ctx.pool.clone(), source);

    let mut findings: Vec<LocatedFinding> = Vec::new();
    let mut rows_scanned: u64 = 0;
    let mut capped = false;

    loop {
        if handle.is_cancelled() {
            break;
        }
        let batch = match reader.next_batch().await {
            Ok(b) => b,
            Err(e) => {
                return ScanTableResult {
                    error: Some(format!("stream: {e:#}")),
                    rows_scanned,
                    columns_scanned: cols.len(),
                    findings,
                    ..empty(None)
                };
            }
        };
        rows_scanned += batch.rows.len() as u64;
        for row in &batch.rows {
            let mut pk_previews = Vec::with_capacity(pk_columns.len());
            let mut pk_values = Vec::with_capacity(pk_columns.len());
            for name in &pk_columns {
                let value = source_columns
                    .iter()
                    .position(|c| &c.name == name)
                    .and_then(|idx| row.cells.get(idx))
                    .and_then(|cell| cell.value.as_deref())
                    .unwrap_or("");
                pk_previews.push(mask_value(value, PiiType::OtherPii));
                // Raw PK values stay in RawExportRecord, never in ScanResult.
                pk_values.push(value.to_string());
            }
            for (ci, col) in source_columns.iter().enumerate() {
                // Binary PKs are retained above for row identification only.
                if is_binary_data_type(&col.data_type) {
                    continue;
                }
                let Some(cell) = row.cells.get(ci) else {
                    continue;
                };
                let Some(value) = cell.value.as_deref() else {
                    continue;
                };
                let cx = CellContext {
                    table: Some(table.name.clone()),
                    column: Some(col.name.clone()),
                    column_type: Some(col.data_type.clone()),
                    column_comment: col.comment.clone(),
                };
                for f in ctx.engine.scan_cell(value, &cx) {
                    if f.confidence < MIN_CONFIDENCE {
                        continue;
                    }
                    if findings.len() >= MAX_FINDINGS_PER_TABLE {
                        if !capped {
                            capped = true;
                            warn!(
                                table = %table.name,
                                "findings cap reached for table; further findings dropped"
                            );
                        }
                        break;
                    }
                    let row_key = fingerprint(&row.row_key);
                    handle.push_raw_export_record(RawExportRecord {
                        schema: table.schema.clone(),
                        table: table.name.clone(),
                        row_no: row.row_no,
                        row_key: row_key.clone(),
                        pk_columns: pk_columns.clone(),
                        pk_values: pk_values.clone(),
                        column: col.name.clone(),
                        value: value.to_string(),
                        finding: f.clone(),
                    });
                    findings.push(LocatedFinding {
                        row_no: row.row_no,
                        // The public result DTO contains only the fingerprint;
                        // raw PK/cell values are kept separately for CSV export.
                        row_key,
                        pk_columns: pk_columns.clone(),
                        pk_previews: pk_previews.clone(),
                        column: col.name.clone(),
                        masked_preview: mask_value(value, f.pii_type),
                        finding: f,
                        ai_verdict: None,
                    });
                }
            }
        }
        if batch.exhausted {
            break;
        }
        // Per-batch progress tick.
        let _ = &mut reader;
    }

    let mut result = ScanTableResult {
        schema: table.schema.clone(),
        table: table.name.clone(),
        rows_scanned,
        columns_scanned: cols.len(),
        findings,
        meta_risks: Vec::new(),
        error: None,
        duration_ms: t0.elapsed().as_millis() as u64,
        findings_truncated: capped,
        row_analysis: Vec::new(),
        sensitive_review_required: false,
    };
    super::row_analysis::refresh(&mut result);
    if capped {
        result.error = Some(format!(
            "findings cap ({MAX_FINDINGS_PER_TABLE}) reached; results truncated"
        ));
    }
    result
}

#[cfg(test)]
mod tests {
    use super::is_binary_data_type;

    #[test]
    fn binary_types_are_excluded_from_text_scanning() {
        for data_type in ["bytea", "BLOB", "varbinary(16)", "longblob", "image"] {
            assert!(is_binary_data_type(data_type), "{data_type}");
        }
        for data_type in ["text", "character varying(50)", "uuid", "timestamp"] {
            assert!(!is_binary_data_type(data_type), "{data_type}");
        }
    }
}
