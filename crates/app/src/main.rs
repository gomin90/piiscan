//! piiscan desktop app — Tauri 2 GUI (VS Code-style).
//!
//! Thin command layer over piiscan-core: the webview (ui/index.html) talks
//! to these `#[tauri::command]` functions; all scanning/model logic lives in
//! the core crate. GUI is the primary interface (CLI is secondary).
mod release;

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use piiscan_core::ai::{AiEngine, AiStatus};
use piiscan_core::config::{AppPaths, DisabledSecretStore, Settings};
use piiscan_core::db::metadata::{list_columns, list_schemas, list_tables, ColumnInfo, TableInfo};
use piiscan_core::db::{
    test_connection, ConnectionConfig, ConnectionStore, ConnectionSummary, PoolCache, TestResult,
};
use piiscan_core::models::catalog::CatalogModel;
use piiscan_core::models::hub::HubModel;
use piiscan_core::models::{InstalledModel, ModelManager};
use piiscan_core::report::streaming::{
    write_legacy_csv, write_legacy_html, write_legacy_jsonl, write_legacy_raw_csv,
    write_persistent_csv, write_persistent_html, write_persistent_jsonl, ExportControl,
    ExportProgress,
};
use piiscan_core::rules::RuleEngine;
use piiscan_core::scan::planner::PlanReport;
use piiscan_core::scan::result_store::{
    ColumnSummaryRecord, FindingSampleRecord, Page, ResultSort, ResultStore, ScanErrorRecord,
    StoredScanRun, TableProgressRecord, TableSummaryRecord,
};
use piiscan_core::scan::{
    start_persistent_scan, start_scan, RawExportRecord, ScanContext, ScanHandle, ScanOptions,
    ScanProgress, ScanResult,
};
use serde::Serialize;
use tauri::{Emitter, State};
use tauri_plugin_dialog::DialogExt;

struct ExportJob {
    control: Arc<ExportControl>,
    format: String,
    status: String,
}

#[derive(Serialize)]
struct ExportJobStatus {
    run_id: String,
    format: String,
    status: String,
    records_written: u64,
    bytes_written: u64,
    cancelled: bool,
}

struct AppState {
    paths: AppPaths,
    settings: Mutex<Settings>,
    pools: PoolCache,
    models: Arc<ModelManager>,
    scans: Mutex<HashMap<String, ScanHandle>>,
    exports: Mutex<HashMap<String, ExportJob>>,
}

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info,sqlx=warn")),
        )
        .init();

    let paths = AppPaths::resolve();
    paths
        .ensure_dirs()
        .expect("failed to create data directories");

    let state = AppState {
        settings: Mutex::new(piiscan_core::load_settings(&paths)),
        pools: PoolCache::new(),
        models: Arc::new(ModelManager::new(&paths)),
        scans: Mutex::new(HashMap::new()),
        exports: Mutex::new(HashMap::new()),
        paths,
    };

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(state)
        .invoke_handler(tauri::generate_handler![
            connections_list,
            connections_save,
            connections_remove,
            connections_test,
            explorer_schemas,
            explorer_tables,
            explorer_columns,
            models_catalog,
            models_installed,
            models_download,
            models_remove,
            models_search,
            models_hf_files,
            models_download_repo,
            settings_get,
            settings_save,
            ai_status,
            scan_start,
            scan_start_persistent,
            scan_progress,
            scan_cancel,
            scan_result,
            scan_plan,
            scan_run_summary,
            scan_table_summaries,
            scan_table_summaries_sorted,
            scan_column_summaries,
            scan_column_summaries_sorted,
            scan_finding_samples,
            scan_finding_samples_sorted,
            scan_error_page,
            scan_table_progress,
            export_report,
            export_cancel,
            export_progress,
            open_html_report,
            choose_export_path,
            check_for_updates,
        ])
        .run(tauri::generate_context!())
        .expect("error while running piiscan");
}
// ---------------------------------------------------------------------------
// Connections
// ---------------------------------------------------------------------------

/// The OS keychain feature is disabled (per user request): credentials are kept
/// in the local 0600 `connections.json` via the load/save fallback path instead.
fn secret_store() -> DisabledSecretStore {
    DisabledSecretStore
}

fn load_store(state: &AppState) -> ConnectionStore {
    ConnectionStore::load_with_secrets(&state.paths.connections_file(), &secret_store())
}

#[tauri::command]
fn connections_list(state: State<'_, AppState>) -> Result<Vec<ConnectionSummary>, String> {
    // Redacted DTO: the password never crosses the IPC boundary (S2/S6).
    Ok(load_store(&state)
        .connections
        .iter()
        .map(|c| c.summary())
        .collect())
}

#[tauri::command]
async fn connections_save(
    state: State<'_, AppState>,
    mut cfg: ConnectionConfig,
) -> Result<(), String> {
    cfg.to_url().map_err(|e| e.to_string())?;
    // New connections arrive without an id — mint one here so upsert/test/remove work.
    if cfg.id.trim().is_empty() {
        cfg.id = uuid::Uuid::new_v4().to_string();
    }
    let id = cfg.id.clone();
    let mut store = load_store(&state);
    store.upsert(cfg);
    store
        .save_with_secrets(&state.paths.connections_file(), &secret_store())
        .map_err(|e| e.to_string())?;
    // config may have changed (host/credentials) — force a fresh pool next access
    state.pools.drop(&id).await;
    Ok(())
}

#[tauri::command]
async fn connections_remove(state: State<'_, AppState>, id: String) -> Result<bool, String> {
    let mut store = load_store(&state);
    let secrets = secret_store();
    let removed = store.remove_with_secrets(&id, &secrets);
    if removed {
        store
            .save_with_secrets(&state.paths.connections_file(), &secrets)
            .map_err(|e| e.to_string())?;
        state.pools.drop(&id).await;
    }
    Ok(removed)
}

#[tauri::command]
async fn connections_test(state: State<'_, AppState>, id: String) -> Result<TestResult, String> {
    let store = load_store(&state);
    let cfg = store
        .get(&id)
        .cloned()
        .ok_or_else(|| format!("connection not found: {id}"))?;
    Ok(test_connection(&cfg).await)
}

// ---------------------------------------------------------------------------
// Explorer (schema browser)
// ---------------------------------------------------------------------------

async fn pool_for(
    state: &AppState,
    conn_id: &str,
) -> Result<(piiscan_core::db::AnyPool, piiscan_core::DbKind), String> {
    let store = load_store(state);
    let cfg = store
        .get(conn_id)
        .cloned()
        .ok_or_else(|| format!("connection not found: {conn_id}"))?;
    let kind = cfg.kind;
    let pool = state.pools.pool(&cfg).await.map_err(|e| e.to_string())?;
    Ok((pool, kind))
}

#[tauri::command]
async fn explorer_schemas(
    state: State<'_, AppState>,
    conn_id: String,
) -> Result<Vec<String>, String> {
    let (pool, kind) = pool_for(&state, &conn_id).await?;
    list_schemas(kind, &pool).await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn explorer_tables(
    state: State<'_, AppState>,
    conn_id: String,
    schema: String,
) -> Result<Vec<TableInfo>, String> {
    let (pool, kind) = pool_for(&state, &conn_id).await?;
    list_tables(kind, &pool, &schema)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn explorer_columns(
    state: State<'_, AppState>,
    conn_id: String,
    schema: String,
    table: String,
) -> Result<Vec<ColumnInfo>, String> {
    let (pool, kind) = pool_for(&state, &conn_id).await?;
    list_columns(kind, &pool, &schema, &table)
        .await
        .map_err(|e| e.to_string())
}
// ---------------------------------------------------------------------------
// Models (catalog + Hugging Face downloads)
// ---------------------------------------------------------------------------

#[tauri::command]
fn models_catalog() -> Vec<CatalogModel> {
    piiscan_core::models::catalog::catalog()
}

#[tauri::command]
fn models_installed(state: State<'_, AppState>) -> Vec<InstalledModel> {
    state.models.installed()
}

#[tauri::command]
async fn models_download(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    key: String,
) -> Result<InstalledModel, String> {
    state
        .models
        .download_catalog_model(&key, &|p| {
            let _ = app.emit("piiscan://model-download", &p);
        })
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn models_remove(state: State<'_, AppState>, key: String) -> Result<bool, String> {
    state.models.remove(&key).map_err(|e| e.to_string())
}

#[tauri::command]
async fn models_search(state: State<'_, AppState>, query: String) -> Result<Vec<HubModel>, String> {
    state
        .models
        .search_hf(&query, 20)
        .await
        .map_err(|e| e.to_string())
}

/// File list of an HF repo — feeds the search-result download picker.
#[tauri::command]
async fn models_hf_files(
    state: State<'_, AppState>,
    repo: String,
) -> Result<Vec<piiscan_core::models::hub::HubFileInfo>, String> {
    state
        .models
        .hf_files(&repo)
        .await
        .map_err(|e| e.to_string())
}

/// Download selected files from an arbitrary HF repo (search-result install).
/// Emits the same `piiscan://model-download` progress events as catalog downloads.
#[tauri::command]
async fn models_download_repo(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    repo: String,
    files: Vec<String>,
    kind: piiscan_core::models::catalog::ModelKind,
    display_name: Option<String>,
) -> Result<InstalledModel, String> {
    let dn = display_name
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| repo.clone());
    state
        .models
        .download_repo_files(&repo, &files, kind, &dn, &|p| {
            let _ = app.emit("piiscan://model-download", &p);
        })
        .await
        .map_err(|e| e.to_string())
}

// ---------------------------------------------------------------------------
// Settings + AI status
// ---------------------------------------------------------------------------

#[tauri::command]
fn settings_get(state: State<'_, AppState>) -> Result<Settings, String> {
    Ok(state.settings.lock().expect("settings lock").clone())
}

#[tauri::command]
fn settings_save(state: State<'_, AppState>, settings: Settings) -> Result<(), String> {
    piiscan_core::save_settings(&state.paths, &settings).map_err(|e| e.to_string())?;
    *state.settings.lock().expect("settings lock") = settings;
    Ok(())
}

#[tauri::command]
fn ai_status(state: State<'_, AppState>) -> AiStatus {
    let settings = state.settings.lock().expect("settings lock").clone();
    AiEngine::new(&settings, &state.models, &state.paths)
        .status()
        .clone()
}

// ---------------------------------------------------------------------------
// Scan orchestration
// ---------------------------------------------------------------------------

async fn scan_context_for(
    state: &AppState,
    conn_id: &str,
    options: ScanOptions,
) -> Result<Arc<ScanContext>, String> {
    let store = load_store(state);
    let cfg = store
        .get(conn_id)
        .cloned()
        .ok_or_else(|| format!("connection not found: {conn_id}"))?;
    let kind = cfg.kind;
    let label = cfg.masked_display();
    let pool = state.pools.pool(&cfg).await.map_err(|e| e.to_string())?;
    let settings = state.settings.lock().expect("settings lock").clone();
    Ok(Arc::new(ScanContext {
        pool,
        kind,
        engine: Arc::new(RuleEngine::with_paths(&state.paths)),
        ai: Arc::new(AiEngine::new(&settings, &state.models, &state.paths)),
        _models: Arc::clone(&state.models),
        options,
        label,
    }))
}

async fn start_scan_handle(
    state: &AppState,
    conn_id: &str,
    options: ScanOptions,
    persistent: bool,
) -> Result<String, String> {
    let ctx = scan_context_for(state, conn_id, options).await?;
    // Keep the original command's legacy result/raw-export behavior available
    // to older IPC clients. The current UI explicitly opts into persistent mode.
    let handle = if persistent {
        start_persistent_scan(ctx)
    } else {
        start_scan(ctx)
    };
    let run_id = handle.progress().run_id;
    {
        let mut scans = state.scans.lock().expect("scans lock");
        // bound memory: evict finished runs once the map grows past 64
        // (the UI keeps result payloads in its tabs; live runs are non-terminal)
        if scans.len() >= 64 {
            scans.retain(|_, h| !h.progress().status.is_terminal());
        }
        scans.insert(run_id.clone(), handle);
    }
    Ok(run_id)
}

#[tauri::command]
async fn scan_start(
    state: State<'_, AppState>,
    conn_id: String,
    options: ScanOptions,
) -> Result<String, String> {
    start_scan_handle(&state, &conn_id, options, false).await
}

#[tauri::command]
async fn scan_start_persistent(
    state: State<'_, AppState>,
    conn_id: String,
    options: ScanOptions,
) -> Result<String, String> {
    start_scan_handle(&state, &conn_id, options, true).await
}

#[tauri::command]
fn scan_progress(state: State<'_, AppState>, run_id: String) -> Result<ScanProgress, String> {
    let scans = state.scans.lock().expect("scans lock");
    scans
        .get(&run_id)
        .map(|h| h.progress())
        .ok_or_else(|| format!("unknown run: {run_id}"))
}

#[tauri::command]
fn scan_cancel(state: State<'_, AppState>, run_id: String) -> Result<(), String> {
    let scans = state.scans.lock().expect("scans lock");
    match scans.get(&run_id) {
        Some(h) => {
            h.cancel();
            Ok(())
        }
        None => Err(format!("unknown run: {run_id}")),
    }
}

#[tauri::command]
async fn scan_result(
    state: State<'_, AppState>,
    run_id: String,
) -> Result<Option<ScanResult>, String> {
    let handle = {
        let scans = state.scans.lock().expect("scans lock");
        scans
            .get(&run_id)
            .cloned()
            .ok_or_else(|| format!("unknown run: {run_id}"))?
    };
    scan_result_for_handle(&handle, &run_id).await
}

async fn scan_result_for_handle(
    handle: &ScanHandle,
    run_id: &str,
) -> Result<Option<ScanResult>, String> {
    if handle.is_persistent_only() {
        if let Some(store) = handle.persistent_store() {
            return store
                .compatibility_result(run_id)
                .await
                .map_err(|error| error.to_string());
        }
    }
    // Legacy handles, including persistent scans that fell back to the legacy
    // in-memory path, retain their existing result behavior.
    Ok(handle.result())
}

async fn persistent_store_for(state: &AppState, run_id: &str) -> Result<ResultStore, String> {
    let existing = {
        let scans = state.scans.lock().expect("scans lock");
        scans
            .get(run_id)
            .and_then(|handle| handle.persistent_store())
    };
    if let Some(store) = existing {
        return Ok(store);
    }
    ResultStore::open_existing_for_run(&state.paths, run_id)
        .await
        .map_err(|error| error.to_string())
}

fn begin_export(
    state: &AppState,
    run_id: &str,
    format: &str,
) -> Result<Arc<ExportControl>, String> {
    let control = Arc::new(ExportControl::new());
    let mut jobs = state.exports.lock().expect("exports lock");
    if jobs
        .get(run_id)
        .is_some_and(|job| matches!(job.status.as_str(), "running" | "cancelling"))
    {
        return Err(format!("export already running for run: {run_id}"));
    }
    jobs.insert(
        run_id.to_string(),
        ExportJob {
            control: control.clone(),
            format: format.to_string(),
            status: "running".into(),
        },
    );
    Ok(control)
}

fn finish_export(
    state: &AppState,
    run_id: &str,
    format: &str,
    control: Arc<ExportControl>,
    status: &str,
) {
    let mut jobs = state.exports.lock().expect("exports lock");
    if jobs.len() >= 64 {
        jobs.retain(|id, job| {
            id == run_id || matches!(job.status.as_str(), "running" | "cancelling")
        });
    }
    // Keep the same control so final progress and cancellation state remain
    // observable after the worker has finished.
    jobs.insert(
        run_id.to_string(),
        ExportJob {
            control,
            format: format.to_string(),
            status: status.to_string(),
        },
    );
}

#[tauri::command]
fn export_cancel(state: State<'_, AppState>, run_id: String) -> Result<(), String> {
    let mut jobs = state.exports.lock().expect("exports lock");
    let job = jobs
        .get_mut(&run_id)
        .ok_or_else(|| format!("unknown export run: {run_id}"))?;
    if job.status == "running" {
        job.control.cancel();
        job.status = "cancelling".into();
    }
    Ok(())
}

#[tauri::command]
fn export_progress(state: State<'_, AppState>, run_id: String) -> Result<ExportJobStatus, String> {
    let jobs = state.exports.lock().expect("exports lock");
    let job = jobs
        .get(&run_id)
        .ok_or_else(|| format!("unknown export run: {run_id}"))?;
    let progress = job.control.progress();
    let status = if job.status == "running" && progress.cancelled {
        "cancelling"
    } else {
        job.status.as_str()
    };
    Ok(ExportJobStatus {
        run_id,
        format: job.format.clone(),
        status: status.into(),
        records_written: progress.records_written,
        bytes_written: progress.bytes_written,
        cancelled: progress.cancelled,
    })
}

/// Metadata-only planner preview. It never starts a scan or reads cell values.
#[tauri::command]
async fn scan_plan(
    state: State<'_, AppState>,
    conn_id: String,
    options: ScanOptions,
) -> Result<PlanReport, String> {
    let store = load_store(&state);
    let cfg = store
        .get(&conn_id)
        .cloned()
        .ok_or_else(|| format!("connection not found: {conn_id}"))?;
    let pool = state.pools.pool(&cfg).await.map_err(|e| e.to_string())?;
    let settings = state.settings.lock().expect("settings lock").clone();
    let ctx = Arc::new(ScanContext {
        pool,
        kind: cfg.kind,
        engine: Arc::new(RuleEngine::with_paths(&state.paths)),
        ai: Arc::new(AiEngine::new(&settings, &state.models, &state.paths)),
        _models: Arc::clone(&state.models),
        options,
        label: cfg.masked_display(),
    });
    let preview_id = format!("run-plan-{}", uuid::Uuid::new_v4().simple());
    Ok(piiscan_core::scan::planner::plan_run(&ctx, &preview_id).await)
}

#[tauri::command]
async fn scan_run_summary(
    state: State<'_, AppState>,
    run_id: String,
) -> Result<StoredScanRun, String> {
    let store = persistent_store_for(&state, &run_id).await?;
    store
        .get_run(&run_id)
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("unknown persisted run: {run_id}"))
}

#[tauri::command]
async fn scan_table_summaries(
    state: State<'_, AppState>,
    run_id: String,
    table_id: Option<String>,
    limit: usize,
    offset: u64,
) -> Result<Page<TableSummaryRecord>, String> {
    let store = persistent_store_for(&state, &run_id).await?;
    store
        .table_summaries(&run_id, table_id.as_deref(), limit, offset)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn scan_column_summaries(
    state: State<'_, AppState>,
    run_id: String,
    table_id: String,
    pii_type: Option<String>,
    search: Option<String>,
    limit: usize,
    offset: u64,
) -> Result<Page<ColumnSummaryRecord>, String> {
    let store = persistent_store_for(&state, &run_id).await?;
    store
        .column_summaries(
            &run_id,
            &table_id,
            pii_type.as_deref(),
            search.as_deref(),
            limit,
            offset,
        )
        .await
        .map_err(|e| e.to_string())
}

#[allow(clippy::too_many_arguments)]
#[tauri::command]
async fn scan_finding_samples(
    state: State<'_, AppState>,
    run_id: String,
    table_id: Option<String>,
    column_id: Option<String>,
    pii_type: Option<String>,
    search: Option<String>,
    limit: usize,
    offset: u64,
) -> Result<Page<FindingSampleRecord>, String> {
    let store = persistent_store_for(&state, &run_id).await?;
    store
        .finding_samples(
            &run_id,
            table_id.as_deref(),
            column_id.as_deref(),
            pii_type.as_deref(),
            search.as_deref(),
            limit,
            offset,
        )
        .await
        .map_err(|e| e.to_string())
}

/// Additive paged query with store-side ordering. The original command above
/// remains available for existing IPC clients.
#[tauri::command]
async fn scan_table_summaries_sorted(
    state: State<'_, AppState>,
    run_id: String,
    table_id: Option<String>,
    limit: usize,
    offset: u64,
    sort: Option<ResultSort>,
) -> Result<Page<TableSummaryRecord>, String> {
    let store = persistent_store_for(&state, &run_id).await?;
    store
        .table_summaries_sorted(&run_id, table_id.as_deref(), limit, offset, sort)
        .await
        .map_err(|e| e.to_string())
}

#[allow(clippy::too_many_arguments)]
#[tauri::command]
async fn scan_column_summaries_sorted(
    state: State<'_, AppState>,
    run_id: String,
    table_id: String,
    pii_type: Option<String>,
    search: Option<String>,
    limit: usize,
    offset: u64,
    sort: Option<ResultSort>,
) -> Result<Page<ColumnSummaryRecord>, String> {
    let store = persistent_store_for(&state, &run_id).await?;
    store
        .column_summaries_sorted(
            &run_id,
            &table_id,
            pii_type.as_deref(),
            search.as_deref(),
            limit,
            offset,
            sort,
        )
        .await
        .map_err(|e| e.to_string())
}

#[allow(clippy::too_many_arguments)]
#[tauri::command]
async fn scan_finding_samples_sorted(
    state: State<'_, AppState>,
    run_id: String,
    table_id: Option<String>,
    column_id: Option<String>,
    pii_type: Option<String>,
    search: Option<String>,
    limit: usize,
    offset: u64,
    sort: Option<ResultSort>,
) -> Result<Page<FindingSampleRecord>, String> {
    let store = persistent_store_for(&state, &run_id).await?;
    store
        .finding_samples_sorted(
            &run_id,
            table_id.as_deref(),
            column_id.as_deref(),
            pii_type.as_deref(),
            search.as_deref(),
            limit,
            offset,
            sort,
        )
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn scan_error_page(
    state: State<'_, AppState>,
    run_id: String,
    table_id: Option<String>,
    limit: usize,
    offset: u64,
) -> Result<Page<ScanErrorRecord>, String> {
    let store = persistent_store_for(&state, &run_id).await?;
    store
        .errors(&run_id, table_id.as_deref(), limit, offset)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn scan_table_progress(
    state: State<'_, AppState>,
    run_id: String,
    limit: usize,
    offset: u64,
) -> Result<Page<TableProgressRecord>, String> {
    let store = persistent_store_for(&state, &run_id).await?;
    store
        .progress(&run_id, limit, offset)
        .await
        .map_err(|e| e.to_string())
}

/// Ask for a user-selected destination without blocking Tauri's main thread.
#[tauri::command]
async fn choose_export_path(
    app: tauri::AppHandle,
    format: String,
) -> Result<Option<String>, String> {
    let (extension, title) = match format.as_str() {
        "html" => ("html", "HTML 보고서 저장"),
        "csv" => ("csv", "원본 PII CSV 저장"),
        "csv_masked" => ("csv", "마스킹 CSV 저장"),
        "jsonl" => ("jsonl", "JSONL 보고서 저장"),
        _ => return Err("format must be html, csv, csv_masked, or jsonl".into()),
    };
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.dialog()
        .file()
        .set_title(title)
        .set_file_name(format!(
            "piiscan-export-{}.{extension}",
            uuid::Uuid::new_v4().simple()
        ))
        .add_filter(title, &[extension])
        .save_file(move |path| {
            let result: Result<Option<String>, String> = match path {
                None => Ok(None),
                Some(path) => path
                    .into_path()
                    .map(|path| Some(path.to_string_lossy().into_owned()))
                    .map_err(|e| format!("invalid save path: {e}")),
            };
            let _ = tx.send(result);
        });
    let selected = rx
        .await
        .map_err(|_| "save dialog could not be opened".to_string())?;
    selected
}

enum ReportSource {
    Legacy {
        result: Box<ScanResult>,
        raw_records: Vec<RawExportRecord>,
    },
    Persistent(ResultStore),
}

async fn report_source(
    state: &AppState,
    run_id: &str,
    format: &str,
) -> Result<ReportSource, String> {
    // Masked/streamed reports can use the sidecar even for a legacy handle, so
    // they retain DB/rule metadata. Raw CSV must use the legacy handle instead.
    if format != "csv" {
        if let Ok(store) = persistent_store_for(state, run_id).await {
            return Ok(ReportSource::Persistent(store));
        }
    }
    // A legacy handle has the full masked result and, for the explicit raw CSV
    // command, its raw records. Persistent handles deliberately do not.
    let handle = state.scans.lock().expect("scans lock").get(run_id).cloned();
    if let Some(handle) = handle {
        if let Some(result) = handle.result() {
            return Ok(ReportSource::Legacy {
                result: Box::new(result),
                raw_records: handle.raw_export_records(),
            });
        }
    }
    Ok(ReportSource::Persistent(
        persistent_store_for(state, run_id).await?,
    ))
}

async fn write_report<W: Write + Send>(
    source: ReportSource,
    run_id: &str,
    format: &str,
    output: &mut W,
    control: &ExportControl,
) -> anyhow::Result<ExportProgress> {
    match source {
        ReportSource::Legacy {
            result,
            raw_records,
        } => match format {
            "html" => write_legacy_html(&result, output, control),
            "csv" => write_legacy_raw_csv(&result, &raw_records, output, control),
            "csv_masked" => write_legacy_csv(&result, output, control),
            "jsonl" => write_legacy_jsonl(&result, output, control),
            _ => anyhow::bail!("unsupported export format: {format}"),
        },
        ReportSource::Persistent(store) => {
            if format == "csv" {
                anyhow::bail!(
                    "raw PII CSV is unavailable for persistent scans because raw values are not retained; use csv_masked or jsonl"
                );
            }
            match format {
                "html" => write_persistent_html(&store, run_id, output, control).await,
                "csv_masked" => write_persistent_csv(&store, run_id, output, control).await,
                "jsonl" => write_persistent_jsonl(&store, run_id, output, control).await,
                _ => anyhow::bail!("unsupported export format: {format}"),
            }
        }
    }
}

fn private_temp_file(parent: &Path) -> Result<tempfile::NamedTempFile, String> {
    let temp = tempfile::Builder::new()
        .prefix(".piiscan-export-")
        .tempfile_in(parent)
        .map_err(|e| {
            format!(
                "failed to create temporary export in {}: {e}",
                parent.display()
            )
        })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(temp.path(), std::fs::Permissions::from_mode(0o600))
            .map_err(|e| format!("failed to protect temporary export: {e}"))?;
    }
    Ok(temp)
}

fn persist_private(temp: tempfile::NamedTempFile, path: &Path) -> Result<(), String> {
    temp.as_file()
        .sync_all()
        .map_err(|e| format!("failed to sync export {}: {e}", path.display()))?;
    temp.persist_noclobber(path)
        .map(|_| ())
        .map_err(|e| format!("failed to publish export {}: {e}", path.display()))
}

/// Write a report to a user-selected destination. HTML and masked CSV use only
/// the public result DTO. The `csv` format is an explicit raw-PII export; raw
/// records never cross the normal scan-result IPC boundary. `destination=None`
/// retains the legacy private runs-directory fallback for older IPC clients.
#[tauri::command]
async fn export_report(
    state: State<'_, AppState>,
    run_id: String,
    format: String,
    destination: Option<String>,
) -> Result<String, String> {
    if !matches!(format.as_str(), "html" | "csv" | "csv_masked" | "jsonl") {
        return Err("format must be html, csv, csv_masked, or jsonl".into());
    }
    let control = begin_export(&state, &run_id, &format)?;
    let result: Result<String, String> = async {
        let source = report_source(&state, &run_id, &format).await?;
        let extension = if format == "html" {
            "html"
        } else if format == "jsonl" {
            "jsonl"
        } else {
            "csv"
        };
        let path = match destination {
            Some(destination) => selected_export_path(&destination, extension)?,
            None => {
                state.paths.ensure_dirs().map_err(|e| e.to_string())?;
                state.paths.runs_dir().join(format!(
                    "piiscan-export-{}.{}",
                    uuid::Uuid::new_v4().simple(),
                    extension
                ))
            }
        };
        let parent = path
            .parent()
            .ok_or_else(|| "export destination has no parent directory".to_string())?;
        let mut temp = private_temp_file(parent)?;
        write_report(source, &run_id, &format, temp.as_file_mut(), &control)
            .await
            .map_err(|e| e.to_string())?;
        if control.is_cancelled() {
            return Err("export cancelled".into());
        }
        persist_private(temp, &path)?;
        Ok(path.to_string_lossy().into_owned())
    }
    .await;
    let status = if control.is_cancelled() {
        "cancelled"
    } else if result.is_ok() {
        "done"
    } else {
        "failed"
    };
    finish_export(&state, &run_id, &format, control, status);
    result
}

/// Create a masked HTML report in the private runs directory and open it with
/// the OS default browser. No save dialog or raw PII export is involved.
#[tauri::command]
async fn open_html_report(state: State<'_, AppState>, run_id: String) -> Result<String, String> {
    let source = report_source(&state, &run_id, "html").await?;
    state.paths.ensure_dirs().map_err(|e| e.to_string())?;
    let path = state.paths.runs_dir().join(format!(
        "piiscan-report-{}.html",
        uuid::Uuid::new_v4().simple()
    ));
    let parent = path
        .parent()
        .ok_or_else(|| "report destination has no parent directory".to_string())?;
    let mut temp = private_temp_file(parent)?;
    let control = ExportControl::new();
    write_report(source, &run_id, "html", temp.as_file_mut(), &control)
        .await
        .map_err(|e| e.to_string())?;
    persist_private(temp, &path)?;
    open_path(&path)?;
    Ok(path.to_string_lossy().into_owned())
}

fn selected_export_path(destination: &str, extension: &str) -> Result<PathBuf, String> {
    let mut path = PathBuf::from(destination);
    if !path.is_absolute() {
        return Err("export destination must be an absolute path".into());
    }
    if path.extension().is_none() {
        path.set_extension(extension);
    }
    let matches_extension = path
        .extension()
        .and_then(|value| value.to_str())
        .is_some_and(|value| value.eq_ignore_ascii_case(extension));
    if !matches_extension {
        return Err(format!("export destination must end with .{extension}"));
    }
    if let Some(parent) = path.parent() {
        if !parent.is_dir() {
            return Err(format!(
                "export directory does not exist: {}",
                parent.display()
            ));
        }
    }
    Ok(path)
}

#[cfg(test)]
fn write_private(path: &Path, content: &[u8]) -> Result<(), String> {
    let parent = path
        .parent()
        .ok_or_else(|| "export destination has no parent directory".to_string())?;
    let mut temp = private_temp_file(parent)?;
    temp.write_all(content)
        .map_err(|e| format!("failed to write export {}: {e}", path.display()))?;
    temp.flush()
        .map_err(|e| format!("failed to flush export {}: {e}", path.display()))?;
    persist_private(temp, path)
}

fn open_path(path: &Path) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    let mut command = std::process::Command::new("open");
    #[cfg(target_os = "windows")]
    let mut command = std::process::Command::new("explorer.exe");
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let mut command = std::process::Command::new("xdg-open");

    command
        .arg(path)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("failed to open HTML report {}: {e}", path.display()))
}

#[tauri::command]
async fn check_for_updates() -> Result<release::ReleaseStatus, String> {
    release::latest_release_status().await
}

#[cfg(test)]
mod export_tests {
    use super::{selected_export_path, write_private};

    #[test]
    fn private_export_round_trip_and_permissions() {
        let path = std::env::temp_dir().join(format!(
            "piiscan-export-test-{}.html",
            uuid::Uuid::new_v4().simple()
        ));
        write_private(&path, b"masked report").expect("write private export");
        assert_eq!(std::fs::read(&path).expect("read export"), b"masked report");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path)
                .expect("export metadata")
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600);
        }
        assert!(write_private(&path, b"replacement").is_err());
        assert_eq!(
            std::fs::read(&path).expect("read export after rejected overwrite"),
            b"masked report"
        );
        std::fs::remove_file(path).expect("remove test export");
    }

    #[test]
    fn selected_export_path_validates_destination() {
        let root = std::env::temp_dir();
        let destination = root.join("report.html").to_string_lossy().into_owned();
        assert_eq!(
            selected_export_path(&destination, "html").expect("valid HTML destination"),
            root.join("report.html")
        );
        let without_extension = root.join("report").to_string_lossy().into_owned();
        assert_eq!(
            selected_export_path(&without_extension, "csv").expect("append CSV extension"),
            root.join("report.csv")
        );
        assert!(selected_export_path("report.html", "html").is_err());
        let wrong_extension = root.join("report.csv").to_string_lossy().into_owned();
        assert!(selected_export_path(&wrong_extension, "html").is_err());
    }

    #[cfg(windows)]
    #[test]
    fn selected_export_path_accepts_windows_absolute_path() {
        let destination = r"C:\Users\Test User\report.html";
        assert_eq!(
            selected_export_path(destination, "html").expect("Windows HTML path"),
            std::path::PathBuf::from(destination)
        );
        let without_extension = r"C:\Users\Test User\report";
        assert_eq!(
            selected_export_path(without_extension, "csv").expect("Windows CSV path"),
            std::path::PathBuf::from(r"C:\Users\Test User\report.csv")
        );
    }
}

#[cfg(test)]
mod scan_result_tests {
    use super::scan_result_for_handle;
    use piiscan_core::ai::AiEngine;
    use piiscan_core::config::{AppPaths, Settings};
    use piiscan_core::db::{ConnectionConfig, DbKind, PoolCache};
    use piiscan_core::models::ModelManager;
    use piiscan_core::rules::RuleEngine;
    use piiscan_core::scan::{start_persistent_scan, ScanContext, ScanOptions};
    use std::sync::Arc;
    use std::time::Duration;

    static ENV_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    #[tokio::test]
    async fn persistent_handle_returns_compatibility_snapshot() {
        let dir = tempfile::tempdir().expect("tempdir");
        let _home_guard = ENV_LOCK.lock().await;
        std::env::set_var("PIISCAN_HOME", dir.path().join("data"));
        let paths = AppPaths::resolve();
        paths.ensure_dirs().expect("data dirs");

        // An empty SQLite database is sufficient to exercise the command's
        // persistent-handle branch without adding a database test dependency.
        let db_path = dir.path().join("empty.db");
        std::fs::write(&db_path, b"").expect("pre-create SQLite file");
        let mut config = ConnectionConfig::new("scan-result-test", DbKind::Sqlite);
        config.sqlite_path = Some(db_path.to_str().expect("UTF-8 path").to_string());
        let pool = PoolCache::new().pool(&config).await.expect("scan pool");
        let models = Arc::new(ModelManager::new(&paths));
        let context = Arc::new(ScanContext {
            pool,
            kind: DbKind::Sqlite,
            engine: Arc::new(RuleEngine::new()),
            ai: Arc::new(AiEngine::new(&Settings::default(), models.as_ref(), &paths)),
            _models: models,
            options: ScanOptions::default(),
            label: "scan-result-test".into(),
        });

        let handle = start_persistent_scan(context);
        let run_id = handle.progress().run_id;
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                if handle.progress().status.is_terminal() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("persistent scan must finish");

        assert!(handle.result().is_none());
        let result = scan_result_for_handle(&handle, &run_id)
            .await
            .expect("compatibility result")
            .expect("persistent compatibility snapshot");
        assert_eq!(result.summary.run_id, run_id);
        assert!(result.tables.is_empty());
        assert!(result
            .summary
            .persistence_notes
            .iter()
            .any(|note| note.contains("bounded masked compatibility snapshot")));
    }
}
