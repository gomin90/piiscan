//! P0 regression tests against real temporary SQLite databases.
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use piiscan_core::ai::AiEngine;
use piiscan_core::config::{AppPaths, Settings};
use piiscan_core::db::metadata::list_columns;
use piiscan_core::db::stream::{ScanSource, TableReader};
use piiscan_core::db::{ConnectionConfig, DbKind, PoolCache};
use piiscan_core::models::ModelManager;
use piiscan_core::rules::RuleEngine;
use piiscan_core::scan::{
    run_scan_once, start_scan, ScanContext, ScanMode, ScanOptions, ScanResult, ScanStatus,
    ScanTableResult,
};

static ENV_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

async fn isolate_home(dir: &Path) -> tokio::sync::MutexGuard<'static, ()> {
    let guard = ENV_LOCK.lock().await;
    std::env::set_var("PIISCAN_HOME", dir);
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
    let mut config = ConnectionConfig::new("p0", DbKind::Sqlite);
    config.sqlite_path = Some(path.to_str().expect("UTF-8 path").to_string());
    let pool = PoolCache::new()
        .pool(&config)
        .await
        .expect("read-only scan pool");
    (fixture, pool)
}

fn context(
    pool: sqlx::AnyPool,
    paths: &AppPaths,
    batch_size: usize,
    sample_rate: f64,
    max_rows: u64,
) -> Arc<ScanContext> {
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
            batch_size,
            max_rows,
            sample_rate,
            ai_review: false,
            include_clean: false,
        },
        label: "p0-test".into(),
    })
}

async fn run(ctx: Arc<ScanContext>) -> ScanResult {
    tokio::time::timeout(Duration::from_secs(5), run_scan_once(ctx))
        .await
        .expect("scan must not loop indefinitely")
}

fn table<'a>(result: &'a ScanResult, name: &str) -> &'a ScanTableResult {
    result
        .tables
        .iter()
        .find(|table| table.table == name)
        .unwrap_or_else(|| panic!("missing table {name}: {:?}", result.tables))
}

#[tokio::test]
async fn p0_pagination_stats_and_failure_regressions() {
    let dir = tempfile::tempdir().expect("tempdir");
    let _home_guard = isolate_home(dir.path()).await;
    let paths = AppPaths {
        data_dir: dir.path().join("data"),
    };
    paths.ensure_dirs().expect("data dirs");

    // Composite PK: the first page ends inside tenant_id=1. A single-column
    // cursor would skip (1,3) and (1,4).
    let db_path = dir.path().join("composite.db");
    let (fixture, pool) = open_fixture(&db_path).await;
    sqlx::query(
        "CREATE TABLE composite_rows (\n            tenant_id INTEGER NOT NULL, user_id INTEGER NOT NULL, email TEXT, memo TEXT,\n            PRIMARY KEY (tenant_id, user_id)\n         )",
    )
    .execute(&fixture)
    .await
    .expect("create composite table");
    for (tenant, user) in [(1i64, 1i64), (1, 2), (1, 3), (1, 4), (2, 1), (2, 2)] {
        sqlx::query(
            "INSERT INTO composite_rows (tenant_id, user_id, email, memo) VALUES (?1, ?2, ?3, ?4)",
        )
        .bind(tenant)
        .bind(user)
        .bind(format!("user{tenant}-{user}@example.com"))
        .bind("duplicate-non-pk-value")
        .execute(&fixture)
        .await
        .expect("insert composite row");
    }
    fixture.close().await;
    let result = run(context(pool.clone(), &paths, 2, 1.0, 0)).await;
    assert!(matches!(result.summary.status, ScanStatus::Done));
    let composite = table(&result, "composite_rows");
    assert!(
        composite.error.is_none(),
        "composite error: {:?}",
        composite.error
    );
    assert_eq!(composite.cursor_strategy, "keyset");
    assert!(!composite.resume_supported);
    assert_eq!(composite.stats.rows_fetched, 6);
    assert_eq!(composite.stats.rows_sampled, 6);
    assert_eq!(composite.stats.rows_analyzed, 6);
    assert_eq!(composite.stats.rows_with_findings, 6);
    assert_eq!(composite.stats.findings_count, 6);
    assert_eq!(composite.findings.len(), 6);
    assert!(composite
        .findings
        .iter()
        .all(|f| f.pk_columns == ["tenant_id", "user_id"]));
    assert!(composite.findings.iter().all(|f| f.pk_previews.len() == 2));
    let unique_rows = composite
        .findings
        .iter()
        .map(|f| f.row_key.clone())
        .collect::<std::collections::HashSet<_>>();
    assert_eq!(
        unique_rows.len(),
        6,
        "composite row fingerprints must be distinct"
    );

    // A zero sample rate must still advance the keyset cursor for every fetched
    // row. Otherwise this loop repeats the first two rows forever.
    let sampled_out = run(context(pool, &paths, 2, 0.0, 0)).await;
    assert!(matches!(sampled_out.summary.status, ScanStatus::Done));
    let composite = table(&sampled_out, "composite_rows");
    assert_eq!(composite.stats.rows_fetched, 6);
    assert_eq!(composite.stats.rows_sampled, 0);
    assert_eq!(composite.stats.rows_analyzed, 0);
    assert_eq!(composite.stats.findings_count, 0);
    assert!(composite.findings.is_empty());
}

#[tokio::test]
async fn p0_no_pk_fallback_and_long_text_are_bounded() {
    let dir = tempfile::tempdir().expect("tempdir");
    let _home_guard = isolate_home(dir.path()).await;
    let paths = AppPaths {
        data_dir: dir.path().join("data"),
    };
    paths.ensure_dirs().expect("data dirs");

    let db_path = dir.path().join("offset-and-text.db");
    let (fixture, pool) = open_fixture(&db_path).await;
    sqlx::query("CREATE TABLE no_pk (value TEXT, duplicate TEXT)")
        .execute(&fixture)
        .await
        .expect("create no-PK table");
    for i in 0..5i64 {
        sqlx::query("INSERT INTO no_pk (value, duplicate) VALUES (?1, ?2)")
            .bind(if i % 2 == 0 { "same" } else { "other" })
            .bind("duplicate")
            .execute(&fixture)
            .await
            .expect("insert no-PK row");
    }
    sqlx::query("CREATE TABLE long_rows (id INTEGER PRIMARY KEY, body TEXT)")
        .execute(&fixture)
        .await
        .expect("create long-text table");
    sqlx::query("INSERT INTO long_rows (id, body) VALUES (?1, ?2)")
        .bind(1i64)
        .bind("x".repeat(5_000))
        .execute(&fixture)
        .await
        .expect("insert long text");
    fixture.close().await;

    let result = run(context(pool.clone(), &paths, 2, 1.0, 0)).await;
    assert!(matches!(result.summary.status, ScanStatus::Done));
    let no_pk = table(&result, "no_pk");
    assert_eq!(no_pk.stats.rows_fetched, 5);
    assert_eq!(no_pk.stats.rows_sampled, 5);
    assert_eq!(no_pk.stats.rows_analyzed, 5);
    assert_eq!(no_pk.cursor_strategy, "offset");
    assert!(!no_pk.resume_supported);
    assert!(
        no_pk
            .pagination_note
            .as_deref()
            .is_some_and(|note| note.contains("OFFSET")),
        "no-PK fallback must disclose its non-resumable behavior: {:?}",
        no_pk.pagination_note
    );
    let long = table(&result, "long_rows");
    assert!(long.error.is_none(), "long text error: {:?}", long.error);
    assert_eq!(long.stats.rows_analyzed, 1);

    // Inspect the reader directly to verify that the original length is kept
    // while the value passed to the rule engine is capped.
    let columns = list_columns(DbKind::Sqlite, &pool, "main", "long_rows")
        .await
        .expect("long table columns");
    let source = ScanSource {
        kind: DbKind::Sqlite,
        schema: "main".into(),
        table: "long_rows".into(),
        columns,
        key_column: Some("id".into()),
        batch_size: 1,
        max_rows: 0,
        sample_rate: 1.0,
    };
    let mut reader = TableReader::new_with_key_columns(pool, source, vec!["id".into()]);
    let batch = reader.next_batch().await.expect("read long row");
    assert_eq!(batch.rows.len(), 1);
    let body = batch.rows[0]
        .cells
        .iter()
        .find(|cell| cell.column == "body")
        .expect("body cell");
    assert_eq!(body.value_len, 5_000);
    assert!(body.truncated);
    assert_eq!(
        body.value.as_deref().expect("body value").chars().count(),
        4_096
    );
}

#[tokio::test]
async fn p0_nullable_composite_pk_falls_back_without_losing_rows() {
    let dir = tempfile::tempdir().expect("tempdir");
    let _home_guard = isolate_home(dir.path()).await;
    let paths = AppPaths {
        data_dir: dir.path().join("data"),
    };
    paths.ensure_dirs().expect("data dirs");

    let db_path = dir.path().join("nullable-composite.db");
    let (fixture, pool) = open_fixture(&db_path).await;
    sqlx::query(
        "CREATE TABLE nullable_composite (\
           tenant_id INTEGER, user_id INTEGER, email TEXT,\n           PRIMARY KEY (tenant_id, user_id)\
         )",
    )
    .execute(&fixture)
    .await
    .expect("create nullable composite table");
    sqlx::query(
        "INSERT INTO nullable_composite (tenant_id, user_id, email) VALUES \
         (NULL, 1, 'null-tenant@example.com'), \
         (1, NULL, 'null-user@example.com'), \
         (1, 2, 'normal@example.com')",
    )
    .execute(&fixture)
    .await
    .expect("insert nullable composite rows");
    sqlx::query("CREATE TABLE nullable_desc (id INTEGER PRIMARY KEY DESC, email TEXT)")
        .execute(&fixture)
        .await
        .expect("create nullable DESC key table");
    sqlx::query(
        "INSERT INTO nullable_desc (id, email) VALUES \
         (NULL, 'null-desc@example.com'), (2, 'normal-desc@example.com')",
    )
    .execute(&fixture)
    .await
    .expect("insert nullable DESC rows");
    fixture.close().await;

    let result = run(context(pool, &paths, 1, 1.0, 0)).await;
    assert!(matches!(result.summary.status, ScanStatus::Done));
    let nullable = table(&result, "nullable_composite");
    assert!(
        nullable.error.is_none(),
        "nullable key error: {:?}",
        nullable.error
    );
    assert_eq!(nullable.cursor_strategy, "offset");
    assert!(!nullable.resume_supported);
    assert_eq!(nullable.stats.rows_fetched, 3);
    assert_eq!(nullable.stats.rows_analyzed, 3);
    assert_eq!(nullable.stats.findings_count, 3);
    assert_eq!(nullable.findings.len(), 3);
    let desc = table(&result, "nullable_desc");
    assert!(desc.error.is_none(), "DESC key error: {:?}", desc.error);
    assert_eq!(desc.cursor_strategy, "offset");
    assert!(!desc.resume_supported);
    assert_eq!(desc.stats.rows_fetched, 2);
    assert_eq!(desc.stats.rows_analyzed, 2);
    assert_eq!(desc.findings.len(), 2);
}

#[tokio::test]
async fn p0_table_errors_produce_partial_and_failed_statuses() {
    let dir = tempfile::tempdir().expect("tempdir");
    let _home_guard = isolate_home(dir.path()).await;
    let paths = AppPaths {
        data_dir: dir.path().join("data"),
    };
    paths.ensure_dirs().expect("data dirs");

    let db_path = dir.path().join("table-errors.db");
    let (fixture, pool) = open_fixture(&db_path).await;
    sqlx::query("CREATE TABLE good_rows (id INTEGER PRIMARY KEY, email TEXT)")
        .execute(&fixture)
        .await
        .expect("create good table");
    sqlx::query("INSERT INTO good_rows (id, email) VALUES (1, 'user@example.com')")
        .execute(&fixture)
        .await
        .expect("insert good row");
    // SQLite catalogs the view, but PRAGMA table_info fails because its source
    // table does not exist. This gives a real per-table metadata failure.
    sqlx::query("CREATE VIEW broken_view AS SELECT * FROM missing_table")
        .execute(&fixture)
        .await
        .expect("create broken view");
    fixture.close().await;

    let result = run(context(pool.clone(), &paths, 2, 1.0, 0)).await;
    assert!(matches!(result.summary.status, ScanStatus::Partial));
    assert_eq!(result.summary.tables_failed, 1);
    let good = table(&result, "good_rows");
    assert!(!good.failed);
    assert!(good.error.is_none());
    let broken = table(&result, "broken_view");
    assert!(broken.failed);
    assert!(broken.error.is_some(), "table error was not preserved");

    let mut only_broken = context(pool, &paths, 2, 1.0, 0);
    Arc::get_mut(&mut only_broken)
        .expect("unique context")
        .options
        .tables = vec!["broken_view".into()];
    let failed = run(only_broken).await;
    assert!(matches!(failed.summary.status, ScanStatus::Failed));
    assert_eq!(failed.summary.tables_failed, 1);
}

#[tokio::test]
async fn p0_reader_cancellation_and_query_timeout() {
    let dir = tempfile::tempdir().expect("tempdir");
    let _home_guard = isolate_home(dir.path()).await;
    let paths = AppPaths {
        data_dir: dir.path().join("data"),
    };
    paths.ensure_dirs().expect("data dirs");

    let db_path = dir.path().join("timeout.db");
    let (fixture, pool) = open_fixture(&db_path).await;
    sqlx::query("CREATE TABLE slow_rows (value TEXT, duplicate TEXT)")
        .execute(&fixture)
        .await
        .expect("create slow table");
    // A no-PK ORDER BY over enough rows makes the timeout path observable
    // without relying on a database-specific sleep function.
    sqlx::query(
        "WITH RECURSIVE cnt(x) AS (\
           SELECT 1 UNION ALL SELECT x + 1 FROM cnt WHERE x < 20000\
         ) \
         INSERT INTO slow_rows (value, duplicate) \
         SELECT printf('value-%05d', x), 'duplicate' FROM cnt",
    )
    .execute(&fixture)
    .await
    .expect("insert slow rows");
    fixture.close().await;

    let columns = list_columns(DbKind::Sqlite, &pool, "main", "slow_rows")
        .await
        .expect("slow table columns");
    let source = ScanSource {
        kind: DbKind::Sqlite,
        schema: "main".into(),
        table: "slow_rows".into(),
        columns,
        key_column: None,
        batch_size: 1_000,
        max_rows: 0,
        sample_rate: 1.0,
    };
    let mut cancelled_reader =
        TableReader::new_with_key_columns(pool.clone(), source.clone(), Vec::new());
    let error = cancelled_reader
        .next_batch_with_cancel(|| true)
        .await
        .expect_err("cancellation must stop the reader");
    assert!(error.to_string().contains("cancelled"));

    let mut timeout_reader = TableReader::new_with_key_columns(pool, source, Vec::new())
        .with_query_timeout(Duration::from_millis(1));
    let error = timeout_reader
        .next_batch()
        .await
        .expect_err("slow query must time out");
    assert!(format!("{error:#}").contains("timed out"), "{error:#}");
}

#[tokio::test]
async fn p0_cancelled_run_has_terminal_result() {
    let dir = tempfile::tempdir().expect("tempdir");
    let _home_guard = isolate_home(dir.path()).await;
    let paths = AppPaths {
        data_dir: dir.path().join("data"),
    };
    paths.ensure_dirs().expect("data dirs");

    let db_path = dir.path().join("cancel.db");
    let (fixture, pool) = open_fixture(&db_path).await;
    sqlx::query("CREATE TABLE many_rows (id INTEGER PRIMARY KEY, email TEXT)")
        .execute(&fixture)
        .await
        .expect("create many table");
    for i in 0..100i64 {
        sqlx::query("INSERT INTO many_rows (id, email) VALUES (?1, ?2)")
            .bind(i)
            .bind(format!("user{i}@example.com"))
            .execute(&fixture)
            .await
            .expect("insert many row");
    }
    fixture.close().await;

    let handle = start_scan(context(pool, &paths, 1, 1.0, 0));
    handle.cancel();
    let result = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Some(result) = handle.result() {
                return result;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("cancelled scan must finish");
    assert!(matches!(result.summary.status, ScanStatus::Cancelled));
}
