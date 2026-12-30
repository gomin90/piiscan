# piiscan

데이터베이스에 저장된 개인정보(PII)를 탐지하는 스캐너. Rust 재작성 버전으로, CSV 파일 분석 없이 **DB 직접 연결**과 **VS Code 스타일 데스크톱 GUI**를 기본으로 한다.

*A PII scanner for databases — a full Rust rewrite that connects directly to PostgreSQL/MySQL/SQLite and ships a VS Code–style desktop GUI instead of CSV analysis.*

---

## 왜 재작성했나

기존 piiscan(legacy)은 Python/Streamlit 기반 CSV 파일 분석기였다. 실제 개인정보는 CSV 내보내가 아니라 데이터베이스 안에 있으므로, 이를 해결하기 위해 완전히 다시 만들었다.

- **DB 직접 연결**: PostgreSQL / MySQL / SQLite에 직접 연결(sqlx)해 스캔한다.
- **GUI가 기본 인터페이스**: 스크립트를 실행하고 로그를 읽는 방식 대신, Tauri 2 + Svelte 5 기반의 VS Code 스타일 데스크톱 앱(액티비티바 / 사이드바 트리 / 에디터 탭 / 출력 패널 / 스테이터스바, VS Code Dark+ 테마)이 기본 조작 수단이다. CLI는 자동화·에어갭 환경용 보조 수단이다.
- **Rust + 리소스 제어**: Rust 워크스페이스와 Tauri 번들로 배포하고, 스트리밍 스캔으로 메모리 부하를 줄인다.

*A rewrite from a Python/Streamlit CSV analyzer into a Rust workspace with direct DB connectivity and a first-class VS Code–style Tauri desktop GUI.*

---

## 주요 기능

### 스캔 2모드

| 모드 | 설명 |
|------|------|
| **Function A — 테이블 전체 스트리밍 스캔** | 키셋(keyset) 페이지네이션으로 테이블을 행 단위로 스트리밍한다(키 컬럼이 없으면 `LIMIT/OFFSET` fallback). 설정 가능한 행 배치, 결정론적 샘플링, 행 상한(max_rows) 지원. 리더 API는 `resume_from_key`를 제공하지만, 현재 스캔 파이프라인의 자동 재개 기능으로 연결되어 있지는 않습니다. |
| **Function B — 메타데이터만 스캔** | 행을 읽지 않고 컬럼명·타입·주석만으로 위험 컬럼 후보를 추정한다. |

### 탐지 2계층

1. **규칙 엔진 (권위 있음, 완전 오프라인)** — 체크섬 기반 규칙으로 주민등록번호, 사업자등록번호, 계좌번호(Luhn), 카드번호, 전화번호, 이메일, 주소, 여권, 운전면허, IP/MAC/UUID, AWS 키 등을 판정하고, 컬럼명 힌트를 함께 사용한다.
2. **메타데이터 2차 검토 (선택)** — 스캔 결과의 검출 항목을 컬럼 메타데이터와 후보 PII 타입으로 다시 확인한다. 결정론적 휴리스틱이며 원본 셀 값이나 다운로드한 모델을 사용하지 않는다. GGUF/ONNX 추론 런타임은 현재 버전에 포함되지 않았다.

### 프라이버시 원칙

1. 기본 결과 DTO, HTML 보고서, 마스킹 CSV(`csv_masked`)에는 마스킹 프리뷰와 솔트 fingerprint를 사용하고, row key는 원값 대신 fingerprint로 저장/전송한다. DB 코멘트는 redaction과 길이 제한 후 표시한다.
2. 2차 검토는 원본 셀 값을 전달하지 않고 컬럼 메타데이터와 후보 PII 타입으로 결정론적 휴리스틱을 실행한다. 다운로드한 모델로 추론하지 않는다.
3. 현재 버전은 모델 추론을 제공하지 않는다. 모델 파일은 다운로드·관리와 SHA-256 기록·검증을 지원한다. `PIISCAN_HOME`으로 포터블 모드도 사용할 수 있다.
4. GUI와 CLI는 현재 OS keychain을 사용하지 않으며, 커넥션 비밀번호는 `connections.json`에 평문으로 저장된다. 화면에는 비밀번호를 제외한 요약을 표시하고, CLI의 `--json` 출력도 비밀번호를 제외한다.
5. HTML 보고서와 마스킹 CSV는 원본 PII/PK를 포함하지 않는다. **원본 PII·PK CSV(`csv`)는 사용자가 명시적으로 요청할 때만** 별도 생성된다. GUI는 저장 대화상자로 경로를 선택하며, 파일은 기존 파일을 덮어쓰지 않고 생성한다. Unix에서는 0600 권한으로 작성한다. `destination`이 없는 기존 IPC 클라이언트는 `runs/` 폴백을 사용할 수 있다.


*Two scan modes (full streaming scan vs. metadata-only), an authoritative offline rule engine plus an optional deterministic metadata second pass. Default results and masked exports use masked previews and fingerprints; an explicit raw PII CSV export is separate. Model inference is not included in this version.*

---

## 추천 모델 카탈로그

앱 내에 내장된 카탈로그이며, Hugging Face 존재가 확인된 모델이다. 현재 버전은 카탈로그 표시와 다운로드·SHA-256 기록·검증을 제공하며, 다운로드한 모델로 추론하지 않는다. GUI의 참고용 RoBERTa 항목은 ONNX 변환이 필요해 다운로드 버튼이 비활성화된다.

| 모델 | 용도 | 포맷 | 라이선스 |
|------|------|------|----------|
| Qwen2.5-0.5B-Instruct Q4_K_M | 향후 판정 LLM 파일 (현재 추론 미지원) | GGUF | Apache-2.0 |
| Qwen2.5-1.5B-Instruct Q4_K_M | 향후 고품질 판정 LLM 파일 (현재 추론 미지원) | GGUF | Apache-2.0 |
| Gemma-3-1B-Instruct Q4_K_M | 향후 판정 LLM 대안 (현재 추론 미지원) | GGUF | Gemma license |
| Korean NER (Electra, ONNX) | 향후 한국어 NER 보조 (현재 추론 미지원) | ONNX | Apache-2.0 |
| Multilingual NER (DistilBERT, ONNX) | 향후 다국어 NER 보조 (현재 추론 미지원) | ONNX | 저장소 라이선스 참고 |
| Korean PII-NER (RoBERTa, KLUE finetune) | 참고 전용 — ONNX 변환 필요 | PyTorch Safetensors | CC-BY-SA-4.0 |

*Built-in catalog of HF-verified model files. Catalog download and SHA-256 recording/verification are available, but model inference is not included; the reference RoBERTa entry requires ONNX conversion.*

---

## 아키텍처

```
┌──────────────────────────────────────────────┐
│  GUI (Tauri 2 window)                        │
│  Svelte 5 + TypeScript + Vite                │
│  VS Code 스타일: 액티비티바 / 사이드바 트리 / │
│  에디터 탭 / 출력 패널 / 스테이터스바        │
└──────────────────┬───────────────────────────┘
                   │ Tauri commands (IPC)
┌──────────────────┴───────────────────────────┐
│  crates/app — Tauri 셸                        │
├──────────────────────────────────────────────┤
│  crates/core — 스캔 파이프라인                │
│                                              │
│  커넥션(sqlx: PG/MySQL/SQLite)               │
│    → Function A: 스트리밍 리더               │
│        (키셋 페이지네이션, 설정 가능 배치)   │
│      Function B: 메타데이터만 분석           │
│    → 규칙 엔진 (체크섬/컬럼 힌트, 오프라인)  │
│    → [선택] 메타데이터 2차 검토               │
│    → 결과 (마스킹 값 + fingerprint JSON)     │
└──────────────────┬───────────────────────────┘
                   │
        ~/.local/share/piiscan (OS별 data dir)
```

CLI(`crates/cli`)는 같은 core 파이프라인을 자동으로 호출하는 보조 인터페이스다.

*A Tauri 2 Svelte frontend talks to the core scan pipeline over Tauri IPC. The optional second pass uses column metadata and candidate types only; normal results carry masked previews and salted fingerprints, and raw cell values are not included in findings. A separate explicit raw PII CSV export is available.*

---

## 빌드 / 실행

요구 사항: **Rust stable**, **Node 20+**. GUI 개발 모드에는 Tauri CLI(`cargo install tauri-cli`)가 추가로 필요합니다.

```bash
# CLI (저장소 루트)
cargo build -p piiscan-cli
cargo run -p piiscan-cli -- --help

# GUI 프론트엔드 (저장소 루트)
cd ui
npm ci
npm run check
npm run build
cd ..

# GUI 앱 (프론트엔드 빌드 후 저장소 루트)
cargo build -p piiscan-app

# GUI 개발 모드 (Tauri CLI 설치 후 crates/app에서 실행)
cd crates/app
cargo tauri dev
```

*Requires Rust stable and Node 20+. Build the CLI with `cargo build -p piiscan-cli`; build the UI with `npm ci`, `npm run check`, and `npm run build`, then build the app with `cargo build -p piiscan-app`. For hot reload, install Tauri CLI and run `cargo tauri dev` from `crates/app`.*

### 버전 확인과 아이콘

- 설정 화면의 **업데이트 확인**은 공식 GitHub Release 메타데이터만 조회하며, 자동 다운로드·설치는 하지 않습니다. 새 버전이 있으면 공식 릴리즈 페이지 링크를 제공합니다.
- 마스코트 아이콘은 `python3 scripts/generate_icon.py`로 재현할 수 있습니다(Pillow 필요).

### 릴리스

- `v*` 태그 푸시 → GitHub Actions(`release.yml`)가 macOS/Ubuntu/Windows에서 Tauri
  번들(app·dmg·msi·nsis·deb·rpm)을 빌드해 GitHub Release에 업로드한다.
  (로컬 `cargo tauri build`는 `crates/app`에서 실행하고, `ui/dist`를 먼저 빌드해야 한다 —
  CI는 이를 별도 스텝으로 수행한다.)
- CI(`ci.yml`): fmt/clippy/test/workspace 빌드 + UI type-check/build.
- 버전 번호는 legacy Python 라인(v0.7.x, `legacy-py` 브랜치)을 계승한다 — CHANGELOG.md 참조.

---

## 데이터 디렉터리

OS별 data dir(Linux: `~/.local/share/piiscan`, macOS: `~/Library/Application Support/piiscan` 등)에 저장된다. `PIISCAN_HOME`으로 포터블 모드를 켤 수 있다.

```
piiscan/
├── models/            다운로드한 모델 파일
├── models.json        설치 모델 매니페스트 (SHA-256 등)
├── runs/              스캔 결과 JSON 영속화 미지원
├── logs/              로그 디렉터리 (파일 로거 미구현)
├── connections.json   커넥션 정보 (비밀번호는 평문 저장, 출력에는 제외)
├── settings.json      설정
└── custom_rules.json  사용자 정의 규칙
```

`runs/`와 `logs/`는 앱이 생성하는 디렉터리이며, 현재 스캔 결과 JSON 영속화는 지원하지 않습니다. GUI의 기본 내보내기는 저장 대화상자를 사용합니다.

*Per-OS data dir (`~/.local/share/piiscan` on Linux, `~/Library/Application Support/piiscan` on macOS) holds model files, the model manifest, connections, settings, custom rules, and app-created run/log directories; scan-result JSON persistence and file logging are not currently implemented. `PIISCAN_HOME` enables portable mode.*

---

## 저장소 구조

```
crates/
├── core/   스캔 파이프라인 라이브러리 (커넥션, 리더, 규칙 엔진, AI, 결과)
├── app/    Tauri 2 데스크톱 앱
└── cli/    보조 CLI
ui/         Svelte 5 + TypeScript + Vite 프론트엔드
```

*Three-crate Rust workspace (`core`, `app`, `cli`) plus the Svelte frontend under `ui/`.*

---

## 로드맵

전체 경로(M0~M7), 갭 인벤토리, 브랜치/버전 전략: [docs/ROADMAP-v1.0.md](docs/ROADMAP-v1.0.md).

### 현재 버전에 포함된 핵심 기능

- DB 연결 / 스키마 탐색
- 규칙 엔진
- 스트리밍 리더
- 모델 카탈로그 + HF 검색/다운로드 + 검증
- VS Code형 GUI 셸
- 스캔 오케스트레이션
- 메타데이터 기반 2차 검토 (모델 추론 아님)
- HTML / 마스킹 CSV / 명시적 원본 PII CSV 내보내기

### 향후 기능 (M2/M3/M4)

- GGUF/ONNX 모델 추론 런타임 통합 — feature `ai-llama` / `ai-onnx`가 선언되어 있으나 실제 추론 런타임은 아직 미구현
- 커스텀 규칙 UI
- 스캔 결과 JSON 영속화·이력

*Current: DB connect/schema browsing, rule engine, streaming reader, model catalog + HF search/download/verification, VS Code–style GUI shell, scan orchestration, metadata second-pass review, and HTML/masked CSV/explicit raw PII CSV export. Future: GGUF/ONNX inference runtime integration, custom-rule UI, and scan-result JSON persistence/history.*

---

## legacy 버전과의 차이

| 항목 | legacy (Python) | 재작성 (Rust) |
|------|-----------------|----------------|
| 입력 | CSV/TXT 파일 | DB 직접 연결 (PostgreSQL / MySQL / SQLite, sqlx) |
| 인터페이스 | Streamlit/CLI 스크립트 | Tauri 2 + Svelte 5 VS Code형 GUI (기본), CLI는 보조 |
| 언어 | Python | Rust 워크스페이스 (core/app/cli) |
| 탐지 | 규칙 + Jev-Style 로컬 모델 | 규칙 엔진(권위, 오프라인) + 선택적 메타데이터 2차 검토(모델 추론 미포함) |
| 스캔 | 파일 스트리밍 파싱 | Function A 키셋 페이지네이션 스트리밍 스캔 / Function B 메타데이터만 |
| 모델 | 번들에 GGUF 모델 동봉(Git LFS, 2.5GB 번들) | 앱 내 카탈로그에서 HF 다운로드, 규칙 엔진만으로 완전 동작 |
| 프라이버시 | 원본 미저장, HMAC 그룹핑 | 기본 결과·마스킹 내보내기는 마스킹 값 + fingerprint; 원본 PII/PK CSV는 명시적 요청 시 별도 내보내기. 규칙·메타데이터 검토는 로컬/오프라인, 모델 추론 미포함 |

*Legacy analyzed exported CSV files in Python with bundled models; the rewrite scans live databases in Rust through a VS Code–style GUI and keeps the offline rule engine authoritative. The optional second pass is metadata-based in the current version; normal results and masked exports use masked previews and fingerprints, while raw PII CSV export is explicit and separate.*

---

## 라이선스

MIT — [LICENSE](LICENSE) 파일 참고. (legacy Python 버전은 Apache-2.0이며 `legacy-py` 브랜치와 v0.3.0…v0.7.1 태그로 보존된다.)

*MIT — see the LICENSE file; the legacy Python version was Apache-2.0 and is preserved on the `legacy-py` branch and its tags.*