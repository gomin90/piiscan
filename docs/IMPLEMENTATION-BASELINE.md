# Piiscan Implementation Baseline — Step 0

> **분석 범위:** Step 0만 수행했다. P0~P4의 구현은 하지 않았으며, 소스 코드는 변경하지 않았다. 분석 대상은 HEAD `a50986d`의 현재 작업 트리와 그 위에 있는 기존 미커밋 변경을 포함한 스냅숏이다. 실제 코드가 이전 문서나 감사 결과보다 우선한다.
> **Recovery note (2026-12-31):** This is the original Step 0 snapshot. Current
> progress and remaining work are recorded in `docs/RECOVERY-HANDOFF.md`; the
> P0/P1 statements below are historical, not a current completion claim.


## 요약

현재 Piiscan은 Rust `core` + Tauri 2 + Svelte 5 구조이며, SQLite/PostgreSQL/MySQL을 `sqlx::AnyPool`으로 연결한다. 전체 셀 스캔과 메타데이터만 스캔하는 두 모드를 제공하고, 결정론적 규칙 엔진과 선택적 외부 2차 검토를 연결한다. 그러나 현재 결과와 진행 상태는 주로 프로세스 메모리에 보관되며, 샘플링 커서·복합 PK·전체 결과 통계·쿼리 취소/타임아웃·부분 실패·페이지 단위 결과 조회는 P0 완료 조건에 도달하지 못했다.

## 1. 현재 아키텍처와 데이터 흐름

### 1.1 요청부터 결과까지

1. **UI 스캔 요청:** `ScanView.svelte`의 `start()`는 `store.startScan({...form})`을 호출한다 (`/Users/gomin/Workspace/piiscan/ui/src/components/ScanView.svelte:43-45`). 스토어는 활성 커넥션 ID와 `scanTargets`를 사용해 `api.scanStart`를 호출한다 (`/Users/gomin/Workspace/piiscan/ui/src/lib/store.svelte.ts:276-310`).
2. **Tauri IPC:** JS는 `invoke('scan_start', { connId, options })`를 호출한다 (`/Users/gomin/Workspace/piiscan/ui/src/lib/tauri.ts:61-63`). Rust Tauri 명령 `scan_start`는 커넥션 설정을 읽어 `PoolCache`에서 pool을 얻고 `ScanContext`를 만든 뒤 `start_scan`을 실행한다 (`/Users/gomin/Workspace/piiscan/crates/app/src/main.rs:319-356`). `scan_progress`, `scan_cancel`, `scan_result`는 같은 프로세스의 `scans: HashMap`에서 handle을 찾는다 (`main.rs:359-387`).
3. **DB 연결:** 지원 종류는 PostgreSQL, MySQL/MariaDB, SQLite뿐이다 (`/Users/gomin/Workspace/piiscan/crates/core/src/db/connection.rs:14-22`). SQLite는 `mode=ro` URL을 사용하지만 PostgreSQL/MySQL에는 스캔 전용 read-only 강제가 없다. `test_connection`에는 10초 타임아웃이 있지만 실제 스캔 pool/query에는 동일한 타임아웃이 없다 (`connection.rs:305-380`).
4. **메타데이터와 테이블 선택:** GUI 탐색기는 `explorer_schemas/tables/columns`를 통해 `db/metadata.rs`를 호출한다 (`/Users/gomin/Workspace/piiscan/crates/app/src/main.rs:164-210`). 스캔은 `select_tables`가 스키마/테이블 allowlist와 시스템 스키마를 필터링해 순차적으로 대상을 정한다 (`/Users/gomin/Workspace/piiscan/crates/core/src/scan/table_scan.rs:50-89`). `TableInfo.row_estimate`는 `list_tables`에서 `None`으로 생성되며, `estimate_row_count` 헬퍼는 현재 호출자가 없다 (`metadata.rs:111-117,373-390`).
5. **배치 읽기:** 전체 스캔은 `scan_full`이 컬럼과 PK 정보를 읽어 `ScanSource`와 `TableReader`를 만든다 (`table_scan.rs:127-187`). `TableReader`는 텍스트 캐스트 SELECT와 함께 단일 키 keyset 또는 `LIMIT/OFFSET`을 사용한다. `fetch_all`으로 한 배치를 모두 읽은 뒤 샘플링과 셀 정규화를 적용한다 (`/Users/gomin/Workspace/piiscan/crates/core/src/db/stream.rs:90-284`). 셀 문자열은 분석용으로 최대 4096자까지 잘린다 (`stream.rs:13-14,241-258`).
6. **Rule Engine:** 각 sampled row의 각 cell에 `RuleEngine::scan_cell`을 호출한다. 내장 detector와 사용자 규칙을 실행하고 confidence 필터/중복 제거를 한다 (`/Users/gomin/Workspace/piiscan/crates/core/src/rules/mod.rs:88-174`). `table_scan`은 마스킹된 `LocatedFinding`과 fingerprint를 결과에, 원본 셀/PK 값을 별도의 `RawExportRecord`에 넣는다 (`table_scan.rs:209-279`).
7. **집계와 메모리 결과:** `ScanHandle::run`은 테이블을 순차 처리하며 `results: Vec<ScanTableResult>`, 행/finding 카운터, `row_analysis`를 만든다 (`/Users/gomin/Workspace/piiscan/crates/core/src/scan/mod.rs:286-410`). `ScanInner`에는 progress, 완료 결과, 원본 export records가 모두 메모리에 있다 (`mod.rs:161-173`). `start_scan`은 tokio task로 실행하고 handle을 반환한다 (`mod.rs:536-559`).
8. **UI 진행/결과:** 스토어는 500ms마다 `scan_progress`를 폴링하고 완료 후 전체 `ScanResult`를 `scan_result`로 받는다 (`store.svelte.ts:313-370`). 완료 결과는 `scanResults` 배열과 탭 payload에 보관된다. `ResultView`는 테이블, finding, row analysis, metadata risk를 각각 모두 렌더링한다 (`/Users/gomin/Workspace/piiscan/ui/src/components/ResultView.svelte:221-300`).
9. **보고서/내보내기:** Tauri는 native save dialog 후 `render_html`, `render_csv`, `render_csv_raw` 결과를 문자열로 만들어 파일에 쓴다 (`/Users/gomin/Workspace/piiscan/crates/app/src/main.rs:389-473`). HTML과 마스킹 CSV는 마스킹 DTO만 사용하고, 원본 PII CSV는 명시적 `csv` 형식에만 `raw_records`를 사용한다. 파일은 `create_new`와 Unix 0600로 작성한다 (`main.rs:525-543`).

## 2. 실제 코드에서 확인된 문제

### 2.1 P0 관련 확인 사항

1. **샘플링 제외 행 때문에 keyset 커서가 잘못 이동할 수 있음 — 코드 구조상 확인됨.**
   `/Users/gomin/Workspace/piiscan/crates/core/src/db/stream.rs:231-283`에서 `self.row_no`는 DB에서 가져온 모든 행에 대해 증가하지만, `last_key`는 샘플링을 통과한 행에서만 갱신된다. 한 배치의 모든 행이 제외되고 `rows.len() == limit`이면 이전 커서가 그대로라 같은 배치를 반복 조회할 수 있다. 마지막 행들이 제외된 경우에는 마지막 sampled key 이후의 제외 행을 다음 배치에서 다시 읽을 수 있다. 이는 무한 반복/재읽기 위험이며, 기존 테스트는 이 시나리오를 다루지 않는다.

2. **복합 PK를 단일 컬럼 커서로 사용함 — 행 누락 구조가 확인됨.**
   `/Users/gomin/Workspace/piiscan/crates/core/src/scan/table_scan.rs:156-175`는 모든 PK를 식별용으로 모으지만, 페이징 `key_column`은 첫 번째 비-binary PK 하나만 선택한다. `/Users/gomin/Workspace/piiscan/crates/core/src/db/stream.rs:120,138`의 `key > last` 조건은 복합 키의 lexicographic 비교가 아니다. 예를 들어 `(tenant_id, user_id)`에서 첫 페이지가 같은 `tenant_id` 안에 끊기면 나머지 `user_id` 행이 다음 페이지에서 제외될 수 있다. `row_key`도 단일 키만 fingerprint하므로 복합 PK 행의 식별자가 충돌할 수 있다. 이 시나리오는 현재 테스트에 없다.

3. **PK 없는 테이블은 OFFSET fallback이며 재개 가능하다고 볼 수 없음.**
   `/Users/gomin/Workspace/piiscan/crates/core/src/db/stream.rs:122-127,221-229,277`은 첫 컬럼 기준 `ORDER BY 1 LIMIT/OFFSET`을 사용하고, offset은 가져온 행 수로 증가시킨다. 첫 컬럼이 유일하지 않으면 동점 행의 순서가 보장되지 않으며, 원본 테이블 변경 시 중복/누락 위험이 있다. `resume_from_key`는 `last_key`만 설정하고 offset을 복구하지 않으며, 현재 호출자는 없다 (`stream.rs:80-84`; 저장소 검색 결과 정의만 존재).

4. **샘플링과 실제 DB I/O를 구분하는 통계가 없음.**
   샘플링은 DB 조회 후 `sample_kept`로 적용된다 (`stream.rs:231-265`). 따라서 DB I/O가 줄어들지 않는다. `max_rows`는 `row_no`(-fetch 기준)를 사용해 fetched row를 제한하지만, `rows_scanned`는 `batch.rows.len()`(sampled row)을 더한다 (`table_scan.rs:183-194,209`). `rows_fetched`, `rows_sampled`, `rows_analyzed`, `rows_with_findings`는 별도의 필드가 없다. 현재 `rows_scanned`는 분석 대상 sampled row 수에 가깝지만 이름만으로 fetched/sampled/analyzed를 구분하기 어렵다.

5. **Finding 카운터와 보존 상한이 전체 탐지 통계와 다르다.**
   `findings_total`은 retention truncation 후의 `findings.len() + meta_risks.len()`으로 계산된다 (`/Users/gomin/Workspace/piiscan/crates/core/src/scan/mod.rs:352-375`). 따라서 실제 발생한 전체 finding 수가 아니라 보관된-detail 기준이다. `row_analysis`도 저장된 finding만으로 재계산된다 (`/Users/gomin/Workspace/piiscan/crates/core/src/scan/row_analysis.rs:64-119`). `keep_detail_samples` 설정은 config에만 존재하고 scan 파이프라인의 소비자 검색 결과는 없다.

6. **메모리 상한은 부분적으로만 적용됨.**
   `MAX_FINDINGS_PER_TABLE = 100_000`은 테이블별 detail vector에 상한을 주지만, cap에 도달해도 내부 finding 루프만 중단하고 이후 row/cell 처리는 계속한다 (`/Users/gomin/Workspace/piiscan/crates/core/src/scan/table_scan.rs:12-14,241-279`). 실행 전체 `keep_detail_hits`는 테이블이 끝난 뒤 적용된다 (`scan/mod.rs:352-365`). `raw_records`, `results`, `ScanInner.result`와 UI `scanResults`/탭 payload도 모두 메모리에 누적된다. `result()`는 전체 `ScanResult`를 clone해 반환하므로 결과 조회도 전체 payload이다 (`scan/mod.rs:231-248`).

7. **취소·타임아웃·재개는 한계가 명확함.**
   취소는 `AtomicBool`를 설정하고 배치/테이블 경계에서 확인한다 (`scan/mod.rs:277-284,311-323`; `table_scan.rs:193-208`). 진행 중인 `fetch_all` 쿼리를 취소하는 코드나 스캔 query timeout은 없다. 연결 테스트의 10초 타임아웃과 미사용 `estimate_row_count` 헬퍼의 5초 타임아웃을 스캔 query의 보호로 볼 수 없다. 체크포인트/영속 재개 흐름도 없으며 `resume_from_key`는 정의만 있다. `Paused` 상태도 실제 pause/resume 구현은 없다.

8. **테이블 오류가 전체 성공 상태로 섞일 수 있음.**
   `ScanTableResult.error`는 컬럼 조회·스트림 오류·cap 등을 보존하지만, `run`의 최종 status는 취소 여부 외에는 `Done`으로만 계산한다 (`scan/mod.rs:378-399`). `Failed` 변형은 존재하지만 현재 `run`에서 할당되는 경로를 찾지 못했다. `select_tables`는 `list_tables` 오류를 warn 후 스키마를 건너뛰고, `list_schemas` 오류는 기본 스키마로 fallback한다 (`table_scan.rs:51-70`). 따라서 부분 성공/실패 테이블/전체 실패를 구분하는 상태 모델이 없다.

### 2.2 이후 단계에 해당하는 현재 격차 (구현 아님)

- Preflight Analyzer, Scan Planner, SQLite sidecar 결과 store, Streaming Aggregator, 페이지 단위 결과 API는 현재 코드에 없다. `estimate_row_count`도 현재 스캔 흐름에 연결되어 있지 않다.
- HTML/CSV/원본 CSV는 모두 전체 `String`을 만든다 (`/Users/gomin/Workspace/piiscan/crates/core/src/report.rs:87-190,194-273,278-368`). 원본 CSV는 각 finding에 대해 records를 다시 검색해 O(findings × records) 조회 위험이 있다. 스트리밍 writer, 내보내기 취소/진행률, 부분 파일 정책은 없다.
- UI는 전체 결과 payload를 받아 모든 finding/row analysis를 `{#each}`로 렌더링하며 pagination, virtual scrolling, 서버 측 filter/search/sort API가 없다 (`ResultView.svelte:221-300`; `store.svelte.ts:342-360`).

## 3. 이전 감사 결과·문서와 현재 코드의 차이

- `/Users/gomin/Workspace/piiscan/docs/spec-scan.md`의 앞부분은 이전 API(`TableTarget`, `run_name`, `meta_only` 등)를 설명하지만, 같은 파일의 `REVISED` 블록(136-143)이 이를 채택하지 않았음을 명시한다. 현재 정준 계약은 `ScanMode`, `ScanOptions`, `ScanProgress`, `ScanResult`의 revised 형태이므로 old spec을 구현 기준으로 삼으면 안 된다.
- 과거 보안 감사에서 지적한 **raw `row_key` 노출** 문제는 현재 `table_scan.rs:255-278`에서 fingerprint와 마스킹 프리뷰로 대체됐고, SQLite 통합 테스트가 raw 값 미노출을 확인한다. 반면 `keep_detail_samples`는 여전히 config만 있고 수집 로직이 없다.
- 과거 문서의 “`runs/`에 결과 저장 코드가 없음”이라는 표현은 현재와 다르다. 현재 Tauri는 HTML/CSV 보고서를 `runs/`에 쓸 수 있지만, **스캔 결과 JSON/SQLite 영속 저장소는 없다**. 보고서 파일과 scan result store를 혼동하면 안 된다.
- 과거 keychain 관련 설명과 달리 현재 GUI/CLI는 `DisabledSecretStore`를 사용한다 (`/Users/gomin/Workspace/piiscan/crates/app/src/main.rs:95-103`, `/Users/gomin/Workspace/piiscan/crates/cli/src/main.rs:166-172`). keychain unavailable 시 `ConnectionStore` fallback이 평문 비밀번호를 0600 파일에 남길 수 있다. 이는 기업 환경 검토가 필요한 실제 기준선이다.
- 현재 작업 트리에는 AI provider 등 다른 미커밋 변경이 이미 존재한다. Step 0은 이 변경을 되돌리거나 새 기능을 추가하지 않고, 현재 코드 그대로 분석했다.

## 4. 테스트 기준선

### 4.1 실행 결과

| 명령 | 결과 |
|---|---|
| `cargo test --workspace` | 총 116개 목록, **114 passed / 0 failed / 2 ignored** |
| `cargo test --workspace -- --list` | 116개 테스트 목록 확인 |
| `npm --prefix /Users/gomin/Workspace/piiscan/ui run check` | **0 errors / 0 warnings** |

세부 내역: app unit 5개(4 passed, 1 ignored), CLI unit 0개, core library 106개(105 passed, 1 ignored), `retention_cap` integration 1개 passed, `scan_sqlite` integration 4개 passed, doc-tests 0개. ignored는 네트워크 의존 `release::tests::live_github_release_status`와 `models::hub::tests::hf_search_live`이다.

### 4.2 DB별 범위

- **SQLite:** 임시 실제 DB를 사용하는 통합 테스트 4개가 통과했다. 전체/메타 스캔, DATETIME/TIMESTAMP와 단일 PK 배치, sensitive row/metadata, binary column 제외를 다룬다 (`/Users/gomin/Workspace/piiscan/crates/core/tests/scan_sqlite.rs`).
- **PostgreSQL/MySQL:** 실제 서버 연결을 사용하는 통합 테스트는 없다. dialect SQL, cursor binding, 권한/타임아웃/실패 동작은 현재 테스트로 검증되지 않았다.
- **Tauri IPC/UI:** Rust 테스트는 core 중심이며, Tauri command의 실제 IPC 왕복이나 대용량 결과 UI 렌더링 테스트는 없다. Svelte check는 정적 타입/진단 검사일 뿐 대용량 UI 검증이 아니다.

### 4.3 미수행·미검증 예외

샘플링률 0/매우 낮음, 한 배치 전체 제외, 복합 PK, PK 없음, 중복 비-PK 값, 매우 긴 TEXT, 쿼리 중단/타임아웃, 특정 테이블 실패, 다중 테이블 부분 실패, 취소/재시작/재개, 대용량 finding·보고서·UI 렌더링, 원본 테이블 변경은 현재 테스트로 검증하지 못했다. Step 0에서는 새 재현 테스트를 추가하지 않았으며, 네트워크 ignored 테스트와 실제 PG/MySQL 테스트도 수행하지 않았다.

## 5. 개선 단계별 의존성 (분석용 순서)

1. **P0 우선:** DB별 cursor 계약, 복합 PK, PK-less 전략, fetched/sampled/analyzed 카운터, 실시간 detail 상한, 취소/타임아웃/부분 실패 상태를 먼저 확정해야 한다. 이 기준 없이는 재개와 영속 저장소의 정확성을 보장할 수 없다.
2. **P1은 P0 이후:** Preflight/Planner는 P0의 cursor와 통계 의미를 사용해야 하며, SQLite result store와 페이지 API는 P0의 진행/상태 모델 위에 설계해야 한다. 원본값 저장 범위와 보존 정책도 함께 확정해야 한다.
3. **P2는 P1 이후:** 저장소의 요약/상세 데이터와 페이지 API가 있어야 streaming export와 보고서 메타데이터를 정확하게 만들 수 있다. HTML은 제한된 요약/샘플, 상세는 CSV/JSONL로 분리하는 방향이 적합하다.
4. **P3는 P1 API 이후:** ResultView의 전체 렌더링을 페이지/가상 스크롤로 바꾸려면 P1의 페이지 단위 조회와 필터 계약이 필요하다. Tauri/Svelte 구조와 기존 IPC/CLI는 유지해야 한다.
5. **P4는 correctness 이후:** 재현 가능한 DB 환경과 데이터 규모별 측정은 P0~P3의 정확성/메모리 정책을 확정한 뒤 수행해야 한다. 현재 단계에서 처리량이나 지원 규모를 주장하지 않는다.

## 6. 구현 시 주의할 호환성·보안 사항

- **공개 계약:** `ScanOptions`, `ScanProgress`, `ScanResult`, `ScanTableResult`, `LocatedFinding`의 serde 필드와 Tauri 명령 이름/인자(`scan_start`, `scan_progress`, `scan_result`, `scan_cancel`, export 관련 명령), CLI option을 임의로 변경하지 않아야 한다. 변경이 필요하면 기존 클라이언트 호환성 전략을 먼저 정해야 한다.
- **DB별 문법:** 현재 `DbKind`는 SQLite/PostgreSQL/MySQL 세 가지이며, identifier quoting과 text cast는 dialect별로 분리돼 있다. 복합 tuple cursor, parameter binding, NULL/시간/숫자 키, 쿼리 취소/타임아웃은 각 DB와 `sqlx::Any` 드라이버에서 확인해야 하며 임의로 구현하지 말아야 한다.
- **메모리 주장:** `fetch_all`은 배치 단위로 제한하지만 전체 result/raw records/UI는 메모리에 누적된다. “streaming”과 “bounded total memory”를 동일한 의미로 보면 안 된다.
- **개인정보:** 일반 `ScanResult`에는 마스킹 값/fingerprint만 직렬화하고, `RawExportRecord`는 명시적 raw CSV에만 사용해야 한다. raw records를 IPC나 로그에 노출하지 말아야 한다. SQLite는 read-only이지만 PostgreSQL/MySQL의 read-only 계정 강제는 현재 코드에 없다.
- **설정/상태 의미:** `keep_detail_hits = 0`은 unlimited, `max_rows`는 fetched row 기준, `rows_scanned`는 sampled row 기준이라는 현재 동작을 임의로 바꾸면 기존 CLI/UI 결과와 충돌할 수 있다. `Paused`와 `Failed` 변형이 있어도 실제 상태 전이가 없음을 고려해야 한다.
- **작업 트리:** 기존 미커밋 변경을 덮어쓰지 않고, 새 문서 외 파일은 Step 0에서 수정하지 않았다.

## 7. Step 0 완료 판단과 남은 위험

Step 0의 분석 문서 작성은 완료했다. 그러나 P0 완료 조건은 **충족하지 않았다**: 샘플링 커서 반복 위험, 복합 PK 누락 구조, 통계 의미 불일치, 부분 메모리 상한, 쿼리 취소/타임아웃 부재, 부분 실패 상태 부재가 확인됐다. 대용량 성능과 실제 PG/MySQL 동작도 측정하지 않았다.

다음 단계는 별도의 지시를 받아야 하며, P0를 착수했다고 간주하지 않는다. P0를 진행한다면 우선 위 항목의 cursor·통계·상태를 재현 테스트로 고정하고, 기존 공개 IPC/CLI 계약을 유지하는지 확인해야 한다.
