//! P3 persistent run-list regressions using real SQLite sidecars.

use fs2::FileExt as _;
use piiscan_core::config::AppPaths;
use piiscan_core::scan::result_store::ResultStore;
use piiscan_core::scan::{ScanOptions, ScanStatus, ScanSummary};

async fn create_run(paths: &AppPaths, run_id: &str, started_at: &str) {
    let store = ResultStore::open_for_run(paths, run_id)
        .await
        .expect("create run sidecar");
    let summary = ScanSummary {
        run_id: run_id.to_string(),
        started_at: started_at.to_string(),
        status: ScanStatus::Done,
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
}

#[tokio::test]
async fn p3_run_list_pages_valid_sidecars_and_skips_invalid_files() {
    let dir = tempfile::tempdir().expect("tempdir");
    let paths = AppPaths {
        data_dir: dir.path().join("data"),
    };
    paths.ensure_dirs().expect("data dirs");
    create_run(&paths, "run-a", "2027-01-02T00:00:00Z").await;
    create_run(&paths, "run-b", "2027-01-01T00:00:00Z").await;

    const RAW_MARKER: &str = "raw-sidecar-marker";
    std::fs::write(paths.runs_dir().join("notes.txt"), RAW_MARKER).expect("non-sqlite file");
    std::fs::write(paths.runs_dir().join("broken.sqlite"), RAW_MARKER).expect("corrupt sidecar");

    // A valid SQLite file with an invalid run ID must not be listed either.
    let invalid_store = ResultStore::open(paths.runs_dir().join("invalid.id.sqlite"))
        .await
        .expect("create invalid-ID fixture");
    let invalid_summary = ScanSummary {
        run_id: "invalid.id".into(),
        ..ScanSummary::default()
    };
    invalid_store
        .create_run(
            &invalid_summary,
            &ScanOptions::default(),
            "sqlite test database",
            "builtin-rules-v1",
            &[],
        )
        .await
        .expect("persist invalid-ID fixture");
    drop(invalid_store);

    let first = ResultStore::list_persisted_runs(&paths, 1, 0)
        .await
        .expect("first run page");
    assert_eq!(first.items.len(), 1);
    assert_eq!(first.items[0].summary.run_id, "run-a");
    assert!(first.has_more);
    assert_eq!(first.next_offset, Some(1));
    assert!(!serde_json::to_string(&first)
        .expect("serialize first page")
        .contains(RAW_MARKER));

    let second =
        ResultStore::list_persisted_runs(&paths, 1, first.next_offset.expect("next offset"))
            .await
            .expect("second run page");
    assert_eq!(second.items.len(), 1);
    assert_eq!(second.items[0].summary.run_id, "run-b");
    assert!(!second.has_more);
    assert_eq!(second.next_offset, None);

    // Listing a missing runs directory is empty and must not create directories
    // or sidecars as a side effect.
    let missing_paths = AppPaths {
        data_dir: dir.path().join("missing-data"),
    };
    let empty = ResultStore::list_persisted_runs(&missing_paths, 10, 0)
        .await
        .expect("empty run list");
    assert!(empty.items.is_empty());
    assert!(!empty.has_more);
    assert!(!missing_paths.runs_dir().exists());
}

#[tokio::test]
async fn p3_run_list_does_not_hide_lock_failures() {
    let dir = tempfile::tempdir().expect("tempdir");
    let paths = AppPaths {
        data_dir: dir.path().join("data"),
    };
    paths.ensure_dirs().expect("data dirs");
    create_run(&paths, "run-locked-list", "2027-01-02T00:00:00Z").await;

    let lock_path = paths.runs_dir().join(".locks").join("run-locked-list.lock");
    let lock = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(lock_path)
        .expect("open run lock");
    lock.lock_exclusive().expect("exclusive list lock");

    assert!(
        ResultStore::list_persisted_runs(&paths, 10, 0)
            .await
            .is_err(),
        "a lock conflict must not return a successful incomplete page"
    );
    drop(lock);
    let page = ResultStore::list_persisted_runs(&paths, 10, 0)
        .await
        .expect("list after releasing lock");
    assert_eq!(page.items.len(), 1);
}
