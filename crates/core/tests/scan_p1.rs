//! P1 planner, persistent store, pagination, and privacy regressions.
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use piiscan_core::ai::AiEngine;
use piiscan_core::config::{AppPaths, Settings};
use piiscan_core::db::{ConnectionConfig, DbKind, PoolCache};
use piiscan_core::models::ModelManager;
use piiscan_core::rules::RuleEngine;
use piiscan_core::scan::planner;
use piiscan_core::scan::result_store::{ResultSort, ResultStore};
use piiscan_core::scan::{
    run_scan_once, start_persistent_scan, ScanContext, ScanMode, ScanOptions, ScanStatus,
};

static ENV_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

async fn isolate_home(dir: &Path) -> tokio::sync::MutexGuard<'static, ()> {
    let guard = ENV_LOCK.lock().await;
    let home = dir.join("data");
    std::env::set_var("PIISCAN_HOME", &home);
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
    let mut config = ConnectionConfig::new("p1", DbKind::Sqlite);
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
        label: "p1-test".into(),
    })
}

async fn run(ctx: Arc<ScanContext>) -> piiscan_core::ScanResult {
    tokio::time::timeout(Duration::from_secs(10), run_scan_once(ctx))
        .await
        .expect("P1 scan must finish")
}

#[tokio::test]
async fn p1_planner_store_and_paged_queries_are_private() {
    let dir = tempfile::tempdir().expect("tempdir");
    let _home_guard = isolate_home(dir.path()).await;
    let paths = AppPaths::resolve();
    paths.ensure_dirs().expect("data dirs");
    let db_path = dir.path().join("people.db");
    let (fixture, pool) = open_fixture(&db_path).await;
    sqlx::query("CREATE TABLE people (id INTEGER PRIMARY KEY, email TEXT, payload BLOB)")
        .execute(&fixture)
        .await
        .expect("create people");
    for i in 1..=3i64 {
        sqlx::query("INSERT INTO people (id, email, payload) VALUES (?1, ?2, ?3)")
            .bind(i)
            .bind(format!("user{i}@example.com"))
            .bind(vec![1u8, 2, 3])
            .execute(&fixture)
            .await
            .expect("insert person");
    }
    sqlx::query("ANALYZE")
        .execute(&fixture)
        .await
        .expect("analyze");
    fixture.close().await;

    let ctx = context(pool, &paths);
    let preview = planner::plan_run(&ctx, "run-plan-preview").await;
    assert!(preview.errors.is_empty(), "{preview:?}");
    assert_eq!(preview.plans.len(), 1);
    let plan = &preview.plans[0];
    assert_eq!(plan.strategy, planner::ScanStrategy::Chunked);
    assert_eq!(plan.cursor_strategy, "keyset");
    assert!(!plan.resume_supported);
    assert!(plan
        .risks
        .iter()
        .any(|risk| risk.contains("persistent resume")));
    assert!(
        plan.estimated_rows.is_some(),
        "ANALYZE should provide sqlite_stat1"
    );
    assert!(plan.preflight.columns.iter().any(|c| c.excluded));

    let result = run(ctx).await;
    assert!(matches!(result.summary.status, ScanStatus::Done));
    let run_id = result.summary.run_id.clone();
    let store = ResultStore::open_for_run(&paths, &run_id)
        .await
        .expect("open persisted run");
    let stored = store
        .get_run(&run_id)
        .await
        .expect("get run")
        .expect("run row");
    assert_eq!(stored.summary.run_id, run_id);
    assert_eq!(stored.coverage.rows_analyzed, 3);

    let tables = store
        .table_summaries(&run_id, None, 10, 0)
        .await
        .expect("table summaries");
    assert_eq!(tables.items.len(), 1);
    assert_eq!(tables.items[0].rows_fetched, 3);
    assert_eq!(tables.items[0].affected_rows, 3);
    assert_eq!(tables.items[0].total_findings, 3);

    let columns = store
        .column_summaries(&run_id, "main.people", None, None, 10, 0)
        .await
        .expect("column summaries");
    assert_eq!(columns.items.len(), 1);
    assert_eq!(columns.items[0].findings_count, 3);
    assert_eq!(columns.items[0].affected_rows, 3);

    let first = store
        .finding_samples(&run_id, None, None, None, None, 1, 0)
        .await
        .expect("first finding page");
    assert_eq!(first.items.len(), 1);
    assert!(first.has_more);
    let second = store
        .finding_samples(
            &run_id,
            None,
            None,
            None,
            None,
            1,
            first.next_offset.expect("next page"),
        )
        .await
        .expect("second finding page");
    assert_eq!(second.items.len(), 1);
    assert_ne!(first.items[0].id, second.items[0].id);
    assert!(!first.items[0].masked_value.contains("user1@example.com"));

    let sorted = store
        .finding_samples_sorted(
            &run_id,
            None,
            None,
            None,
            None,
            10,
            0,
            Some(ResultSort {
                column: "row_no".into(),
                descending: true,
            }),
        )
        .await
        .expect("store-side descending row sort");
    assert_eq!(
        sorted
            .items
            .iter()
            .map(|item| item.row_no)
            .collect::<Vec<_>>(),
        vec![3, 2, 1]
    );
    let invalid_sort = store
        .finding_samples_sorted(
            &run_id,
            None,
            None,
            None,
            None,
            10,
            0,
            Some(ResultSort {
                column: "id; DROP TABLE finding_samples".into(),
                descending: false,
            }),
        )
        .await;
    assert!(invalid_sort.is_err(), "sort columns must be allowlisted");
    let progress = store.progress(&run_id, 10, 0).await.expect("progress");
    assert_eq!(progress.items.len(), 1);
    assert_eq!(progress.items[0].status, "done");
    let errors = store.errors(&run_id, None, 10, 0).await.expect("errors");
    assert!(errors.items.is_empty());

    let compatibility = store
        .compatibility_result(&run_id)
        .await
        .expect("compatibility snapshot")
        .expect("compatibility result");
    assert_eq!(compatibility.tables.len(), 1);
    assert_eq!(compatibility.tables[0].findings.len(), 3);
    let html = piiscan_core::report::render_html(&compatibility);
    assert!(!html.contains("user1@example.com"));

    let bytes = std::fs::read(store.path()).expect("read sidecar");
    let text = String::from_utf8_lossy(&bytes);
    assert!(
        !text.contains("user1@example.com"),
        "raw PII leaked into sidecar"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(store.path())
            .expect("sidecar metadata")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
    }
}

#[tokio::test]
async fn p1_detail_cap_preserves_persistent_aggregate_counts() {
    let dir = tempfile::tempdir().expect("tempdir");
    let _home_guard = isolate_home(dir.path()).await;
    let paths = AppPaths::resolve();
    paths.ensure_dirs().expect("data dirs");
    let settings = Settings {
        keep_detail_hits: 1,
        ..Settings::default()
    };
    piiscan_core::save_settings(&paths, &settings).expect("save settings");

    let db_path = dir.path().join("capped.db");
    let (fixture, pool) = open_fixture(&db_path).await;
    sqlx::query("CREATE TABLE capped (id INTEGER PRIMARY KEY, email TEXT)")
        .execute(&fixture)
        .await
        .expect("create capped");
    for i in 1..=3i64 {
        sqlx::query("INSERT INTO capped (id, email) VALUES (?1, ?2)")
            .bind(i)
            .bind(format!("capped{i}@example.com"))
            .execute(&fixture)
            .await
            .expect("insert capped row");
    }
    fixture.close().await;

    let result = run(context(pool.clone(), &paths)).await;
    let table = result
        .tables
        .iter()
        .find(|table| table.table == "capped")
        .expect("capped table");
    assert_eq!(table.stats.findings_count, 3);
    assert_eq!(table.findings.len(), 1);
    assert!(table.findings_truncated);

    let store = ResultStore::open_for_run(&paths, &result.summary.run_id)
        .await
        .expect("open capped run");
    let columns = store
        .column_summaries(&result.summary.run_id, "main.capped", None, None, 10, 0)
        .await
        .expect("column summaries");
    assert_eq!(columns.items[0].findings_count, 3);
    assert_eq!(columns.items[0].affected_rows, 3);
    let samples = store
        .finding_samples(&result.summary.run_id, None, None, None, None, 10, 0)
        .await
        .expect("samples");
    assert_eq!(samples.items.len(), 1);
    let compatibility = store
        .compatibility_result(&result.summary.run_id)
        .await
        .expect("compatibility snapshot")
        .expect("compatibility result");
    assert_eq!(compatibility.summary.findings_total, 3);
    assert_eq!(compatibility.tables[0].findings.len(), 1);
    assert!(compatibility.tables[0].findings_truncated);

    // Repeat the same capped fixture through the actual persistent handle. The
    // aggregate must survive even though only one detail sample is retained.
    let handle = start_persistent_scan(context(pool, &paths));
    let run_id = handle.progress().run_id;
    let progress = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let current = handle.progress();
            if current.status.is_terminal() {
                break current;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("persistent capped scan must finish");
    assert!(matches!(progress.status, ScanStatus::Done));
    assert!(handle.result().is_none());
    assert!(handle.raw_export_records().is_empty());
    let persistent_store = handle.persistent_store().expect("persistent store");
    let stored = persistent_store
        .get_run(&run_id)
        .await
        .expect("persistent capped run")
        .expect("run row");
    assert_eq!(stored.coverage.findings_count, 3);
    assert_eq!(stored.summary.findings_total, 3);
    let samples = persistent_store
        .finding_samples(&run_id, None, None, None, None, 10, 0)
        .await
        .expect("persistent capped samples");
    assert_eq!(samples.items.len(), 1);
    let bytes = std::fs::read(persistent_store.path()).expect("read persistent sidecar");
    let text = String::from_utf8_lossy(&bytes);
    assert!(!text.contains("capped1@example.com"));
}

#[tokio::test]
async fn p1_table_errors_are_persisted() {
    let dir = tempfile::tempdir().expect("tempdir");
    let _home_guard = isolate_home(dir.path()).await;
    let paths = AppPaths::resolve();
    paths.ensure_dirs().expect("data dirs");
    let db_path = dir.path().join("errors.db");
    let (fixture, pool) = open_fixture(&db_path).await;
    sqlx::query("CREATE TABLE good_rows (id INTEGER PRIMARY KEY, email TEXT)")
        .execute(&fixture)
        .await
        .expect("create good");
    sqlx::query("INSERT INTO good_rows (id, email) VALUES (1, 'good@example.com')")
        .execute(&fixture)
        .await
        .expect("insert good");
    sqlx::query("CREATE VIEW broken_view AS SELECT * FROM missing_table")
        .execute(&fixture)
        .await
        .expect("create broken view");
    fixture.close().await;

    let result = run(context(pool, &paths)).await;
    assert!(matches!(result.summary.status, ScanStatus::Partial));
    let store = ResultStore::open_for_run(&paths, &result.summary.run_id)
        .await
        .expect("open error run");
    let errors = store
        .errors(&result.summary.run_id, None, 10, 0)
        .await
        .expect("errors");
    assert!(!errors.items.is_empty());
    assert!(errors
        .items
        .iter()
        .any(|error| error.table_id == "main.broken_view"));
}

#[tokio::test]
async fn p1_unknown_run_does_not_create_sidecar() {
    let dir = tempfile::tempdir().expect("tempdir");
    let paths = AppPaths {
        data_dir: dir.path().join("data"),
    };
    paths.ensure_dirs().expect("data dirs");
    let run_id = "run-missing";
    let Err(error) = ResultStore::open_existing_for_run(&paths, run_id).await else {
        panic!("unknown run must fail");
    };
    assert!(error.to_string().contains("unknown persisted run"));
    assert!(!paths.runs_dir().join(format!("{run_id}.sqlite")).exists());
}

#[tokio::test]
async fn p1_persistent_handle_uses_store_instead_of_legacy_result() {
    let dir = tempfile::tempdir().expect("tempdir");
    let _home_guard = isolate_home(dir.path()).await;
    let paths = AppPaths::resolve();
    paths.ensure_dirs().expect("data dirs");
    let db_path = dir.path().join("persistent.db");
    let (fixture, pool) = open_fixture(&db_path).await;
    sqlx::query("CREATE TABLE persistent_rows (id INTEGER PRIMARY KEY, email TEXT)")
        .execute(&fixture)
        .await
        .expect("create persistent table");
    for i in 1..=3i64 {
        sqlx::query("INSERT INTO persistent_rows (id, email) VALUES (?1, ?2)")
            .bind(i)
            .bind(format!("persistent{i}@example.com"))
            .execute(&fixture)
            .await
            .expect("insert persistent row");
    }
    fixture.close().await;

    let handle = start_persistent_scan(context(pool, &paths));
    let progress = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let current = handle.progress();
            if current.status.is_terminal() {
                break current;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("persistent scan must finish");
    assert!(matches!(progress.status, ScanStatus::Done));
    assert!(handle.result().is_none());
    assert!(handle.raw_export_records().is_empty());

    let store = handle.persistent_store().expect("persistent store");
    let stored = store
        .get_run(&progress.run_id)
        .await
        .expect("get persistent run")
        .expect("run row");
    assert_eq!(stored.coverage.rows_analyzed, 3);
    assert_eq!(stored.summary.tables_done, 1);
    let samples = store
        .finding_samples(&progress.run_id, None, None, None, None, 10, 0)
        .await
        .expect("persistent samples");
    assert_eq!(samples.items.len(), 3);
    let compatibility = store
        .compatibility_result(&progress.run_id)
        .await
        .expect("persistent compatibility snapshot")
        .expect("persistent compatibility result");
    assert_eq!(compatibility.summary.run_id, progress.run_id);
    assert_eq!(compatibility.tables.len(), 1);
    assert_eq!(compatibility.tables[0].findings.len(), 3);
    let serialized = serde_json::to_string(&compatibility).expect("serialize compatibility");
    assert!(!serialized.contains("persistent1@example.com"));
    let bytes = std::fs::read(store.path()).expect("read persistent sidecar");
    let text = String::from_utf8_lossy(&bytes);
    assert!(!text.contains("persistent1@example.com"));

    // A cached terminal handle can reacquire a shared lease on a clone. The
    // returned store therefore remains protected until the caller drops it.
    assert!(ResultStore::delete_run(&paths, &progress.run_id).is_err());
    drop(store);
    assert!(ResultStore::delete_run(&paths, &progress.run_id).expect("delete after reader"));
}

#[tokio::test]
async fn p1_cancel_waits_for_final_persistent_progress() {
    let dir = tempfile::tempdir().expect("tempdir");
    let _home_guard = isolate_home(dir.path()).await;
    let paths = AppPaths::resolve();
    paths.ensure_dirs().expect("data dirs");
    let db_path = dir.path().join("cancel-persistent.db");
    let (fixture, pool) = open_fixture(&db_path).await;
    sqlx::query("CREATE TABLE many_rows (id INTEGER PRIMARY KEY, email TEXT)")
        .execute(&fixture)
        .await
        .expect("create cancellation table");
    sqlx::query(
        "WITH RECURSIVE cnt(x) AS (\
           SELECT 1 UNION ALL SELECT x + 1 FROM cnt WHERE x < 1000\
         ) \
         INSERT INTO many_rows (id, email) \
         SELECT x, 'user' || x || '@example.com' FROM cnt",
    )
    .execute(&fixture)
    .await
    .expect("insert cancellation rows");
    fixture.close().await;

    let mut ctx = context(pool, &paths);
    Arc::get_mut(&mut ctx)
        .expect("unique cancellation context")
        .options
        .batch_size = 1;
    let handle = start_persistent_scan(ctx);
    let run_id = handle.progress().run_id;
    let final_progress = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let current = handle.progress();
            if current.current_table.is_some() && !handle.is_cancelled() {
                handle.cancel();
            }
            if current.status.is_terminal() {
                break current;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    })
    .await
    .expect("cancelled persistent scan must finish");
    assert!(matches!(final_progress.status, ScanStatus::Cancelled));

    let store = handle.persistent_store().expect("persistent store");
    let progress = store
        .progress(&run_id, 10, 0)
        .await
        .expect("persistent progress");
    assert_eq!(progress.items.len(), 1);
    let table = &progress.items[0];
    assert_eq!(table.status, "cancelled");
    assert!(table.rows_fetched >= table.rows_analyzed);
    assert!(table.rows_sampled <= table.rows_fetched);
    let run = store
        .get_run(&run_id)
        .await
        .expect("final run")
        .expect("final run row");
    assert!(matches!(run.summary.status, ScanStatus::Cancelled));
}

#[tokio::test]
async fn p1_prestart_persistent_failure_keeps_legacy_failure_result() {
    let dir = tempfile::tempdir().expect("tempdir");
    let _home_guard = isolate_home(dir.path()).await;
    let paths = AppPaths::resolve();
    paths.ensure_dirs().expect("data dirs");
    // Force lock-file creation to fail before a worker or sidecar can start.
    std::fs::write(paths.runs_dir().join(".locks"), b"not a directory")
        .expect("invalid lock directory fixture");
    let db_path = dir.path().join("prestart.db");
    let (fixture, pool) = open_fixture(&db_path).await;
    fixture.close().await;

    let handle = start_persistent_scan(context(pool, &paths));
    assert!(!handle.is_persistent_only());
    let result = handle.result().expect("stored pre-start failure");
    assert!(matches!(result.summary.status, ScanStatus::Failed));
    assert!(result
        .summary
        .persistence_notes
        .iter()
        .any(|note| note.contains("sidecar protection unavailable")));
    assert!(!paths
        .runs_dir()
        .read_dir()
        .expect("runs directory")
        .any(|entry| entry
            .expect("run entry")
            .path()
            .extension()
            .and_then(|value| value.to_str())
            == Some("sqlite")));
}
