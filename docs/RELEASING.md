# 릴리즈 검증 절차 (RELEASING)

piiscan 공식 배포물(github.com/gomin90/piiscan releases)을 받았습니다.
이 문서는 **무결성 검증**과 **미서명 아티팩트 허용 절차**를 설명합니다.

## 1. 체크섬 검증 (필수)

릴리즈 페이지에 `SHA256SUMS.txt`가 첨부되어 있습니다 (release.yml의 checksum job이 자동 생성).

```sh
# macOS / Linux
sha256sum -c SHA256SUMS.txt        # Linux
shasum -a 256 -c SHA256SUMS.txt    # macOS

# Windows (PowerShell)
Get-FileHash <파일> -Algorithm SHA256   # SHA256SUMS.txt 값과 대조
```

모든 줄이 `OK`이면 자산이 빌드 산출物과 정확히 일치합니다.
한 줄이라도 실패하면 그 파일은 사용 금지(재다운로드 후 재검증, 그래도 실패면 이슈 리포트).

## 2. 서명 상태 (v0.8.x 기준)

| 플랫폼 | 상태 | consequence |
|---|---|---|
| macOS | **미서명·미공증** | Gatekeeper: 우클릭 → 열기, 또는 `xattr -dr com.apple.quarantine /Applications/piiscan.app` |
| Windows | **미서명** | SmartScreen: "추가 정보" → "실행" |
| Linux | 해당 없음 (AppImage/tar는 서명 관행 없음) | — |

의도된 결정입니다(개발자 계정/서명 인증서 비용 게이트 — RELEASE-SECURITY-PLAN.md §Phase 3).
서명이 도입되면 이 표가 교체되고 체크섬 검증은 그대로 유지됩니다.

## 3. 서명을 신뢰할 수 없는 경우: 소스 빌드

공식 자산 대신 직접 빌드하면 공급망 검증이 빌드 재현으로 대체됩니다:

```sh
git tag   # 검증할 태그 확인 (예: v0.8.1)
git checkout v0.8.1
# CI와 동일 절차: .github/workflows/release.yml 참고
cd ui && npm ci && npm run build && cd ..
cargo build --release -p piiscan-app
# 번들: target/release/bundle/…
```

CI 산출物과 로컬 빌드가 동일 소스·동일 워크플로에서 나오므로, 체크섬 대안이 필요하면
이 절차의 산출물 해시를 비교할 수 있습니다.

## 4. 릴리즈 체크리스트 (메인테이너)

- [ ] CHANGELOG.md 엔트리 + 버전 3곳 동기화 (Cargo.toml workspace / tauri.conf.json / ui/package.json)
- [ ] `npm run build` (dev-mock 유출 가드 포함) 통과
- [ ] `cargo test --workspace` green
- [ ] 태그 푸시 → release.yml 3-OS 매트릭스 green
- [ ] SHA256SUMS.txt 자산 자동 첨부 확인
- [ ] (결정 시) 서명/공증步骤 추가