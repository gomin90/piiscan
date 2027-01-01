//! piiscan-core: PII scanning engine library.
//!
//! Design pillars (see README):
//! 1. **Database-first** — connect to PostgreSQL/MySQL/SQLite directly;
//!    no CSV import path exists.
//! 2. **Rules are authoritative** — the deterministic rule engine works
//!    fully offline; an optional metadata second pass confirms or keeps verdicts.
//! 3. **Bounded memory** — streaming reads with keyset pagination and
//!    deterministic sampling; raw values never leave the process unmasked.
//!
//! Module map:
//! - [`config`]: app paths, settings, JSON persistence
//! - [`db`]: connections (sqlx `Any`), metadata discovery, streaming reader
//! - [`rules`]: deterministic PII detectors + custom rules
//! - [`privacy`]: masking / fingerprinting / redaction helpers
//! - [`models`]: curated catalog, Hugging Face downloads, local model store
//! - [`ai`]: prompt parsing + deterministic metadata review; model runtimes are future work
//! - [`scan`] — orchestration (meta-only Function B, full Function A)
//! - [`util`]: small helpers (HyperLogLog cardinality estimate)
pub mod ai;
pub mod config;
pub mod db;
pub mod models;
pub mod privacy;
pub mod report;
pub mod rules;
pub mod scan;
pub mod util;

pub use config::{load_settings, save_settings, AppPaths, ReviewMode, Settings, SidecarRetention};
pub use db::{test_connection, ConnectionConfig, ConnectionStore, DbKind, SslMode};
pub use models::{catalog::CatalogModel, InstalledModel, ModelManager};
pub use scan::{ScanContext, ScanHandle, ScanOptions, ScanResult};
