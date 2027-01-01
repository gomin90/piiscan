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
2. **2차 검토 (선택)** — 기본값은 컬럼 메타데이터와 후보 PII 타입을 사용하는 결정론적 휴리스틱이다. 설정에서 TypeSafe Jev 또는 BYO LLM을 선택하면 각각 네이티브 System One Choice API 또는 OpenAI 호환 HTTP completions API를 사용한다. 자체 GGUF/ONNX 추론 runtime은 만들지 않는다.

### 프라이버시 원칙

1. 기본 결과 DTO, HTML 보고서, 마스킹 CSV(`csv_masked`)에는 마스킹 프리뷰와 솔트 fingerprint를 사용하고, row key는 원값 대신 fingerprint로 저장/전송한다. DB 코멘트는 redaction과 길이 제한 후 표시한다.
2. 2차 검토는 원본 셀 값을 전달하지 않는다. 외부 판정 API에는 마스킹 값과 정제된 컬럼 메타데이터만 전송하며, API 키는 설정 파일에 저장하지 않고 Jev는 `TYPESAFE_API_KEY`, BYO는 `PIISCAN_LLM_API_KEY`, Anthropic는 `ANTHROPIC_API_KEY`, Alibaba는 `DASHSCOPE_API_KEY` 환경 변수로만 읽는다.
3. 로컬 GGUF/ONNX 파일 추론 runtime은 제공하지 않는다. 모델 파일은 다운로드·관리와 SHA-256 기록·검증을 지원하며, Jev·BYO·Anthropic·Alibaba는 별도 HTTP API에 연결한다. `PIISCAN_HOME`으로 포터블 모드도 사용할 수 있다.
4. GUI와 CLI는 OS keychain을 사용하지 않는다. `connections.json`에는 비밀번호를 저장하지 않으며, GUI 입력값은 현재 앱 세션에만 유지한다. CLI는 `--password-env`/환경 변수(`PIISCAN_DB_PASSWORD` 기본) 또는 `--password-stdin`으로 실행마다 주입한다. 기존 `--password`도 유지하지만 저장하지 않으며, 화면/IPC/CLI JSON 요약에는 비밀번호를 노출하지 않는다. 기존 평문 값은 로드 시 secret store 확인 후 마이그레이션을 시도하고, 불가하면 파일에서 제거한다.
5. HTML 보고서와 마스킹 CSV는 원본 PII/PK를 포함하지 않는다. **원본 PII·PK CSV(`csv`)는 사용자가 명시적으로 요청할 때만** 별도 생성된다. GUI는 저장 대화상자로 경로를 선택하며, 파일은 기존 파일을 덮어쓰지 않고 생성한다. Unix에서는 0600 권한으로 작성한다. `destination`이 없는 기존 IPC 클라이언트는 `runs/` 폴백을 사용할 수 있다.


*Two scan modes (full streaming scan vs. metadata-only), an authoritative offline rule engine plus optional metadata, TypeSafe Jev, BYO, Anthropic Messages API, or Alibaba OpenAI-compatible review. Default results and masked exports use masked previews and fingerprints; an explicit raw PII CSV export is separate. Local GGUF/ONNX inference is not included; external providers use their documented HTTP APIs.*

### AI 2차 검토 연결 (Jev / BYO / Anthropic / Alibaba)

설정 화면에서 백엔드, API root/endpoint, 모델 ID를 지정하고 스캔 화면에서 **AI 2차 검토**를 켜면 된다.

**Jev (TypeSafe System One)** — [공식 소개](https://docs.typesafe.ai/introduction)와 [API 명세](https://docs.typesafe.ai/api)를 따른다. 일반 챗 completions API가 아니라 `POST https://api.typesafe.ai/v1/systemone`을 호출한다.

- 기본 API root: `https://api.typesafe.ai`; 기본 모델 alias: `jev-latest`.
- `Authorization: Bearer <TYPESAFE_API_KEY>`로 인증한다.
- 요청 본문은 `state`, `model`, `questions`이며, 판정 질문은 `type: "choice"`, `instructions`, `criteria` 형태의 Choice이다.
- 응답의 `answers[id].choice`, `confidence`, `probabilities`를 사용한다.
- `TYPESAFE_BASE_URL`, `TYPESAFE_DEFAULT_MODEL`, `TYPESAFE_API_KEY`로 override할 수 있다. 기존 `PIISCAN_LLM_*` 값도 호환 override로 허용한다.

**BYO LLM** — 직접 서빙 중인 엔진이나 구독한 LLM API를 연결한다. 서버가 OpenAI 호환 completions 규격을 제공해야 한다.

- `http://host:port` → `http://host:port/v1/chat/completions`
- `http://host:port/v1` → `http://host:port/v1/chat/completions`
- 전체 `/v1/chat/completions` URL도 허용한다.
- `PIISCAN_LLM_BASE_URL`, `PIISCAN_LLM_MODEL`, 선택적인 `PIISCAN_LLM_API_KEY`를 사용한다.

**Anthropic Claude Opus/Sonnet** — [Messages API](https://platform.claude.com/docs/en/api/messages)와 [인증 규격](https://platform.claude.com/docs/en/manage-claude/authentication)을 따른다. LLM-as-a-Judge는 별도의 평가 엔드포인트가 아니라 Messages API에 판정 프롬프트를 전달하는 방식이다.

- 기본 API root: `https://api.anthropic.com`; 전체 `/v1/messages` URL도 허용한다.
- `ANTHROPIC_API_KEY`를 사용하며 `ANTHROPIC_BASE_URL`, `ANTHROPIC_MODEL`, `ANTHROPIC_API_VERSION`으로 override할 수 있다. API 버전 기본값은 공식 문서의 `2026-10-21`이다.
- 모델 ID는 설정에서 Opus/Sonnet 중 원하는 것을 지정한다.

**Alibaba Qwen3.8-Max** — [Model Studio OpenAI 호환 API](https://www.alibabacloud.com/help/en/model-studio/compatibility-of-openai-with-dashscope)를 따른다. Workspace/리전별 Base URL을 콘솔에서 발급받아 설정한다.

- 예: `https://{WorkspaceId}.ap-southeast-1.maas.aliyuncs.com/compatible-mode/v1` → `/chat/completions` 추가.
- `DASHSCOPE_API_KEY` Bearer 인증을 사용하며, 같은 리전의 API 키가 필요하다. 모델은 기본적으로 `qwen3.8-max`이다.
- Pass/Fail·수치 평가는 별도 [Model Evaluation 작업](https://www.alibabacloud.com/help/en/model-studio/model-evaluation-overview)이며, 현재 스캔의 셀 판정과 혼동하지 않는다.

**안전성·평가 서비스 구분:** [업체별 연결 참고](docs/ai-providers.md)에는 AWS Bedrock Evaluations, Meta Llama Guard 4, Alibaba Qwen3Guard, Mistral Moderation 2603, Azure AI Content Safety의 공식 연결 방법과 적용 범위를 정리했다. 이들 중 PII 범주 판정 API가 아닌 서비스는 판정 백엔드로 선택하지 않는다.

API 키와 URL의 사용자 정보·쿼리는 settings.json에 저장하지 않는다. 외부 서버 응답은 스캔 결과나 HTML 보고서에 그대로 기록하지 않으며, 규칙 판정은 권위 있게 유지한다.

### HTML 보고서와 폰트

결과 화면의 **HTML 보고서 열기**는 저장 다이얼로그 없이 `runs/piiscan-report-*.html`을 0600 권한으로 만들고 OS 기본 브라우저로 연다. **HTML 보고서 저장**은 기존과 같이 사용자 선택 경로에 저장한다. UI와 독립 HTML 보고서 모두 [서울알림체](https://noonnu.cc/font_page/1604)의 Medium/Bold/ExtraBold/Heavy를 jsDelivr CDN `@font-face`로 적용한다(네트워크가 없어도 시스템 폰트로 fallback).

---

## 추천 모델 카탈로그

앱 내에 내장된 카탈로그이며, Hugging Face 존재가 확인된 모델이다. 현재 버전은 카탈로그 표시와 다운로드·SHA-256 기록·검증을 제공하며, 다운로드한 GGUF/ONNX 파일의 로컬 추론은 지원하지 않는다. 외부 LLM은 Jev·BYO·Anthropic·Alibaba의 별도 HTTP API 설정으로 사용한다. GUI의 참고용 RoBERTa 항목은 ONNX 변환이 필요해 다운로드 버튼이 비활성화된다.

| 모델 | 용도 | 포맷 | 라이선스 |
|------|------|------|----------|
| Qwen2.5-0.5B-Instruct Q4_K_M | 로컬 파일 추론 미지원 · 외부 HTTP LLM 사용 가능 | GGUF | Apache-2.0 |
| Qwen2.5-1.5B-Instruct Q4_K_M | 로컬 파일 추론 미지원 · 외부 HTTP LLM 사용 가능 | GGUF | Apache-2.0 |
| Gemma-3-1B-Instruct Q4_K_M | 로컬 파일 추론 미지원 · 외부 HTTP LLM 사용 가능 | GGUF | Gemma license |
| Korean NER (Electra, ONNX) | 로컬 파일 추론 미지원 | ONNX | Apache-2.0 |
| Multilingual NER (DistilBERT, ONNX) | 로컬 파일 추론 미지원 | ONNX | 저장소 라이선스 참고 |
| Korean PII-NER (RoBERTa, KLUE finetune) | 참고 전용 — ONNX 변환 필요 | PyTorch Safetensors | CC-BY-SA-4.0 |

*Built-in catalog of HF-verified model files. Download and SHA-256 verification are available, but local GGUF/ONNX inference is not included; Jev, BYO, Anthropic and Alibaba use separate external HTTP APIs. The reference RoBERTa entry requires ONNX conversion.*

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
│    → [선택] 메타데이터 / Jev / BYO / Claude / Qwen 2차 검토 │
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
├── runs/              스캔 sidecar(`<run_id>.sqlite`)와 마스킹 HTML 보고서
├── logs/              로그 디렉터리 (파일 로거 미구현)
├── connections.json   커넥션 메타데이터/TLS 설정 (비밀번호 미저장)
├── settings.json      설정 및 sidecar 보존 정책
└── custom_rules.json  사용자 정의 규칙
```

`runs/`에는 마스킹된 sample과 집계를 저장하는 스캔 sidecar와 HTML 보고서가 들어 있습니다. GUI의 저장 내보내기는 저장 대화상자를 사용합니다. sidecar는 `settings.json`의 `sidecar_retention_days`, `sidecar_max_runs`, `sidecar_max_bytes`(각 0=무제한)로 연령/개수/용량 기준 자동 정리하며, 실행 중인 스캔과 내보내기는 `runs/.locks/<run_id>.lock`의 OS 파일 잠금으로 보호합니다. CLI에서는 `runs list`, `runs delete <run_id>`, `runs prune`로 확인·삭제·정리를 할 수 있습니다.

*Per-OS data dir (`~/.local/share/piiscan` on Linux, `~/Library/Application Support/piiscan` on macOS) holds model files, the model manifest, password-free connection metadata, settings, custom rules, and app-created run/log directories. `PIISCAN_HOME` enables portable mode.*

### 연결 자격증명·TLS·실행 보존 CLI 예시

```bash
# 환경 변수 이름만 저장하고 값은 저장하지 않음
export PIISCAN_DB_PASSWORD='...'
piiscan-cli conn add --name pg --kind postgres --host db.internal \
  --user scanner --database app --password-env PIISCAN_DB_PASSWORD \
  --ssl-mode verify-full --ssl-root-cert /abs/path/ca.pem

# 실행마다 stdin으로 주입 (저장되지 않음)
printf '%s\n' '...' | piiscan-cli conn test pg --password-stdin
piiscan-cli scan --conn pg --password-stdin

# 영속 실행 관리
piiscan-cli runs list
piiscan-cli runs delete run-...
piiscan-cli runs prune
```

PostgreSQL은 `sslmode`(`disable|allow|prefer|require|verify-ca|verify-full`), MySQL은 `ssl-mode`(`disabled|preferred|required|verify_ca|verify_identity`)에 매핑되며, CA/클라이언트 인증서·키 경로도 연결 설정에 추가할 수 있습니다. SQLite는 TLS 설정을 거부합니다.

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
- 메타데이터 휴리스틱 또는 Jev/BYO/Anthropic/Alibaba 외부 HTTP API 2차 검토
- HTML 즉시 열람 / 저장 / 마스킹 CSV / 명시적 원본 PII CSV 내보내기
- env/stdin/session 자격증명 주입, PostgreSQL/MySQL TLS 설정
- sidecar 보존 기간·개수·용량 정책 및 실행 삭제

### 향후 기능 (M2/M3/M4)

- GGUF/ONNX 모델 추론 런타임 통합 — feature `ai-llama` / `ai-onnx`가 선언되어 있으나 실제 추론 런타임은 아직 미구현
- 커스텀 규칙 UI
- 스캔 결과 JSON 영속화·이력

*Current: DB connect/schema browsing, rule engine, streaming reader, model catalog + HF search/download/verification, VS Code–style GUI shell, scan orchestration, metadata or external HTTP LLM review, and immediate HTML viewing plus CSV export. Local GGUF/ONNX inference remains unimplemented; custom-rule UI and scan-result JSON persistence/history remain future work.*

---

## legacy 버전과의 차이

| 항목 | legacy (Python) | 재작성 (Rust) |
|------|-----------------|----------------|
| 입력 | CSV/TXT 파일 | DB 직접 연결 (PostgreSQL / MySQL / SQLite, sqlx) |
| 인터페이스 | Streamlit/CLI 스크립트 | Tauri 2 + Svelte 5 VS Code형 GUI (기본), CLI는 보조 |
| 언어 | Python | Rust 워크스페이스 (core/app/cli) |
| 탐지 | 규칙 + Jev-Style 로컬 모델 | 규칙 엔진(권위, 오프라인) + 메타데이터 휴리스틱 또는 Jev/BYO/Anthropic/Alibaba 외부 HTTP API 2차 검토 |
| 스캔 | 파일 스트리밍 파싱 | Function A 키셋 페이지네이션 스트리밍 스캔 / Function B 메타데이터만 |
| 모델 | 번들에 GGUF 모델 동봉(Git LFS, 2.5GB 번들) | 앱 내 카탈로그에서 HF 다운로드, 규칙 엔진만으로 완전 동작 |
| 프라이버시 | 원본 미저장, HMAC 그룹핑 | 기본 결과·마스킹 내보내기는 마스킹 값 + fingerprint; 원본 PII/PK CSV는 명시적 요청 시 별도 내보내기. 외부 판정 API에는 마스킹 값과 정제된 메타데이터만 전송 |

*Legacy analyzed exported CSV files in Python with bundled models; the rewrite scans live databases in Rust through a VS Code–style GUI and keeps the offline rule engine authoritative. The optional second pass uses metadata heuristics or an explicitly configured external HTTP LLM; normal results and masked exports use masked previews and fingerprints, while raw PII CSV export is explicit and separate.*

---

## 라이선스

MIT — [LICENSE](LICENSE) 파일 참고. (legacy Python 버전은 Apache-2.0이며 `legacy-py` 브랜치와 v0.3.0…v0.7.1 태그로 보존된다.)

*MIT — see the LICENSE file; the legacy Python version was Apache-2.0 and is preserved on the `legacy-py` branch and its tags.*