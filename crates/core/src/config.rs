//! Application configuration & persistent settings.
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

/// Resolves per-user data directories (models, connections, runs, logs).
/// Override with `PIISCAN_HOME` for portable/air-gapped installs and tests.
#[derive(Debug, Clone)]
pub struct AppPaths {
    pub data_dir: PathBuf,
}

impl AppPaths {
    pub fn resolve() -> Self {
        let base = std::env::var("PIISCAN_HOME")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                dirs::data_dir()
                    .unwrap_or_else(|| PathBuf::from("."))
                    .join("piiscan")
            });
        Self { data_dir: base }
    }

    pub fn models_dir(&self) -> PathBuf {
        self.data_dir.join("models")
    }
    pub fn runs_dir(&self) -> PathBuf {
        self.data_dir.join("runs")
    }
    pub fn logs_dir(&self) -> PathBuf {
        self.data_dir.join("logs")
    }
    pub fn connections_file(&self) -> PathBuf {
        self.data_dir.join("connections.json")
    }
    pub fn settings_file(&self) -> PathBuf {
        self.data_dir.join("settings.json")
    }
    pub fn custom_rules_file(&self) -> PathBuf {
        self.data_dir.join("custom_rules.json")
    }

    pub fn ensure_dirs(&self) -> Result<()> {
        for d in [
            self.data_dir.clone(),
            self.models_dir(),
            self.runs_dir(),
            self.logs_dir(),
        ] {
            std::fs::create_dir_all(&d)
                .with_context(|| format!("failed to create {}", d.display()))?;
        }
        Ok(())
    }
}

/// How aggressively the AI layer reviews rule-unconfirmed cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ReviewMode {
    #[default]
    Selective,
    All,
    None,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// UI language: "ko" | "en"
    pub language: String,
    /// Rows fetched per DB round-trip.
    pub scan_batch_size: usize,
    /// Cap on scanned rows; 0 = unlimited.
    pub scan_max_rows: u64,
    /// Deterministic sampling rate for rows (1.0 = every row).
    pub scan_sample_rate: f64,
    /// Cap on stored hit cells per run (bounded memory).
    pub keep_detail_hits: usize,
    /// Cap on stored masked samples per column.
    pub keep_detail_samples: usize,
    pub ai_enabled: bool,
    pub ai_review_mode: ReviewMode,
    pub ai_max_reviews_per_run: usize,
    pub ai_cell_batch_size: usize,
    /// Installed-model keys chosen as the active judge / NER model.
    pub active_judge_model: Option<String>,
    pub active_ner_model: Option<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            language: "ko".into(),
            scan_batch_size: 1_000,
            scan_max_rows: 0,
            scan_sample_rate: 1.0,
            keep_detail_hits: 20_000,
            keep_detail_samples: 50,
            ai_enabled: true,
            ai_review_mode: ReviewMode::Selective,
            ai_max_reviews_per_run: 5_000,
            ai_cell_batch_size: 200,
            active_judge_model: None,
            active_ner_model: None,
        }
    }
}

pub fn load_settings(paths: &AppPaths) -> Settings {
    std::fs::read_to_string(paths.settings_file())
        .ok()
        .and_then(|s| serde_json::from_str::<Settings>(&s).ok())
        .unwrap_or_default()
}

pub fn save_settings(paths: &AppPaths, settings: &Settings) -> Result<()> {
    write_json_atomic(&paths.settings_file(), settings)
}

/// Atomic JSON write helper used by all stores.
pub fn write_json_atomic(path: &Path, value: &impl Serialize) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("tmp");
    let text = serde_json::to_string_pretty(value)?;
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

pub fn read_json_file<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
}
