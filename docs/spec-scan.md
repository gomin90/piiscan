# piiscan 스캔 파이프라인 구현 사양 (Rust, piiscan-core)

너는 piiscan-core의 스캔 오케스트레이션을 전담한다.
**네가 만질 수 있는 파일은 `crates/core/src/scan/` 하위뿐이다** (mod.rs, table_scan.rs, meta_scan.rs + 필요 시 scan 내 하위 모듈). 다른 크레이트/모듈 수정 금지. 기존에 있는 타입은 그대로 사용하고, 없으면 scan 모듈 안에서 정의한다.

## 현재 상태 (반드시 읽을 것)
- `crates/core/src/scan/mod.rs`에는 모듈 선언만 있다. 네가 전체를 작성한다.
- 의존 모듈의 공개 API(사용 가능):
  - `db::stream::{TableReader, ScanSource, Batch, RawRow, RawCell, MAX_CELL_CHARS}` — `TableReader::new(pool: AnyPool, source: ScanSource)`, `next_batch() -> Result<Batch>`, `resume_from_key(String)`, `columns()`. ScanSource 필드: `{kind, schema, table, columns: Vec<ColumnInfo>, key_column: Option<String>, batch_size: usize, max_rows: u64, sample_rate: f64}`
  - `db::metadata::{list_tables, list_columns, estimate_row_count, qualified_name, TableInfo, ColumnInfo}`
  - `db::connection::DbKind` (Serialize, Copy)
  - `rules::RuleEngine` — `RuleEngine::with_paths(&AppPaths)`, `scan_cell(&self, value: &str, ctx: &CellContext) -> Vec<Finding>`
  - `rules::types::{PiiType, Taxonomy, Finding, CellContext, VerdictSource, hint_keywords, column_type_boost}` — CellContext { table, column, column_type, column_comment }, Finding { pii_type, confidence, source, detail, span }. `PiiType::taxonomy()` separates direct/combinatory/technical/sensitive identification strength; `is_sensitive()` is an independent review flag.
  - `privacy::{mask_value(value, pii) -> String, fingerprint(value) -> String, redact_for_log}`
  - `ai::AiEngine` — `judge_cells(&[JudgeItem]) -> Result<Vec<JudgeOutcome>>` (v0.1은 Err 반환이 정상 — graceful 처리 필수), `status() -> &AiStatus`; `ai::prompt::{JudgeRequest, build_prompt, parse_answer}`; `JudgeItem { id, column, masked_value, candidates: Vec<PiiType>, context_note }`
  - `config::{AppPaths, Settings, ReviewMode}` — Settings 필드: scan_batch_size, scan_max_rows, scan_sample_rate, keep_detail_hits, keep_detail_samples, ai_enabled, ai_review_mode, ai_max_reviews_per_run, ai_cell_batch_size
  - `models::ModelManager` (Clone 아님 — Arc로 전달됨)
- `crates/app/src/main.rs`가 아래 시그니처를 **정확히** 사용한다 (변경 금지):

```rust
// mod.rs가 export해야 할 것 (pub):
pub struct TableTarget { pub schema: String, pub table: String, pub key_column: Option<String> } // Serialize+Deserialize+Clone

#[derive(Serialize, Deserialize, Clone)]
pub struct ScanOptions {
    pub targets: Vec<TableTarget>,
    #[serde(default)] pub run_name: Option<String>,
    #[serde(default)] pub meta_only: bool,   // true면 meta_scan만 실행
}

pub struct ScanContext {
    pub pool: sqlx::any::AnyPool,        // db::stream이 재수출하는 AnyPool과 동일 타입
    pub kind: DbKind,
    pub engine: Arc<RuleEngine>,
    pub ai: Arc<AiEngine>,
    pub _models: Arc<ModelManager>,
    pub options: ScanOptions,
    pub label: String,                   // 커넥션 표시명 (결과 메타에 기록)
}

pub fn start_scan(ctx: Arc<ScanContext>) -> ScanHandle;  // 백그라운드 tokio task 시작, 즉시 반환

pub struct ScanHandle; // Clone 가능, Send+Sync. 내부: run_id, Arc<Mutex<ScanProgress>>, AtomicBool cancel, Arc<Mutex<Option<ScanResult>>>, JoinHandle
impl ScanHandle {
    pub fn progress(&self) -> ScanProgress;   // Snapshot (Clone+Serialize)
    pub fn result(&self) -> Option<ScanResult>; // Clone+Serialize; 완료 전엔 None
    pub fn cancel(&self);
}

#[derive(Clone, Serialize)]
pub struct ScanProgress {
    pub run_id: String,
    pub state: ScanState,          // enum: Running|Done|Cancelled|Failed  (serde rename_all="snake_case" → "running"|"done"|"cancelled"|"failed")
    pub phase: String,             // "meta" | "table:<schema>.<table>" | "ai" | "finalizing"
    pub total_units: u64,          // 전체 대상 테이블 수 (meta) 또는 전체 대상 수
    pub done_units: u64,
    pub rows_scanned: u64,
    pub hits: u64,
    pub message: String,           // 사람용 진행 문구 (한국어)
    pub error: Option<String>,
}

#[derive(Clone, Serialize)]
pub struct ScanResult {
    pub run_id: String,
    pub run_name: Option<String>,
    pub connection_label: String,
    pub started_at: String,        // RFC3339
    pub finished_at: String,
    pub duration_ms: u64,
    pub rows_scanned: u64,
    pub hits: u64,
    pub per_table: Vec<TableStat>,
    pub by_type: Vec<TypeStat>,    // PiiType별 집계
    pub column_risks: Vec<ColumnRisk>, // meta_scan 산출물
    pub samples: Vec<SampleItem>,  // 마스킹된 샘플 (keep_detail_samples 상한)
    pub ai_notes: Vec<String>,     // AI 리뷰 결과/실패 사유 (rules-only 폴백 설명 포함)
    pub error: Option<String>,
}

pub struct TableStat { pub schema: String, pub table: String, pub rows_scanned: u64, pub hits: u64, pub columns_scanned: usize }
pub struct TypeStat { pub pii_type: String, pub label_ko: String, pub hits: u64 }
pub struct ColumnRisk { pub schema: String, pub table: String, pub column: String, pub data_type: String, pub pii_type: String, pub label_ko: String, pub reason: String, pub confidence: f64 }
pub struct SampleItem { pub schema: String, pub table: String, pub column: String, pub pii_type: String, pub masked: String, pub fingerprint: String }
```

## 구현 요구사항
### mod.rs
- `start_scan`: tokio::spawn. 진행 상태는 `Arc<Mutex<ScanProgress>>`, 취소는 `AtomicBool`. 완료/실패/취소 시 state 전이 + result 채움. **task 내부 모든 에러는 result.error로 수렴** (panic 금지, unwrap 금지 — expect도 금지).
- run_id: `format!("run-{}", uuid::Uuid::new_v4())` — uuid 크레이트가 core deps에 없으면 `chrono::Utc::now().timestamp_nanos_opt()` + 난수 suffix로 대체하고 보고.
- 진행률 갱신: 테이블 단위 + 배치 단위(10배치마다). 메시지 한국어 예: "users 테이블 스캔 중 (12,340행)".
- 완료 시 결과를 `AppPaths::runs_dir()/run-<id>.json`으로 atomic 저장 (write_json_atomic 사용, 경로 실패는 로그만).
- Settings는 `ScanContext`에 없다 — 파이프라인은 options + engine/ai 동작으로만 구동. 배치 크기 등은 `TableReader`의 ScanSource에 options 기반 기본값 사용: batch_size=1000, max_rows=0, sample_rate=1.0 (Settings 연동은 앱 레이어 몫이므로 하드코딩 기본값으로 충분).
### table_scan.rs (Function A: 전체 스캔)
- 대상 테이블마다:
  1. `list_columns`로 컬럼 조회 → 실패 시 해당 테이블만 error로 skip하고 계속.
  2. key_column 검증: 지정 있으면 컬럼 목록에 있는지 확인, 없으면 None으로 폴백(로그).
  3. `ScanSource { columns, key_column, batch_size: 1000, max_rows: 0, sample_rate: 1.0 }`로 TableReader 생성.
  4. 배치 루프: 취소 체크(매 배치) → 각 row의 각 cell:
     - `value`가 None/공백이면 skip.
     - `CellContext { table, column, column_type }` 구성 → `engine.scan_cell(value, ctx)`.
     - Finding 있으면: `rows_scanned` 외 hit 집계, `keep_detail_hits` 상한 내 상세 저장(메모리 상한严格遵守), 샘플은 `privacy::mask_value(raw, pii)` + `fingerprint(raw)`로 SampleItem 저장(컬럼당 `keep_detail_samples` 상한).
     - **AI 2차 판정(선택)**: `ai.status().enabled`이고 Finding confidence가 0.9 미만인 셀을 `JudgeItem`으로 수집 (candidates = 해당 PiiType + 인접 후보 1~2개, context_note = "table: X, column: Y"). 수집분이 `ai_max_reviews_per_run`(기본 5000) 초과면 중단.
       - `ai.judge_cells(&items)` 호출 — **v0.1은 Err가 정상이므로**: Err면 `ai_notes`에 "AI 리뷰 건너뜀: <에러 요약> — 규칙 판정만 적용됨 (rules authoritative)" 1회만 기록하고 규칙 결과 유지. Ok면 outcome.chosen으로 confidence 보정(+0.05, 상한 0.98) 및 VerdictSource::RuleAndAi 표기.
       - AI는 raw 값 절대 전달 금지 — JudgeItem.masked_value에는 `privacy::mask_value` 결과만.
  5. `estimate_row_count`는 시작 시 1회 호출해 TableStat의 참고치로 (실패 무시).
- 테이블 간 독립 실패(하나라도 실패해도其余 계속), 최종 state는 Done(에러 있으면 error 요약 채움).

### meta_scan.rs (Function B: 메타데이터만)
- 행을 읽지 않는다. 대상 테이블의 컬럼명/데이터타입/주석/row_estimate만으로 위험 컬럼 추정:
  - 각 컬럼에 대해 `rules::types::hint_keywords(pii)`의 모든 PiiType과 컬럼명(소문자)+주석 매칭 → 매칭되면 ColumnRisk { reason: "컬럼명/주석에 '<키워드>' 포함", confidence: 0.5~0.7 }
  - 데이터타입 보조: char/varchar 길이max가 국가Identifier 범위(13~14)면 confidence +0.1 등 간단한 휴리스틱 2~3개만.
  - PiiType별 representative: 최고 confidence만 기록.
- `options.meta_only == true`면 이 것만 실행하고 Done.

## 테스트 (각 파일 하단 #[cfg(test)])
- mod.rs: run_id 형식, cancel → state Cancelled 전이 (가짜 ctx 없이 단위 테스트 가능한 부분만 — pool이 필요하면 테스트는 progress/state 로직 위주로 추출한 헬퍼 함수로).
- table_scan: 수집 로직(상한 apply, mask+fingerprint 변환)은 순수 함수로 추출해 테스트.
- meta_scan: 컬럼명 "resident_no"/"RRN"/"주민" → Srn 감지, "card_no" → Confidence 등 3개 이상 케이스.
- 모든 테스트는 DB 없이 실행 가능해야 함.

## 검증 (반드시 수행)
```
export PATH="$HOME/.cargo/bin:$PATH"
cd /Users/gomin/Workspace/piiscan
cargo check -p piiscan-core 2>&1 | tail -20      # 에러 0
cargo test -p piiscan-core 2>&1 | tail -15       # 전부 통과
cargo check -p piiscan-app 2>&1 | tail -5        # 앱 크레이트 import도 통과해야 함
```
실패하면 수정하고 재검증. **cargo check -p piiscan-app의 에러가 scan 모듈 관련이면 네 책임, 무관하면 보고만.**

## 완료 보고 (3줄 이내)
수정한 파일 목록 / test 결과 요약 / piiscan-app check 상태.

---
## REVISED (2026-12-21, 코디네이터) — 이 사양은 채택되지 않음
`crates/core/src/scan/`에 이미 더 풍부한 구현이 존재하며 **그것이 정준(canonical) API**로 채택되었다:
- `ScanMode { MetaOnly, Full }` (serde: "meta_only"|"full"), `ScanStatus { Pending, Running, Paused, Done, Partial, Failed, Cancelled }`
- `ScanOptions { mode, tables: Vec<String>("schema.table" allowlist), batch_size, max_rows, sample_rate, ai_review, include_clean }`
- `ScanProgress { run_id, status, current_table, tables_total, tables_done, rows_scanned, findings_total, rows_in_table, message }`
- `ScanResult { summary: ScanSummary, tables: Vec<ScanTableResult> }`, `ScanTableResult { schema, table, rows_scanned, columns_scanned, findings: Vec<LocatedFinding>, meta_risks: Vec<MetaRisk>, error, duration_ms, row_analysis: Vec<RowAnalysis>, sensitive_review_required: bool }`. `LocatedFinding` additionally carries `pk_columns` and masked `pk_previews`; raw PK/cell values are never serialized. `report::{render_html, render_csv}` exports only these masked result fields. `report::render_csv_raw` is a separate explicit export path backed by `ScanHandle::raw_export_records()`; raw records are capped with findings and are never sent through `scan_result` IPC. Row analysis uses only row number, salted row-key fingerprint, and PII types; it never needs raw cell values. Sensitive/biometric/medical/criminal/genetic/sexual-life/belief/labor-union detectors are metadata-hint review-grade findings, not claims of free-text semantic classification.
- `start_scan(ctx) -> ScanHandle` (progress()/result()/cancel()/is_cancelled()/run()), `run_scan_once(ctx) -> ScanResult`
- consumers: crates/app/src/main.rs (통과), crates/cli/src/main.rs (통과). consumers를 이 사양에 맞게 역수정하지 말 것.