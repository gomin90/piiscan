# piiscan 정식 릴리즈(v1.0) 보안 플랜

> 작성: 2026-12-21 · 현황: v0.8.1 릴리즈 완료(GitHub Release 6자산) · 방법: 코디네이터 직접 검증(file:line) + Splash 코드 감사(병합 표시) + 기능 레벨 리뷰(Gemini — §5)

## 0. 요약 (TL;DR)

**정식 릴리즈 차단 항목 5개:**
1. `row_key`(키 컬럼 원값) + `MetaRisk.comment`(컬럼 코멘트 원문)가 스캔 결과/UI에 평문 — privacy.rs 미배선(M1 잔여)
2. 커넥션 비밀번호 평문 JSON 저장 + **CLI `--json` stdout 유출** — 최소 0600+DTO 제거, OS keychain(M5)
3. `csp: null` + `withGlobalTauri: true` — 웹뷰 공격면(M5)
4. 모델 다운로드 `dir.join(f)` 경로 세니티제이션 없음 — 웹뷰 장악 시 디스크 임의 쓰기
5. 릴리즈 아티팩트 서명/체크섬/provenance 없음 — "정식" 배포의 기본 신뢰

나머지는 권장/참고 또는 마일스톤(M1/M2/M5) 항목. 상세 §2~§3. Splash 독립 감사 16건 전부 병합(§3 S표, 전문 `docs/SECURITY-AUDIT-SPLASH.md`).

## 1. 위협 모델 (로컬 데스크톱 앱)

| 공격자 | 경로 | 대응 상태 |
|---|---|---|
| 로컬 디스크 읽는 자(공유 PC/백업) | connections.json 평문, runs JSON의 row_key | **미대응 (B1/B2)** |
| 악의적 DB 콘텐츠/서버 | 스캔 대상 셀 값 → 결과/UI/로그 | Finding에 원값 필드 없음 ✓, row_key 원값 ✗ |
| HF 공급망 | 모델 파일 다운로드 | sha256 계산만, known-good 대조 없음 (R2) |
| 웹뷰 XSS → IPC | DB 값 렌더링 + IPC 21개 커맨드 | Svelte 이스케이프 ✓, `{@html}` 0 ✓, CSP 부재로 방어선 얇음 (B3) |
| 릴리즈 아티팩트 변조 | 미서명 바이너리 | **미대응 (B5)** |

해당 없음: 원격 서버 공격(서버 없음), 멀티유저 세션.

## 2. 기능별 분석

### 1) 커넥션 관리
- 현재: 비밀번호 평문 JSON (`db/connection.rs:319-324` `write_json_atomic(path, self)`), **파일 권한 미강제(umask 의존)**. URL 조립 인코딩 ✓ (`connection.rs:170-179`). `masked_display()` 비밀번호 제외하나 **username 노출**(`connection.rs:190+`, S8). tracing 유출 0건(grep 검증).
- **CLI stdout 유출(S2)**: `piiscan-cli conn add/list --json`이 비밀번호 포함 전체 ConnectionConfig를 stdout 출력(`cli/main.rs:207,216`) — CI/터미널에 평문 잔존. **필수: DTO password 제거**.
- **IPC 노출(S6)**: `connections_list`가 password 포함 설정을 웹뷰로 전송 — UI엔 표시·편집 플로우가 없는데 표면만 넓음(`main.rs:89-91`). 목록 DTO에서 password 제외.
- **풀 잔존(S7)**: 삭제/수정 시 `drop_pool` 미호출(`connection.rs:279-310`) — 자격증명 풀이 메모리 잔존 + 수정 자격증명으로 재연결 실패(기능 버그 겸보안).
- **필수(B2)**: keychain 이관(M5) 또는 최소한 파일 0600 + README 평문 고지. **의사결정 필요**.

### 2) 스키마 탐색기
- 메타데이터 읽기 전용. 식별자 quoting+이스케이프 ✓ (`connection.rs:62-63`).
- **SQLite RW 모드(S3)**: `sqlite://{path}`에 `mode=ro` 미부착(`connection.rs:154`) — 스캐너가 대상 DB를 read-write로 열어 -wal/-shm/journal 생성, 오타 시 빈 DB silent 생성. **SHOULD: read_only 옵션/`?mode=ro`**.

### 3) 스캔 — 핵심 갭
- `privacy.rs` 결과 파이프라인 **미배선** — 유일한 호출은 truncate (`db/stream.rs:246`). `keep_detail_samples`(config.rs:84-85, 주석 "masked")는 **수집 코드 부재**(설정만). `row_key` = 키 컬럼 **원값**이 `LocatedFinding.row_key`(scan/mod.rs:53)·stream.rs:235-262 거쳐 결과/runs/UI 노출.
- **필수(B1, M1)**: privacy 배선(row_key mask+fingerprint, samples 마스킹 또는 제거, merge_findings dedupe). README 주장("마스킹된 결과와 fingerprint만 저장")이 현재 **거짓** — 릴리즈 전 truth화 필수. 단서: **runs/는 디렉토리만 생성되고 쓰기 코드 전무**(S1) — "결과 저장" 기능 자체가 미구현이라 주장이 이중 거짓.
- **컬럼 코멘트 원문(S3→B1 계열)**: `MetaRisk.comment`가 DB 컬럼 코멘트 원문을 UI에 그대로 렌더(`scan/meta_scan.rs:41` → `ResultView.svelte:102`) — 코멘트에 PII면 직접 노출. **필수: 마스킹 또는 옵션화**.

### 4) 모델 관리
- sha256 계산·저장만, known-good 대조 없음 (models/mod.rs:175-186). 임의 repo 다운로드 UI 고지 없음. **`dir.join(f)` 세니티제이션 없음** (models/mod.rs:168) — 웹뷰 장악 시 `["../../../.zshrc"]` 등으로 models 밖 쓰기 가능(B3와 결합 amplification).
- **필수(B4, 저렴)**: `..`/절대경로 거부 + 정규화 후 `dir` 하위 검사. Windows 백슬래시 잔존(`repo`→key가 `/`만 치환, `models/mod.rs:145`)·HF URL 조립 미인코딩(`hub.rs:110`)도 세니티제이션 범위 포함(S5).
- **권장(R2, M2 전)**: 카탈로그 known-good pin 대조 + 임의 repo 경고 문구. `verify()`는 **TOFU**(파일 vs 자기 manifest, `models/mod.rs:219`) — 다운로드 진본성 미보장. 크기/개수 상한 없음 → 임의 repo로 디스크 포화 가능. **SHOULD: 크기 상한**(S5).

### 5) 설정
- 로컬 저장만. 요구: 없음.

### 6) 결과 뷰 / export
- `Finding` 구조에 **원값 필드 없음** (`rules/types.rs:139-148`: pii_type/confidence/source/detail/span) ✓ — 원본 셀 값이 결과에 안 실리는 구조. 그러나 JSON export의 `row_key` 원값 → B1 수정으로 자동 해소.

### 7) 저장소 (앱 데이터 디렉토리)
- connections/models/runs/logs. 원자적 쓰기 ✓(`write_json_atomic`). 파일 권한 미지정(umask 의존).
- **권장(R3)**: 생성 시 0600 강제(Unix).
- **SHOULD(S4)**: tmp 파일명 고정(`path.with_extension("tmp")`) → GUI+CLI 동시 save 시 같은 tmp에交错 write 후 rename → 손상 + 무잠금 load→save lost update. tmp명 unique화(pid+uuid).

### 8) 네트워크
- HF API만 외부, TLS rustls ✓, 텔레메트리 0 ✓(주장 truth). 릴리즈 노트에 "외부 통신 = HF 다운로드뿐" 명시 권장.

### 9) 배포 파이프라인
- release.yml: 3-OS 빌드 + Release 업로드. **SHA256SUMS 없음, 서명 없음(macOS 공증/Windows 서명), attestations 없음**(workflow grep: checksum/sign/notar/cert 0건).
- **필수(B5)**: ① SHA256SUMS 자산 첨부 ② `actions/attest-build-provenance` ③ 서명 의사결정(Developer ID+공증 / Windows 서명 vs 미서명+검증 절차 문서화). 미서시면 Gatekeeper/SmartScreen 우회 절차 릴리즈 노트 필수. ④ **액션 SHA 핀**(`tauri-apps/tauri-action@v0` 가변 태그, `release.yml:38-47` — 공급망, S5 계열).

### 10) 웹뷰/IPC 보안
- `csp: null`(tauri.conf.json:26) + `withGlobalTauri: true`(:12). IPC 21커맨드(main.rs). Svelte 자동 이스케이프 ✓, `{@html}` 0 ✓.
- **필수(B3, M5)**: CSP复活(`default-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; connect-src ipc: http://ipc.localhost` 수준에서 시작). `withGlobalTauri: false` — **ui 코드가 `window.__TAURI__` 전역을 미사용 확인**(grep 0건, `__TAURI_INTERNALS__`는 탐지/목업 전용) → 즉시 off 가능.

## 3. Findings 표 (직접 검증분)

| # | 심각도 | 위치 | 내용 | 수정 |
|---|---|---|---|---|
| B1 | RELEASE-BLOCKER | stream.rs:235-262, scan/mod.rs:53 | row_key 원값 PII가 결과/runs에 평문 | privacy 배선: mask+fingerprint (M1) |
| B2 | RELEASE-BLOCKER | connection.rs:319-324 | 비밀번호 평문 JSON | keychain(M5) 또는 0600+고지 |
| B3 | RELEASE-BLOCKER | tauri.conf.json:12,26 | CSP 없음 + global 전역 노출 | CSP复活 + withGlobalTauri off (M5) |
| B4 | RELEASE-BLOCKER | models/mod.rs:168 | join 미검증 → traversal | `..`/절대경로 거부 + 하위 검사 |
| B5 | RELEASE-BLOCKER | release.yml | 서명/체크섬/provenance 없음 | SHA256SUMS + attestations + 서명 결정 |
| R1 | RECOMMENDED | config.rs:84-85 | keep_detail_samples 미배선(주석 불일치) | 배선 또는 제거 (M1) |
| R2 | RECOMMENDED | models/mod.rs:175-186 | sha256 known-good 대조 없음 | pin 대조 (M2 전) |
| R3 | RECOMMENDED | config/AppPaths | 데이터 파일 권한 미강제 | 0600 |
| R4 | RECOMMENDED | ModelsView 검색 행 | 임의 repo 다운로드 경고 없음 | UI 경고 + license 표시 |
| I1 | INFO | — | `{@html}` 0, 로그 유출 0, SQL quoting, URL encoding, atomic write, 무텔레메트리 | 유지 |
| I2 | INFO | 전체 | clippy 1.100 신규 린트 15건(기존 코드) | `-D` 게이트 전 정리 |

**Splash 독립 감사**(전문: `docs/SECURITY-AUDIT-SPLASH.md`, 16 findings): B1~B5 재확인 + 신규 병합분:

| # | 심각도 | 위치 | 내용 |
|---|---|---|---|
| S1 | RELEASE-BLOCKER | README:37,92 + tauri.conf longDescription | 거짓 프라이버시 주장 + runs/ 쓰기 코드 전무 (B1 계열 — 문구 truth화 필수) |
| S2 | RELEASE-BLOCKER | cli/main.rs:207,216 | `conn add/list --json`이 password를 stdout에 출력 (B2 계열) |
| S3 | RECOMMENDED | connection.rs:154 | SQLite RW 모드(mode=ro 결여) — 대상 DB에 journal/wal 생성 가능 |
| S4 | RECOMMENDED | config.rs:130-133 | atomic write tmp명 고정 경합 + lost update |
| S5 | RECOMMENDED | models/mod.rs:145,164-174, hub.rs:110 | repo key 백슬래시, URL 미인코딩, 크기 상한 부재 (B4/R2 계열) |
| S6 | INFO | main.rs:89-91 | connections_list가 password를 웹뷰로 전송(UI 미사용) |
| S7 | INFO | connection.rs:279-310 | 삭제/수정 시 drop_pool 미호출 |
| S8 | INFO | connection.rs:190-208 | masked_display username 노출 + 에러 체인 미redaction |
| S9 | INFO | main.rs:52 | tauri-plugin-dialog 등록만 되고 미사용 |
| S10 | INFO | privacy.rs:85 + config.rs:34-36 | logs/ 생성만, redact_for_log 고아(파일 로깅 도입 시 가드 필수) |
| S11 | INFO | scan/mod.rs:332 | run_id 예측 가능 + scans 맵 lifetime 누적 |

Splash GOOD: SQL 인젝션 방어(dialect quoting+bind param), URL percent 인코딩, dev-mock 이중 게이트, `RawCell/RawRow` Serialize 아님(디스크에 PII 경로 현재 없음), 의존성 위생(default-features off·rustls·AI optional·ci 시크릿 없음).

## 4. 실행 순서 (정식 릴리즈 게이트)

- **Phase 0 (즉시, 차기 패스)**: B4 traversal guard + B5 SHA256SUMS/attestations/액션 핀 + R3 파일 권한 + **S2 CLI password 제거 + S3 SQLite ro + S4 tmp unique화** (전부 저비용). 디자인 불요, 반나절 규모.
  - **진행 (2026-12-21, 병렬 개발)**: ✅ B5 ①SHA256SUMS job + ④액션 SHA 핀 (release.yml; ②attestation은 tauri-action이 release 직접 업로드라 불가 — 주석+Phase 3 이연 문서화) · ✅ AI UI v1.0 게이트(ScanView ai_review 체크박스·SettingsView AI 카드 fieldset disabled·ModelsView 지정 버튼 disabled, i18n `ai_not_supported`). 🔶 B4/S2/S3/S4/R3 → strata-A 워커 · 🔶 Phase 1 항목(B1/comment/R1/S1) → strata-B 워커 (진행 결과 §7에 기록).
- **Phase 1 (M1)**: B1 privacy 배선(row_key/sample mask+fingerprint, merge dedupe, **MetaRisk.comment 마스킹**) + R1 + **S1 README/longDescription truth화**. → 프라이버시 주장 truth화.
- **Phase 2 (M5)**: B2 keychain + B3 CSP/withGlobalTauri off(global 미사용 확인済み, 즉시 가능) + R2 pin.
- **Phase 3 (서명 결정)**: B5 서명 부분 — Developer ID+공증 / Windows 서명 비용 vs "미서명+검증 절차 문서화". **사용자 결정 게이트**.
- **v1.0.0 태그 게이트**: Phase 0~2 완료 + 서명 결정 문서화 + CI green. AI 2차 판정(M2) 미구현은 릴리즈 노트에 명시 필수.

## 5. Gemini 4 Neon 기능 레벨 리뷰 (완료 2026-12-21)

- 초기 phantom(게이트웨이) 인증 실패는 사용자 지시로 **직결 프로바이더**(`providerId: gemini`, `modelId: gemini-4-neon`) 호출로 해소 — 소스 미포함, 기능 설명 10개만 전달. 전문: `docs/RELEASE-FEATURE-REVIEW-NEON.md`.
- **판정: 현 상태 그대로는 불가, 아래 6조건 충족 시 공개 배포**: ① 키체인+권한(0700/0600/ACL)+난수 tmp 원자적 쓰기 ② path traversal 수정 + 미구현 AI UI(Judge LLM/모델 지정/AI 토글) v1.0 비활성화 ③ privacy 배선 + 보존 한도 실제 연동 ④ withGlobalTauri off + 엄격 CSP ⑤ SHA256SUMS + attestation + 공증/서명 ⑥ 스캔 취소·읽기 전용·타임아웃 + 실행 이력 삭제.
- **Neon MUST 중 §2/§3에 없던 신규**: 스캔 취소/쿼리 타임아웃/읽기 전용 강제(#3), 미구현 AI review/AI 토글 v1.0 UI 숨김(#3·4·5), 탐색기 에러 격리+시스템 스키마 제외(#2), HF 타임아웃·응답 크기 상한·오프라인 스캔 독립(#8), findings 대량 페이지네이션(#6), CSV 내보내기 시 수식 인젝션 방어(#6 SHOULD), TLS/sslmode 옵션(#1 SHOULD), SBOM + cargo-audit/npm audit CI 게이트(#9 SHOULD).
- **독립 감사·코디네이터 플랜과 합의**: Neon top5 = §4 Phase 0~3 순서(자격증명/저장소 → traversal+미구현 정리 → privacy 배선 → 웹뷰/IPC → 릴리즈 신뢰)와 동일 계열.
- **차이吸收**: Neon이 "미구현 AI UI 숨김"을 MUST로 규정 → v1.0 게이트로 채택(스캔 뷰 `ai_review` 체크박스·설정 AI 토글·모델 지정 버튼은 v1.0에서 비활성/숨김, M2에서 재노출).

## 6. 이미 완료된 릴리즈 위생

- 목업 유출 가드(`check:no-mock` — 빌드 자동 실패), dev-mock은 DEV+무-Tauri 게이트 뒤 dynamic import.
- CI(fmt/clippy/test/build) + 태그 릴리즈 워크플로 성공 이력(v0.8.0/0.8.1).
- SQL 식별자 quoting, URL 자격증명 인코딩, 원자적 쓰기, tracing 유출 0, 텔레메트리 0, Svelte 자동 이스케이프, Finding 원값 필드 부재.

## 7. 병렬 개발 로그 (2026-12-21, strata 워커 2 + 코디네이터)

| 워커 | 범위 | 상태 |
|---|---|---|
| 코디네이터 | release.yml SHA 핀+SHA256SUMS job, AI UI v1.0 게이트(3뷰), i18n | ✅ 완료(svelte-check 0 err, build+mock 가드 통과) |
| strata-A | B4 traversal 가드, S2/S6 password 제거(redacted DTO), S3 SQLite ro, S4 tmp unique, R3 0600/0700 + 테스트 | 🔶 진행 |
| strata-B | B1 privacy 배선(row_key fingerprint), comment 마스킹, R1 보존한도 배선, S1 README/longDescription truth화 + 테스트 | ✅ 완료 — `scan/table_scan.rs:196-200`(row_key→`fingerprint`, `masked_preview` 추가), `privacy.rs:112-122`(`sanitize_comment` 200자+redaction)·`meta_scan.rs:41-46`, `scan/mod.rs:220-275`(keep_detail_hits cap + `findings_truncated`), `keep_detail_samples` UI 제거(파이프라인에 샘플 개념 부재 — 이유 문서화), `scan/mod.rs:333-336`(dedupe), README:37,92·longDescription truth화. 테스트 34 passed(retention_cap.rs 신규, scan_sqlite fingerprint 단정, privacy 단위테스트) |
| strata-A | B4 traversal 가드, S2/S6 password 제거(redacted DTO), S3 SQLite ro(옵션 a: to_url 전면+scan_sqlite 픽스처 writable 분리), S4 tmp unique(uuid), R3 0600/0700(모델 하위 포함) + hub.rs:88 인코딩·:116 .part unique + 테스트 | ✅ 완료 — `models/mod.rs:50,63,86,142-156,200,223`(validate_key/validate_repo_rel/resolve_model_path), `hub.rs:54-76`(encode_segments/model_info_url/resolve_url/unique_part_name), `connection.rs:156`(?mode=ro)·`:218,231`(ConnectionSummary), `cli/main.rs:209,218`, `app/main.rs:91-94`, `config.rs:69,154,180-186`. **49 passed/0 failed**(신규 15). deviations 승인: DTO 필드 `username`+`sqlite_path` 포함(GUI round-trip 보존), `retention_cap.rs` 픽스처 writable 분리(ro 호환 필수) |

(완료 시 각 행에 file:line 결과와 cargo test 요약으로 갱신)