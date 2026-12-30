# Piiscan 세션 핸들오프 (2026-12-21)

새 세션에서 이어서 작업할 때 이 문서를 컨텍스트로 사용하세요.

## 현재 상태 (완료)
- **v1.0 로드맵**: `docs/ROADMAP-v1.0.md` — M0~M7 마일스톤
- **Git**: `origin/main` = Rust 재작성(v0.8.0), legacy Python은 `legacy-py` 브랜치 + v0.x 태그로 보존
- **릴리스**: GitHub Release `v0.8.0` (draft=false, dmg/tar.gz/deb/rpm/msi/exe 6개 자산)
- **CI**: `.github/workflows/ci.yml` (fmt/clippy/test/build + UI check/build) 성공
- **Release**: `.github/workflows/release.yml` (v* 태그 → 3 OS 매트릭스 빌드) 성공

## 완료된 커밋 (main)
- `c2a1f21` fix: sqlx Any 드라이버 DATETIME/TIMESTAMP 디코딩 실패 → 스트리밍 SELECT 텍스트 CAST 전환 + 회귀 테스트
- `a6879a8` docs: v1.0 로드맵
- 릴리스 준비 커밋들 (tauri 번들 활성화, beforeBuildCommand 제거, MIT LICENSE, CHANGELOG, CI/release 워크플로, v0.8.0)
- `350afb0` 이후 상태가 main HEAD

## 검증된 사실
- 로컬: cargo test 26+2 통과, clippy deny-level 통과, svelte-check 0 errors
- CI + Release 워크플로 GitHub에서 성공 확인
- GUI는 브라우저 + `__TAURI_INTERNALS__` IPC 목업으로만 검증 (`/tmp/piiscan-demo/tauri-mock.init.js`, 스크린샷 `/tmp/piiscan-demo/shots/`)
- 데모 DB: `/tmp/piiscan-demo/demo.db` (customers 7행 + audit_logs), `PIISCAN_HOME=/tmp/piiscan-demo/home`
- 스캔 결과: meta 8 리스크, full 7행/49 findings/66ms

## UI 개선 패스 (2026-12-21, 커밋 70070f7)
- UI를 VS Code Dark+ 충실도로 재작성: codicon풍 인라인 SVG 아이콘 세트(`ui/src/components/Icon.svelte`)가 이모지 전면 대체, 사이드바 섹션 헤더+액션 아이콘, 브레드크럼 바, 탭/출력 패널/스테이터스바 크롬, 빈 에디터 워크마크, Dark+ 컨트롤 스타일(버튼 #0e639c, 포커스 #007fd4, 커스텀 체크박스/셀렉트)
- 목업 픽스처를 `ui/public/mock` → `ui/mock`으로 이동, vite dev 전용 미들웨어가 `/mock/*` 서빙 (Tauri 번들에 미포함). dev 서버: `cd ui && npm run dev` (1420)
- 검증: svelte-check 0 errors, vite build 성공, 브라우저+Tauri mock으로 전 뷰 스크린샷 (탐색기/컬럼/스캔/결과/모델/설정)
- 남은 사소 항목(리뷰 2차): 클릭 전용 트리의 키보드 a11y(role/keydown), 스테이터스바 버전 하드코딩(0.8.0)

## 다음 작업 (우선순위)
1. **M1** (로드맵 §M1): 
   - `privacy.rs` 미배선 해결 — 결과에 마스킹+fingerprint 적용 (README 주장과 불일치 상태)
   - `merge_findings` dedupe
   - `include_clean` / `resume_from_key` / `estimate_row_count` 배선 또는 제거
   - 오탐 튜닝: client_ip→DOB 0.55, signup_at→DOB 0.80 등
   - PG/MySQL 테스트 하네스 (현재 sqlite e2e만 있음)
2. **M2**: ai-onnx 크레이트 (ORT 세션 + `maybe_ai_review` 실구현)
3. **M5**: 보안 게이트 — 자격증명 평문 JSON 저장 → OS keychain, CSP复活, `withGlobalTauri` 축소

## 실앱 구동 매핑 + 릴리즈 가드 (2026-12-21)

### 실앱(Tauri) 실행 — 목업 없음
- 디버그 바이너리 `target/debug/piiscan`는 `devUrl`(localhost:1420)을 임베드 → **정상 개발 루프**: 터미널1 `cd ui && npm run dev`, 터미널2 `cargo run -p piiscan-app`. Tauri 셸에 `__TAURI_INTERNALS__`가 주입되므로 dev-mock은 **절대 설치되지 않음** (`main.ts`의 `!__TAURI_INTERNALS__ && import.meta.env.DEV` 게이트).
- 에측 검증(2026-12-21 17:08): LaunchServices(`open`)로 실앱 기동 → 새 `com.apple.WebKit.WebContent` XPC 프로세스 생성 + WebKit Networking이 vite(1420)에 ESTABLISHED → **실 webview가 실 UI를 로드**함을 확인. 시작 IPC(`connections_list`/`settings_get`/`ai_status`)는 디스크 쓰기가 없어 "새 파일 없음"이 정상 상태.
- `AppPaths::resolve()` = `config_dir()/piiscan` → `~/Library/Application Support/piiscan/{logs,models,runs}` (실기존 디렉토리와 일치).
- **에이전트 러너 제약**: 이 세션의 셸 컨텍스트는 WindowServer/Screen-Recording TCC 접근이 없어 `screencapture`("could not create image from display")·`osascript` 보조 접근 모두 거부됨. GUI 앱은 `open`(LaunchServices)으로 사용자 세션에 위임해야 띄워짐 (이번엔 `/tmp/PiiScan.app` 최소 번들 래퍼로 기동). 사용자 터미널에서는 `cargo run`으로 직접 실행하면-window가 정상 뜸.
- **tauri CLI 2.13 quirk**: `tauri dev`의 `beforeDevCommand`(`npm --prefix ../../ui run dev`)를 CLI가 `crates/app` 이외의 cwd에서 실행해 ENOENT (`crates/app`에서 직접 같은 명령은 `piiscan/ui`로 정확히 해석됨 — CLI cwd 버그). 우회: vite 수동 기동 + 바이너리 직접 실행(위). CLI가 `crates/app/Cargo.toml` EOF 개행도 정규화함(무해, 커밋됨).
- `@tauri-apps/cli ^2.13.1`을 `ui` devDependencies에 추가. 백그라운드 셸은 nvm PATH 미로드 → `export PATH="$HOME/.nvm/versions/node/v24.14.1/bin:$PATH"` 필요.

### 릴리즈 가드 — "목업이 번들에 새면 빌드 실패"
- `ui/scripts/check-no-mock.mjs` 신규: `dist/` 전체를 재귀 스캔해 ① sentinel 문자열 `__PIISCAN_DEV_MOCK__`(dev-mock.ts의 `DEV_MOCK_SENTINEL`, minify 생존) ② `dev-mock` 이름 청크 발견 시 **exit 1**.
- `npm run build` = `vite build && npm run check:no-mock` → 릴리즈 빌드가 목업 유출로 **자동 실패**. 양성(주입 시 exit 1, 2 hits 감지)/음성(정상 빌드 4개 파일 통과) 테스트 완료.
- 목업 유입 경로 자체도 차단됨: 픽스처는 `ui/mock/`(public 아님) + vite 미들웨어는 `apply: 'serve'` (dev 서버 전용), dev-mock은 DEV+무-Tauri 게이트 뒤 dynamic import → 프로덕션 번들에서 트리셰이킹.

## HF 검색 결과 다운로드 — 구현 완료 (2026-12-21)
- 배경: "검색은 되는데 다운로드는 어떻게?" → 검색 결과 행에 "파일 목록" 버튼 + picker 추가 (기존엔 "v0.2 예정" 텍스트만 표시).
- Rust: `models_hf_files(repo)` / `models_download_repo(repo, files, kind, display_name?)` 신규 Tauri 명령 (crates/app/src/main.rs). 코어의 `ModelManager::hf_files`/`download_repo_files`는 이미 구현돼 있었음 — 미배선만 해결. 진행률 이벤트는 카탈로그 다운로드와 동일(`piiscan://model-download`).
- UI: ModelsView picker 카드 — 파일 크기 오름차순 체크박스 목록(스크롤), NER/Judge 종류 선택, 선택 총 크기 표시, 진행률 바, 완료 시 설치된 모델 테이블 갱신 + picker 닫힘. dev-mock 패리티(2케이스), i18n `download_selected`, types `HubFileInfo`, tauri.ts api 2건 추가.
- 검증: cargo check/build exit 0 · svelte-check 0 errors · `npm run build`+mock 가드 통과 · 브라우저 E2E(검색→파일 목록→2파일 체크→선택 다운로드→설치 테이블 행 + 출력 로그) 통과.
- **실다운로드 증빙**: `PIISCAN_HOME=/tmp/piiscan-dl-probe piiscan-cli models download korean-ner-electra-onnx` → 실HF에서 450,507,675B受信 + sha256 `c0c6eb44…` + models.json 기록(source=catalog). 참고: 카탈로그 size_hint "~50 MB"가 실제 450MB — 문서 보정 후보(사소).
- 실앱(/tmp/PiiScan.app)은 신규 바이너리로 재기동 완료 → 앱 내에서도 picker 동작. 브라우저(1420)는 여전히 dev-mock(스테이터스바 배지 표시), Tauri 셸에서는 목업 미설치.
- spec-ui.md 동기화: 명령 2건 + HubFileInfo 타입 + §3 검색 결과 다운로드 문구.

## UX 개선 1차: Models 뷰 인뷰 탭 (2026-12-21)
- 불편 보고: "스크롤 안 하면 뭐가 있는지 모른다" — 실측(1440×900 스크린샷): Models가 카탈로그+설치됨+HF검색 단일 스크롤 컬럼이라 카탈로그 6카드가 뷰포트를 채우고 검색 입력/picker가 폴드 아래로 밀림.
- 해결: ModelsView를 **인뷰 탭 3종**으로 전환 — `모델 카탈로그 (N)` / `설치된 모델 (N)` / `HUGGINGFACE 검색` (기존 `.panel-tabs/.panel-tab` 스타일 재사용 + 카운트 배지). 각 섹션이 창 높이에 fit, 탭 전환 시 상태(hubResults/picker) 보존, 설치 수 변화가 탭 라벨에 실시간 반영.
- 전역: 스크롤바 thumb `#424242→#4f4f4f` (hover `#686868`) — 스크롤 가능 여부의 discoverability 개선.
- 검증: before/after 스크린샷(1440×900), 검색 탭 E2E 재통과(검색→파일 목록→picker), svelte-check 0 errors. 실앱은 vite HMR로 자동 반영됨.
- 다음 UX 패스 후보: Settings/Result/Scan 뷰 동일 패턴 점검(필요 시 탭/접기 섹션), 출력 패널 기본 높이, `class:active` deprecated warning → Svelte 5 배열 class form 정리(기존 코드 전반).

## 릴리즈 v0.8.1 (2026-12-21)
- 태그 `v0.8.1` push (main `538d054`) → release.yml 3-OS 매트릭스 (run 50853991198), CI run (main) 50853986583.
- 범위(v0.8.0 이후 전부): UI VS Code Dark+ 패스, dev-mock + 릴리즈 가드(check:no-mock), HF 검색 결과 다운로드(models_hf_files/models_download_repo + picker), Models 인뷰 탭, StatusBar 버전 동적화(package.json), null-able IPC 타입, /mock 미들웨어 수정.
- 게이트: cargo fmt ✓, clippy CI-parity(exit 0) ✓, cargo test 26+2 ✓, svelte-check 0 errors ✓, build+mock 가드 ✓.
- 참고: 로컬 clippy 1.100의 신규 린트 15건은 **기존 코드**(prompt/metadata/stream/checksums/hll/lib doc-link 등) — CI는 `-D warnings` 미사용이라 green. 정리는 별도 후보(`-D warnings` 게이트를 넣을 거면 이때 정리).

## 로컬 환경 메모
- cargo: `$HOME/.cargo/bin/cargo` (PATH에 직접 넣어서 사용)
- GUI 로컬 실행: `cd ui && npm run dev` (port 1420). **Tauri 없이 브라우저로 열면 dev-mock(`src/lib/dev-mock.ts`)이 자동 설치되어 모든 기능이 클릭 가능** (DEV 전용, 프로덕션 번들 제외). 수동 목업 주입은 불필요해짐
- Splash 서브에이전트: `127.0.0.1:8000` (로컬), 다운 시 Strata 폴백
## Phase 0+1 보안 개발 완료 (2026-12-21, strata 병렬)
- strata-B(privacy): row_key→fingerprint+masked_preview(scan/table_scan.rs), sanitize_comment(privacy.rs), keep_detail_hits cap+truncated 배지, keep_detail_samples UI 제거, dedupe, README/longDescription truth화.
- strata-A(hardening): validate_repo_rel/validate_key/resolve_model_path(models/mod.rs), hub URL 인코딩+unique .part, ConnectionSummary DTO(cli/app), sqlite ?mode=ro+픽스처 분리, tmp unique(uuid), 0600/0700.
- 코디네이터: release.yml SHA 핀+SHA256SUMS job, AI UI v1.0 게이트(ScanView/SettingsView/ModelsView + i18n ai_not_supported).
- 검증: cargo test 49 passed/0 failed, clippy warning만(기존 부채), svelte-check 0 errors, build+mock 가드 통과.
- 미완료(플랜 §4): Phase 2(M5 keychain+CSP)·Phase 3(서명 결정) — 사용자 게이트.

## UX 리뷰 2차 반영 (2026-12-22, 커밋 a404abc)
- P0: 결과 뷰 첫 findings 아코디언 자동 오픈 / 컬럼 에디터 인라인 "스캔 대상" 토글(App.svelte) / 스키마 일괄 체크박스(ExplorerTree).
- P1: 출력 패널 기본 접기(store.outputOpen=false) / openTab에서 액티비티바 동기화 / 스캔 옵션↔설정 sync(batch 1000) / 설정 = 액티비티바 하단 gear / 브레드크럼은 columns 뷰만.
- ko 용어: 히트→검출, 스캔 모드(전체/메타만), 미검출 컬럼 포함, 샘플링 비율, 테이블/행/검출/메타 리스크/깨끗함/보존 한도 절단됨 — 스테이터스바·배지·라벨·출력 로그 전체.
- 대비/가시성: tree-check 상시(opacity .8), btn-danger 테두리+#f48771, watermark/placeholder --text-dim, 검색 버튼 primary.
- 식별성: 결과 탭/H1 = "결과 · <conn> <로컬시간>"(run_id truncate 폐기), 결과/모델 시각 로컬 포맷, 카탈로그 card-foot 정렬, 검색 결과 installed 배지, 설치 테이블 "사용 중" 배지.
- 검증: svelte-check 0 errors(경고는 기존 class: deprecated 관행), build+mock 가드, E2E(일괄선택→컬럼 인라인 토글→스캔→결과 자동오픈→한국어 스테이터스바) 스크린샷.

## "보고됨·미처리" 전수 처리 (2026-12-22, 커밋 64e24b4..936952c, 항목별 커밋+푸시)
1. `64e24b4` class: deprecated 12개소 → template-class (svelte-check 0 warnings 달성)
2. `bcf909d` a11y: 트리 treeitem(tabindex/aria-selected/aria-expanded, Enter·Space·Arrow), 탭 close·커넥션 행 role=button+keydown, focus-visible
3. `cfe3058` catalog size_hint 실측 (~450 MB)
4. `537b1d0` CSP 명시 + withGlobalTauri off (B3)
5. `0738035` keychain 비밀번호 저장 + legacy 마이그레이션 + 파일 폴백 (B2/M5, strata 구현·코디 배선): SecretStore/KeyringStore(keyring 3, Entry::new)/MemoryStore, load/save/remove_with_secrets, main.rs·cli 배선
6. `8656040` run_id uuid v4 + scans 맵 evict(64 초과 시 terminal 제거) (#16)
7. `572cdec`+`73151fe` 미사용 tauri-plugin-dialog 제거 (+capabilities dialog 권한 잔여분 수정)
8. `82cb204` masked_display username 마스킹 + scrub_error(redact_for_log+username) (#15)
9. `d5f018a` connections save/remove 시 PoolCache::drop (command async 전환) (#12)
10. `936952c` write_json_atomic 크로스프로세스 WriteLock + 동시성 테스트 (#10 잔여)
11. `1869298` docs/RELEASING.md (체크섬 검증·미서명 처리·소스 빌드 대안, Phase 3 문서화)

검증: cargo test workspace 51+1+2 passed / clippy 신규 0 / svelte-check 0 errors 0 warnings / npm build+mock 가드 / Tauri debug 빌드 exit 0.
실셸: /tmp/piiscan-dev.app(Info.plist 래퍼)로 LaunchServices 기동 → WebContent XPC 확인 (headless 셸에선 nohup으로 창 미생성 —래퍼 필요).
참고: CSP는 release 번들에서만 주입됨(debug devUrl은 미적용) — 런타임 CSP 검증은 v0.8.2 release 빌드 때.
남은 결정 게이트: Phase 3 서명(Developer ID/Windows) — 비용 결정 필요. keychain 첫 저장은 macOS 로그인 키체인 항목 생성(piiscan service).

## 커넥션 편집 기능 (2026-12-22)
- ConnectionView: 행별 연필 버튼 → startEdit(Summary 프리필, password는 IPC로 오지 않으므로 빈 값=기존 keychain 유지), 카드 제목 "커넥션 수정", password placeholder 안내, + 버튼은 새 폼 리셋, cancel=resetForm.
- onSave: password 빈 값 → undefined (기존 시크릿 보존). i18n: edit_connection/keep_password_hint. Icon pencil 추가.
- 검증: svelte-check 0/0, build+mock 가드. dev-mock connections_save는 id 기반 upsert(기존).

## 비밀번호 미저장 가시화 (2026-12-22, 사용자 리포트 대응)
- 원인: 최초 저장이 missing-id 버그로 실패하며 비밀번호 유실 → 이후密码 없는 레코드 저장 → 서버 auth 에러로 위장 노출. 스크럽 ***은 username 마스킹(정상).
- 수정: ConnectionSummary.has_password 추가 → 행 "비밀번호 미저장" 배지, 테스트 시 IPC 선차단( localize된 안내), 수정 폼 warn-box. 테스트 단정 보정(has_password 부분문자 오검출).
- 재빌드+재기동 완료. 사용자 조치: 수정→비밀번호 입력→저장→테스트.

## keyring 모의 스토어 함정 (2026-12-22, 사용자 리포트 2차)
- 증상: 비밀번호 저장해도 미저장 배지 유지 + 서버 auth 에러.
- 루트: keyring 3.x는 백엔드 feature 없으면 **프로세스 내 mock 스토어** 사용(set→Ok인데 소실). 유닛테스트는 MemoryStore만 사용해 미검출. 마이그레이션이 mock Ok를 신뢰하고 평문 사본까지 삭제(데이터 유실.side effect).
- 수정(5a90b83): apple-native/sync-secret-service/windows-native 타깃별 feature 고정.
- 실측: CLI add → login.keychain-db 항목 생성 + JSON password 없음 + has_password=true. 잔여 항목 security delete로 정리.
- 사용자 조치 필요: Icandb 비밀번호는 유실됨 → 수정→비밀번호 입력→저장→테스트.
- 교훈: 시큐리티 크레이트는 \"빌드 통과\"로 검증 금지 — 실스토어 round-trip 테스트(이 머신에서 security CLI로) 필수.

## 탐색기 오류 표시 + 스키마 단위 스캔 타깃 (2026-12-22, 사용자 리포트)
- **"스키마가 없습니다" 오도 원인**: `explorer_schemas` 실패(예: 권한)가 output 패널(접힘)로만 흐르고 UI는 빈 목록으로 표시 → 이제 ExplorerTree에 **오류 박스 표시** (schemas.length===0 && schemaError).
- **저장 후 자동 재조회**: 커넥션 저장 시 `store.schemaRev++` → ExplorerTree effect 재실행 (비밀번호 재입력 후 재시도 UX).
- **스키마 단위 스캔 타깃**: 스키마 행의 + 버튼 → `schema:<name>` 타깃 (테이블 개별 타깃과 병행 가능). Rust `select_tables`에 `schema:` 프리픽스 필터 배선 (table_scan.rs).
- **ScanView 빈 상태**:误导性 "스키마가 없습니다 → 전체" 제거 → "스캔 대상이 없습니다 — 탐색기에서 지정" + Postgres/MySQL일 때 "한 커넥션 = 한 DB" 가이던스.
- 검증: cargo test 52+2 pass, svelte-check 0 errors, build 가드 통과.

## "스키마가 없습니다" 근본 원인 수정 (2026-12-22, 사용자 리포트)
- **원인 1 (코드 버그)**: `list_schemas`가 `information_schema.schemata` + `filter_map(...ok())`로 디코딩 실패/권한 이상을 **조용히 빈 목록으로** 만듦 → "스키마가 없습니다". → `pg_catalog.pg_namespace`(권한 무관, text 이름)로 교체, 디코딩 실패는 에러로 surface.
- **원인 2 (사용자 오해)**: PostgreSQL은 **DB 단위** — 커넥션이 붙은 DB의 스키마만 보임. 사용자는 테이블이 있는 DB와 다른 DB(`postgres`)에 접속. → 탐색기 헤더에 **현재 DB 이름** 표시 + 빈 목록일 때 "한 커넥션=한 DB" 가이던스(기존 pg_hint) 노출.
- 검증: 로컬 PG18에서 pg_namespace 쿼리가 `public` 반환 확인, cargo test 52+2, svelte-check 0 errors.

## 테이블 조회 권한 필터 수정 (2026-12-22, 사용자 리포트)
- `list_tables`가 `information_schema.tables`(권한 필터됨)를 써서 SELECT 권한 없는 테이블이 **조용히 "테이블 없음"**으로 보임. → `pg_catalog.pg_class`(권 무관, relkind r/p/v/m)로 교체. 로컬 PG18에서 테이블+뷰 반환 확인.
- 주의: 컬럼 조회(`list_columns`)도 information_schema.columns(권한 필터)라 같은 증상 가능 — 필요 시 pg_attribute로 이관(남은 작업).

## 컬럼 조회를 pg_catalog로 이관 (2026-12-22, 사용자 리포트 "list_columns failed")
- `list_columns`가 `information_schema.columns`(권한 필터/오류 가능)를 써서 스캔 중 "failed to list columns"로 실패. → Postgres 전용 `list_columns_pg` 신설: `pg_attribute`(이름/순서/format_type/notnull) + `pg_index`(PK) + `col_description`(주석). 로컬 PG18에서 3개 쿼리 검증.
- 이제 스키마→테이블→컬럼 전 경로가 pg_catalog(권 무관)라 restricted role에서도 안 깨짐. MySQL은 information_schema 유지.

## 키체인 비활성화 (2026-12-22, 사용자 요청)
- OS keychain 기능 제거: `DisabledSecretStore`(get/set은 Err)를 주입 → load/save가 기존 **파일 폴백** 경로(0600 connections.json 평문)로 전환. OS 프롬프트/키체인 읽기쓰기 없음.
- 기존에 keychain으로 마이그레이션된 비밀번호는 파일로 자동 복원되지 않으므로, 첫 저장 시 **비밀번호 1회 재입력** 필요(이후 파일에 평문 보존).
- keyring 크레이트 의존은 유지(KeyringStore 코드는 남겨두고 미사용). 재활성화는 main.rs secret_store()만 바꾸면 됨.

## AI 2차 판정 (오프라인 메타데이터 저지) 구현 (2026-12-22)
- strata 서버 문제 → 직접 구현. `ai/heuristic.rs` 신설: `ColumnMeta`+`judge()` — 원본 PII 없이 컬럼 메타(이름/타입/주석)+후보 타입으로 확인/유지 결정(결정론적, 테스트 3건).
- `maybe_ai_review`가 테이블 컬럼(list_columns)을 읽어 휴리스틱 저지를 돌리고, 확인된 결的是置信도 uplift + `ai_verdict`("confirmed"/"rule") 부여. 호출부는 merge 대신 갱신된 목록으로 교체.
- UI: ScanView/SettingsView AI 체크박스·fieldset 잠금 해제, "메타데이터 기반 2차 판정(오프라인)" 힌트, ResultView에 판정 배지. i18n 추가.
- 검증: cargo test 55+2, svelte-check 0, build 가드 통과. GGUF/ONNX 런타임은 feature 뒤로 유지.

## v0.8.2 릴리스 후보 정리 (2026-12-30)
- 문제: 설치된 Korean NER Electra ONNX가 AI 판정에 쓰이는 것처럼 보였지만 실제 추론 코드/런타임은 없고, 현재 AI 2차 판정은 `ai/heuristic.rs`의 메타데이터 휴리스틱이다.
- 백엔드: `maybe_ai_review`의 `list_columns` 오류를 `unwrap_or_default()`으로 숨기지 않고 전파; 다운로드 실패 시 `.part` 정리; 기존 테스트-only dedupe helper를 cfg(test)로 분리.
- UI/UX: 설정의 미사용 AI 입력/모델 자유 입력 제거, 스캔의 미사용 `include_clean` 체크박스 제거, 모델 지정 버튼/`사용 중` 배지 제거, AI/모델 문구를 메타데이터 검토와 추론 미지원으로 정합화. 설정 초기화 시 AI 상태도 함께 로드.
- 문서/버전: README의 모델 추론·개인정보 주장을 실제 동작에 맞추고, v0.8.2 버전 3곳 + package-lock + CHANGELOG 갱신. 태그/Release는 미수행.
- 릴리스 후보 push: `f66c59a`를 `origin/main`에 push, GitHub Actions CI `52688890006`에서 Rust/UI 모두 success 확인.
- 검증: `cargo test --workspace` (55+1+2 통과, live HF 1개 ignored), SQLite e2e에 AI review 적용 회귀 추가, `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `svelte-check` 0 errors/0 warnings, `npm run build` + no-mock 가드 통과.
- 추가 정합성: 모델 카탈로그 purpose/notes도 "현재 추론 미지원·다운로드/검증만"으로 수정, ConnectionView에 평문 JSON 저장 경고 추가, Tauri longDescription/README의 AI 추론 표현 정정.
- 실 CLI 검증: 임시 SQLite DB `scan --ai --json`에서 `ai_review_applied=true`, `confirmed/rule` 배지 데이터 확인, 원본 이메일/RRN이 결과 JSON에 없음. v0.8.2 앱 재기동 확인.
- 남은 릴리스 리스크: 현재 기본 auth는 평문 JSON(이전 사용자 요청으로 keychain 비활성), PG/MySQL 실서버 QA, 서명/공증, ONNX/GGUF M2/M3는 별도. 규칙 오탐(예: resident_no → bank_account_number shape)은 M1 정밀도 작업으로 유지.

## v1.0 최종 구상 확정 (2026-12-30)
- `docs/V1.0-FINAL-PLAN.md`에 제품 범위, AI/보안/QA 완료 조건, 실행 순서를 정리.
- 현재 ONNX/GGUF 추론 미구현과 외부 QA/서명 차단 항목을 명시해 v1.0 완료와 구분.
- 이번 구상 작업은 문서 중심으로 진행했으며 태그·GitHub Release는 생성하지 않음.
