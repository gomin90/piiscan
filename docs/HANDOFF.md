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

## 다음 작업 (우선순위)
1. **M1** (로드맵 §M1): 
   - `privacy.rs` 미배선 해결 — 결과에 마스킹+fingerprint 적용 (README 주장과 불일치 상태)
   - `merge_findings` dedupe
   - `include_clean` / `resume_from_key` / `estimate_row_count` 배선 또는 제거
   - 오탐 튜닝: client_ip→DOB 0.55, signup_at→DOB 0.80 등
   - PG/MySQL 테스트 하네스 (현재 sqlite e2e만 있음)
2. **M2**: ai-onnx 크레이트 (ORT 세션 + `maybe_ai_review` 실구현)
3. **M5**: 보안 게이트 — 자격증명 평문 JSON 저장 → OS keychain, CSP复活, `withGlobalTauri` 축소

## 로컬 환경 메모
- cargo: `$HOME/.cargo/bin/cargo` (PATH에 직접 넣어서 사용)
- GUI 로컬 실행: `cd ui && npm run dev` (port 1420) + Tauri mock 주입 필요
- Splash 서브에이전트: `127.0.0.1:8000` (로컬), 다운 시 Strata 폴백