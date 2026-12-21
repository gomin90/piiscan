//! End-to-end pipeline test on a real (temporary) SQLite database:
//! create a table with PII-shaped cells, run the full scan through
//! `run_scan_once`, and assert detections; then run meta-only mode and
//! assert column-level risks. No external services needed.
use std::sync::Arc;

use piiscan_core::ai::AiEngine;
use piiscan_core::config::{AppPaths, Settings};
use piiscan_core::db::{ConnectionConfig, DbKind, PoolCache};
use piiscan_core::models::ModelManager;
use piiscan_core::rules::{PiiType, RuleEngine};
use piiscan_core::scan::{run_scan_once, ScanContext, ScanMode, ScanOptions, ScanStatus};

/// Build a valid Korean RRN in canonical `YYMMDD-7digits` form (the final
/// digit is the mod-11 check digit).
fn rrn(first12: &str) -> String {
    const W: [u32; 12] = [2, 3, 4, 5, 6, 7, 8, 9, 2, 3, 4, 5];
    let sum: u32 = first12
        .bytes()
        .enumerate()
        .map(|(i, b)| W[i] * (b - b'0') as u32)
        .sum();
    let r = sum % 11;
    let c = ((11 - r) % 10) as u8;
    format!("{}-{}{}", &first12[..6], &first12[6..], c)
}

fn test_ctx(pool: sqlx::AnyPool, paths: &AppPaths, mode: ScanMode) -> Arc<ScanContext> {
    let models = ModelManager::new(paths);
    Arc::new(ScanContext {
        pool,
        kind: DbKind::Sqlite,
        engine: Arc::new(RuleEngine::new()),
        ai: Arc::new(AiEngine::new(&Settings::default(), &models, paths)),
        _models: Arc::new(models),
        options: ScanOptions {
            mode,
            tables: Vec::new(),
            batch_size: 10,
            max_rows: 0,
            sample_rate: 1.0,
            ai_review: false,
            include_clean: false,
        },
        label: "test-sqlite".into(),
    })
}

#[tokio::test]
async fn sqlite_end_to_end_full_and_meta_scan() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("t.db");
    let mut cfg = ConnectionConfig::new("t", DbKind::Sqlite);
    cfg.sqlite_path = Some(db_path.to_str().expect("utf8 path").to_string());
    // Pre-create the file: piiscan scans EXISTING databases (creating a new
    // sqlite file at connect time also fails in some sandboxed shells).
    std::fs::write(&db_path, b"").expect("pre-create db file");
    let pool = PoolCache::new().pool(&cfg).await.expect("pool");

    sqlx::query(
        "CREATE TABLE users (id INTEGER PRIMARY KEY, resident_no TEXT, email TEXT, memo TEXT)",
    )
    .execute(&pool)
    .await
    .expect("create table");

    let rows = vec![
        (rrn("800101123456"), "gomin@example.com", "clean note"),
        (
            rrn("900215987654"),
            "other.user@test.co.kr",
            "another clean note",
        ),
    ];
    for (i, (rn, em, memo)) in rows.iter().enumerate() {
        sqlx::query("INSERT INTO users (id, resident_no, email, memo) VALUES (?1, ?2, ?3, ?4)")
            .bind(i as i64)
            .bind(rn)
            .bind(em)
            .bind(memo)
            .execute(&pool)
            .await
            .expect("insert");
    }

    let paths = AppPaths {
        data_dir: dir.path().join("data"),
    };
    paths.ensure_dirs().expect("dirs");

    // ---- Function A: full streaming scan ----
    let result = run_scan_once(test_ctx(pool.clone(), &paths, ScanMode::Full)).await;
    assert!(
        matches!(result.summary.status, ScanStatus::Done),
        "status {:?}",
        result.summary.status
    );
    assert_eq!(result.summary.rows_scanned, 2);
    assert!(!result.summary.run_id.is_empty());
    assert!(!result.summary.started_at.is_empty());

    let t = result
        .tables
        .iter()
        .find(|t| t.table == "users")
        .expect("users table result");
    assert!(t.error.is_none(), "table error: {:?}", t.error);
    let types: Vec<PiiType> = t.findings.iter().map(|f| f.finding.pii_type).collect();
    assert!(types.contains(&PiiType::Srn), "Srn missing: {types:?}");
    assert!(
        types.contains(&PiiType::EmailAddress),
        "Email missing: {types:?}"
    );
    // Raw values never appear in findings (only type/confidence/detail).
    for f in &t.findings {
        assert!(
            !f.finding.detail.contains(&rrn("800101123456")),
            "raw leak in detail"
        );
    }

    // ---- Function B: metadata-only scan flags the resident_no column ----
    let result2 = run_scan_once(test_ctx(pool, &paths, ScanMode::MetaOnly)).await;
    let t2 = result2
        .tables
        .iter()
        .find(|t| t.table == "users")
        .expect("users table result (meta)");
    assert!(t2.error.is_none(), "meta error: {:?}", t2.error);
    assert!(
        t2.meta_risks.iter().any(|r| r.column == "resident_no"),
        "meta risks: {:?}",
        t2.meta_risks.iter().map(|r| &r.column).collect::<Vec<_>>()
    );
    assert_eq!(t2.rows_scanned, 0, "meta mode must not read rows");
}

/// Regression: tables with declared DATETIME/TIMESTAMP columns must scan
/// cleanly. The sqlx `Any` driver cannot decode those declared types
/// (`Error::ColumnDecode` aborts row decoding), so the streaming SELECT casts
/// every column to text. 7 rows with batch_size 3 also exercise the keyset
/// pagination path across multiple batches.
#[tokio::test]
async fn sqlite_full_scan_with_datetime_columns_and_batches() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("t.db");
    let mut cfg = ConnectionConfig::new("t", DbKind::Sqlite);
    cfg.sqlite_path = Some(db_path.to_str().expect("utf8 path").to_string());
    std::fs::write(&db_path, b"").expect("pre-create db file");
    let pool = PoolCache::new().pool(&cfg).await.expect("pool");

    sqlx::query(
        "CREATE TABLE orders (
            id INTEGER PRIMARY KEY,
            customer_email TEXT,
            created_at DATETIME,
            updated_at TIMESTAMP
         )",
    )
    .execute(&pool)
    .await
    .expect("create table");

    for i in 0..7i64 {
        sqlx::query(
            "INSERT INTO orders (id, customer_email, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4)",
        )
        .bind(i)
        .bind(format!("user{i}@example.com"))
        .bind(format!("2026-01-0{} 10:00:00", i + 1))
        .bind(format!("2026-02-0{} 11:00:00", i + 1))
        .execute(&pool)
        .await
        .expect("insert");
    }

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
            batch_size: 3, // < 7 rows → forces keyset re-fetches
            max_rows: 0,
            sample_rate: 1.0,
            ai_review: false,
            include_clean: false,
        },
        label: "test-sqlite-datetime".into(),
    });

    let result = run_scan_once(ctx).await;
    assert!(
        matches!(result.summary.status, ScanStatus::Done),
        "status {:?}, tables: {:?}",
        result.summary.status,
        result
            .tables
            .iter()
            .map(|t| (t.table.clone(), t.error.clone()))
            .collect::<Vec<_>>()
    );
    assert_eq!(result.summary.rows_scanned, 7, "all rows across batches");
    let t = result
        .tables
        .iter()
        .find(|t| t.table == "orders")
        .expect("orders table result");
    assert!(t.error.is_none(), "table error: {:?}", t.error);
    let types: Vec<PiiType> = t.findings.iter().map(|f| f.finding.pii_type).collect();
    assert!(
        types.contains(&PiiType::EmailAddress),
        "Email missing: {types:?}"
    );
    // All 7 emails must be found → keyset batches did not skip or duplicate rows.
    assert_eq!(
        t.findings
            .iter()
            .filter(|f| f.finding.pii_type == PiiType::EmailAddress)
            .count(),
        7,
        "one email finding per row: {:?}",
        t.findings.iter().map(|f| f.row_no).collect::<Vec<_>>()
    );
}
