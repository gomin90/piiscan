//! piiscan desktop app — Tauri 2 GUI (VS Code-style).
//!
//! Thin command layer over piiscan-core: the webview (ui/index.html) talks
//! to these `#[tauri::command]` functions; all scanning/model logic lives in
//! the core crate. GUI is the primary interface (CLI is secondary).
mod release;

use std::collections::HashMap;
use std::io::Write as _;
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
use piiscan_core::rules::RuleEngine;
use piiscan_core::scan::{
    start_scan, ScanContext, ScanHandle, ScanOptions, ScanProgress, ScanResult,
};
use tauri::{Emitter, State};
use tauri_plugin_dialog::DialogExt;

struct AppState {
    paths: AppPaths,
    settings: Mutex<Settings>,
    pools: PoolCache,
    models: Arc<ModelManager>,
    scans: Mutex<HashMap<String, ScanHandle>>,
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
            scan_progress,
            scan_cancel,
            scan_result,
            export_report,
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

#[tauri::command]
async fn scan_start(
    state: State<'_, AppState>,
    conn_id: String,
    options: ScanOptions,
) -> Result<String, String> {
    let store = load_store(&state);
    let cfg = store
        .get(&conn_id)
        .cloned()
        .ok_or_else(|| format!("connection not found: {conn_id}"))?;
    let kind = cfg.kind;
    let label = cfg.masked_display();
    let pool = state.pools.pool(&cfg).await.map_err(|e| e.to_string())?;

    let settings = state.settings.lock().expect("settings lock").clone();
    let ctx = Arc::new(ScanContext {
        pool,
        kind,
        engine: Arc::new(RuleEngine::with_paths(&state.paths)),
        ai: Arc::new(AiEngine::new(&settings, &state.models, &state.paths)),
        _models: Arc::clone(&state.models),
        options,
        label,
    });

    let handle = start_scan(ctx);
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
fn scan_result(state: State<'_, AppState>, run_id: String) -> Result<Option<ScanResult>, String> {
    let scans = state.scans.lock().expect("scans lock");
    scans
        .get(&run_id)
        .map(|h| h.result())
        .ok_or_else(|| format!("unknown run: {run_id}"))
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
        _ => return Err("format must be html, csv, or csv_masked".into()),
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

/// Write a report to a user-selected destination. HTML and masked CSV use only
/// the public result DTO. The `csv` format is an explicit raw-PII export; raw
/// records never cross the normal scan-result IPC boundary. `destination=None`
/// retains the legacy private runs-directory fallback for older IPC clients.
#[tauri::command]
fn export_report(
    state: State<'_, AppState>,
    run_id: String,
    format: String,
    destination: Option<String>,
) -> Result<String, String> {
    let (result, raw_records) = {
        let scans = state.scans.lock().expect("scans lock");
        let handle = scans
            .get(&run_id)
            .ok_or_else(|| format!("unknown run: {run_id}"))?;
        let result = handle
            .result()
            .ok_or_else(|| format!("scan result is not ready: {run_id}"))?;
        let raw_records = if format == "csv" {
            handle.raw_export_records()
        } else {
            Vec::new()
        };
        (result, raw_records)
    };
    let (extension, content) = match format.as_str() {
        "html" => ("html", piiscan_core::report::render_html(&result)),
        "csv" => (
            "csv",
            piiscan_core::report::render_csv_raw(&result, &raw_records),
        ),
        "csv_masked" => ("csv", piiscan_core::report::render_csv(&result)),
        _ => return Err("format must be html, csv, or csv_masked".into()),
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
    write_private(&path, content.as_bytes())?;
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

fn write_private(path: &Path, content: &[u8]) -> Result<(), String> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .open(path)
        .map_err(|e| format!("failed to create export {}: {e}", path.display()))?;
    if let Err(e) = file.write_all(content).and_then(|_| file.flush()) {
        // Windows may not delete a file while its handle is still open.
        drop(file);
        let _ = std::fs::remove_file(path);
        return Err(format!("failed to write export {}: {e}", path.display()));
    }
    Ok(())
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
