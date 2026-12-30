# piiscan

데이터베이스에 저장된 개인정보(PII)를 탐지하는 스캐너. Rust 재작성 버전으로, CSV 파일 분석 없이 **DB 직접 연결**과 **VS Code 스타일 데스크톱 GUI**를 기본으로 한다.

*A PII scanner for databases — a full Rust rewrite that connects directly to PostgreSQL/MySQL/SQLite and ships a VS Code–style desktop GUI instead of CSV analysis.*

---

## 왜 재작성했나

기존 piiscan(legacy)은 Python/Streamlit 기반 CSV 파일 분석기였다. 실제 개인정보는 CSV 내보내가 아니라 데이터베이스 안에 있으므로, 이를 해결하기 위해 완전히 다시 만들었다.

- **DB 직접 연결**: PostgreSQL / MySQL / SQLite에 직접 연결(sqlx)해 스캔한다.
- **GUI가 기본 인터페이스**: 스크립트를 실행하고 로그를 읽는 방식 대신, Tauri 2 + Svelte 5 기반의 VS Code 스타일 데스크톱 앱(액티비티바 / 사이드바 트리 / 에디터 탭 / 출력 패널 / 스테이터스바, VS Code Dark+ 테마)이 기본 조작 수단이다. CLI는 자동화·에어갭 환경용 보조 수단이다.
- **Rust + 리소스 제어**: 단일 정적 바이너리에 가깝게 배포하고, 스트리밍 스캔으로 메모리를 억제한다.

*A rewrite from a Python/Streamlit CSV analyzer into a Rust workspace with direct DB connectivity and a first-class VS Code–style Tauri desktop GUI.*

---

## 주요 기능

### 스캔 2모드

| 모드 | 설명 |
|------|------|
| **Function A — 테이블 전체 스트리밍 스캔** | 키셋(keyset) 페이지네이션으로 테이블을 행 단위로 스트리밍한다. 설정 가능한 행 배치, 결정론적 샘플링, 행 상한(max_rows) 지원. 리더는 재개 지점(resume key)을 지원한다. |
| **Function B — 메타데이터만 스캔** | 행을 읽지 않고 컬럼명·타입·주석만으로 위험 컬럼 후보를 추정한다. |

### 탐지 2계층

1. **규칙 엔진 (권위 있음, 완전 오프라인)** — 체크섬 기반 규칙으로 주민등록번호, 사업자등록번호, 계좌번호(Luhn), 카드번호, 전화번호, 이메일, 주소, 여권, 운전면허, IP/MAC/UUID, AWS 키 등을 판정하고, 컬럼명 힌트를 함께 사용한다.
2. **메타데이터 2차 검토 (선택)** — 스캔 결과의 검출 항목을 컬럼 이름·데이터 타입·DB 주석만으로 다시 확인한다. 결정론적 휴리스틱이며 원본 셀 값이나 다운로드한 모델을 사용하지 않는다. GGUF/ONNX 추론 런타임은 현재 버전에 포함되지 않았다.

### 프라이버시 원칙

1. 일반 결과·HTML 보고서·마스킹 CSV에는 셀별 마스킹 프리뷰(`mask_value`)와 솔트 fingerprint만 남는다. row key는 원값 대신 fingerprint로 저장/전송되고, DB 코멘트는 redaction + 길이 제한 후 표시된다. **원본 PII·PK CSV는 사용자가 명시적으로 저장할 때만** 생성되며, 저장 대화상자에서 선택한 경로에 0600 권한으로 작성된다. 기존 파일은 덮어쓰지 않는다.
2. 2차 검토는 원본 셀 값을 전달하지 않고 컬럼 메타데이터만 사용한다.
3. 현재 버전은 모델 추론을 제공하지 않는다. 모델 파일은 다운로드·검증만 하며, 추론 런타임은 향후 기능이다(`PIISCAN_HOME` 포터블 모드 지원).
4. 커넥션 비밀번호는 로컬에 저장하고 화면에는 마스킹해 표시한다. 현재 기본 설정은 OS keychain을 사용하지 않으므로 `connections.json`에 평문으로 저장될 수 있다.
5. 결과 화면의 HTML 보고서와 CSV 내보내기도 원본 PII/PK가 아닌 마스킹된 값, PK 컬럼명, row fingerprint와 판정 근거만 포함한다. 파일은 사용자가 저장 대화상자에서 선택한 경로에 저장된다.


*Two scan modes (full streaming scan vs. metadata-only), an authoritative offline rule engine plus an optional deterministic metadata second pass, and privacy-safe results (masked values + fingerprints only). Model inference is not included in this version.*

---

## 추천 모델 카탈로그

앱 내에 내장된 카탈로그이며, Hugging Face 존재가 확인된 모델이다. 현재 버전은 목록 표시·다운로드·검증만 지원하며, 다운로드한 모델로 추론하지 않는다.

| 모델 | 용도 | 포맷 | 라이선스 |
|------|------|------|----------|
| Qwen2.5-0.5B-Instruct | 판정 LLM | GGUF | Apache-2.0 |
| Qwen2.5-1.5B-Instruct | 판정 LLM (고품질) | GGUF | Apache-2.0 |
| Gemma-3-1B-it | 판정 LLM 대안 | GGUF | Gemma 약관 |
| Korean NER Electra (Jsfumato/korean-ner-onnx) | 한국어 NER | ONNX | 오픈 |
| Multilingual DistilBERT NER (Xenova) | 다국어 NER | ONNX | 오픈 |
| Korean PII-NER RoBERTa (vmaca123) | 참고 전용 — ONNX 변환 필요 | (변환 필요) | 저장소 참고 |

*Built-in recommended-model catalog (HF-verified GGUF/ONNX judgement LLMs and NER models); users download from Hugging Face in-app.*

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

*A Tauri 2 Svelte frontend talks to the core scan pipeline over Tauri IPC. The optional second pass uses column metadata only; results carry masked previews and salted fingerprints, and raw cell values are not included in findings.*

---

## 빌드 / 실행

요구 사항: **Rust stable**, **Node 20+**.

```bash
# CLI
cargo build

# GUI
cd ui && npm install && npm run build
cargo tauri dev             # 개발 모드
# 또는
cargo build -p piiscan-app  # GUI 빌드
```

*Requires Rust stable and Node 20+. Build the CLI with `cargo build`; build the GUI frontend in `ui/` then run `cargo tauri dev` or `cargo build -p piiscan-app`.*

### 버전 확인과 아이콘

- 설정 화면의 **업데이트 확인**은 공식 GitHub Release 메타데이터만 조회하며, 자동 다운로드·설치는 하지 않습니다. 새 버전이 있으면 공식 릴리즈 페이지 링크를 제공합니다.
- 마스코트 아이콘은 `python3 scripts/generate_icon.py`로 재현할 수 있습니다(Pillow 필요).

### 릴리스

- `v*` 태그 푸시 → GitHub Actions(`release.yml`)가 macOS/Ubuntu/Windows에서 Tauri
  번들(app·dmg·msi·nsis·deb·rpm)을 빌드해 GitHub Release에 업로드한다.
  (로컬 `cargo tauri build` 사용 시에도 `ui/dist`가 사전에 빌드되어 있어야 한다 —
  CI는 이를 별도 스텝으로 수행한다.)
- CI(`ci.yml`): fmt/clippy/test/workspace 빌드 + UI type-check/build.
- 버전 번호는 legacy Python 라인(v0.7.x, `legacy-py` 브랜치)을 계승한다 — CHANGELOG.md 참조.

---

## 데이터 디렉터리

OS별 data dir(linux: `~/.local/share/piiscan` 등)에 저장된다. `PIISCAN_HOME`으로 포터블 모드를 켤 수 있다.

```
piiscan/
├── models/            다운로드한 AI 모델
├── runs/              스캔 결과 보관Dir (현재는 결과 JSON 영속화 미지원)
├── connections.json   커넥션 정보 (비밀번호는 로컬 저장, 마스킹 표시)
├── settings.json      설정
└── custom_rules.json  사용자 정의 규칙
```

*Per-OS data dir (`~/.local/share/piiscan` on Linux) holds models, run results, connections, settings and custom rules; `PIISCAN_HOME` enables portable mode.*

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
- 모델 카탈로그 + HF 다운로드 + 검증
- VS Code형 GUI 셸
- 스캔 오케스트레이션

### 향후 기능 (M2/M3/M4)

- llama.cpp(GGUF 판정 LLM) / ONNX Runtime(NER) 추론 런타임 통합 — feature `ai-llama` / `ai-onnx`
- 커스텀 규칙 UI

*Current: DB connect/schema browsing, rule engine, streaming reader, model catalog + HF download/verification, VS Code–style GUI shell, scan orchestration, and metadata second-pass review. Future: GGUF/ONNX inference runtimes, custom-rule UI, and report export.*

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
| 프라이버시 | 원본 미저장, HMAC 그룹핑 | 원칙 유지: 마스킹 값 + fingerprint만, 전 추론 로컬, 에어갭/포터블 지원 |

*Legacy analyzed exported CSV files in Python with bundled models; the rewrite scans live databases in Rust through a VS Code–style GUI and keeps the offline rule engine authoritative. The optional second pass is metadata-based in the current version.*

---

## 라이선스

MIT — [LICENSE](LICENSE) 파일 참고. (legacy Python 버전은 Apache-2.0이며 `legacy-py` 브랜치와 v0.3.0…v0.7.1 태그로 보존된다.)

*MIT — see the LICENSE file; the legacy Python version was Apache-2.0 and is preserved on the `legacy-py` branch and its tags.*