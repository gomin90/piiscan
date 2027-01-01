//! Scan pipeline: orchestration, run state, progress/cancellation, results.
pub mod aggregator;
pub mod meta_scan;
pub mod planner;
pub mod result_store;
pub mod row_analysis;
pub mod table_scan;
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use anyhow::Context as _;
use serde::{Deserialize, Serialize};

use crate::ai::AiEngine;
use crate::db::AnyPool;
use crate::models::ModelManager;
use crate::rules::{Finding, PiiType, RuleEngine};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScanMode {
    /// Metadata-only: schema + comments + column names (+ stats), no cell reads.
    MetaOnly,
    /// Full: streams cells through the rule engine (and optional AI review).
    #[default]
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
    /// Some tables succeeded and at least one table/selection step failed.
    Partial,
    Failed,
    Cancelled,
}

impl ScanStatus {
    pub fn is_terminal(&self) -> bool {
        matches!(
            self,
            ScanStatus::Done | ScanStatus::Partial | ScanStatus::Failed | ScanStatus::Cancelled
        )
    }
}

/// Processing-stage counters. These are additive and defaulted so older
/// serialized results remain readable. `rows_scanned` remains the legacy
/// analyzed-row count; the new fields distinguish DB I/O from analysis.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ScanStats {
    #[serde(default)]
    pub rows_fetched: u64,
    #[serde(default)]
    pub rows_sampled: u64,
    #[serde(default)]
    pub rows_analyzed: u64,
    #[serde(default)]
    pub rows_with_findings: u64,
    /// All accepted cell findings before detail retention, including dropped samples.
    #[serde(default)]
    pub findings_count: usize,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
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
    #[serde(default)]
    pub stats: ScanStats,
    /// True only for an actual table failure, not for retention warnings.
    #[serde(default)]
    pub failed: bool,
    #[serde(default)]
    pub cancelled: bool,
    /// `keyset`, `offset`, or `metadata`.
    #[serde(default)]
    pub cursor_strategy: String,
    /// True only when a persistent checkpoint can actually restore the scan.
    /// Keyset pagination alone does not set this flag.
    #[serde(default)]
    pub resume_supported: bool,
    #[serde(default)]
    pub pagination_note: Option<String>,
    /// Salted fingerprint of the last keyset cursor; never a raw key.
    #[serde(default)]
    pub checkpoint: Option<String>,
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

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ScanSummary {
    pub run_id: String,
    pub connection_label: String,
    pub mode: ScanMode,
    pub status: ScanStatus,
    pub started_at: String,
    pub finished_at: Option<String>,
    pub tables_total: usize,
    pub tables_done: usize,
    #[serde(default)]
    pub tables_failed: usize,
    pub rows_scanned: u64,
    pub findings_total: usize,
    #[serde(default)]
    pub stats: ScanStats,
    #[serde(default)]
    pub selection_errors: Vec<String>,
    pub duration_ms: u64,
    pub ai_review_applied: bool,
    pub ai_notes: Vec<String>,
    /// Persistent-store/planner warnings; older serialized results default to empty.
    #[serde(default)]
    pub persistence_notes: Vec<String>,
}

/// Live progress emitted during a run (UI polls or subscribes).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ScanProgress {
    pub run_id: String,
    pub status: ScanStatus,
    pub current_table: Option<String>,
    pub tables_total: usize,
    pub tables_done: usize,
    #[serde(default)]
    pub tables_failed: usize,
    pub rows_scanned: u64,
    pub findings_total: usize,
    #[serde(default)]
    pub stats: ScanStats,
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
    /// SQLite sidecar for the new paged result API. The legacy result field is
    /// retained only for backward-compatible IPC/export clients.
    store: Mutex<Option<result_store::ResultStore>>,
    persistent_only: AtomicBool,
}

/// Reference-counted, process-local sidecar protection. A scan worker and an
/// export can protect the same run independently; dropping one lease must not
/// make the other lease unsafe.
static RETENTION_PROTECTIONS: OnceLock<Mutex<HashMap<String, usize>>> = OnceLock::new();
static RETENTION_OPERATION_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

pub(crate) fn retention_operation_lock() -> &'static Mutex<()> {
    RETENTION_OPERATION_LOCK.get_or_init(|| Mutex::new(()))
}

fn retention_protections() -> &'static Mutex<HashMap<String, usize>> {
    RETENTION_PROTECTIONS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn register_retention_protection(run_id: &str) {
    let mut protections = retention_protections()
        .lock()
        .expect("retention protections lock");
    *protections.entry(run_id.to_string()).or_insert(0) += 1;
}

fn unregister_retention_protection(run_id: &str) {
    let mut protections = retention_protections()
        .lock()
        .expect("retention protections lock");
    if let Some(count) = protections.get(run_id).copied() {
        if count <= 1 {
            protections.remove(run_id);
        } else {
            protections.insert(run_id.to_string(), count - 1);
        }
    }
}

/// RAII lease for a run that must not be removed by automatic retention.
/// Finished scans do not need a lease merely because their handle remains in
/// the app's bounded handle cache; active workers and in-flight exports do.
#[must_use]
pub struct RunProtectionGuard {
    run_id: String,
    /// Keep the OS lock file open until the lease ends. The file itself is
    /// deliberately retained; unlinking a locked inode can let waiters open
    /// different inodes and defeat mutual exclusion.
    lock_file: Option<File>,
}

impl RunProtectionGuard {
    fn build(run_id: &str, lock_file: Option<File>) -> Self {
        let _operation = retention_operation_lock()
            .lock()
            .expect("retention operation lock");
        register_retention_protection(run_id);
        Self {
            run_id: run_id.to_string(),
            lock_file,
        }
    }

    /// In-process lease for tests or callers that already serialize access.
    /// Use `new_for_paths` when another process may prune the same directory.
    pub fn new(run_id: &str) -> Self {
        Self::build(run_id, None)
    }

    /// Acquire a shared cross-process sidecar lock without waiting. Scans,
    /// exports and readers may hold shared leases concurrently; delete/prune
    /// require an exclusive lock. Lock files are released by the OS when a
    /// process exits. A conflicting exclusive operation returns an error.
    pub fn new_for_paths(paths: &crate::config::AppPaths, run_id: &str) -> anyhow::Result<Self> {
        Self::try_new_for_paths(paths, run_id)
    }

    /// Non-blocking variant for GUI exports: an active exclusive lock is an
    /// error rather than a reason to hold the app's operation mutex while
    /// waiting. Shared scan/export/read leases remain compatible.
    pub fn try_new_for_paths(
        paths: &crate::config::AppPaths,
        run_id: &str,
    ) -> anyhow::Result<Self> {
        let file = result_store::ResultStore::open_retention_lock(paths, run_id)?;
        file.try_lock_shared()
            .map_err(|error| anyhow::anyhow!("run sidecar is locked: {run_id}: {error}"))?;
        Ok(Self::build(run_id, Some(file)))
    }
}

impl Drop for RunProtectionGuard {
    fn drop(&mut self) {
        let _operation = retention_operation_lock()
            .lock()
            .expect("retention operation lock");
        unregister_retention_protection(&self.run_id);
        // Close while holding the operation lock, after unregistering. This
        // releases the OS lock without unlinking the shared lock inode.
        drop(self.lock_file.take());
    }
}

/// Current process-local leases, including scans and GUI exports.
pub fn retention_protected_run_ids() -> HashSet<String> {
    retention_protections()
        .lock()
        .expect("retention protections lock")
        .keys()
        .cloned()
        .collect()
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

/// Persistent scans keep only a small compatibility sample in the current
/// table while aggregate events go to SQLite. The legacy path retains its
/// existing configurable detail policy.
const PERSISTENT_DETAIL_CAP: usize = 1_000;

impl ScanHandle {
    pub fn progress(&self) -> ScanProgress {
        self.inner.progress.lock().expect("progress lock").clone()
    }

    /// Legacy full-result view. Persistent handles intentionally return `None`;
    /// their detailed results are queried through `persistent_store()` pages.
    pub fn result(&self) -> Option<ScanResult> {
        if self.is_persistent_only() {
            return None;
        }
        self.inner.result.lock().expect("result lock").clone()
    }

    /// Return raw records for the app's explicit CSV export command only.
    /// There is no Tauri command that serializes this method's return value.
    /// Persistent handles never retain raw export records.
    /// Open handle for the new persistent, paged result APIs.
    pub fn persistent_store(&self) -> Option<result_store::ResultStore> {
        let mut store = self
            .inner
            .store
            .lock()
            .expect("result store lock")
            .clone()?;
        // Finalization releases the cached store's lease. Reacquire it on the
        // clone while holding the store mutex, so a concurrent delete cannot
        // slip between a terminal-status check and an unprotected clone.
        store.ensure_retention_lock().ok()?;
        Some(store)
    }

    pub fn raw_export_records(&self) -> Vec<RawExportRecord> {
        if self.is_persistent_only() {
            return Vec::new();
        }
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

    pub fn cancel(&self) {
        self.inner.cancel.store(true, Ordering::SeqCst);
        // Cancellation is a request, not proof that the worker has stopped.
        // Keep the run non-terminal until `run` has persisted its final summary;
        // otherwise the UI can read a partially written result store.
        let mut progress = self.inner.progress.lock().expect("progress lock");
        if !progress.status.is_terminal() {
            progress.message = "취소 요청됨; 스캔 종료를 기다리는 중".into();
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.inner.cancel.load(Ordering::SeqCst)
    }

    pub fn is_persistent_only(&self) -> bool {
        self.inner.persistent_only.load(Ordering::SeqCst)
    }
    /// Run the scan to completion (blocking the calling task).
    pub async fn run(self, ctx: Arc<ScanContext>) -> ScanResult {
        // Also cover direct callers of `run`; the spawned worker in
        // `start_scan_inner` holds a second shared lease while the run is pending.
        let _protection = match RunProtectionGuard::new_for_paths(
            &crate::config::AppPaths::resolve(),
            &self.progress().run_id,
        ) {
            Ok(protection) => protection,
            Err(error) => {
                return fail_scan_before_start(
                    &self,
                    format!("sidecar protection unavailable: {error:#}"),
                );
            }
        };
        let opts = ctx.options.clone();
        let handle = self.clone();
        let (tables, selection_errors) = table_scan::select_tables_detailed(&ctx).await;
        let total = tables.len();
        {
            let mut p = handle.inner.progress.lock().expect("progress lock");
            p.tables_total = total;
            p.status = ScanStatus::Running;
            p.message = format!("{total}개 테이블 스캔 시작");
        }

        let mut results = Vec::with_capacity(total);
        let mut totals = ScanStats::default();
        let mut findings_total = 0usize;
        let mut stored_details_total = 0usize;
        let mut tables_failed = 0usize;
        let mut tables_done = 0usize;
        let mut succeeded = 0usize;
        let mut any_cancelled = false;
        let mut ai_notes = Vec::new();
        let mut ai_review_applied = false;
        // Retention cap from app settings. 0 = unlimited; a remaining budget of
        // Some(0) means no more detail may be stored in subsequent tables.
        let retention_hits =
            crate::config::load_settings(&crate::config::AppPaths::resolve()).keep_detail_hits;
        let start = std::time::Instant::now();
        let started_at = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        let run_id = handle.progress().run_id.clone();
        let mut persistence_notes = Vec::new();
        let paths = crate::config::AppPaths::resolve();
        let mut store = match result_store::ResultStore::open_for_run(&paths, &run_id).await {
            Ok(store) => Some(store),
            Err(error) => {
                persistence_notes.push(format!("result store unavailable: {error:#}"));
                None
            }
        };
        if let Some(existing) = store.clone() {
            *handle.inner.store.lock().expect("result store lock") = Some(existing.clone());
            let plan_report = planner::plan_tables(&ctx, &run_id, &tables).await;
            persistence_notes.extend(plan_report.errors);
            let initial_summary = ScanSummary {
                run_id: run_id.clone(),
                connection_label: ctx.connection_label(),
                mode: opts.mode,
                status: ScanStatus::Running,
                started_at: started_at.clone(),
                finished_at: None,
                tables_total: total,
                tables_done: 0,
                tables_failed: 0,
                rows_scanned: 0,
                findings_total: 0,
                stats: ScanStats::default(),
                selection_errors: selection_errors.clone(),
                duration_ms: 0,
                ai_review_applied: false,
                ai_notes: Vec::new(),
                persistence_notes: persistence_notes.clone(),
            };
            if let Err(error) = existing
                .create_run(
                    &initial_summary,
                    &opts,
                    &ctx.connection_label(),
                    "builtin-rules-v1",
                    &plan_report.plans,
                )
                .await
            {
                persistence_notes.push(format!("result store initialization failed: {error:#}"));
                store = None;
                *handle.inner.store.lock().expect("result store lock") = None;
            } else if let Err(error) = existing.set_database_type(&run_id, ctx.kind.label()).await {
                persistence_notes.push(format!("database type metadata failed: {error:#}"));
            }
        }

        // If the sidecar cannot be initialized, retain the legacy result/export
        // path instead of silently dropping a persistent run's results.
        if handle.is_persistent_only() && store.is_none() {
            handle.inner.persistent_only.store(false, Ordering::SeqCst);
            persistence_notes.push(
                "persistent result store unavailable; legacy in-memory result fallback used".into(),
            );
        }

        for (i, t) in tables.iter().enumerate() {
            if handle.is_cancelled() {
                break;
            }
            {
                let mut p = handle.inner.progress.lock().expect("progress lock");
                p.current_table = Some(format!("{}.{}", t.schema, t.name));
                p.message = format!("({}/{}) {}.{} 스캔 중", i + 1, total, t.schema, t.name);
            }
            let aggregator = store.as_ref().map(|store| {
                aggregator::ResultAggregator::new(
                    store.clone(),
                    run_id.clone(),
                    t.schema.clone(),
                    t.name.clone(),
                )
            });
            let mut table_result = match opts.mode {
                ScanMode::MetaOnly => table_scan::scan_meta_only(&ctx, t).await,
                ScanMode::Full => {
                    let detail_limit = if handle.is_persistent_only() {
                        let configured = if retention_hits > 0 {
                            retention_hits
                        } else {
                            PERSISTENT_DETAIL_CAP
                        };
                        Some(
                            configured
                                .min(PERSISTENT_DETAIL_CAP)
                                .saturating_sub(stored_details_total),
                        )
                    } else {
                        (retention_hits > 0)
                            .then(|| retention_hits.saturating_sub(stored_details_total))
                    };
                    let r = table_scan::scan_full_with_aggregator(
                        &ctx,
                        t,
                        &handle,
                        detail_limit,
                        aggregator.as_ref(),
                    )
                    .await;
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
            // Recompute legacy row summaries after the optional AI metadata pass.
            // Persistent mode keeps only aggregate store data and does not build
            // an unbounded row-analysis vector.
            if handle.is_persistent_only() {
                table_result.row_analysis.clear();
            } else {
                row_analysis::refresh(&mut table_result);
            }
            if let Some(aggregator) = &aggregator {
                if let Err(error) = aggregator
                    .persist_table(&table_result, table_result.checkpoint.clone())
                    .await
                {
                    let message = format!(
                        "{}.{}: persistent result write failed — {error:#}",
                        t.schema, t.name
                    );
                    persistence_notes.push(message.clone());
                    table_result.failed = true;
                    table_result.error = Some(message);
                }
            }
            tables_done += 1;
            any_cancelled |= table_result.cancelled;
            if !table_result.failed && !table_result.cancelled {
                succeeded += 1;
            }
            let analyzed = if table_result.stats.rows_analyzed == 0 {
                table_result.rows_scanned
            } else {
                table_result.stats.rows_analyzed
            };
            let detected = table_result
                .stats
                .findings_count
                .max(table_result.findings.len());
            totals.rows_fetched += table_result.stats.rows_fetched;
            totals.rows_sampled += table_result.stats.rows_sampled;
            totals.rows_analyzed += analyzed;
            totals.rows_with_findings += table_result.stats.rows_with_findings;
            totals.findings_count += detected;
            // Legacy findings_total now represents all detections, not just
            // details retained after the cap. Stored details remain in findings[].
            findings_total += detected + table_result.meta_risks.len();
            stored_details_total += table_result.findings.len();
            if table_result.failed {
                tables_failed += 1;
            }
            {
                let mut p = handle.inner.progress.lock().expect("progress lock");
                p.tables_done = i + 1;
                p.tables_failed = tables_failed;
                p.rows_scanned = totals.rows_analyzed;
                p.findings_total = findings_total;
                p.stats = totals.clone();
                p.rows_in_table = analyzed;
            }
            if !handle.is_persistent_only() {
                results.push(table_result);
            }
        }

        let was_cancelled = handle.is_cancelled() || any_cancelled;
        let status = if was_cancelled {
            ScanStatus::Cancelled
        } else if tables_failed > 0 || !selection_errors.is_empty() {
            if succeeded > 0 || tables_done > tables_failed {
                ScanStatus::Partial
            } else {
                ScanStatus::Failed
            }
        } else {
            ScanStatus::Done
        };
        let mut summary = ScanSummary {
            run_id,
            connection_label: ctx.connection_label(),
            mode: opts.mode,
            status,
            started_at,
            finished_at: Some(
                chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
            ),
            tables_total: total,
            tables_done,
            tables_failed,
            rows_scanned: totals.rows_analyzed,
            findings_total,
            stats: totals.clone(),
            selection_errors,
            duration_ms: start.elapsed().as_millis() as u64,
            ai_review_applied,
            ai_notes,
            persistence_notes,
        };
        if let Some(mut store) = store {
            if let Err(error) = store.finish_run(&summary).await {
                summary
                    .persistence_notes
                    .push(format!("result store finalization failed: {error:#}"));
                let _ = store.finish_run(&summary).await;
            }
            // The handle cache may outlive the worker. Do not let its SQLite
            // pool keep a shared retention lease forever; any concurrently
            // returned clone still keeps its own Arc lease until it is dropped.
            store.release_retention_lock();
            if let Some(cached) = handle
                .inner
                .store
                .lock()
                .expect("result store lock")
                .as_mut()
            {
                cached.release_retention_lock();
            }
        }

        // Apply the configured sidecar retention after final aggregation. All
        // live handles (including this one) are protected; the guard removes
        // the id only after the last handle/worker is dropped. A damaged or
        // unreadable settings file skips automatic deletion rather than
        // silently selecting the default retention policy.
        let mut protected = retention_protected_run_ids();
        protected.insert(summary.run_id.clone());
        match crate::config::try_load_settings(&paths) {
            Ok(settings) => {
                let retention = settings.sidecar_retention();
                match result_store::ResultStore::prune_runs(&paths, &retention, &protected) {
                    Ok(report) if !report.failed_run_ids.is_empty() => {
                        tracing::warn!(
                            "sidecar retention pass partially failed: {}",
                            report.failed_run_ids.join(", ")
                        );
                    }
                    Ok(_) => {}
                    Err(error) => tracing::warn!("sidecar retention pass failed: {error:#}"),
                }
            }
            Err(error) => {
                tracing::warn!("sidecar retention settings unavailable; skipping pass: {error:#}");
            }
        }

        let persistent = handle.is_persistent_only();
        let result = ScanResult {
            summary,
            tables: if persistent { Vec::new() } else { results },
        };
        if !persistent {
            *handle.inner.result.lock().expect("result lock") = Some(result.clone());
        }
        {
            let mut p = handle.inner.progress.lock().expect("progress lock");
            p.status = result.summary.status;
            p.tables_failed = result.summary.tables_failed;
            p.stats = result.summary.stats.clone();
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
    if !ctx.ai.status().enabled {
        return Ok(None);
    }
    // The review pass never sends raw PII. It uses masked values plus sanitized
    // column metadata; the rule engine remains authoritative.
    let cols = crate::db::metadata::list_columns(ctx.kind, &ctx.pool, &r.schema, &r.table)
        .await
        .context("failed to load column metadata for AI review")?;
    let meta: Vec<crate::ai::heuristic::ColumnMeta> = cols
        .iter()
        .map(|c| crate::ai::heuristic::ColumnMeta {
            name: c.name.clone(),
            data_type: c.data_type.clone(),
            comment: c.comment.as_deref().map(|comment| {
                crate::privacy::sanitize_comment(comment, crate::privacy::MAX_COMMENT_CHARS)
            }),
        })
        .collect();

    let mut items: Vec<crate::ai::JudgeItem> = r
        .findings
        .iter()
        .enumerate()
        .map(|(i, f)| {
            let context_note = meta
                .iter()
                .find(|c| c.name.eq_ignore_ascii_case(&f.column))
                .map(|c| {
                    format!(
                        "table: {}.{}, column type: {}, comment: {}",
                        r.schema,
                        r.table,
                        c.data_type,
                        c.comment.as_deref().unwrap_or("(none)")
                    )
                })
                .unwrap_or_default();
            crate::ai::JudgeItem {
                id: i as u64,
                column: f.column.clone(),
                masked_value: f.masked_preview.clone(),
                candidates: vec![f.finding.pii_type],
                context_note,
            }
        })
        .collect();
    if items.is_empty() {
        return Ok(None);
    }
    // Zero means unlimited; otherwise bound external requests per run.
    if ctx.ai.external_backend().is_some() {
        let max = ctx.ai.max_reviews_per_run();
        if max > 0 && items.len() > max {
            items.truncate(max);
        }
    }

    let outcomes = ctx.ai.review_cells(&items, &meta).await?;
    let mut confirmed = 0usize;
    let mut kept = 0usize;
    let detail_tag = ctx
        .ai
        .external_backend()
        .map(|backend| format!("+ai_{}", backend.as_str()))
        .unwrap_or_else(|| "+ai_meta".to_string());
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
                    f.finding.detail = format!("{} {detail_tag}", f.finding.detail);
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

    let backend = ctx
        .ai
        .external_backend()
        .map(|backend| backend.as_str())
        .unwrap_or("heuristic");
    let notes = vec![format!(
        "AI({backend}) 2차 판정: {}건 확인 / {}건 규칙 유지",
        confirmed, kept
    )];
    Ok(Some((updated, notes)))
}

/// Create a handle + spawn the scan on a background task.
/// Returns the handle immediately; poll [`ScanHandle::progress`] /
/// [`ScanHandle::result`] for state.
pub fn start_scan(ctx: Arc<ScanContext>) -> ScanHandle {
    start_scan_inner(ctx, false)
}

/// Start the P1 persistent path. The legacy full result vector and raw export
/// records are not retained; query the sidecar through `persistent_store()`.
pub fn start_persistent_scan(ctx: Arc<ScanContext>) -> ScanHandle {
    start_scan_inner(ctx, true)
}

fn fail_scan_before_start(handle: &ScanHandle, message: String) -> ScanResult {
    // No sidecar was initialized on this path. Use the legacy result fallback
    // so callers receive the stored failure instead of looking for a sidecar.
    handle.inner.persistent_only.store(false, Ordering::SeqCst);
    let run_id = handle.progress().run_id;
    let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let result = ScanResult {
        summary: ScanSummary {
            run_id: run_id.clone(),
            status: ScanStatus::Failed,
            started_at: now.clone(),
            finished_at: Some(now),
            persistence_notes: vec![message.clone()],
            ..ScanSummary::default()
        },
        tables: Vec::new(),
    };
    {
        let mut progress = handle.inner.progress.lock().expect("progress lock");
        progress.status = ScanStatus::Failed;
        progress.message = message;
    }
    *handle.inner.result.lock().expect("result lock") = Some(result.clone());
    result
}

fn start_scan_inner(ctx: Arc<ScanContext>, persistent_only: bool) -> ScanHandle {
    let run_id = format!("run-{}", uuid::Uuid::new_v4());
    let handle = ScanHandle {
        inner: Arc::new(ScanInner {
            progress: Mutex::new(ScanProgress {
                run_id: run_id.clone(),
                status: ScanStatus::Pending,
                ..Default::default()
            }),
            cancel: AtomicBool::new(false),
            result: Mutex::new(None),
            raw_records: Mutex::new(Vec::new()),
            store: Mutex::new(None),
            persistent_only: AtomicBool::new(persistent_only),
        }),
    };
    // Cover the pending interval as well as the active worker. Shared locks
    // let the worker add its own lease without self-deadlocking; if the OS
    // lock cannot be acquired, fail before any sidecar operation.
    let protection =
        match RunProtectionGuard::new_for_paths(&crate::config::AppPaths::resolve(), &run_id) {
            Ok(protection) => protection,
            Err(error) => {
                fail_scan_before_start(
                    &handle,
                    format!("sidecar protection unavailable: {error:#}"),
                );
                return handle;
            }
        };
    let h = handle.clone();
    tokio::spawn(async move {
        let _protection = protection;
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
                ScanStatus::Done
                | ScanStatus::Partial
                | ScanStatus::Failed
                | ScanStatus::Cancelled => {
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
    fn run_protection_leases_are_reference_counted() {
        let run_id = format!("test-retention-{}", uuid::Uuid::new_v4().simple());
        let first = RunProtectionGuard::new(&run_id);
        let second = RunProtectionGuard::new(&run_id);
        assert!(retention_protected_run_ids().contains(&run_id));
        drop(first);
        assert!(
            retention_protected_run_ids().contains(&run_id),
            "the remaining export/scan lease must stay protected"
        );
        drop(second);
        assert!(!retention_protected_run_ids().contains(&run_id));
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
