# piiscan 정식 릴리즈(v1.0) 보안 플랜

> 작성: 2026-12-21 · 현황: v0.8.1 릴리즈 완료(GitHub Release 6자산) · 방법: 코디네이터 직접 검증(file:line) + Splash 코드 감사(병합 표시) + 기능 레벨 리뷰(Gemini — §5)

## 0. 요약 (TL;DR)

**정식 릴리즈 차단 항목 5개:**
1. `row_key`(키 컬럼 원값)가 스캔 결과/runs JSON에 평문 저장 — privacy.rs 미배선(M1 잔여)
2. 커넥션 비밀번호 평문 JSON 저장 — OS keychain 필요(M5)
3. `csp: null` + `withGlobalTauri: true` — 웹뷰 공격면(M5)
4. 모델 다운로드 `dir.join(f)` 경로 세니티제이션 없음 — 웹뷰 장악 시 디스크 임의 쓰기
5. 릴리즈 아티팩트 서명/체크섬/provenance 없음 — "정식" 배포의 기본 신뢰

나머지는 권장/참고 또는 마일스톤(M1/M2/M5) 항목. 상세 §2~§3.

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
- 현재: 비밀번호 평문 JSON (`db/connection.rs:319-324` `write_json_atomic(path, self)`). URL 조립 인코딩 ✓ (`connection.rs:170-179`). `masked_display()` 비밀번호 제외 ✓ (`connection.rs:190+`). tracing 유출 0건(grep 검증).
- **필수(B2)**: keychain 이관(M5) 또는 최소한 파일 0600 + README 평문 고지. **의사결정 필요**.

### 2) 스키마 탐색기
- 메타데이터 읽기 전용. 식별자 quoting+이스케이프 ✓ (`connection.rs:62-63`). 요구: 없음.

### 3) 스캔 — 핵심 갭
- `privacy.rs` 결과 파이프라인 **미배선** — 유일한 호출은 truncate (`db/stream.rs:246`). `keep_detail_samples`(config.rs:84-85, 주석 "masked")는 **수집 코드 부재**(설정만). `row_key` = 키 컬럼 **원값**이 `LocatedFinding.row_key`(scan/mod.rs:53)·stream.rs:235-262 거쳐 결과/runs/UI 노출.
- **필수(B1, M1)**: privacy 배선(row_key mask+fingerprint, samples 마스킹 또는 제거, merge_findings dedupe). README 주장("마스킹된 결과와 fingerprint만 저장")이 현재 **거짓** — 릴리즈 전 truth화 필수.

### 4) 모델 관리
- sha256 계산·저장만, known-good 대조 없음 (models/mod.rs:175-186). 임의 repo 다운로드 UI 고지 없음. **`dir.join(f)` 세니티제이션 없음** (models/mod.rs:168) — 웹뷰 장악 시 `["../../../.zshrc"]` 등으로 models 밖 쓰기 가능(B3와 결합 amplification).
- **필수(B4, 저렴)**: `..`/절대경로 거부 + 정규화 후 `dir` 하위 검사.
- **권장(R2, M2 전)**: 카탈로그 known-good pin 대조 + 임의 repo 경고 문구.

### 5) 설정
- 로컬 저장만. 요구: 없음.

### 6) 결과 뷰 / export
- `Finding` 구조에 **원값 필드 없음** (`rules/types.rs:139-148`: pii_type/confidence/source/detail/span) ✓ — 원본 셀 값이 결과에 안 실리는 구조. 그러나 JSON export의 `row_key` 원값 → B1 수정으로 자동 해소.

### 7) 저장소 (앱 데이터 디렉토리)
- connections/models/runs/logs. 원자적 쓰기 ✓(`write_json_atomic`). 파일 권한 미지정(umask 의존).
- **권장(R3)**: 생성 시 0600 강제(Unix).

### 8) 네트워크
- HF API만 외부, TLS rustls ✓, 텔레메트리 0 ✓(주장 truth). 릴리즈 노트에 "외부 통신 = HF 다운로드뿐" 명시 권장.

### 9) 배포 파이프라인
- release.yml: 3-OS 빌드 + Release 업로드. **SHA256SUMS 없음, 서명 없음(macOS 공증/Windows 서명), attestations 없음**(workflow grep: checksum/sign/notar/cert 0건).
- **필수(B5)**: ① SHA256SUMS 자산 첨부 ② `actions/attest-build-provenance` ③ 서명 의사결정(Developer ID+공증 / Windows 서명 vs 미서명+검증 절차 문서화). 미서시면 Gatekeeper/SmartScreen 우회 절차 릴리즈 노트 필수.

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

**Splash 코드 감사 결과**: (병합 대기 — 완료 시 보강)

## 4. 실행 순서 (정식 릴리즈 게이트)

- **Phase 0 (즉시, 차기 패스)**: B4 traversal guard + B5 SHA256SUMS/attestations + R3 파일 권한. 디자인 불요, 반나절 규모.
- **Phase 1 (M1)**: B1 privacy 배선(row_key/sample mask+fingerprint, merge dedupe) + R1. → README 주장 truth화.
- **Phase 2 (M5)**: B2 keychain + B3 CSP/withGlobalTauri off(global 미사용 확인済み, 즉시 가능) + R2 pin.
- **Phase 3 (서명 결정)**: B5 서명 부분 — Developer ID+공증 / Windows 서명 비용 vs "미서명+검증 절차 문서화". **사용자 결정 게이트**.
- **v1.0.0 태그 게이트**: Phase 0~2 완료 + 서명 결정 문서화 + CI green. AI 2차 판정(M2) 미구현은 릴리즈 노트에 명시 필수.

## 5. Gemini(phantom) 기능 레벨 리뷰 상태

- 기능 설명(소스 미포함, model-role 규칙 준수)을 phantom(Gemini 기반, 게이트웨이 quota) 에이전트에 전달했으나 **인증 실패**: `Unauthorized: re-authenticate your Cline account`.
- Cline 계정 재인증 후 동일 태스크 재실행 → 결과 §2/§3 병합. (사용자 조치 필요)

## 6. 이미 완료된 릴리즈 위생

- 목업 유출 가드(`check:no-mock` — 빌드 자동 실패), dev-mock은 DEV+무-Tauri 게이트 뒤 dynamic import.
- CI(fmt/clippy/test/build) + 태그 릴리즈 워크플로 성공 이력(v0.8.0/0.8.1).
- SQL 식별자 quoting, URL 자격증명 인코딩, 원자적 쓰기, tracing 유출 0, 텔레메트리 0, Svelte 자동 이스케이프, Finding 원값 필드 부재.