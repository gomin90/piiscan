//! Retention cap wiring (M1/R1): `settings.keep_detail_hits` is consumed by
//! the scan pipeline — excess findings are truncated per run and surfaced via
//! the `findings_truncated` display field + error note. Lives in its own test
//! binary so the PIISCAN_HOME env override cannot race other suites.
use std::sync::Arc;

use piiscan_core::ai::AiEngine;
use piiscan_core::config::{save_settings, AppPaths, Settings};
use piiscan_core::db::{ConnectionConfig, DbKind, PoolCache};
use piiscan_core::models::ModelManager;
use piiscan_core::rules::RuleEngine;
use piiscan_core::scan::{start_scan, ScanContext, ScanMode, ScanOptions};

#[tokio::test]
async fn keep_detail_hits_cap_truncates_and_flags() {
    let dir = tempfile::tempdir().expect("tempdir");
    // Isolate settings resolution: this binary's PIISCAN_HOME → dir/settings.json.
    std::env::set_var("PIISCAN_HOME", dir.path());
    let settings = Settings {
        keep_detail_hits: 1,
        ..Settings::default()
    };
    save_settings(
        &AppPaths {
            data_dir: dir.path().to_path_buf(),
        },
        &settings,
    )
    .expect("save settings");

    let db_path = dir.path().join("cap.db");
    let mut cfg = ConnectionConfig::new("cap", DbKind::Sqlite);
    cfg.sqlite_path = Some(db_path.to_str().expect("utf8 path").to_string());
    std::fs::write(&db_path, b"").expect("pre-create db file");
    // S3: fixture writes use a writable pool; the scan pool is read-only.
    let fixture = sqlx::sqlite::SqlitePool::connect_with(
        sqlx::sqlite::SqliteConnectOptions::new()
            .filename(&db_path)
            .create_if_missing(true),
    )
    .await
    .expect("writable fixture pool");

    sqlx::query("CREATE TABLE leads (id INTEGER PRIMARY KEY, email TEXT)")
        .execute(&fixture)
        .await
        .expect("create table");
    for i in 0..3i64 {
        sqlx::query("INSERT INTO leads (id, email) VALUES (?1, ?2)")
            .bind(i)
            .bind(format!("user{i}@example.com"))
            .execute(&fixture)
            .await
            .expect("insert");
    }
    fixture.close().await;

    let pool = PoolCache::new()
        .pool(&cfg)
        .await
        .expect("read-only scan pool");

    let paths = AppPaths {
        data_dir: dir.path().join("data"),
    };
    paths.ensure_dirs().expect("dirs");
    let models = ModelManager::new(&paths);
    let ctx = Arc::new(ScanContext {
        pool,
        kind: DbKind::Sqlite,
        engine: Arc::new(RuleEngine::new()),
        ai: Arc::new(AiEngine::new(&Settings::default(), &models, &paths)),
        _models: Arc::new(models),
        options: ScanOptions {
            mode: ScanMode::Full,
            tables: Vec::new(),
            batch_size: 10,
            max_rows: 0,
            sample_rate: 1.0,
            ai_review: false,
            include_clean: false,
        },
        label: "test-retention".into(),
    });

    let handle = start_scan(ctx);
    loop {
        if handle.progress().status.is_terminal() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    let result = handle.result().expect("scan result");
    let raw_records = handle.raw_export_records();
    let t = result
        .tables
        .iter()
        .find(|t| t.table == "leads")
        .expect("leads table result");
    // 3 email findings in the table, cap = 1 → exactly one kept.
    assert_eq!(
        t.findings.len(),
        1,
        "cap not applied: {:?}",
        t.findings.len()
    );
    assert!(t.findings_truncated, "findings_truncated flag missing");
    assert_eq!(t.rows_scanned, 3, "row counting must continue past the cap");
    assert!(
        t.error
            .as_deref()
            .is_some_and(|e| e.contains("keep_detail_hits")),
        "cap note missing in error field: {:?}",
        t.error
    );
    // Raw export records follow the same retention cap and retain the raw PK.
    assert_eq!(raw_records.len(), t.findings.len());
    assert_eq!(raw_records[0].value, "user0@example.com");
    assert_eq!(raw_records[0].pk_values, ["0"]);
    let raw_csv = piiscan_core::report::render_csv_raw(&result, &raw_records);
    assert!(raw_csv.contains("user0@example.com"));
    let json = serde_json::to_string(&result).expect("serialize result");
    assert!(!json.contains("user0@example.com"));
}
