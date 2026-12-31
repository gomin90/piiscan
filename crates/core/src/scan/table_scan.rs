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
/// The legacy wrapper remains available; the run pipeline uses the detailed
/// version so selection errors are not silently converted into success.
pub async fn select_tables(ctx: &ScanContext) -> Vec<TableInfo> {
    select_tables_detailed(ctx).await.0
}

pub async fn select_tables_detailed(ctx: &ScanContext) -> (Vec<TableInfo>, Vec<String>) {
    let mut out = Vec::new();
    let mut errors = Vec::new();
    let fallback = || {
        if ctx.kind == crate::db::DbKind::Sqlite {
            "main".to_string()
        } else {
            "public".to_string()
        }
    };
    let schemas = match tokio::time::timeout(
        std::time::Duration::from_secs(10),
        list_schemas(ctx.kind, &ctx.pool),
    )
    .await
    {
        Ok(Ok(s)) if !s.is_empty() => s,
        Ok(Ok(_)) => vec![fallback()],
        Ok(Err(e)) => {
            errors.push(format!("list_schemas: {e}"));
            vec![fallback()]
        }
        Err(_) => {
            errors.push("list_schemas timed out after 10s".into());
            vec![fallback()]
        }
    };
    for schema in &schemas {
        if is_system_schema(ctx.kind, schema) {
            continue;
        }
        let tables = match tokio::time::timeout(
            std::time::Duration::from_secs(10),
            list_tables(ctx.kind, &ctx.pool, schema),
        )
        .await
        {
            Ok(Ok(t)) => t,
            Ok(Err(e)) => {
                errors.push(format!("list_tables {schema}: {e}"));
                warn!(schema, error = %e, "list_tables failed, schema skipped");
                continue;
            }
            Err(_) => {
                errors.push(format!("list_tables {schema} timed out after 10s"));
                continue;
            }
        };
        for t in tables {
            if !ctx.options.tables.is_empty() {
                let full = format!("{}.{}", t.schema, t.name);
                let ok = ctx.options.tables.iter().any(|p| {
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
    (out, errors)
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
                failed: true,
                cursor_strategy: "metadata".into(),
                ..Default::default()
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
        cursor_strategy: "metadata".into(),
        ..Default::default()
    }
}
/// Full scan of one table using the legacy in-memory result path.
pub async fn scan_full(
    ctx: &ScanContext,
    table: &TableInfo,
    handle: &ScanHandle,
    detail_limit: Option<usize>,
) -> ScanTableResult {
    scan_full_with_aggregator(ctx, table, handle, detail_limit, None).await
}

/// Full scan with an optional bounded persistent aggregator. The legacy
/// wrapper above remains available to existing callers and tests.
pub async fn scan_full_with_aggregator(
    ctx: &ScanContext,
    table: &TableInfo,
    handle: &ScanHandle,
    detail_limit: Option<usize>,
    aggregator: Option<&super::aggregator::ResultAggregator>,
) -> ScanTableResult {
    let t0 = std::time::Instant::now();
    let empty = |error: Option<String>| {
        let failed = error.is_some();
        ScanTableResult {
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
            failed,
            ..Default::default()
        }
    };

    let cols = match list_columns(ctx.kind, &ctx.pool, &table.schema, &table.name).await {
        Ok(c) => c,
        Err(e) => return empty(Some(format!("list_columns: {e}"))),
    };
    if cols.is_empty() {
        return empty(Some("table has no columns".into()));
    }

    // PK ordinal, not table column order, defines the lexicographic cursor.
    let mut pk_column_infos: Vec<_> = cols.iter().filter(|c| c.is_primary_key).cloned().collect();
    pk_column_infos.sort_by_key(|c| (c.primary_key_position, c.position));
    let pk_columns: Vec<String> = pk_column_infos.iter().map(|c| c.name.clone()).collect();
    let source_columns = cols
        .iter()
        .filter(|c| !is_binary_data_type(&c.data_type) || c.is_primary_key)
        .cloned()
        .collect::<Vec<_>>();
    if source_columns.is_empty() {
        return empty(Some("no scannable text columns".into()));
    }

    // Binary keys are not compared through a lossy text cast. SQLite also
    // permits NULL in some PK declarations; a NULL cursor cannot use the
    // portable `>` predicate, so use the explicitly non-resumable OFFSET
    // fallback for nullable keys. SQLite metadata marks rowid aliases non-NULL.
    let can_keyset = !pk_columns.is_empty()
        && pk_column_infos
            .iter()
            .all(|c| !is_binary_data_type(&c.data_type) && !c.is_nullable);
    let key_columns = if can_keyset {
        pk_columns.clone()
    } else {
        Vec::new()
    };
    let (cursor_strategy, resume_supported, pagination_note) = if key_columns.is_empty() {
        (
            "offset",
            false,
            Some("PK 없음, NULL 가능 키 또는 binary 키: LIMIT/OFFSET fallback. 안정적인 재개는 지원하지 않으며 원본 테이블 변경 시 중복/누락 가능성이 있습니다.".into()),
        )
    } else {
        (
            "keyset",
            false,
            Some("모든 PK 컬럼의 keyset cursor를 사용합니다. 프로세스 내 페이지네이션은 지원하지만, fingerprint 체크포인트만 저장하므로 영속 재개는 아직 지원하지 않습니다.".into()),
        )
    };

    let source = ScanSource {
        kind: ctx.kind,
        schema: table.schema.clone(),
        table: table.name.clone(),
        columns: source_columns.clone(),
        key_column: key_columns.first().cloned(),
        batch_size: ctx.options.batch_size.max(1),
        max_rows: ctx.options.max_rows,
        sample_rate: ctx.options.sample_rate.clamp(0.0, 1.0),
    };
    let mut reader = TableReader::new_with_key_columns(ctx.pool.clone(), source, key_columns);

    // None means unlimited detail retention; Some(0) means the run budget is
    // already exhausted. The per-table hard cap always remains in force.
    let detail_cap = detail_limit
        .unwrap_or(MAX_FINDINGS_PER_TABLE)
        .min(MAX_FINDINGS_PER_TABLE);
    let mut findings: Vec<LocatedFinding> = Vec::new();
    let mut rows_analyzed: u64 = 0;
    let mut rows_with_findings: u64 = 0;
    let mut findings_count: usize = 0;
    let mut cancelled = false;
    let mut truncated = false;
    let mut cap_note: Option<String> = None;
    let mut persistence_error: Option<String> = None;
    let mut sensitive_review_required = false;

    'batches: loop {
        if handle.is_cancelled() {
            cancelled = true;
            break;
        }
        let batch = match reader
            .next_batch_with_cancel(|| handle.is_cancelled())
            .await
        {
            Ok(batch) => batch,
            Err(error) => {
                let was_cancelled = handle.is_cancelled();
                let mut result = ScanTableResult {
                    schema: table.schema.clone(),
                    table: table.name.clone(),
                    rows_scanned: rows_analyzed,
                    columns_scanned: cols.len(),
                    findings,
                    meta_risks: Vec::new(),
                    error: if was_cancelled {
                        None
                    } else {
                        Some(format!("stream: {error:#}"))
                    },
                    duration_ms: t0.elapsed().as_millis() as u64,
                    findings_truncated: truncated,
                    row_analysis: Vec::new(),
                    sensitive_review_required,
                    stats: super::ScanStats {
                        rows_fetched: reader.fetched_rows(),
                        rows_sampled: reader.sampled_rows(),
                        rows_analyzed,
                        rows_with_findings,
                        findings_count,
                    },
                    failed: !was_cancelled,
                    cancelled: was_cancelled,
                    cursor_strategy: cursor_strategy.into(),
                    resume_supported,
                    pagination_note,
                    checkpoint: reader.cursor_fingerprint(),
                };
                if handle.is_persistent_only() {
                    result.row_analysis.clear();
                } else {
                    super::row_analysis::refresh(&mut result);
                }
                return result;
            }
        };
        if handle.is_cancelled() {
            cancelled = true;
            break;
        }
        for row in &batch.rows {
            if handle.is_cancelled() {
                cancelled = true;
                break 'batches;
            }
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
                pk_values.push(value.to_string());
            }
            let row_key = fingerprint(&row.row_key);
            let mut row_has_findings = false;
            for (ci, col) in source_columns.iter().enumerate() {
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
                for finding in ctx.engine.scan_cell(value, &cx) {
                    if finding.confidence < MIN_CONFIDENCE {
                        continue;
                    }
                    sensitive_review_required |= finding.pii_type.is_sensitive();
                    if let Some(aggregator) = aggregator {
                        let event = super::result_store::FindingEvent {
                            row_no: row.row_no,
                            row_key: row_key.clone(),
                            column: col.name.clone(),
                            data_type: col.data_type.clone(),
                            pii_type: finding.pii_type,
                            confidence: finding.confidence,
                        };
                        if let Err(error) = aggregator.push(event).await {
                            persistence_error = Some(format!("result store: {error:#}"));
                            break 'batches;
                        }
                    }
                    findings_count += 1;
                    row_has_findings = true;
                    if findings.len() >= detail_cap {
                        if !truncated {
                            warn!(
                                table = %table.name,
                                "detail retention cap reached; further finding details dropped"
                            );
                        }
                        truncated = true;
                        cap_note = Some(if detail_limit.is_some() {
                            "keep_detail_hits cap reached; findings truncated".into()
                        } else {
                            format!("findings cap ({MAX_FINDINGS_PER_TABLE}) reached; results truncated")
                        });
                        continue;
                    }
                    if !handle.is_persistent_only() {
                        handle.push_raw_export_record(RawExportRecord {
                            schema: table.schema.clone(),
                            table: table.name.clone(),
                            row_no: row.row_no,
                            row_key: row_key.clone(),
                            pk_columns: pk_columns.clone(),
                            pk_values: pk_values.clone(),
                            column: col.name.clone(),
                            value: value.to_string(),
                            finding: finding.clone(),
                        });
                    }
                    findings.push(LocatedFinding {
                        row_no: row.row_no,
                        row_key: row_key.clone(),
                        pk_columns: pk_columns.clone(),
                        pk_previews: pk_previews.clone(),
                        column: col.name.clone(),
                        masked_preview: mask_value(value, finding.pii_type),
                        finding,
                        ai_verdict: None,
                    });
                }
            }
            rows_analyzed += 1;
            if row_has_findings {
                rows_with_findings += 1;
            }
        }
        if let Some(aggregator) = aggregator {
            if let Err(error) = aggregator.flush().await {
                persistence_error = Some(format!("result store: {error:#}"));
                break;
            }
            let status = if cancelled {
                "cancelled"
            } else if persistence_error.is_some() {
                "failed"
            } else {
                "running"
            };
            if let Err(error) = aggregator
                .persist_progress(
                    reader.fetched_rows(),
                    reader.sampled_rows(),
                    rows_analyzed,
                    reader.cursor_fingerprint(),
                    status,
                )
                .await
            {
                persistence_error = Some(format!("result store progress: {error:#}"));
                break;
            }
        }
        if batch.exhausted {
            break;
        }
    }

    if let Some(aggregator) = aggregator {
        if let Err(error) = aggregator.flush().await {
            persistence_error = Some(format!("result store: {error:#}"));
        }
    }
    let failed = persistence_error.is_some();
    let error = persistence_error.or(cap_note);
    let mut result = ScanTableResult {
        schema: table.schema.clone(),
        table: table.name.clone(),
        rows_scanned: rows_analyzed,
        columns_scanned: cols.len(),
        findings,
        meta_risks: Vec::new(),
        error,
        duration_ms: t0.elapsed().as_millis() as u64,
        findings_truncated: truncated,
        row_analysis: Vec::new(),
        sensitive_review_required,
        stats: super::ScanStats {
            rows_fetched: reader.fetched_rows(),
            rows_sampled: reader.sampled_rows(),
            rows_analyzed,
            rows_with_findings,
            findings_count,
        },
        failed,
        cancelled,
        cursor_strategy: cursor_strategy.into(),
        resume_supported,
        pagination_note,
        checkpoint: reader.cursor_fingerprint(),
    };
    if handle.is_persistent_only() {
        result.row_analysis.clear();
    } else {
        super::row_analysis::refresh(&mut result);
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
