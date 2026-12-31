//! P2 streaming report/export regressions using real SQLite sidecars.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use piiscan_core::ai::AiEngine;
use piiscan_core::config::{AppPaths, Settings};
use piiscan_core::db::{ConnectionConfig, DbKind, PoolCache};
use piiscan_core::models::ModelManager;
use piiscan_core::report::streaming::{
    write_legacy_csv, write_legacy_html, write_legacy_jsonl, write_legacy_raw_csv,
    write_persistent_csv, write_persistent_html, write_persistent_jsonl, ExportControl,
    ReportMetadata,
};
use piiscan_core::rules::RuleEngine;
use piiscan_core::scan::result_store::ResultStore;
use piiscan_core::scan::{
    start_persistent_scan, start_scan, ScanContext, ScanHandle, ScanMode, ScanOptions, ScanStatus,
};

static ENV_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

async fn isolate_home(dir: &Path) -> tokio::sync::MutexGuard<'static, ()> {
    let guard = ENV_LOCK.lock().await;
    std::env::set_var("PIISCAN_HOME", dir.join("data"));
    guard
}

async fn open_fixture(path: &Path) -> (sqlx::sqlite::SqlitePool, sqlx::AnyPool) {
    std::fs::write(path, b"").expect("pre-create SQLite file");
    let fixture = sqlx::sqlite::SqlitePool::connect_with(
        sqlx::sqlite::SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(true),
    )
    .await
    .expect("writable fixture");
    let mut config = ConnectionConfig::new("p2", DbKind::Sqlite);
    config.sqlite_path = Some(path.to_str().expect("UTF-8 path").to_string());
    let pool = PoolCache::new()
        .pool(&config)
        .await
        .expect("read-only scan pool");
    (fixture, pool)
}

fn context(pool: sqlx::AnyPool, paths: &AppPaths) -> Arc<ScanContext> {
    let models = ModelManager::new(paths);
    Arc::new(ScanContext {
        pool,
        kind: DbKind::Sqlite,
        engine: Arc::new(RuleEngine::new()),
        ai: Arc::new(AiEngine::new(&Settings::default(), &models, paths)),
        _models: Arc::new(models),
        options: ScanOptions {
            mode: ScanMode::Full,
            tables: Vec::new(),
            batch_size: 2,
            max_rows: 0,
            sample_rate: 1.0,
            ai_review: false,
            include_clean: false,
        },
        label: "p2-test".into(),
    })
}

async fn wait_handle(handle: &ScanHandle) -> ScanStatus {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let progress = handle.progress();
            if progress.status.is_terminal() {
                break progress.status;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("scan must finish")
}

async fn make_database(dir: &Path, name: &str) -> (AppPaths, sqlx::AnyPool) {
    let paths = AppPaths::resolve();
    paths.ensure_dirs().expect("data dirs");
    let db_path = dir.join(name);
    let (fixture, pool) = open_fixture(&db_path).await;
    sqlx::query("CREATE TABLE people (id INTEGER PRIMARY KEY, email TEXT)")
        .execute(&fixture)
        .await
        .expect("create people");
    for i in 1..=3i64 {
        sqlx::query("INSERT INTO people (id, email) VALUES (?1, ?2)")
            .bind(i)
            .bind(format!("user{i}@example.com"))
            .execute(&fixture)
            .await
            .expect("insert person");
    }
    sqlx::query("ANALYZE")
        .execute(&fixture)
        .await
        .expect("analyze");
    fixture.close().await;
    (paths, pool)
}

#[tokio::test]
async fn p2_persistent_streaming_reports_are_masked_and_complete_metadata() {
    let dir = tempfile::tempdir().expect("tempdir");
    let _home_guard = isolate_home(dir.path()).await;
    let (paths, pool) = make_database(dir.path(), "persistent.db").await;
    let handle = start_persistent_scan(context(pool, &paths));
    let run_id = handle.progress().run_id;
    assert_eq!(wait_handle(&handle).await, ScanStatus::Done);
    let store = handle.persistent_store().expect("persistent store");

    let metadata = ReportMetadata::from_store(&store, &run_id)
        .await
        .expect("report metadata");
    assert_eq!(metadata.rule_version, "builtin-rules-v1");
    assert!(metadata.database_type.to_lowercase().contains("sqlite"));
    assert_eq!(metadata.rows_analyzed, 3);
    assert_eq!(metadata.affected_tables, 1);
    assert_eq!(metadata.affected_columns, 1);
    assert!(metadata.estimated_rows.is_some());

    let columns = store
        .column_summaries(&run_id, "main.people", None, None, 10, 0)
        .await
        .expect("column summaries");
    assert_eq!(columns.items[0].data_type, "TEXT");

    let control = ExportControl::new();
    let mut html_bytes = Vec::new();
    let html_progress = write_persistent_html(&store, &run_id, &mut html_bytes, &control)
        .await
        .expect("stream HTML");
    let html = String::from_utf8(html_bytes).expect("HTML UTF-8");
    assert!(html.contains("builtin-rules-v1"));
    assert!(html.contains("estimated"));
    assert!(html.contains("main.people"));
    assert!(html.contains("TEXT"));
    assert!(!html.contains("user1@example.com"));
    assert!(html_progress.bytes_written > 0);

    let control = ExportControl::new();
    let mut csv_bytes = Vec::new();
    let csv_progress = write_persistent_csv(&store, &run_id, &mut csv_bytes, &control)
        .await
        .expect("stream CSV");
    let csv = String::from_utf8(csv_bytes).expect("CSV UTF-8");
    assert!(csv.starts_with('\u{feff}'));
    assert!(csv.contains("metadata"));
    assert!(csv.contains("main,people"));
    assert!(!csv.contains("user1@example.com"));
    assert_eq!(csv_progress.bytes_written, csv.len() as u64);

    let control = ExportControl::new();
    let mut jsonl_bytes = Vec::new();
    write_persistent_jsonl(&store, &run_id, &mut jsonl_bytes, &control)
        .await
        .expect("stream JSONL");
    let jsonl = String::from_utf8(jsonl_bytes).expect("JSONL UTF-8");
    assert!(!jsonl.contains("user1@example.com"));
    let records = jsonl
        .lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).expect("JSONL record"))
        .collect::<Vec<_>>();
    assert_eq!(records[0]["record_type"], "run");
    assert_eq!(records[0]["metadata"]["rule_version"], "builtin-rules-v1");
    assert!(records
        .iter()
        .any(|record| record["record_type"] == "finding"));

    let cancelled = ExportControl::new();
    cancelled.cancel();
    let mut cancelled_output = Vec::new();
    let error = write_persistent_html(&store, &run_id, &mut cancelled_output, &cancelled)
        .await
        .expect_err("cancellation must stop export");
    assert!(error.to_string().contains("cancelled"));
    assert!(cancelled_output.is_empty());
}

#[tokio::test]
async fn p2_legacy_streaming_keeps_raw_export_separate() {
    let dir = tempfile::tempdir().expect("tempdir");
    let _home_guard = isolate_home(dir.path()).await;
    let (paths, pool) = make_database(dir.path(), "legacy.db").await;
    let handle = start_scan(context(pool, &paths));
    assert_eq!(wait_handle(&handle).await, ScanStatus::Done);
    let result = handle.result().expect("legacy result");
    let raw_records = handle.raw_export_records();
    assert!(!raw_records.is_empty());

    let control = ExportControl::new();
    let mut html = Vec::new();
    write_legacy_html(&result, &mut html, &control).expect("legacy HTML");
    let html = String::from_utf8(html).expect("HTML UTF-8");
    assert!(!html.contains("user1@example.com"));

    let control = ExportControl::new();
    let mut masked = Vec::new();
    write_legacy_csv(&result, &mut masked, &control).expect("legacy masked CSV");
    let masked = String::from_utf8(masked).expect("CSV UTF-8");
    assert!(masked.starts_with('\u{feff}'));
    assert!(!masked.contains("user1@example.com"));

    let control = ExportControl::new();
    let mut jsonl = Vec::new();
    write_legacy_jsonl(&result, &mut jsonl, &control).expect("legacy JSONL");
    assert!(!String::from_utf8(jsonl)
        .expect("JSONL UTF-8")
        .contains("user1@example.com"));

    let control = ExportControl::new();
    let mut raw = Vec::new();
    write_legacy_raw_csv(&result, &raw_records, &mut raw, &control).expect("legacy raw CSV");
    let raw = String::from_utf8(raw).expect("raw CSV UTF-8");
    assert!(raw.contains("user1@example.com"));
    assert!(raw.contains("metadata"));
}

#[tokio::test]
async fn p2_unknown_run_export_does_not_create_store() {
    let dir = tempfile::tempdir().expect("tempdir");
    let paths = AppPaths {
        data_dir: dir.path().join("data"),
    };
    paths.ensure_dirs().expect("data dirs");
    let run_id = "run-p2-missing";
    let store = ResultStore::open_existing_for_run(&paths, run_id).await;
    assert!(store.is_err());
    assert!(!paths.runs_dir().join(format!("{run_id}.sqlite")).exists());
}
