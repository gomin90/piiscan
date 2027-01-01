//! Application configuration & persistent settings.
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[cfg(unix)]
use std::os::unix::fs::DirBuilderExt;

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
            create_dir_private(&d)?;
        }
        Ok(())
    }
}

/// Create a directory tree with owner-only permissions (0o700) on unix.
/// Non-unix platforms fall back to plain `create_dir_all` (no-op).
/// Used for every piiscan-owned directory (data/models/runs/logs and
/// atomic-write parents) so nothing is group/world accessible (R3).
pub(crate) fn create_dir_private(dir: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        std::fs::DirBuilder::new()
            .mode(0o700)
            .recursive(true)
            .create(dir)
            .with_context(|| format!("failed to create {}", dir.display()))?;
        Ok(())
    }
    #[cfg(not(unix))]
    {
        std::fs::create_dir_all(dir)
            .with_context(|| format!("failed to create {}", dir.display()))?;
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

/// External second-pass review backend. No GGUF/ONNX runtime is required.
/// Jev uses TypeSafe's native System One API; BYO and Alibaba use an
/// OpenAI-compatible chat-completions endpoint. Anthropic uses the Messages API.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum LlmBackend {
    #[default]
    None,
    Jevai,
    Byo,
    Anthropic,
    Alibaba,
}

impl LlmBackend {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Jevai => "jevai",
            Self::Byo => "byo",
            Self::Anthropic => "anthropic",
            Self::Alibaba => "alibaba",
        }
    }
}

/// Sidecar (`runs/<run_id>.sqlite`) retention policy.
/// A zero limit disables that dimension; all three zero = keep everything.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SidecarRetention {
    /// Remove sidecars older than this many days (mtime).
    pub retention_days: u64,
    /// Keep at most this many sidecars (oldest removed first).
    pub max_runs: usize,
    /// Keep total sidecar bytes at or below this cap (oldest removed first).
    pub max_bytes: u64,
}

impl Default for SidecarRetention {
    fn default() -> Self {
        Self {
            retention_days: 30,
            max_runs: 200,
            max_bytes: 1 << 30, // 1 GiB
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// UI language: "ko" | "en"
    pub language: String,
    /// UI color theme: "dark" | "light". Missing values default to dark.
    pub theme: String,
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
    /// Automatic sidecar retention: age in days (0 = unlimited).
    pub sidecar_retention_days: u64,
    /// Automatic sidecar retention: maximum number of run sidecars (0 = unlimited).
    pub sidecar_max_runs: usize,
    /// Automatic sidecar retention: maximum total sidecar bytes (0 = unlimited).
    pub sidecar_max_bytes: u64,
    pub ai_enabled: bool,
    pub ai_review_mode: ReviewMode,
    pub ai_max_reviews_per_run: usize,
    pub ai_cell_batch_size: usize,
    /// Installed-model keys chosen as the active judge / NER model.
    pub active_judge_model: Option<String>,
    pub active_ner_model: Option<String>,
    /// External review backend (none = metadata heuristic).
    pub llm_backend: LlmBackend,
    /// Backend-specific API root or full endpoint URL.
    pub llm_base_url: String,
    /// Model identifier/alias sent to the external endpoint.
    pub llm_model: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            language: "ko".into(),
            theme: "dark".into(),
            scan_batch_size: 1_000,
            scan_max_rows: 0,
            scan_sample_rate: 1.0,
            keep_detail_hits: 20_000,
            keep_detail_samples: 50,
            sidecar_retention_days: SidecarRetention::default().retention_days,
            sidecar_max_runs: SidecarRetention::default().max_runs,
            sidecar_max_bytes: SidecarRetention::default().max_bytes,
            ai_enabled: true,
            ai_review_mode: ReviewMode::Selective,
            ai_max_reviews_per_run: 5_000,
            ai_cell_batch_size: 200,
            active_judge_model: None,
            active_ner_model: None,
            llm_backend: LlmBackend::None,
            llm_base_url: String::new(),
            llm_model: String::new(),
        }
    }
}

impl Settings {
    pub fn sidecar_retention(&self) -> SidecarRetention {
        SidecarRetention {
            retention_days: self.sidecar_retention_days,
            max_runs: self.sidecar_max_runs,
            max_bytes: self.sidecar_max_bytes,
        }
    }
}

/// Load settings while distinguishing a missing file from an unreadable or
/// malformed one. Retention callers use this checked form so a damaged settings
/// file cannot silently turn into the aggressive default deletion policy.
pub fn try_load_settings(paths: &AppPaths) -> Result<Settings> {
    let path = paths.settings_file();
    let contents = match std::fs::read_to_string(&path) {
        Ok(contents) => contents,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Settings::default());
        }
        Err(error) => {
            return Err(error)
                .with_context(|| format!("failed to read settings {}", path.display()));
        }
    };
    serde_json::from_str::<Settings>(&contents)
        .with_context(|| format!("failed to parse settings {}", path.display()))
}

/// Compatibility settings loader for UI and non-retention callers. New code
/// that performs deletion must use `try_load_settings` instead of falling back
/// to defaults after an error.
pub fn load_settings(paths: &AppPaths) -> Settings {
    try_load_settings(paths).unwrap_or_default()
}

pub fn save_settings(paths: &AppPaths, settings: &Settings) -> Result<()> {
    write_json_atomic(&paths.settings_file(), settings)
}

/// Cross-process advisory lock around JSON writes (S4 remainder: GUI and CLI
/// sharing one PIISCAN_HOME must not interleave writes). A sidecar
/// `<path>.lock` file created with `create_new`; contenders wait up to ~2 s.
/// A stale lock (crashed writer) is ignored after the timeout so one stuck
/// process can never wedge the app permanently.
struct WriteLock {
    path: PathBuf,
    held: bool,
}

impl WriteLock {
    fn acquire(path: &Path) -> Self {
        let lock_path = path.with_extension("lock");
        for _ in 0..40 {
            match std::fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(&lock_path)
            {
                Ok(mut f) => {
                    let _ = f.write_all(std::process::id().to_string().as_bytes());
                    return Self {
                        path: lock_path,
                        held: true,
                    };
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    std::thread::sleep(Duration::from_millis(50));
                }
                Err(_) => {
                    return Self {
                        path: lock_path,
                        held: false,
                    }
                }
            }
        }
        Self {
            path: lock_path,
            held: false,
        }
    }
}

impl Drop for WriteLock {
    fn drop(&mut self) {
        if self.held {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// Atomic JSON write helper used by all stores.
/// `NamedTempFile` creates a unique file in the destination directory and its
/// `persist` operation replaces an existing destination on both Unix and
/// Windows. On Unix the temporary file is explicitly owner-only (0o600).
/// A cross-process lock serializes writers (S4).
pub fn write_json_atomic(path: &Path, value: &impl Serialize) -> Result<()> {
    let _lock = WriteLock::acquire(path);
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    create_dir_private(parent)?;
    let text = serde_json::to_string_pretty(value)?;
    let mut file = tempfile::NamedTempFile::new_in(parent)
        .with_context(|| format!("failed to create temporary file in {}", parent.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.as_file()
            .set_permissions(std::fs::Permissions::from_mode(0o600))
            .context("failed to set temporary file permissions")?;
    }
    file.write_all(text.as_bytes())?;
    file.flush()?;
    let tmp = file.into_temp_path();
    // TempPath::persist uses the platform's atomic replace operation. If it
    // fails, dropping the error also removes the temporary file instead of
    // leaving a credential-bearing temp file behind on Windows.
    tmp.persist(path)
        .map_err(|e| e.error)
        .with_context(|| format!("failed to replace {}", path.display()))?;
    Ok(())
}

pub fn read_json_file<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
}

/// OS keychain abstraction for credentials (B2/M5).
///
/// `account` identifies the credential (for DB connections: the connection
/// id). Errors are plain `String`s so callers can log the failure without
/// matching backend error types. Secret *values* must never be logged by
/// callers, and unavailable stores must not cause plaintext file fallback.
pub trait SecretStore: Send + Sync {
    /// Stored secret, or `Ok(None)` when no entry exists.
    fn get(&self, account: &str) -> Result<Option<String>, String>;
    /// Create or overwrite the stored secret.
    fn set(&self, account: &str, secret: &str) -> Result<(), String>;
    /// Remove the stored secret; a missing entry is not an error.
    fn delete(&self, account: &str) -> Result<(), String>;
    /// Whether this store persists credentials. Disabled stores return false
    /// so connection loading/saving never attempts OS keychain I/O.
    fn persists_secrets(&self) -> bool {
        true
    }
}

/// Default keychain service name for piiscan entries.
pub const KEYRING_SERVICE: &str = "piiscan";

/// OS keychain backend (macOS Keychain / Windows Credential Manager /
/// Secret Service on Linux) via the `keyring` crate.
#[derive(Debug, Clone)]
pub struct KeyringStore {
    service: String,
}

impl KeyringStore {
    pub fn new(service: &str) -> Self {
        Self {
            service: service.to_string(),
        }
    }

    /// Keychain store under the default `piiscan` service.
    pub fn default_keychain() -> Self {
        Self::new(KEYRING_SERVICE)
    }
}

impl SecretStore for KeyringStore {
    fn get(&self, account: &str) -> Result<Option<String>, String> {
        let entry = keyring::Entry::new(&self.service, account).map_err(|e| e.to_string())?;
        match entry.get_password() {
            Ok(p) => Ok(Some(p.to_string())),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(e.to_string()),
        }
    }

    fn set(&self, account: &str, secret: &str) -> Result<(), String> {
        let entry = keyring::Entry::new(&self.service, account).map_err(|e| e.to_string())?;
        entry.set_password(secret).map_err(|e| e.to_string())
    }

    fn delete(&self, account: &str) -> Result<(), String> {
        let entry = keyring::Entry::new(&self.service, account).map_err(|e| e.to_string())?;
        match entry.delete_credential() {
            Ok(()) => Ok(()),
            // Nothing to remove is not a failure (idempotent delete).
            Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(e.to_string()),
        }
    }
}

/// In-memory [`SecretStore`] for tests and as an explicit fallback when the
/// OS keychain is unavailable. Entries live only for the process lifetime.
#[derive(Debug, Default)]
pub struct MemoryStore {
    entries: std::sync::Mutex<std::collections::HashMap<String, String>>,
}

impl MemoryStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether an entry exists (test helper; never exposes the value).
    pub fn has(&self, account: &str) -> bool {
        self.entries.lock().unwrap().contains_key(account)
    }
}

impl SecretStore for MemoryStore {
    fn get(&self, account: &str) -> Result<Option<String>, String> {
        Ok(self.entries.lock().unwrap().get(account).cloned())
    }

    fn set(&self, account: &str, secret: &str) -> Result<(), String> {
        self.entries
            .lock()
            .unwrap()
            .insert(account.to_string(), secret.to_string());
        Ok(())
    }

    fn delete(&self, account: &str) -> Result<(), String> {
        self.entries.lock().unwrap().remove(account);
        Ok(())
    }
}

/// A [`SecretStore`] that reports the OS keychain as *unavailable*. Connection
/// metadata is still saved, but credentials are not persisted to disk: callers
/// must inject them at runtime through an environment variable, stdin, or a
/// process-local session store. Used to disable keychain prompts/reads/writes.
#[derive(Debug, Default, Clone, Copy)]
pub struct DisabledSecretStore;

impl SecretStore for DisabledSecretStore {
    fn persists_secrets(&self) -> bool {
        false
    }

    fn get(&self, _account: &str) -> Result<Option<String>, String> {
        Err("keychain disabled".to_string())
    }
    fn set(&self, _account: &str, _secret: &str) -> Result<(), String> {
        Err("keychain disabled".to_string())
    }
    fn delete(&self, _account: &str) -> Result<(), String> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_theme_defaults_for_legacy_json() {
        let legacy: Settings =
            serde_json::from_str(r#"{"language":"ko"}"#).expect("legacy settings JSON");
        assert_eq!(legacy.theme, "dark");

        let light: Settings =
            serde_json::from_str(r#"{"theme":"light"}"#).expect("light settings JSON");
        assert_eq!(light.theme, "light");
    }

    #[test]
    fn atomic_write_replaces_existing_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let p = dir.path().join("settings.json");
        write_json_atomic(&p, &serde_json::json!({"version": 1})).expect("first write");
        write_json_atomic(&p, &serde_json::json!({"version": 2})).expect("replacement write");
        let back: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&p).expect("read")).expect("json");
        assert_eq!(back["version"], 2);
        assert!(!p.with_extension("lock").exists(), "lock must be released");
    }

    #[test]
    fn atomic_write_produces_valid_final_file_without_tmp_leftovers() {
        let dir = tempfile::tempdir().expect("tempdir");
        let p = dir.path().join("settings.json");
        let value = serde_json::json!({"language": "ko", "scan_batch_size": 100});
        write_json_atomic(&p, &value).expect("atomic write");
        let back: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&p).expect("read")).expect("json");
        assert_eq!(back["language"], "ko");
        let leftovers: Vec<_> = std::fs::read_dir(dir.path())
            .expect("readdir")
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty(), "tmp leftovers: {leftovers:?}");
    }

    #[cfg(unix)]
    #[test]
    fn atomic_write_file_is_owner_only() {
        use std::os::unix::fs::MetadataExt;
        let dir = tempfile::tempdir().expect("tempdir");
        let p = dir.path().join("connections.json");
        write_json_atomic(&p, &serde_json::json!({"connections": []})).expect("write");
        assert_eq!(
            std::fs::metadata(&p).expect("metadata").mode() & 0o777,
            0o600
        );
    }

    #[cfg(unix)]
    #[test]
    fn ensure_dirs_are_owner_only() {
        use std::os::unix::fs::MetadataExt;
        let dir = tempfile::tempdir().expect("tempdir");
        let paths = AppPaths {
            data_dir: dir.path().join("data"),
        };
        paths.ensure_dirs().expect("ensure_dirs");
        assert_eq!(
            std::fs::metadata(paths.models_dir())
                .expect("metadata")
                .mode()
                & 0o777,
            0o700
        );
        assert_eq!(
            std::fs::metadata(paths.runs_dir())
                .expect("metadata")
                .mode()
                & 0o777,
            0o700
        );
    }
}
