use std::collections::HashSet;
use std::time::{Duration, SystemTime};

use fs2::FileExt as _;
use piiscan_core::config::{AppPaths, SidecarRetention};
use piiscan_core::scan::result_store::ResultStore;
use piiscan_core::scan::{RunProtectionGuard, ScanOptions, ScanStatus, ScanSummary};

fn paths(dir: &tempfile::TempDir) -> AppPaths {
    let paths = AppPaths {
        data_dir: dir.path().to_path_buf(),
    };
    paths.ensure_dirs().expect("data dirs");
    paths
}

fn sidecar(paths: &AppPaths, run_id: &str, contents: &[u8]) -> std::path::PathBuf {
    let path = paths.runs_dir().join(format!("{run_id}.sqlite"));
    std::fs::write(&path, contents).expect("write sidecar");
    std::fs::write(format!("{}-wal", path.display()), b"wal").expect("write wal");
    path
}

fn set_modified(path: &std::path::Path, modified: SystemTime) {
    let file = std::fs::OpenOptions::new()
        .write(true)
        .open(path)
        .expect("open");
    file.set_times(std::fs::FileTimes::new().set_modified(modified))
        .expect("set mtime");
}

#[test]
fn delete_run_removes_sidecar_and_companions_but_rejects_traversal() {
    let dir = tempfile::tempdir().expect("tempdir");
    let paths = paths(&dir);
    let path = sidecar(&paths, "run-delete", b"database");
    let wal = std::path::PathBuf::from(format!("{}-wal", path.display()));
    let shm = std::path::PathBuf::from(format!("{}-shm", path.display()));
    std::fs::write(&shm, b"shm").expect("write shm");

    assert!(ResultStore::delete_run(&paths, "run-delete").expect("delete"));
    assert!(!path.exists() && !wal.exists() && !shm.exists());
    assert!(!ResultStore::delete_run(&paths, "run-delete").expect("idempotent"));
    assert!(ResultStore::delete_run(&paths, "../outside").is_err());
}

#[test]
fn delete_validates_companions_before_removing_the_main_sidecar() {
    let dir = tempfile::tempdir().expect("tempdir");
    let paths = paths(&dir);
    let path = sidecar(&paths, "run-partial", b"database");
    let wal = std::path::PathBuf::from(format!("{}-wal", path.display()));
    std::fs::remove_file(&wal).expect("remove fixture wal");
    std::fs::create_dir(&wal).expect("directory companion");

    assert!(ResultStore::delete_run(&paths, "run-partial").is_err());
    assert!(
        path.exists(),
        "main sidecar must survive validation failure"
    );
    assert!(wal.is_dir());
}

#[test]
fn delete_missing_main_cleans_orphaned_companions() {
    let dir = tempfile::tempdir().expect("tempdir");
    let paths = paths(&dir);
    let path = paths.runs_dir().join("run-orphan.sqlite");
    let wal = std::path::PathBuf::from(format!("{}-wal", path.display()));
    let shm = std::path::PathBuf::from(format!("{}-shm", path.display()));
    std::fs::write(&wal, b"wal").expect("write orphan wal");
    std::fs::write(&shm, b"shm").expect("write orphan shm");

    assert!(!ResultStore::delete_run(&paths, "run-orphan").expect("orphan delete"));
    assert!(!wal.exists() && !shm.exists());
}

#[test]
fn delete_respects_an_os_lock_from_another_process() {
    let dir = tempfile::tempdir().expect("tempdir");
    let paths = paths(&dir);
    let path = sidecar(&paths, "run-locked", b"database");
    let lock_dir = paths.runs_dir().join(".locks");
    std::fs::create_dir_all(&lock_dir).expect("lock dir");
    let lock_path = lock_dir.join("run-locked.lock");
    let lock_file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(lock_path)
        .expect("open lock");
    lock_file.lock_exclusive().expect("lock run");

    assert!(ResultStore::delete_run(&paths, "run-locked").is_err());
    assert!(path.exists(), "locked sidecar must remain untouched");
    drop(lock_file);
    assert!(ResultStore::delete_run(&paths, "run-locked").expect("delete after unlock"));
    assert!(!path.exists());
}

#[test]
fn shared_leases_allow_concurrent_users_but_block_delete() {
    let dir = tempfile::tempdir().expect("tempdir");
    let paths = paths(&dir);
    let path = sidecar(&paths, "run-shared", b"database");
    let first = RunProtectionGuard::new_for_paths(&paths, "run-shared").expect("first lease");
    let second = RunProtectionGuard::new_for_paths(&paths, "run-shared").expect("second lease");

    assert!(ResultStore::delete_run(&paths, "run-shared").is_err());
    drop(first);
    assert!(
        ResultStore::delete_run(&paths, "run-shared").is_err(),
        "the remaining shared lease must still protect the sidecar"
    );
    drop(second);
    assert!(ResultStore::delete_run(&paths, "run-shared").expect("delete after leases"));
    assert!(!path.exists());
}

#[test]
fn delete_checks_process_local_leases_without_an_os_lock() {
    let dir = tempfile::tempdir().expect("tempdir");
    let paths = paths(&dir);
    let path = sidecar(&paths, "run-process-lease", b"database");
    let lease = RunProtectionGuard::new("run-process-lease");

    assert!(ResultStore::delete_run(&paths, "run-process-lease").is_err());
    assert!(path.exists());
    drop(lease);
    assert!(ResultStore::delete_run(&paths, "run-process-lease").expect("delete after lease"));
}

#[tokio::test]
async fn persisted_reader_holds_a_shared_lock_until_dropped() {
    let dir = tempfile::tempdir().expect("tempdir");
    let paths = paths(&dir);
    let writer = ResultStore::open_for_run(&paths, "run-reader")
        .await
        .expect("create sidecar");
    writer
        .create_run(
            &ScanSummary {
                run_id: "run-reader".into(),
                status: ScanStatus::Done,
                ..ScanSummary::default()
            },
            &ScanOptions::default(),
            "sqlite test database",
            "builtin-rules-v1",
            &[],
        )
        .await
        .expect("create run row");
    let reader = ResultStore::open_existing_for_run(&paths, "run-reader")
        .await
        .expect("open persisted reader");

    assert!(ResultStore::delete_run(&paths, "run-reader").is_err());
    drop(reader);
    drop(writer);
    assert!(ResultStore::delete_run(&paths, "run-reader").expect("delete after reader"));
}

#[test]
fn prune_applies_age_count_and_byte_limits_with_protection() {
    let dir = tempfile::tempdir().expect("tempdir");
    let paths = paths(&dir);
    let old = sidecar(&paths, "run-old", b"old-database");
    let new = sidecar(&paths, "run-new", b"new-database");
    set_modified(&old, SystemTime::now() - Duration::from_secs(3 * 86_400));

    let report = ResultStore::prune_runs(
        &paths,
        &SidecarRetention {
            retention_days: 1,
            max_runs: 0,
            max_bytes: 0,
        },
        &HashSet::new(),
    )
    .expect("age prune");
    assert_eq!(report.removed_run_ids, vec!["run-old"]);
    assert!(!old.exists() && new.exists());

    let middle = sidecar(&paths, "run-middle", b"middle-database");
    set_modified(&middle, SystemTime::now() - Duration::from_secs(2 * 86_400));
    set_modified(&new, SystemTime::now() - Duration::from_secs(86_400));

    // Count cap removes only the oldest unprotected sidecar. Protect the new
    // one so the middle one is necessarily the deletion candidate.
    let report = ResultStore::prune_runs(
        &paths,
        &SidecarRetention {
            retention_days: 0,
            max_runs: 1,
            max_bytes: 0,
        },
        &HashSet::from(["run-new".to_string()]),
    )
    .expect("count prune");
    assert_eq!(report.removed_run_ids, vec!["run-middle"]);
    assert_eq!(report.remaining_runs, 1);
    assert!(!middle.exists() && new.exists());

    // A byte cap includes SQLite companion files in the accounting.
    let report = ResultStore::prune_runs(
        &paths,
        &SidecarRetention {
            retention_days: 0,
            max_runs: 0,
            max_bytes: 1,
        },
        &HashSet::new(),
    )
    .expect("byte prune");
    assert!(report.remaining_bytes <= 1);
    assert!(!new.exists());
}

#[test]
fn checked_settings_reject_corrupt_json_instead_of_using_defaults() {
    let dir = tempfile::tempdir().expect("tempdir");
    let paths = paths(&dir);
    assert!(
        piiscan_core::config::try_load_settings(&paths)
            .expect("missing settings use defaults")
            .sidecar_retention_days
            > 0
    );
    std::fs::write(paths.settings_file(), b"{broken").expect("write corrupt settings");
    assert!(
        piiscan_core::config::try_load_settings(&paths).is_err(),
        "retention callers must not silently use defaults for corrupt JSON"
    );
}
