# piiscan README 재작성 사양

너는 piiscan 프로젝트의 README를 새 아키텍처 기준으로 재작성한다.

## 읽을 것 (그리고 읽으면 안 될 것)
- 읽을 것: `/Users/gomin/Workspace/piiscan-legacy/README.md` (구형 CSV 분석 버전의 의도/도메인 지식 — 여기서 "무엇을 하려는 도구였는지"를 파악한다)
- 읽으면 안 될 것: `/Users/gomin/Workspace/piiscan/crates/**` 의 소스 코드 (설계 의도는 아래 facts로 충분히 제공된다)

## 새 프로젝트 facts (이것을 기준으로 작성)
- 이름: **piiscan** — 데이터베이스 개인정보(PII) 스캐너. 완전 재작성 버전.
- 언어: **Rust** (워크스페이스: `crates/core` 라이브러리, `crates/app` Tauri 2 데스크톱 앱, `crates/cli` 보조 CLI)
- **CSV 파일 분석 경로 없음** — 데이터베이스 직접 연결이 기본이다 (PostgreSQL / MySQL / SQLite, sqlx).
- **GUI가 기본 인터페이스**: Tauri 2 + Svelte 5 + TypeScript + Vite, **VS Code 스타일 UI** (액티비티바/사이드바 트리/에디터 탭/출력 패널/스테이터스바, VS Code Dark+ 테마).
- CLI는 보조 수단(자동화/에어갭 환경)으로만 존재.
- 탐지 2계층:
  1. **규칙 엔진(권위 있음, 완전 오프라인)**: 주민등록번호(체크섬), 사업자등록번호, 계좌번호(Luhn), 카드번호, 전화번호/이메일/주소, 여권/운전면허, IP/MAC/UUID, AWS키 등 체크섬 기반 + 컬럼명 힌트.
  2. **AI 2차 판정(선택)**: 규칙이 확정 못 한 모호 셀만 재검토. 모델은 **Hugging Face에서 사용자가 다운로드**하는 방식 (Cline처럼 추천 목록 제공). JEVS 스타일 프롬프트(상태+질문+선택지 → 글자 1개 응답). 다운로드 전까지는 규칙 엔진만으로 Fully 동작.
- 추천 모델 카탈로그(내장, HF 존재 확인됨): Qwen2.5-0.5B/1.5B-Instruct GGUF(판정 LLM, Apache-2.0), Gemma-3-1B-it GGUF(대안), Korean NER Electra ONNX(Jsfumato/korean-ner-onnx), Multilingual DistilBERT NER ONNX(Xenova), Korean PII-NER RoBERTa(vmaca123, 참고 전용 — ONNX 변환 필요).
- 프라이버시 원칙: ① 원본 값은 프로세스 밖으로 나가지 않음(결과에는 마스킹 값+해시 fingerprint만) ② AI에 보내는 것도 마스킹된 값만 ③ 모델 다운로드 후 모든 추론은 로컬(에어갭 가능, PIISCAN_HOME 포터블 모드) ④ 커넥션 비밀번호는 로컬 저장만, 마스킹 표시.
- 스캔 2모드: Function A(테이블 전체 스트리밍 스캔 — 키셋 페이지네이션, 배치 1000행, 결정론적 샘플링, 재개 지점) / Function B(메타데이터만 — 컬럼명·타입·주석으로 위험 컬럼 추정, 행을 읽지 않음).
- 데이터 디렉터리: `~/.local/share/piiscan`(linux) 등 OS별 data dir — models/, runs/(결과 JSON), connections.json, settings.json, custom_rules.json.
- 현재 버전: 0.1.0 — v0.1에完成的 것: DB 연결/스키마 탐색, 규칙 엔진, 스트리밍 리더, 모델 카탈로그+HF 다운로드+검증, VS Code형 GUI 셸, 스캔 오케스트레이션. v0.2 예정: llama.cpp(GGUF 판정)·ONNX Runtime(NER) 추론 런타임 통합(feature `ai-llama`/`ai-onnx`), 커스텀 규칙 UI, 결과 리포트 export.
- 빌드: `cargo build` (CLI), GUI는 `cd ui && npm install && npm run build` 후 `cargo tauri dev` 또는 `cargo build -p piiscan-app`. Rust stable + Node 20+ 필요.
- 라이선스: 미정(저장소 LICENSE 참고 — legacy는 Apache-2.0).

## 작성할 것
1. `/Users/gomin/Workspace/piiscan/README.md` — **한국어 기본**, 각 섹션 끝에 영문 요약 1~2줄. 포함: 한 줄 소개, 왜 재작성했는지(DB 연결+GUI+Rust), 주요 기능(2모드 스캔, 모델 추천 다운로드, 프라이버시), 아키텍처 ASCII 다이어그램(webview↔Tauri commands↔core 파이프라인), 모델 카탈로그 표, 빌드/실행, 디렉터리 구조, 로드맵, legacy 버전과의 차이 표.
2. 톤: 개발자 대상, 과장 없는 문서체. 이모지 최소(섹션 헤더 정도).
3. 레거시 README에서 가져올 것: 도구가 풀던 문제(국내 개인정보 유형 탐지), PII 유형 목록의 도메인 지식. 버릴 것: CSV 관련 모든 서술, Python/Streamlit 관련 서술.

## 완료 보고 (2줄 이내)
작성 파일 경로 + 섹션 목록.