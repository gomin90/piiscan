# piiscan v1.0 로드맵

기준일: 2026-12-21. v0.1.0 (rust-rewrite 브랜치) 상태에서 v1.0까지의 경로 정의.
근거: 전 코드 정찰(Splash 서브에이전트) + 당일 목업 실행(CLI 스캔, GUI 목업 IPC).

> 2026-12-30 현황 보정: `main`은 Rust 재작성이며 v0.8.2 후보를 준비 중이다. 현재 AI 2차 판정은 ONNX/GGUF 추론이 아니라 `ai/heuristic.rs`의 컬럼 메타데이터 휴리스틱이다. M2/M3 런타임은 아직 미구현이며, 아래 §3의 "AI 추론" 갭은 계속 유효하다.
>
> 최종 제품 범위와 완료 게이트는 [V1.0-FINAL-PLAN.md](V1.0-FINAL-PLAN.md)를 따른다.

## 0. 현재 상태 요약

- 저장소 구조: `origin/main` = legacy Python 프로젝트(v0.7.x, 41커밋, LICENSE/번들 포함).
  Rust 재작성은 `origin/rust-rewrite` 브랜치(무관 히스토리, 5커밋).
- 검증 완료(당일 실행): SQLite 연결/테스트, meta 스캔(8개 메타 리스크),
  full 스캔(7행/49 findings — 아래 M0 수정 후), 모델 카탈로그, 설정,
  GUI 셸+스캔 흐름+결과 뷰(브라우저 + 목업 IPC로 검증).
- 미검증: Tauri 네이티브 윈도우 엔투엔드, PostgreSQL/MySQL 실서버, PG/MySQL 스캔.

## 1. M0 — 당일 발견·수신 (완료, c2a1f21)

- **P0 결함**: sqlx `Any` 드라이버가 선언 타입 `DATETIME`/`TIMESTAMP` 컬럼을
  디코딩하지 못함(`Error::ColumnDecode`) → datetime 컬럼을 포함한 모든 테이블의
  full 스캔 실패(`stream: keyset fetch failed`).
- **수신**: 스트리밍 SELECT의 모든 컬럼을 텍스트로 CAST(`DbKind::cast_text`,
  MySQL은 `CAST(.. AS CHAR)`). 규칙 엔진이 어차피 텍스트로 소비하므로 의미 불변.
- 회귀 테스트 추가(DATETIME/TIMESTAMP 컬럼 + 배치 3의 다중 키셋 배치),
  테이블 에러에 anyhow 전 체인(`{e:#}`) 노출.
- 남은 정밀도 문제(목업에서 관측, M1 대상):
  - `client_ip` 192.168.0.23 → date_of_birth (0.55, short_date) 오탐
  - `signup_at` → date_of_birth (0.80, full_date) + bank shape (0.45) 오탐
  - `phone` → bank_account_number (0.45, shape) 중복 hits

## 2. v1.0 정의(제안)

> 단일 인스톨러로 설치해 PG/MySQL/SQLite에 직접 연결해 스캔하고,
> 규칙 엔진(권위·오프라인) + 선택 AI 2차 판정이 동작하며,
> 프라이버시 원칙(마스킹+fingerprint, 로컬 추론)이 코드와 문서로 보증되고,
> 3개 DB 엔진 모두 테스트되며, macOS/Windows/Linux 인스톨러 + CI + 라이선스가
> 확정된 릴리스. GUI(비개발자)와 CLI(자동화)가 동일 코어 파이프라인을 사용.

## 3. 갭 인벤토리 (정찰 결과)

| 영역 | 현재 | 갭 |
|------|------|----|
| AI 추론 | `ai/prompt.rs`(JEVS 프롬프트 생성/파싱)만 존재 | 런타임 부재: feature `ai-llama`/`ai-onnx` 미정의, `maybe_ai_review` 미배선 |
| privacy.rs | 고아 코드 | 마스킹/fingerprint가 결과 경로에 미배선 → README 주장과 불일치 |
| 커스텀 규칙 | `rules/custom.rs`(코어) 존재 | UI·Tauri 커맨드 없음 |
| runs/ 영속화 | 없음 | 결과 JSON 저장·이력 뷰 없음 |
| resume_from_key | 구현됨 | 파이프라인에서 호출 안 함(미배선) |
| estimate_row_count | 데드 코드 | explorer `row_estimate` 항상 None |
| include_clean | 옵션만 존재 | 소비처 없음 |
| merge_findings | 주석만 | dedupe 미실현 |
| 자격증명 | 평문 JSON(connection.rs) | OS keychain 미통합 — 보안 도구의 최대 약점 |
| 패키징 | `bundle.active=false`, 아이콘 빈 배열, CSP null, withGlobalTauri true | 인스톨러 미검증 |
| CI/라이선스 | `.github` 없음, LICENSE 파일 없음 | Cargo.toml MIT vs README "미정" 모순 |
| 테스트 | 단위 26 + sqlite e2e 2(당일 추가) | PG/MySQL 0, UI 0 |

## 4. 마일스톤 (의존순)

- **M0 ✅** DATETIME 캐스트 수정 + 회귀 테스트 + 에러 체인 (c2a1f21).
- **M1 파이프라인 위생·정밀도**: privacy.rs 배선(결과에 마스킹 preview+fingerprint),
  merge_findings dedupe, include_clean 소비 또는 제거, resume 배선 또는 제거,
  estimate_row_count 연결, 오탐 튜닝(IP 규칙 우선, datetime 컬럼 컨텍스트),
  PG/MySQL docker 테스트 하네스.
- **M2 `ai-onnx`**: ort 세션 + 토크나이저 + 라벨→PiiType 매핑, `maybe_ai_review`
  실구현, 카탈로그 ONNX 2종으로 검증. (ONNX가 GGUF보다 단순해 선행)
- **M3 `ai-llama`**: llama-cpp-2 + prompt.rs 배선, AI 리뷰 E2E(mock judge trait).
  CLI `--ai`/GUI ai_review 실동작 증명. → **v0.2 릴리스**.
- **M4 커스텀 규칙 UI + 리포트 export**: rules 커맨드 4개 + Rules 뷰(정규식 실시간
  검증), `runs/<run_id>.json` 영속화, JSON/CSV export, CLI `scan --out`. → **v0.2 완료**.
- **M5 보안·신뢰성 게이트**: keychain(keyring/stronghold) + 평문 마이그레이션,
  CSP复活, withGlobalTauri 축소, cargo audit/deny, 구조화 에러(thiserror),
  스캔 태스크 panic → ScanStatus::Failed 전환.
- **M6 릴리스 엔지니어링**: CI(fmt/clippy/test/피처 빌드), tauri bundle(아이콘+active),
  LICENSE 확정, CHANGELOG, README 로드맵 갱신. *(2026-12-21 진행: ci.yml/release.yml,
  bundle active + 아이콘 세트, MIT LICENSE, CHANGELOG, README — v0.8.0 태그로 릴리스 파이프라인 검증. 서명·공증/QA 매트릭스 잔여.)*
- **M7 v1.0.0**: 버전 bump(workspace+tauri.conf.json), 태그, QA 매트릭스
  (3 DB × 3 OS). 선택: updater, 자동 resume 배선, MSSQL 범위外 공식 문서화.

리스크: `ort`(rc 핀)·`llama-cpp-2`(0.x) 상류 breakingchange — 반드시 피처 뒤에만,
빌드 실패 시 규칙 엔진 단독 동작 불변식을 M3 E2E로 고정.

## 5. 브랜치·버전 전략 — 결정 완료 (2026-12-21)

- 옵션 A 실행: Rust 재작성을 `main`으로 승격(force-push). legacy Python 히스토리는
  `legacy-py` 브랜치(31752dd)와 기존 태그(v0.3.0…v0.7.1)로 보존. `dev/pii-policy-accuracy`는 legacy 계열로 유지.
- 버전 번호계승 실행: 재작성 자체 버전 0.1.0 → **0.8.0**(legacy v0.7.x 계승).
  §4의 "v0.2" 표기는 계승 기준 **v0.9.0**(M3)으로 읽는다. M7에서 1.0.0.

## 6. 목업 실행 증거 (당일)

- CLI: `conn add/test` → `scan --mode meta`(8 메타 리스크) → `scan --mode full`
  (7행/49 findings, 66ms). 데모 DB: `/tmp/piiscan-demo/demo.db`,
  포터블 홈: `PIISCAN_HOME=/tmp/piiscan-demo/home`.
- GUI: vite dev(1420) + `__TAURI_INTERNALS__` 목업 스크립트
  (`/tmp/piiscan-demo/tauri-mock.init.js`), 데이터는 실제 CLI JSON
  (`/tmp/piiscan-demo/scan-full.json` 등). 스크린샷 5장: `/tmp/piiscan-demo/shots/`.
- 재현: `cd ui && npm run dev` 후 Playwright/DevTools에서 init 스크립트 주입 +
  `ui/public/mock/`에 JSON 3종 배치(스크립트头部 주석 참조).