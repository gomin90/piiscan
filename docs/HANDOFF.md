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

## 로컬 환경 메모
- cargo: `$HOME/.cargo/bin/cargo` (PATH에 직접 넣어서 사용)
- GUI 로컬 실행: `cd ui && npm run dev` (port 1420). **Tauri 없이 브라우저로 열면 dev-mock(`src/lib/dev-mock.ts`)이 자동 설치되어 모든 기능이 클릭 가능** (DEV 전용, 프로덕션 번들 제외). 수동 목업 주입은 불필요해짐
- Splash 서브에이전트: `127.0.0.1:8000` (로컬), 다운 시 Strata 폴백