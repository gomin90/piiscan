//! Function A — full scan: stream table cells through the rule engine with
//! bounded memory (keyset pagination + optional deterministic sampling).
use tracing::warn;

use crate::db::metadata::{list_columns, list_schemas, list_tables, TableInfo};
use crate::db::stream::{ScanSource, TableReader};
use crate::privacy::{fingerprint, mask_value};
use crate::rules::{CellContext, MIN_CONFIDENCE};

use super::{LocatedFinding, ScanContext, ScanHandle, ScanTableResult};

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
                let ok = ctx
                    .options
                    .tables
                    .iter()
                    .any(|p| {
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
            };
        }
    };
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
    };

    let cols = match list_columns(ctx.kind, &ctx.pool, &table.schema, &table.name).await {
        Ok(c) => c,
        Err(e) => return empty(Some(format!("list_columns: {e}"))),
    };
    if cols.is_empty() {
        return empty(Some("table has no columns".into()));
    }

    // Prefer the first primary-key column as the keyset key (stable, fast).
    let key_column = cols
        .iter()
        .find(|c| c.is_primary_key)
        .map(|c| c.name.clone());

    let source = ScanSource {
        kind: ctx.kind,
        schema: table.schema.clone(),
        table: table.name.clone(),
        columns: cols.clone(),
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
            for (ci, col) in cols.iter().enumerate() {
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
                    findings.push(LocatedFinding {
                        row_no: row.row_no,
                        // Privacy: the key column value is fingerprinted, never
                        // stored/transmitted raw (same value → same fingerprint).
                        row_key: fingerprint(&row.row_key),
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
        findings_truncated: false,
    };
    if capped {
        result.error = Some(format!(
            "findings cap ({MAX_FINDINGS_PER_TABLE}) reached; results truncated"
        ));
    }
    result
}
