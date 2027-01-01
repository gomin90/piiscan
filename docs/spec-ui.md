# piiscan UI 구현 사양 (Svelte 5 + TypeScript + Vite, Tauri 2)

> **⚠️ REVISED (2026-12-21): 아래 "ScanOptions/ScanProgress/ScanResult" 원문은 폐기.**
> 정준(canonical) 스캔 타입은 아래 ONLY. 백엔드가 이미 이 형태로 구현·컴파일 완료됨.
>
> ```ts
> type ScanMode = 'meta_only' | 'full';
> type ScanStatus = 'pending' | 'running' | 'paused' | 'done' | 'partial' | 'failed' | 'cancelled';
> interface ScanOptions { mode: ScanMode; tables: string[]; batch_size: number; max_rows: number; sample_rate: number; ai_review: boolean; include_clean: boolean }
> // defaults: { mode:'full', tables:[], batch_size:5000, max_rows:0, sample_rate:1.0, ai_review:false, include_clean:false }
> // tables: "schema.table" 문자열 배열, 빈 배열 = 전체 테이블
> interface ScanProgress { run_id: string; status: ScanStatus; current_table: string | null; tables_total: number; tables_done: number; rows_scanned: number; findings_total: number; rows_in_table: number; message: string }
> interface Finding { pii_type: string; confidence: number; source: string; detail: string; span: [number, number] | null }
> interface LocatedFinding { row_no: number; row_key: string; pk_columns?: string[]; pk_previews?: string[]; column: string; masked_preview?: string; finding: Finding; ai_verdict?: string | null }
> interface MetaRisk { schema: string; table: string; column: string; data_type: string; comment: string | null; pii_type: string; reason: string; confidence: number }
> interface ScanSummary { run_id: string; connection_label: string; mode: ScanMode; status: ScanStatus; started_at: string; finished_at: string | null; tables_total: number; tables_done: number; rows_scanned: number; findings_total: number; duration_ms: number; ai_review_applied: boolean; ai_notes: string[] }
> interface RowAnalysis { row_no: number; row_key: string; has_pii: boolean; has_direct_identifier: boolean; has_identifying_pair: boolean; has_sensitive_data: boolean; needs_review: boolean; pii_types: string[]; identifying_pairs: string[] }
> interface ScanTableResult { schema: string; table: string; rows_scanned: number; columns_scanned: number; findings: LocatedFinding[]; meta_risks: MetaRisk[]; error: string | null; duration_ms: number; row_analysis?: RowAnalysis[]; sensitive_review_required?: boolean }
> interface ScanResult { summary: ScanSummary; tables: ScanTableResult[] }
> ```
>
> ScanView: 진행률 = tables_done/tables_total, 상태 배지 = status. 결과 화면 = summary 카드 + 테이블별 아코디언(findings: table/row/column, PK columns + masked PK previews, row fingerprint, pii_type, confidence, readable reason + raw evidence, masked value; row_analysis: direct/pair/sensitive/needs-review badges; meta_risks: "col · pii_type (confidence, reason)"; error 경고). HTML과 `csv_masked`는 마스킹값만 포함합니다. `csv`는 사용자 명시 저장 전용의 원본 PII·PK CSV이며 사용자가 저장 대화상자에서 선택한 경로에 0600 권한으로 저장되며 기존 파일은 덮어쓰지 않습니다. 모델/AI UI와 AI reviewed 배지는 숨김; 백엔드 모델 API는 유지. 스캔 대상은 트리에서 체크한 "schema.table" 문자열들.
> **작업 방식 주의: 각 파일은 editor 호출 1개로 통째로 작성할 것. 파일이 길면 part 파일 여러 개로 나눠 작성 후 `cat`으로 이어 붙일 것. chunk 끝 앵커 replace 편집 금지(이전 시도가 이 때문에 실패함).**

너는 piiscan의 GUI 프론트엔드를 전담한다. 작업 디렉터리: `/Users/gomin/Workspace/piiscan/ui`.
**네가 만질 수 있는 파일은 `ui/` 하위뿐이다.** Rust 코드(`crates/`)는 절대 수정 금지.

## 목표
기존 정적 HTML UI(`ui/index.html`, `ui/css/`, `ui/js/` — 폐기 대상)를 지우고,
**VS Code 스타일의 다중 패널 GUI**를 Svelte 5(runes)+TypeScript+Vite로 새로 구축한다.
GUI가 기본 인터페이스다 (CLI는 보조).

## 프로젝트 셋업 (ui/)
- `npm create vite`방식 수동 구성: `package.json`, `vite.config.ts`, `tsconfig.json`, `index.html`, `src/main.ts`, `src/App.svelte`
- 의존성: `svelte@^5`, `vite@^6`, `@sveltejs/vite-plugin-svelte@^4`, `typescript@^5`, `@tauri-apps/api@^2`
- vite.config.ts: `base: './'`, `build.outDir: 'dist'`, `server.port: 1420`, `clearScreen: false`
- 스크립트: `dev`, `build`(`vite build`), `check`(`svelte-check --tsconfig ./tsconfig.json`, svelte-check도 devDep에 추가)
- `npm install`로 설치 후 `npm run build`와 `npm run check`가 **에러 0**이어야 한다.
- node_modules/.gitignore 반영 (루트 .gitignore에 추가 가능).

## Tauri 백엔드 명령 (그대로 invoke할 것 — 이름/인자 정확히)
모든 명령은 `invoke('name', args)` (camelCase 아님, snake_case 그대로):
- `connections_list() -> ConnectionConfig[]`
- `connections_save(cfg: ConnectionConfig) -> void`
- `connections_remove(id: string) -> boolean`
- `connections_test(id: string) -> TestResult`
- `explorer_schemas(conn_id) -> string[]`
- `explorer_tables(conn_id, schema) -> TableInfo[]`
- `explorer_columns(conn_id, schema, table) -> ColumnInfo[]`
- `models_catalog() -> CatalogModel[]`
- `models_installed() -> InstalledModel[]`
- `models_download(key: string) -> InstalledModel` (진행률 이벤트: `piiscan://model-download`, payload `DownloadProgress{file,downloaded,total}`)
- `models_remove(key) -> boolean`
- `models_search(query: string) -> HubModel[]`
- `models_hf_files(repo: string) -> HubFileInfo[]` (HF repo 파일 목록)
- `models_download_repo(repo: string, files: string[], kind: "ner_onnx"|"judge_gguf", display_name?: string) -> InstalledModel` (임의 repo 선택 파일 다운로드 — 진행률 이벤트는 `models_download`와 동일)
- `settings_get() -> Settings`, `settings_save(settings) -> void`
- `ai_status() -> AiStatus`
- `scan_start(conn_id: string, options: ScanOptions) -> run_id: string`
- `scan_progress(run_id) -> ScanProgress` (폴링 500ms 권장)
- `scan_cancel(run_id)`, `scan_result(run_id) -> ScanResult | null`
- `choose_export_path(format: "html"|"csv"|"csv_masked") -> selected absolute path | null` (native save dialog; cancel returns `null`)
- `export_report(run_id: string, format: "html"|"csv"|"csv_masked", destination?: string) -> saved absolute path` (UI passes the dialog-selected path; omitted destination retains the private `runs` fallback; existing files are not overwritten; `html`/`csv_masked` are masked, `csv` is an explicit raw-PII export with raw PK/cell values)
- `check_for_updates() -> ReleaseStatus` (settings-only manual check of public GitHub Release metadata; official release link only, no automatic download or installation)

타입 필드(serde snake_case 그대로):
- ConnectionConfig: `{id?, name, kind: "sqlite"|"postgres"|"mysql", host?, port?, user?, password?, database, path?(sqlite 파일경로), options?}` — 정확 필드는 Rust 확인 금지, 아래 "연결 폼" 섹션의 최소 필드 사용: name, kind, host, port, user, password, database, path.
- TableInfo: `{schema, name, kind: "TABLE"|"VIEW", comment?, row_estimate?}`
- ColumnInfo: `{schema, table, name, position, data_type, is_nullable, is_primary_key, max_length?, comment?}`
- CatalogModel: `{key, repo, display_name, kind: "ner_onnx"|"judge_gguf", files: string[], size_hint, min_ram_gb, license, languages: string[], recommended, runnable, purpose_ko, purpose_en, notes_ko}`
- InstalledModel: `{key, repo, file, files, display_name, kind, size_bytes, sha256?, installed_at, source}`
- HubModel: `{id, downloads, likes, pipeline_tag?, description?}`
- HubFileInfo: `{rfilename, size?}`
- Settings: `{language: "ko"|"en", theme: "dark"|"light", scan_batch_size, scan_max_rows, scan_sample_rate, keep_detail_hits, keep_detail_samples, ai_enabled, ai_review_mode: "selective"|"all"|"none", ai_max_reviews_per_run, ai_cell_batch_size, active_judge_model?, active_ner_model?}`
- AiStatus: `{enabled, judge_backend, judge_model?, ner_backend, ner_model?, notes: string[]}`
- ScanOptions(너가 구성): `{targets: {schema, table, key_column?}[], run_name?}`
- ScanProgress: `{run_id, state: "running"|"done"|"cancelled"|"failed", phase, total_units, done_units, rows_scanned, hits, message, error?}`
- ScanResult: 표/컬럼별 통계 + PiiType별 집계 + 마스킹된 샘플 + ai_notes 포함 (렌더는 방어적으로: 필드 없으면 숨김)
// __UI2__

## 레이아웃 (VS Code 흉내, 다크 테마 기본)
```
┌──────────────────────────────────────────────┐
│ 타이틀바 (드래그 영역, 앱名 + 커넥션 라벨)      │
├──┬────────────┬──────────────────────────────┤
│활 │ サイドバー    │ 에디터 영역 (탭 형식)          │
│티 │ (트리의/폼)  │  - 스캔 진행/로그 패널         │
│바 │            │  - 결과 테이블               │
│  │            │  - 모델 카탈로그/설정 폼        │
├──┴────────────┴──────────────────────────────┤
│ 스테이텀바 (상태, 진행 요약, 버전)               │
└──────────────────────────────────────────────┘
```
- 액티비티바 아이콘(순서): ① 커넥션/탐색기 ② 스캔 ③ 설정 ④ 결과 (모델은 숨김)
- 사이드바는 뷰별로 내용 교체. 우클릭 메뉴는 MVP에선 제외(버튼으로 대체).
- 탭: 에디터 영역 상단에 열린 뷰 탭 (클릭 전환, × 닫기).
- 하단 출력 패널(접기/펼치기): 스캔 로그 한 줄씩 (timestamp + level + message).

## 테마 (VS Code Dark+準拠)
CSS 변수로: `--bg:#1e1e1e --sidebar:#252526 --activity:#333333 --border:#3c3c3c
--input:#3c3c3c --text:#cccccc --text-dim:#858585 --accent:#007acc
--list-active:#094771 --hover:#2a2d2e --error:#f14c4c --warn:#cca700 --ok:#89d185`
- 폰트: UI `-apple-system, 'Segoe UI', sans-serif`, 코드/값 `ui-monospace, 'Droid Sans Mono', monospace`
- 아이콘: 이모지 또는 인라인 SVG로 (외부 아이콘 라이브러리 금지 — 번들 단순화).
- 트리의/테이블/버튼/입력창/토글 모두 VS Code 느낌(각진 모서리 2px 이하, 호버 #2a2d2e).
- light 테마 토글은 MVP 제외 (다크 고정).

## 뷰별 요구사항
### 1) 커넥션 & 탐색기
- 커넥션 목록(사이드바 상단) + `새 커넥션` 버튼 → 인라인 폼: name, kind(select: SQLite/PostgreSQL/MySQL), host/port/user/password(서버형일 때만), database, path(SQLite 파일 선택 버튼 — `@tauri-apps/api` dialog 미설치면 텍스트 입력으로 대체), 저장/테스트/삭제.
- 테스트 결과(TestResult)를 폼 아래에 표시(성공/실패 + 메시지 + 버전).
- 하위 트리: 커넥션 선택 → schema 목록 → table 목록(종류 배지 TABLE/VIEW, row_estimate 표시) → 클릭 시 에디터에 컬럼 테이블 탭(open).
### 2) 스캔
- 대상 선택: 트리에서 체크하거나 에디터에서 "이 테이블 스캔" 버튼. 대상 목록(Chip) 표시, 각 대상에 key_column 선택(컬럼 중 PK 우선 suggested, 선택 가능).
- 옵션: run_name(선택).
- `스캔 시작` → scan_start → 500ms 폴링 scan_progress → 진행률 바(rows_scanned/hits/message) + 로그 스트림. `중지` 버튼 → scan_cancel.
- 완료 시 scan_result → 결과 탭 자동 open.
### 3) 모델
- 카탈로그 카드 그리드: display_name, kind 라벨(NER 모델/Judge LLM), size_hint, license, languages, recommended 배지(★ 추천), purpose_ko, notes_ko, HF 링크(url은 `https://huggingface.co/<repo>`), `다운로드` 버튼(runnable=false면 비활성+툴팁).
- 다운로드 중: 카드에 진행률(이벤트 `piiscan://model-download` 리슨, downloaded/total).
- 설치된 모델 목록: verify 상태는 표시 생략(MVP), 삭제 버튼, "판정 모델로 지정"/"NER 모델로 지정" 버튼 → settings의 active_judge_model/active_ner_model 갱신 후 settings_save.
- HF 검색: 입력 → models_search → 결과 리스트(id, downloads, likes) → 각 항목에 "파일 목록" 버튼 → models_hf_files로 파일 목록(크기 오름차순, 스크롤) → 체크박스 파일 선택 + 종류(NER/Judge) 선택 → models_download_repo로 다운로드(진행률은 카탈로그와 동일 이벤트, 완료 시 설치된 모델 목록 갱신). (2026-12-21 구현: 원래 "v0.2 예정"이던 임의 repo 다운로드 선행 반영)
### 4) 설정
- 설정 폼 전 항목 + 저장. 언어 토글(ko/en)은 라벨 문자열만 (i18n 테이블을 `src/lib/i18n.ts`에 ko/en 2종).
- AI 상태 패널: ai_status() 표시(백엔드, 모델, notes 목록). "추론 런타임은 v0.2" 안내문구 자동 포함됨.
### 5) 결과
- 상단 요약 카드: rows_scanned, hits, 기간, 상태.
- PiiType별 집계 바 차트(외부 차트 라이브러리 금지 — CSS bar로).
- 테이블별 통계 테이블, 마스킹 샘플 리스트(mono 폰트, 카피 버튼).
- 필터: PiiType select, 테이블 search input.
## 파일 구조 (이 형태 그대로)
```
ui/
  package.json  vite.config.ts  tsconfig.json  svelte.config.js  index.html
  src/
    main.ts            # mountApp(App)
    App.svelte         # 레이아웃 셸: 타이틀바/액티비티바/사이드바/탭영역/출력패널/스테이터스바
    app.css             # 테마 CSS 변수 + 전역 스타일 (위 팔레트)
    lib/
      tauri.ts          # invoke 래퍼: typed cmd<T>(name, args) — 모든 명령 HERE集中于
      i18n.ts           # ko/en 문자열 테이블 + t()
      store.svelte.ts   # $state 기반 글로벌 스토어: 커넥션, 스캔 대상, 진행, 로그, 탭
      types.ts          # 위 명령 payload 타입 전부 (TS interface)
    components/
      TitleBar.svelte  ActivityBar.svelte  Sidebar.svelte  TabBar.svelte
      StatusBar.svelte  OutputPanel.svelte
      ConnectionView.svelte  ExplorerTree.svelte  ScanView.svelte
      ModelsView.svelte  SettingsView.svelte  ResultView.svelte
      ProgressBar.svelte  Badge.svelte  (공용 작는 것만)
```
- Svelte 5 runes만 사용: `$state`, `$derived`, `$effect`, `$props`. store.js 금지.
- 각 컴포넌트는 `<script lang="ts">` 상단. props 타입 명시.
- Tauri 이벤트 리슨은 `src/lib/store.svelte.ts`에서 1회 등록(모델 다운로드 진행).
- 에러 처리: invoke 실패 시 OutputPanel에 error 로그 + 토스트성 статус바 메시지.

## 금지
- Rust/`crates/` 수정 금지. 외부 아이콘/차트 라이브러리 금지.
- `window.__TAURI__` 직접 접근 금지 → 반드시 `@tauri-apps/api`의 `invoke`, `listen` 사용.
- 시크릿(비밀번호)을 로그/로컬스토리지에 남기지 말 것 (폼 제출 후 메모리에서만).

## 완료 기준 (반드시_self_check로 검증)
1. `cd /Users/gomin/Workspace/piiscan/ui && npm install` 성공
2. `npm run build` 성공 → `ui/dist/index.html` 생성
3. `npm run check` 에러 0 (svelte-check)
4. 위 파일 구조 그대로 생성, 명령 이름 19개 전부 `lib/tauri.ts`에 타입 함수 존재
5. 완료 후 보고: 생성 파일 목록 + build/check 출력 요약 (3줄 이내)

작업 중 막히면(의존성 설치 실패 등) 우회 방법을 시도하고 Finally报告中 보고.