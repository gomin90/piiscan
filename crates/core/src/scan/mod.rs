//! Scan pipeline: orchestration, run state, progress/cancellation, results.
pub mod meta_scan;
pub mod row_analysis;
pub mod table_scan;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use anyhow::Context as _;
use serde::{Deserialize, Serialize};

use crate::ai::AiEngine;
use crate::db::AnyPool;
use crate::models::ModelManager;
use crate::rules::{Finding, PiiType, RuleEngine};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScanMode {
    /// Metadata-only: schema + comments + column names (+ stats), no cell reads.
    MetaOnly,
    /// Full: streams cells through the rule engine (and optional AI review).
    Full,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScanStatus {
    #[default]
    Pending,
    Running,
    Paused,
    Done,
    Failed,
    Cancelled,
}

impl ScanStatus {
    pub fn is_terminal(&self) -> bool {
        matches!(
            self,
            ScanStatus::Done | ScanStatus::Failed | ScanStatus::Cancelled
        )
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScanTableResult {
    pub schema: String,
    pub table: String,
    pub rows_scanned: u64,
    pub columns_scanned: usize,
    pub findings: Vec<LocatedFinding>,
    /// Metadata-only risks (Function B): column name/comment/type hints.
    pub meta_risks: Vec<MetaRisk>,
    pub error: Option<String>,
    pub duration_ms: u64,
    /// True when findings were truncated by the retention cap
    /// (`settings.keep_detail_hits`); the raw rows keep being counted.
    pub findings_truncated: bool,
    /// Row-level summaries for rows with at least one finding. The fields are
    /// defaulted so older serialized results remain readable.
    #[serde(default)]
    pub row_analysis: Vec<row_analysis::RowAnalysis>,
    /// True when cell findings or metadata risks require sensitive-data review.
    #[serde(default)]
    pub sensitive_review_required: bool,
}

/// A rule/AI finding located at a concrete row+column.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocatedFinding {
    pub row_no: u64,
    /// Salted fingerprint of the key column value (never the raw value),
    /// else `r<row_no>` fingerprint. Groups equal rows without leaking keys.
    pub row_key: String,
    /// Primary-key column names, in table order. Empty for tables without a PK.
    #[serde(default)]
    pub pk_columns: Vec<String>,
    /// Masked PK values in the same order as `pk_columns`; never raw PK values.
    #[serde(default)]
    pub pk_previews: Vec<String>,
    pub column: String,
    /// Masked preview of the detected cell value (`privacy::mask_value`).
    /// Never the raw value — safe for UI/reports.
    pub masked_preview: String,
    pub finding: Finding,
    /// AI second-pass verdict: "confirmed" (metadata matched) or "rule"
    /// (kept rule verdict). `None` when the AI pass did not run.
    #[serde(default)]
    pub ai_verdict: Option<String>,
}

/// Raw values retained only in memory for an explicit, user-requested CSV export.
/// This type is never serialized into `ScanResult` or sent over Tauri IPC.
/// The normal UI and HTML report continue to use masked DTO fields only.
#[derive(Clone)]
pub struct RawExportRecord {
    pub schema: String,
    pub table: String,
    pub row_no: u64,
    pub row_key: String,
    pub pk_columns: Vec<String>,
    pub pk_values: Vec<String>,
    pub column: String,
    pub value: String,
    pub finding: Finding,
}

/// Metadata-level PII risk (no cell data read): column name/comment/type
/// suggests the column *may* contain PII.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MetaRisk {
    pub schema: String,
    pub table: String,
    pub column: String,
    pub data_type: String,
    pub comment: Option<String>,
    pub pii_type: PiiType,
    pub reason: String,
    pub confidence: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScanSummary {
    pub run_id: String,
    pub connection_label: String,
    pub mode: ScanMode,
    pub status: ScanStatus,
    pub started_at: String,
    pub finished_at: Option<String>,
    pub tables_total: usize,
    pub tables_done: usize,
    pub rows_scanned: u64,
    pub findings_total: usize,
    pub duration_ms: u64,
    pub ai_review_applied: bool,
    pub ai_notes: Vec<String>,
}

/// Live progress emitted during a run (UI polls or subscribes).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ScanProgress {
    pub run_id: String,
    pub status: ScanStatus,
    pub current_table: Option<String>,
    pub tables_total: usize,
    pub tables_done: usize,
    pub rows_scanned: u64,
    pub findings_total: usize,
    /// Rows scanned in the current table (resumable runs may restart).
    pub rows_in_table: u64,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScanResult {
    pub summary: ScanSummary,
    pub tables: Vec<ScanTableResult>,
}

/// Handle used to start/poll/cancel a scan. Cloning is cheap (Arc).
#[derive(Clone)]
pub struct ScanHandle {
    inner: Arc<ScanInner>,
}

struct ScanInner {
    progress: Mutex<ScanProgress>,
    cancel: AtomicBool,
    result: Mutex<Option<ScanResult>>,
    /// Raw export records are capped together with `result.findings`.
    raw_records: Mutex<Vec<RawExportRecord>>,
}

impl ScanInner {
    fn set_status(&self, status: ScanStatus, message: impl Into<String>) {
        let mut p = self.progress.lock().expect("progress lock");
        p.status = status;
        p.message = message.into();
    }
}
/// Options for one scan run.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScanOptions {
    pub mode: ScanMode,
    /// Table allowlist (empty = all user tables).
    pub tables: Vec<String>,
    /// Batch size for streaming reads.
    pub batch_size: usize,
    /// 0 = unlimited.
    pub max_rows: u64,
    /// 1.0 = every row; < 1.0 = deterministic hash sampling.
    pub sample_rate: f64,
    /// Run the (optional) AI review pass on ambiguous findings.
    pub ai_review: bool,
    /// Re-scan columns previously marked clean (off by default).
    pub include_clean: bool,
}

impl Default for ScanOptions {
    fn default() -> Self {
        Self {
            mode: ScanMode::Full,
            tables: Vec::new(),
            batch_size: 5_000,
            max_rows: 0,
            sample_rate: 1.0,
            ai_review: false,
            include_clean: false,
        }
    }
}

/// Scan context shared by all tables of a run.
pub struct ScanContext {
    pub pool: AnyPool,
    pub kind: crate::db::DbKind,
    pub engine: Arc<RuleEngine>,
    pub ai: Arc<AiEngine>,
    pub _models: Arc<ModelManager>,
    pub options: ScanOptions,
    pub label: String,
}

impl ScanContext {
    pub fn connection_label(&self) -> String {
        self.label.clone()
    }
}

impl ScanHandle {
    pub fn progress(&self) -> ScanProgress {
        self.inner.progress.lock().expect("progress lock").clone()
    }

    pub fn result(&self) -> Option<ScanResult> {
        self.inner.result.lock().expect("result lock").clone()
    }

    /// Return raw records for the app's explicit CSV export command only.
    /// There is no Tauri command that serializes this method's return value.
    pub fn raw_export_records(&self) -> Vec<RawExportRecord> {
        self.inner
            .raw_records
            .lock()
            .expect("raw export records lock")
            .clone()
    }

    pub(crate) fn push_raw_export_record(&self, record: RawExportRecord) {
        self.inner
            .raw_records
            .lock()
            .expect("raw export records lock")
            .push(record);
    }

    /// Keep the raw records aligned with a retention-capped finding list.
    pub(crate) fn truncate_raw_export_records(&self, schema: &str, table: &str, keep: usize) {
        let mut records = self
            .inner
            .raw_records
            .lock()
            .expect("raw export records lock");
        let mut seen = 0usize;
        records.retain(|record| {
            if record.schema == schema && record.table == table {
                let keep_record = seen < keep;
                seen += 1;
                keep_record
            } else {
                true
            }
        });
    }

    pub fn cancel(&self) {
        self.inner.cancel.store(true, Ordering::SeqCst);
        self.inner.set_status(ScanStatus::Cancelled, "취소 요청됨");
    }

    pub fn is_cancelled(&self) -> bool {
        self.inner.cancel.load(Ordering::SeqCst)
    }
    /// Run the scan to completion (blocking the calling task).
    pub async fn run(self, ctx: Arc<ScanContext>) -> ScanResult {
        let opts = ctx.options.clone();
        let handle = self.clone();
        let tables = table_scan::select_tables(&ctx).await;
        let total = tables.len();
        {
            let mut p = handle.inner.progress.lock().expect("progress lock");
            p.tables_total = total;
            p.status = ScanStatus::Running;
            p.message = format!("{total}개 테이블 스캔 시작");
        }

        let mut results = Vec::with_capacity(total);
        let mut rows_total = 0u64;
        let mut findings_total = 0usize;
        let mut ai_notes = Vec::new();
        let mut ai_review_applied = false;
        // Retention cap from app settings (config.rs is read-only here, so the
        // scan pipeline consumes it directly). 0 = unlimited.
        let retention_hits =
            crate::config::load_settings(&crate::config::AppPaths::resolve()).keep_detail_hits;
        let start = std::time::Instant::now();
        let started_at = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        let run_id = handle.progress().run_id.clone();

        for (i, t) in tables.iter().enumerate() {
            if handle.is_cancelled() {
                break;
            }
            {
                let mut p = handle.inner.progress.lock().expect("progress lock");
                p.current_table = Some(format!("{}.{}", t.schema, t.name));
                p.message = format!("({}/{}) {}.{} 스캔 중", i + 1, total, t.schema, t.name);
            }
            let mut table_result = match opts.mode {
                ScanMode::MetaOnly => table_scan::scan_meta_only(&ctx, t).await,
                ScanMode::Full => {
                    let r = table_scan::scan_full(&ctx, t, &handle).await;
                    if opts.ai_review {
                        match maybe_ai_review(&ctx, &r).await {
                            Ok(Some((extra, notes))) => {
                                ai_review_applied = true;
                                ai_notes.extend(notes);
                                // The AI pass returns the full updated finding
                                // list (same detections, adjusted confidence +
                                // verdict), so it replaces rather than merges.
                                ScanTableResult {
                                    findings: extra,
                                    ..r
                                }
                            }
                            Ok(None) => r,
                            Err(e) => {
                                ai_notes
                                    .push(format!("{}.{}: AI 리뷰 스킵 — {e}", t.schema, t.name));
                                r
                            }
                        }
                    } else {
                        r
                    }
                }
            };
            // Recompute row summaries after the optional AI metadata pass so
            // confidence/verdict updates are reflected without raw values.
            row_analysis::refresh(&mut table_result);
            // Retention cap (settings.keep_detail_hits): bound findings kept
            // per run. Excess is truncated and surfaced via the display field.
            if retention_hits > 0 && findings_total + table_result.findings.len() > retention_hits {
                let keep = retention_hits.saturating_sub(findings_total);
                table_result.findings.truncate(keep);
                handle.truncate_raw_export_records(&t.schema, &t.name, keep);
                table_result.findings_truncated = true;
                let note =
                    format!("keep_detail_hits cap ({retention_hits}) reached; findings truncated");
                table_result.error = Some(match table_result.error {
                    Some(e) => format!("{e}; {note}"),
                    None => note,
                });
            }
            rows_total += table_result.rows_scanned;
            findings_total += table_result.findings.len() + table_result.meta_risks.len();
            {
                let mut p = handle.inner.progress.lock().expect("progress lock");
                p.tables_done = i + 1;
                p.rows_scanned = rows_total;
                p.findings_total = findings_total;
                p.rows_in_table = table_result.rows_scanned;
            }
            results.push(table_result);
        }

        let status = if handle.is_cancelled() {
            ScanStatus::Cancelled
        } else {
            ScanStatus::Done
        };
        let summary = ScanSummary {
            run_id,
            connection_label: ctx.connection_label(),
            mode: opts.mode,
            status,
            started_at,
            finished_at: Some(
                chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
            ),
            tables_total: total,
            tables_done: results.len(),
            rows_scanned: rows_total,
            findings_total,
            duration_ms: start.elapsed().as_millis() as u64,
            ai_review_applied,
            ai_notes,
        };
        let result = ScanResult {
            summary,
            tables: results,
        };
        *handle.inner.result.lock().expect("result lock") = Some(result.clone());
        {
            let mut p = handle.inner.progress.lock().expect("progress lock");
            p.status = result.summary.status;
            p.message = format!("완료: {}개 findings", result.summary.findings_total);
        }
        result
    }
}

/// Test-only dedupe helper for the intended merge semantics. The current AI
/// pass replaces the finding list, so this is kept for regression coverage.
#[cfg(test)]
fn merge_findings(
    mut base: Vec<LocatedFinding>,
    extra: Vec<LocatedFinding>,
) -> Vec<LocatedFinding> {
    base.extend(extra);
    base.sort_by(|a, b| {
        (a.row_no, &a.column, a.finding.pii_type).cmp(&(b.row_no, &b.column, b.finding.pii_type))
    });
    base.dedup_by(|a, b| {
        a.row_no == b.row_no && a.column == b.column && a.finding.pii_type == b.finding.pii_type
    });
    base
}

/// AI review helper: returns Some((extra_findings, notes)) when the AI pass
/// produced results. Errors are surfaced to the caller (skipped review).
async fn maybe_ai_review(
    ctx: &ScanContext,
    r: &ScanTableResult,
) -> anyhow::Result<Option<(Vec<LocatedFinding>, Vec<String>)>> {
    // Offline, metadata-driven second pass. It never reads raw PII — it only
    // uses column metadata (name/type/comment) to confirm or keep rule verdicts.
    let cols = crate::db::metadata::list_columns(ctx.kind, &ctx.pool, &r.schema, &r.table)
        .await
        .context("failed to load column metadata for AI review")?;
    let meta: Vec<crate::ai::heuristic::ColumnMeta> = cols
        .iter()
        .map(|c| crate::ai::heuristic::ColumnMeta {
            name: c.name.clone(),
            data_type: c.data_type.clone(),
            comment: c.comment.clone(),
        })
        .collect();

    let items: Vec<crate::ai::JudgeItem> = r
        .findings
        .iter()
        .enumerate()
        .map(|(i, f)| crate::ai::JudgeItem {
            id: i as u64,
            column: f.column.clone(),
            masked_value: f.masked_preview.clone(),
            candidates: vec![f.finding.pii_type],
            context_note: String::new(),
        })
        .collect();
    if items.is_empty() {
        return Ok(None);
    }

    let outcomes = crate::ai::heuristic::judge(&items, &meta);
    let mut confirmed = 0usize;
    let mut kept = 0usize;
    let updated: Vec<LocatedFinding> = r
        .findings
        .iter()
        .enumerate()
        .map(|(i, f)| {
            let mut f = f.clone();
            match outcomes.get(i) {
                Some(o) if o.chosen.is_some() => {
                    confirmed += 1;
                    f.finding.confidence = f.finding.confidence.max(o.confidence);
                    f.finding.detail = format!("{} +ai_meta", f.finding.detail);
                    f.ai_verdict = Some("confirmed".into());
                }
                _ => {
                    kept += 1;
                    f.ai_verdict = Some("rule".into());
                }
            }
            f
        })
        .collect();

    let notes = vec![format!(
        "AI(heuristic) 2차 판정: {}건 확인 / {}건 규칙 유지",
        confirmed, kept
    )];
    Ok(Some((updated, notes)))
}

/// Create a handle + spawn the scan on a background task.
/// Returns the handle immediately; poll [`ScanHandle::progress`] /
/// [`ScanHandle::result`] for state.
pub fn start_scan(ctx: Arc<ScanContext>) -> ScanHandle {
    let handle = ScanHandle {
        inner: Arc::new(ScanInner {
            progress: Mutex::new(ScanProgress {
                run_id: format!("run-{}", uuid::Uuid::new_v4()),
                status: ScanStatus::Pending,
                ..Default::default()
            }),
            cancel: AtomicBool::new(false),
            result: Mutex::new(None),
            raw_records: Mutex::new(Vec::new()),
        }),
    };
    let h = handle.clone();
    tokio::spawn(async move {
        let result = h.clone().run(ctx).await;
        // Mark failed on panic-free error paths handled inside run().
        let _ = result;
    });
    handle
}

/// Convenience: run a scan to completion within this call.
pub async fn run_scan_once(ctx: Arc<ScanContext>) -> ScanResult {
    start_scan(ctx).await_run().await
}

impl ScanHandle {
    async fn await_run(self) -> ScanResult {
        // `run` is already spawned; wait for the result via progress polling.
        let interval = std::time::Duration::from_millis(100);
        loop {
            let p = self.progress();
            match p.status {
                ScanStatus::Done | ScanStatus::Failed | ScanStatus::Cancelled => {
                    if let Some(r) = self.result() {
                        return r;
                    }
                    // Terminal but result not yet written — one more tick.
                    tokio::time::sleep(interval).await;
                }
                _ => tokio::time::sleep(interval).await,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::VerdictSource;

    fn lf(row: u64, col: &str, pii: PiiType) -> LocatedFinding {
        LocatedFinding {
            row_no: row,
            row_key: "abcdef012345".into(),
            pk_columns: vec!["id".into()],
            pk_previews: vec!["*".into()],
            column: col.into(),
            masked_preview: "9501**-1******".into(),
            finding: Finding {
                pii_type: pii,
                confidence: 0.9,
                source: VerdictSource::Rule,
                detail: "checksum_ok".into(),
                span: None,
            },
            ai_verdict: None,
        }
    }

    #[test]
    fn merge_findings_dedupes_same_row_column_rule() {
        let base = vec![lf(1, "a", PiiType::Srn), lf(2, "b", PiiType::EmailAddress)];
        // AI pass re-reports the same detection → must collapse to one.
        let extra = vec![lf(1, "a", PiiType::Srn), lf(2, "b", PiiType::Srn)];
        let merged = merge_findings(base, extra);
        assert_eq!(merged.len(), 3);
        // Sorted by (row_no, column, pii_type); Srn precedes EmailAddress
        // in enum declaration order.
        assert_eq!(merged[0].row_no, 1);
        assert_eq!(merged[0].column, "a");
        assert_eq!(merged[1].row_no, 2);
        assert_eq!(merged[1].finding.pii_type, PiiType::Srn);
        assert_eq!(merged[2].finding.pii_type, PiiType::EmailAddress);
    }

    #[test]
    fn merge_findings_keeps_distinct_rules_on_same_cell() {
        let base = vec![lf(1, "a", PiiType::Srn)];
        let extra = vec![lf(1, "a", PiiType::DateOfBirth)];
        let merged = merge_findings(base, extra);
        assert_eq!(
            merged.len(),
            2,
            "different pii_type on one cell must survive"
        );
    }
}
