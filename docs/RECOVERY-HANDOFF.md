# Piiscan Recovery Handoff — 2026-12-31

## 범위와 기준선

- Workspace: `/Users/gomin/Workspace/piiscan`
- Branch: `main`
- Base HEAD at inspection: `a50986d`
- The previous Splash desktop session stopped with uncommitted work. No existing
  uncommitted AI-provider/0.9.0 changes were reverted or overwritten.
- Current version files already say `0.9.0`; this is not a released/tagged version.

## 실제 완료 상태

### Step 0

- `docs/IMPLEMENTATION-BASELINE.md` exists and records the original snapshot.
- Its statement that P0 had not started is historical, not the current state.

### P0

- Composite keyset cursors, post-fetch sampling counters, nullable/no-PK fallback,
  query timeout/cancellation, table failure statuses, and detail caps are present.
- `crates/core/tests/scan_p0.rs` contains six SQLite regression tests.
- Persistent resume is **not** implemented. Keyset pagination and a fingerprint
  checkpoint do not constitute a restorable cursor.

### P1 recovery completed in this session

- Added `ResultStore::open_existing_for_run` so read-only queries for an unknown
  run ID do not create a new sidecar.
- Corrected planner cursor reporting for sampled scans with a safe PK.
- Changed `resume_supported` to mean actual persistent resume; it is currently
  false even for keyset tables. The risk text explains the limitation.
- Persistent handles no longer expose the legacy full `ScanResult` or raw export
  records. If the sidecar cannot be initialized, they explicitly fall back to the
  legacy in-memory path rather than losing results.
- Persistent mode does not build the unbounded row-analysis vector and uses a
  bounded compatibility sample while aggregate events go to SQLite.
- Sensitive-review state is preserved even when detail samples are capped.
- Removed leftover `__NEXT__` markers.
- Added allowlisted, store-side sorting for table, column, and finding pages while
  retaining the original IPC commands and core methods for compatibility.
- Persist table progress after each batch; the fingerprint remains a progress
  marker, not a restorable cursor.
- Cancellation now remains non-terminal until the worker has persisted its final
  summary, preventing the UI from reading a partially written result store.

## 검증

- `cargo check --workspace`: passed.
- `cargo test --workspace`: passed; `scan_p0` 6/6, `scan_p1` 6/6, and `scan_p2`
  3/3, with the existing network-dependent tests ignored.
- `cargo clippy --workspace --all-targets -- -D warnings`: passed.
- `npm --prefix ui run check`: 0 errors / 0 warnings.
- `npm --prefix ui run build` and `check:no-mock`: passed.

No PostgreSQL/MySQL live-server integration test or large-data benchmark was run.

## P1 completion (2026-12-31)

- The UI uses the additive `scan_start_persistent` command and opens persistent
  result tabs by `runId`; `PersistentResultView` loads summary, table pages, and
  finding-sample pages instead of a full `ScanResult`.
- The original Tauri `scan_start` remains the legacy path, so existing clients
  keep `scan_result` and explicit legacy raw CSV behavior. The browser mock
  accepts both start command names and retains its legacy fallback.
- Persistent raw CSV is explicitly rejected because raw values are not retained;
  it is not silently replaced with masked data.

## P2 completion (2026-12-31)

- Added streaming HTML, masked CSV, and JSONL writers in
  `crates/core/src/report/streaming.rs`. Persistent reports read bounded SQLite
  pages; HTML embeds only fixed-size masked samples and error lists. Legacy
  writers remain available for compatibility and do not build a report-sized
  `String`.
- Report metadata includes scan ID, DB type/info, rule version, mode/status,
  strategy, sampling rate, fetched/sampled/analyzed rows, estimated totals,
  affected counts, failures, and cancellation state. Estimated and observed
  values are labeled separately.
- Connected Tauri `export_report` to the streaming writers and added `jsonl`,
  `export_cancel`, and `export_progress` while retaining the existing command
  arguments and path return value. The UI exposes JSONL and export cancellation.
- Export files are written to permission-restricted temporary files and published
  with `persist_noclobber`; cancellation/errors remove the temporary file rather
  than leaving a partial final report. Destination extension, absolute path, and
  parent-directory validation remain in place. HTML escaping and CSV formula
  injection defenses are retained, and evidence/error fields are redacted.
- Added `crates/core/tests/scan_p2.rs` with real SQLite sidecar coverage for
  metadata, masking, CSV/JSONL output, legacy raw separation, and cancellation.

## 남은 호환성/미완료 사항

1. Persistent checkpoint restore and schema-change detection remain unimplemented.
   Batch progress is durable, but it is not a resume contract; `resume_supported`
   stays false.
2. Real PostgreSQL/MySQL cursor binding, query timeout, and cancellation behavior
   still require live-driver verification.
3. P3 Workbench/pagination interactions have not been started. No large-data
   benchmark or real Tauri GUI runtime test has been performed.

## 다음 단계

P1 and P2 are implemented and validated at the Rust/UI build level. P2 uses
streaming exports while preserving the legacy `scan_start` and raw CSV path.
Do not start P3 until a separate instruction is received. Preserve the documented
persistent-resume limits and run live PostgreSQL/MySQL tests before claiming
cross-driver verification.
