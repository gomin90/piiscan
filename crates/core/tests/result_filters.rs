//! P3 filtered result-grid queries using real SQLite sidecars.

use piiscan_core::config::AppPaths;
use piiscan_core::scan::result_store::{ResultSort, ResultStore};
use piiscan_core::scan::{ScanOptions, ScanSummary};

const RUN_ID: &str = "run-result-filters";

async fn fixture() -> (tempfile::TempDir, ResultStore) {
    let dir = tempfile::tempdir().expect("tempdir");
    let paths = AppPaths {
        data_dir: dir.path().join("data"),
    };
    paths.ensure_dirs().expect("data dirs");
    let store = ResultStore::open_for_run(&paths, RUN_ID)
        .await
        .expect("create result store");
    let summary = ScanSummary {
        run_id: RUN_ID.into(),
        ..ScanSummary::default()
    };
    store
        .create_run(
            &summary,
            &ScanOptions::default(),
            "sqlite test database",
            "builtin-rules-v1",
            &[],
        )
        .await
        .expect("persist run summary");

    let pool = sqlx::sqlite::SqlitePool::connect_with(
        sqlx::sqlite::SqliteConnectOptions::new()
            .filename(store.path())
            .create_if_missing(false),
    )
    .await
    .expect("open fixture connection");
    for (table_id, schema, table, status) in [
        ("id-one", "SchemaOne", "TableOne", "done"),
        ("id-two", "SchemaTwo", "TableTwo", "failed"),
        ("id-three", "SchemaThree", "TableThree", "done"),
    ] {
        sqlx::query(
            "INSERT INTO table_summary
             (scan_id, table_id, schema_name, table_name, status, rows_fetched,
              rows_sampled, rows_analyzed, total_findings, affected_rows, risk_summary)
             VALUES (?1, ?2, ?3, ?4, ?5, 10, 10, 10, 1, 1, '{}')",
        )
        .bind(RUN_ID)
        .bind(table_id)
        .bind(schema)
        .bind(table)
        .bind(status)
        .execute(&pool)
        .await
        .expect("insert table summary");
    }
    for (table_id, column_id, pii_type, evidence, row_no, confidence) in [
        ("id-one", "email", "contact", "Contact evidence", 1, 0.4),
        ("id-one", "email", "contact", "Contact evidence", 2, 0.8),
        (
            "id-two",
            "ssn",
            "national_id",
            "National ID evidence",
            3,
            0.6,
        ),
        ("id-three", "email", "contact", "Contact evidence", 4, 0.9),
    ] {
        sqlx::query(
            "INSERT INTO finding_samples
             (scan_id, table_id, column_id, pii_type, masked_value, fingerprint,
              evidence, row_no, row_key, confidence, created_at)
             VALUES (?1, ?2, ?3, ?4, 'masked', 'fingerprint', ?5, ?6, 'row-key', ?7,
                     '2027-01-01T00:00:00Z')",
        )
        .bind(RUN_ID)
        .bind(table_id)
        .bind(column_id)
        .bind(pii_type)
        .bind(evidence)
        .bind(row_no)
        .bind(confidence)
        .execute(&pool)
        .await
        .expect("insert finding sample");
    }
    pool.close().await;
    (dir, store)
}

#[tokio::test]
async fn p3_table_summary_filters_are_case_insensitive_and_paged() {
    let (_dir, store) = fixture().await;

    for (search, expected) in [
        ("ID-ONE", "id-one"),
        ("sChEmAonE", "id-one"),
        ("tAbLeTwO", "id-two"),
    ] {
        let page = store
            .table_summaries_filtered(RUN_ID, None, Some(search), None, 10, 0, None)
            .await
            .expect("filtered table page");
        assert_eq!(page.items.len(), 1, "search: {search}");
        assert_eq!(page.items[0].table_id, expected, "search: {search}");
    }

    let combined = store
        .table_summaries_filtered(
            RUN_ID,
            Some("id-two"),
            Some("SCHEMATWO"),
            Some("failed"),
            10,
            0,
            None,
        )
        .await
        .expect("combined table filters");
    assert_eq!(combined.items.len(), 1);
    assert_eq!(combined.items[0].table_id, "id-two");

    let first = store
        .table_summaries_filtered(RUN_ID, None, Some("id-"), Some("done"), 1, 0, None)
        .await
        .expect("first filtered table page");
    assert_eq!(first.items.len(), 1);
    assert_eq!(first.items[0].table_id, "id-one");
    assert!(first.has_more);
    assert_eq!(first.next_offset, Some(1));

    let second = store
        .table_summaries_filtered(
            RUN_ID,
            None,
            Some("id-"),
            Some("done"),
            1,
            first.next_offset.expect("next table page"),
            None,
        )
        .await
        .expect("second filtered table page");
    assert_eq!(second.items.len(), 1);
    assert_eq!(second.items[0].table_id, "id-three");
    assert!(!second.has_more);
    assert_eq!(second.next_offset, None);

    let sorted = store
        .table_summaries_filtered(
            RUN_ID,
            None,
            Some("id-"),
            Some("done"),
            10,
            0,
            Some(ResultSort {
                column: "table_id".into(),
                descending: true,
            }),
        )
        .await
        .expect("sorted filtered table page");
    assert_eq!(
        sorted
            .items
            .iter()
            .map(|item| item.table_id.as_str())
            .collect::<Vec<_>>(),
        vec!["id-three", "id-one"]
    );

    let invalid_sort = store
        .table_summaries_filtered(
            RUN_ID,
            None,
            None,
            None,
            10,
            0,
            Some(ResultSort {
                column: "table_id; DROP TABLE table_summary".into(),
                descending: false,
            }),
        )
        .await;
    assert!(invalid_sort.is_err(), "sort columns must be allowlisted");

    let legacy = store
        .table_summaries_sorted(RUN_ID, None, 10, 0, None)
        .await
        .expect("legacy sorted table page");
    assert_eq!(legacy.items.len(), 3);
}

#[tokio::test]
async fn p3_finding_confidence_filters_and_pages() {
    let (_dir, store) = fixture().await;

    let combined = store
        .finding_samples_filtered(
            RUN_ID,
            Some("id-one"),
            Some("email"),
            Some("contact"),
            Some("CONTACT EVIDENCE"),
            Some(0.7),
            10,
            0,
            None,
        )
        .await
        .expect("combined finding filters");
    assert_eq!(combined.items.len(), 1);
    assert_eq!(combined.items[0].row_no, 2);
    assert_eq!(combined.items[0].confidence, 0.8);

    let first = store
        .finding_samples_filtered(RUN_ID, None, None, None, None, Some(0.7), 1, 0, None)
        .await
        .expect("first filtered finding page");
    assert_eq!(first.items.len(), 1);
    assert_eq!(first.items[0].row_no, 2);
    assert!(first.has_more);
    assert_eq!(first.next_offset, Some(1));

    let second = store
        .finding_samples_filtered(
            RUN_ID,
            None,
            None,
            None,
            None,
            Some(0.7),
            1,
            first.next_offset.expect("next finding page"),
            None,
        )
        .await
        .expect("second filtered finding page");
    assert_eq!(second.items.len(), 1);
    assert_eq!(second.items[0].row_no, 4);
    assert!(!second.has_more);
    assert_eq!(second.next_offset, None);

    let sorted = store
        .finding_samples_filtered(
            RUN_ID,
            None,
            None,
            None,
            None,
            Some(0.7),
            10,
            0,
            Some(ResultSort {
                column: "confidence".into(),
                descending: true,
            }),
        )
        .await
        .expect("sorted filtered finding page");
    assert_eq!(
        sorted
            .items
            .iter()
            .map(|item| item.row_no)
            .collect::<Vec<_>>(),
        vec![4, 2]
    );

    let invalid_sort = store
        .finding_samples_filtered(
            RUN_ID,
            None,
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

    let legacy = store
        .finding_samples_sorted(RUN_ID, None, None, None, None, 10, 0, None)
        .await
        .expect("legacy sorted finding page");
    assert_eq!(legacy.items.len(), 4);
}
