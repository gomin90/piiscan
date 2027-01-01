# Changelog

All notable changes to this project are documented in this file.
Version line inherited from the legacy Python piiscan (v0.7.x, preserved on the
`legacy-py` branch and its tags); the Rust rewrite picks up at 0.8.0.

## [0.10.0] - 2027-01-01

### Added
- Persistent scan runs, paged result storage, report exports, run history, deletion and retention management with lease/lock protection.
- Runtime credential injection through environment variables or stdin, dialect-specific TLS settings, and no OS keychain persistence in GUI/CLI.
- Workbench GUI improvements, persistent dark/light theme settings, and keychain-independent credential handling.
- PostgreSQL/MySQL integration and performance benchmark harnesses.

### Fixed
- Fail-closed settings and retention handling, sidecar lifecycle errors, and GUI development/production launch paths.

## [0.9.0] - 2026-12-31

### Added
- TypeSafe Jev support through the native `/v1/systemone` Choice API, BYO LLM through custom or subscribed OpenAI-compatible completions endpoints, Anthropic Claude through Messages API, and Alibaba Qwen3.8-Max through Model Studio OpenAI-compatible endpoints; no local GGUF/ONNX runtime is required. API keys are read only from provider-specific environment variables or `PIISCAN_LLM_API_KEY`.
- Official connection references for AWS Bedrock Evaluations, Meta Llama Guard 4, Alibaba Qwen3Guard/Qwen3.8-Max evaluation, Mistral Moderation 2603, and Azure AI Content Safety, with safety/evaluation APIs kept distinct from PII judge backends.
- Optional AI second-pass review in Scan, with masked values and sanitized metadata sent to the configured external endpoint.
- Direct HTML report opening from the result view using a private `runs/` file and the OS default browser.
- Seoul Alrim (서울알림체) fonts from https://noonnu.cc/font_page/1604 in the UI and standalone HTML reports.

## [0.8.3] - 2026-12-30

### Added
- Settings-based GitHub Release version check with an official release link; no automatic download or installation.
- Reproducible shield mascot application icons for macOS, Windows, and Linux assets.
- User-selected HTML report and CSV export destinations, expanded PII taxonomy, sensitive-data review metadata, and row-level identifiability analysis.

## [0.8.2] - 2026-12-30

### Added
- Offline metadata second-pass review: confirms or keeps rule findings using only column name, type and comment; per-finding verdict badges and review notes.
- Installed-state badges on model catalog cards.

### Changed
- PostgreSQL schema/table/column discovery now uses `pg_catalog` instead of privilege-filtered `information_schema` views.
- Settings and model views no longer expose nonfunctional AI model-selection controls; model cards explicitly say inference is unavailable in this build.
- Scan/result terminology now describes the metadata second pass accurately instead of implying GGUF/ONNX inference.
- OS keychain is disabled by default; credentials fall back to a local `0600` `connections.json` (plaintext at rest).

### Fixed
- AI review no longer silently treats column-metadata lookup failures as an empty metadata set; failures are surfaced as skipped review notes.
- Failed model downloads remove their temporary `.part` file.
- Explorer schema-list errors are shown inline, and schema-level scan targets work.

## [0.8.1] - 2026-12-21

### Added
- HF search-result downloads: `models_hf_files` + `models_download_repo`
  commands and an in-view file picker (size-sorted checkboxes, NER/Judge kind,
  progress via `piiscan://model-download`). Arbitrary-repo installs moved from
  "planned for v0.2" to shipped.
- Browser dev fallback IPC (`ui/src/lib/dev-mock.ts`) so every view is
  clickable outside the Tauri shell, with a visible "mock data" status-bar
  indicator; release guard: `npm run build` runs `check:no-mock` and fails if
  any mock code or fixture leaks into `dist/`.

### Changed
- Models view reorganized into in-view tabs (catalog / installed / HF search)
  with live counts — sections no longer hide below the fold.
- VS Code Dark+ fidelity pass across the shell: inline-SVG icon set replaces
  emoji, sidebar sections with action icons, breadcrumb bar, tab/panel/
  status-bar chrome, watermark empty state, Dark+ control styling; brighter
  scrollbar thumbs for scroll discoverability.
- IPC types allow `null` for serde `Option` fields (ConnectionConfig,
  Settings, AiStatus) to match Tauri serialization.

### Fixed
- `/mock` dev middleware no longer hijacks Vite JSON module imports.
- Status-bar version no longer hardcoded (reads package.json at build time).

## [0.8.0] - 2026-12-21

### Changed
- Project promoted to a single mainline: the Rust rewrite is now `main`; the
  legacy Python history is preserved on the `legacy-py` branch (tags v0.3.0…
  v0.7.1 kept).
- Version line inherited from legacy: rewrite 0.1.0 → 0.8.0 (next: 0.9.x at
  the AI-runtime milestones, 1.0.0 per docs/ROADMAP-v1.0.md M7).
- Packaging enabled: Tauri bundle `active: true` with full icon set
  (macOS app/dmg, Windows msi/nsis, Linux deb/rpm via `targets: "all"`).
- Release engineering: CI workflow (fmt/clippy/test/workspace build + UI
  build) and tag-driven release workflow (v* tags build 3-OS bundles and
  publish a GitHub Release with artifacts).

### Fixed
- P0: sqlx `Any` driver cannot decode SQLite declared types DATETIME/TIMESTAMP
  (`Error::ColumnDecode`), which aborted full scans of any table with datetime
  columns. Streamed SELECT now casts every column to text
  (`DbKind::cast_text`; MySQL uses `CAST(.. AS CHAR)`). Analysis semantics
  unchanged (the rule engine consumes text). Regression test added
  (datetime columns + multi-batch keyset pagination).
- Table-level scan errors now surface the full anyhow chain (`{e:#}`).
- Clippy deny-level lints fixed: card masking no longer slices strings at a
  char index (byte-index bug on non-ASCII, `privacy.rs`); dead placeholder
  loop removed from the IMEI test helper (`rules/device.rs`). Workspace
  rustfmt-normalized for CI `fmt --check`.

### Added
- `docs/ROADMAP-v1.0.md` — M0–M7 path to 1.0, gap inventory, branch/version
  strategy.

## [0.1.0] - 2026-12-21

- Initial Rust rewrite baseline (scope per README roadmap v0.1): DB connect /
  schema browsing, rule engine, streaming reader, model catalog + HF download,
  VS Code-style GUI shell, scan orchestration.