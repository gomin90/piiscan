# Changelog

All notable changes to this project are documented in this file.
Version line inherited from the legacy Python piiscan (v0.7.x, preserved on the
`legacy-py` branch and its tags); the Rust rewrite picks up at 0.8.0.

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