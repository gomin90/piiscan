# piiscan v1.0 보안 감사 — Splash 독립 검증 (2026-12-21)

> 서브에이전트 splash(로컬 Qwen4-35B) 전체 감사 보고서. file:line 근거 포함.
> 코디네이터 플랜(docs/RELEASE-SECURITY-PLAN.md) §3에 요약 병합됨.

---


감사 완료. 모든 파일을 읽었고, 각 주장에 file:line 근거를 댰니다. (참고: `docs/RELEASE-SECURITY-PLAN.md`가 최근 커밋에 존재하나, 아래는 Independently 검증한 사실 기반 보고서입니다.)

---

# piiscan v1.0 릴리즈 직전 보안 감사 보고서

## FINDINGS

| # | 심각도 | file:line | 내용 | 수정 제안 |
|---|--------|-----------|------|-----------|
| 1 | **RELEASE-BLOCKER** | `crates/core/src/privacy.rs` (전체), `crates/core/src/db/stream.rs:246` | **privacy.rs 미배선(고아 코드)**. `mask_value`/`fingerprint`/`redact_for_log` 정의만 있고 프로덕션 코드에서 호출처 0건 — 유일한 사용처는 `truncate_chars`(stream.rs:246). ROADMAP-v1.0.md:42,57과 HANDOFF.md:33이 이를.self 인지("privacy.rs 고아 코드 → 결과 경로 미배선"). spec-scan.md:102가 요구한 마스킹 샘플+fingerprint 저장, `keep_detail_hits`/`keep_detail_samples` 설정(config.rs:83-85, SettingsView.svelte:67-73)은 core에 소비처가 전혀 없음 | M1 게이트: 스캔 결과에 `mask_value`+`fingerprint` 배선, 또는 v1.0까지 미지원임을 문서에서 명시 |
| 2 | **RELEASE-BLOCKER** | `README.md:37,92`, `crates/app/tauri.conf.json`(longDescription), `crates/core/src/config.rs:31-33,51` | **거짓 프라이버시 주장**. README:37 "결과에는 마스킹된 값과 해시 fingerprint만 남는다", :92 "results are stored as masked JSON under the OS data dir" — 사실 (a) 마스킹/fingerprint 미배선(#1), (b) runs/는 디렉토리만 생성되고 **쓰기 코드 전무**(grep 결과 config.rs 정의·ensure_dirs 외 引用 0). 번들 설명문도 "Masked results and fingerprints only" | 결과를 저장하려면 마스킹 선행(필수), 아니면 README·tauri.conf主张 즉시 수정 |
| 3 | **RELEASE-BLOCKER** | `crates/core/src/scan/mod.rs:53,55,66`, `scan/table_scan.rs:192`, `scan/meta_scan.rs:41`, `crates/cli/src/main.rs:304` | **결과에 원본 PII 잔존**: `LocatedFinding.row_key`는 키 컬럼의 **raw 값**(scan/mod.rs:53 "Key column value"; table_scan.rs:192 `row.row_key.clone()`) — PK가 이메일/전화 문자열이면 IPC(`scan_result`, main.rs:346)·CLI `--json`(cli/main.rs:304)에 원본 노출. `MetaRisk.comment`는 DB 컬럼 코멘트 원문(meta_scan.rs:41)으로 UI에 그대로 렌더(ResultView.svelte:102). 단, 셀 값 자체는 미노출: `Finding.detail`은 태그 문자열뿐(rules/finance.rs:43 "luhn_ok+prefix_…", rules/mod.rs:92), `RawCell/RawRow`는 Serialize 아님(stream.rs:32-49) | row_key는 fingerprint/해시로 대체, comment는 마스킹 또는 옵션화 |
| 4 | **RELEASE-BLOCKER** | `crates/core/src/db/connection.rs:108-111`, `crates/core/src/config.rs:126-135`, `crates/cli/src/main.rs:207,216` | **비밀번호 평문 저장 + 파일 권한 무통제 + CLI stdout 유출**. connections.json에 평문(주석도 self 인지: "Stored in plain JSON … keychain integration is on the roadmap"). `write_json_atomic`은 `std::fs::write` 기본 권한(umask 의존)으로 0600 미설정 — 멀티유저 Linux에서 타 로컬 계정 읽기 가능. ** sharper: `piiscan-cli conn add --json`/`conn list --json`이 비밀번호 포함 전체 ConnectionConfig를 stdout에 출력**(Serialize에 skip 없음, connection.rs:110-111) — CI 로그/터미널 스크롤에 평문 남음 | 최소한: connections.json 0600 chmod + CLI DTO에서 password 제거. 정식: OS keychain(roadmap 항목이라도 v1.0 게이트로) |
| 5 | **RELEASE-BLOCKER** | `.github/workflows/release.yml:38-47` | **서명·무결성 자산 전무**: macOS 공증(APPLE_CERTIFICATE/notary) 없음 → Gatekeeper 경고·차단, Windows 서명 없음 → SmartScreen 경고. 체크섬 자산(sha256sums) 미 generation, artifact attestations(provenance) 없음, `tauri-apps/tauri-action@v0` 가변 태그 미핀(공급망). ci.yml은 시크릿 노출 없음(기본 GITHUB_TOKEN만, ci.yml 전체) — 양호 | 공증+서명 파이프라인 추가, `sha256sums.txt` 업로드, `actions/attest-build-provenance`, 액션을 SHA로 핀 |
| 6 | RECOMMENDED | `crates/core/src/models/mod.rs:168,145`, `models/hub.rs:110,116` | **모델 다운로드 path traversal 미방어**: `dest = dir.join(f)`에서 `f`(HF rfilename, 또는 IPC 인자)의 `../`·절대경로 필터 0건, `repo`→key 변환도 `/`만 치환(models/mod.rs:145) — Windows 백슬래시 잔존. `models_remove`는 manifest에 있는 key로 `remove_dir_all`(models/mod.rs:205)이라 임의 키는 차단되나 hf key가 미정제 문자열을 그대로 반출. URL 조립(hub.rs:110)도 미인코딩. 현실 악성경로: HF repo id 문자 제한 + 웹뷰 XSS 벡터 부재로 현재 UIからは 어려움 — 그러나 IPC 경계(21개 커맨드)에 방어선 자체가 없음 | `dest`를 canonicalize 후 `models_dir` 하위인지 `starts_with` 검증, `..`/절대경로/백슬래시 거부 |
| 7 | RECOMMENDED | `crates/core/src/models/hub.rs:121-140`, `models/mod.rs:172,183,212-222` | **SHA-256이 self-attested(TOFU)**: 다운로드 중 해시를 계산해 manifest에 저장할 뿐, known-good 대조 없음. `verify()`(models/mod.rs:219)는 파일과 자기 manifest 값 비교 — 로컬 변조 탐지는 가능하나 다운로드 진본성 보장 안 함. `HubModelInfo.sha`(hub.rs:37)는 파싱만 하고 미사용(revision pinning 부재). 파일 크기/개수 상한도 없음(models/mod.rs:164-174) → 임의 repo로 디스크 포화 가능 | catalog에는 공식 checksum/commit pinning, 임의 repo에는 크기 상한+경고 |
| 8 | RECOMMENDED | `crates/app/tauri.conf.json:16,29-31` | **`withGlobalTauri:true` + `csp:null`**: 웹뷰는 로컬 dist만 로드(tauri.conf.json:7, `load_url`/원격 내비게이션 코드 0건), `index.html`에 외부 스크립트 없음, `{@html}`/`innerHTML`/`outerHTML`/`insertAdjacentHTML` UI 전체 grep 0건(재확인 — Svelte 자동 이스케이프 유지). 외부 링크는 `https://huggingface.co/` 고정 prefix + `rel="noreferrer"`(ModelsView.svelte:188)로 안전. 현재 Exploit 가능성 낮으나, 단일 주입 벡터가 생기면 21개 IPC 커맨드(main.rs:54-76)+`window.__TAURI__` 전체 노출 — CSP가 defense-in-depth로 없음 | 최소 CSP 명시(`default-src 'self'; style-src 'self' 'unsafe-inline'` 등) |
| 9 | RECOMMENDED | `crates/core/src/db/connection.rs:154` | **SQLite RW 모드로 접속**: `sqlite://{path}`에 `mode=ro` 미부착 → 스캐너가 대상 DB를 read-write로 열어 -wal/-shm/-journal 생성 가능, 오타 시 **빈 DB 파일 silent 생성**. (절대경로 강제 connection.rs:151-153은 좋음) | `?mode=ro`附加 또는 `SqliteConnectOptions::read_only` |
| 10 | RECOMMENDED | `crates/core/src/config.rs:130-133`, `crates/app/src/main.rs:100-105` | ** atomic write의 동시성 결함**: tmp 파일명이 고정(`path.with_extension("tmp")`) → GUI+CLI가 같은 `PIISCAN_HOME`을 공유하면 동시 save 시 같은 tmp에交错 write 후 rename → 손상 파일 가능. fsync 없음. 게다가 load→modify→save가 무잠금이라 lost update(커넥션 소실) | tmp명 unique화(pid+uuid) + (필요시) 파일 락 |
| 11 | INFO | `crates/app/src/main.rs:89-91`, `ui/src/lib/store.svelte.ts:181` | `connections_list`가 비밀번호 포함 전체 설정을 웹뷰 JS로 전송 — UI는 표시·편집 nowhere(ConnectionView.svelte:14 폼은 항상 빈 값, 편집 플로우 없음)인데 IPC 표면만 넓음 | 목록 DTO에서 password 제외 |
| 12 | INFO | `crates/core/src/db/connection.rs:279-310`, `main.rs:108-117` | 커넥션 삭제/수정 시 `drop_pool` 미호출 → 자격증명 포함 풀이 프로세스 종료까지 메모리 잔존, 수정된 자격증명으로 재연결 안 됨(기능 버그 겸 보안) | remove/save 시 해당 id 풀 드롭 |
| 13 | INFO | `crates/app/src/main.rs:52`, `ui/package.json`(deps) | `tauri-plugin-dialog`는 Rust에 등록만 되고 UI에서 미사용(`@tauri-apps/plugin-dialog` 의존성·호출 0건) — 불필요한 플러그인 표면 | 제거하거나 SQLite 경로 picker에 배선 |
| 14 | INFO | `crates/core/src/config.rs:34-36,51`, `privacy.rs:85` | logs/ 디렉토리 생성만 되고 파일 로거 없음(tracing→stdout만, main.rs:31-36). `redact_for_log` 고아 → 파일 로깅 추가 시 redaction 가드레일 부재. tracing 현재 출력은 테이블/스키마명뿐(table_scan.rs:47,183), `sqlx=warn`(main.rs:34)이 쿼리 로그 억제 — URL/비밀번호 로깅은 발견되지 않음 | 파일 로깅 도입 시 `redact_for_log` 필수 배선 |
| 15 | INFO | `crates/core/src/db/connection.rs:190-208`, `:254,272` | `masked_display`는 "credential-free" 주석과 달리 **username을 노출**(username@host:port/db). `test_connection` 에러는 `{e:#}` 체인을 UI error-box(ConnectionView.svelte:111)·CLI stderr로 전달 — sqlx 인증 에러는 통상 비밀번호 미포함(사용자명 가능)하나 체계적 redaction 없음 | 주석 수정 또는 username 마스킹, 에러에 redact_for_log 적용 |
| 16 | INFO | `crates/core/src/scan/mod.rs:332`, `main.rs:316-321` | run_id가 `run-{timestamp_millis}`로 예측 가능(메모리 HashMap 키 전용이라 실질 위협 낮음). `scans` 맵이终身 누적 — 장기 실행 시 메모리 증가(손상 아님) | uuid 사용 + 완료 run 정리 |

## GOOD (잘 된 점)

1. **SQL 인젝션 방어 철저히**: `quote_ident`이 dialect별 이중 quoteescape(connection.rs:60-65), `validate_ident`가 제어문자·quote·백슬래시 거부(connection.rs:83-94), 모든 동적 SQL은 카탈로그 유 도_identifier만 조합 + 값은 전부 bind parameter(stream.rs:200-215,223-228; metadata.rs:81-84,185-190). `AssertSqlSafe` 사용처에도 주석 근거 존재. 미이스케이프 보간 **발견되지 않음**.
2. **커넥션 URL percent-인코딩**: username/password/host/database 전부 RFC3986 unreserved 외 인코딩(connection.rs:169-183, 211-222) — 비밀번호 내 `@:/` 구분자 인젝션 차단.
3. **dev-mock 이중 게이트**: `!hasTauri && import.meta.env.DEV`dynamic import(main.ts:10-15) + 빌드 후 sentinel/chunk명 스캔으로 dist 유출을 mechanical 차단(check-no-mock.mjs, package.json:8 `build`에 체인). `store.devMock`은 main.ts:14 외 설정처 없음 — 다른 dev 경로 없음.
4. **원본 셀 값의 결과物 persist 부재**: `RawCell/RawRow`가 Serialize 미파생(stream.rs:16,43-49), findings에 셀 값 미포함, runs/ 쓰기 코드 없음 — 디스크에 PII가 남는 경로가 현재 존재하지 않음( disk 유출 관점에서反而是 안전).
5. **의존성 위생**: sqlx/reqwest default-features off + rustls-tls(Cargo.toml:27,30), AI 추론(ort rc.15, llama-cpp-2)은 optional feature로 default off(core/Cargo.toml:37-41), regex 크레이트는线性 시간(커스텀 규칙 ReDoS 불가), ci.yml에 시크릿 없음.

## 정식 릴리즈 차단 항목만 추리면

1. **privacy.rs 배선 완료 또는 프라이버시 주장 철회** — README:37,92·tauri.conf longDescription의 "마스킹+fingerprint만" 주장은 현재 코드로 거짓(#1,#2). v1.0 정의(ROADMAP:33)가 이걸 게이트로 명시.
2. **결과물 raw PII 제거** — `row_key`(키 컬럼 원본)와 `MetaRisk.comment`를 마스킹/fingerprint로 치환(#3).
3. **비밀번호 평문 최소_hardening** — connections.json 0600 + CLI `--json` 출력에서 password 제거(필수), OS keychain은 명시적 미지원 고지(#4).
4. **릴리즈 아티팩트 서명** — macOS 공증 + Windows 서명, sha256 체크섬 자산, (권장) provenance attestation, 액션 SHA 핀(#5).
5. **모델 다운로드 입력 정제** — `files`/`repo`의 path traversal 차단 + 크기 상한(#6,#7). 서명 검증보다 sanitization이 먼저.
6. **명시적 CSP 설정** — `csp:null`解除, 비용 대비 방어심 layer 복원(#8).

(참고: SQLite `mode=ro`(#9)와 atomic-write tmp 경합(#10)은 즉시 수정 권장이나 블로커에는 포함하지 않았습니다 — 로컬 데스크톱 위협 모델에서 손상 확률·영향 낮음.)