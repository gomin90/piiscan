//! Database connections: kinds, configs, URL building, credential store,
//! and a process-wide connection pool cache.
use std::collections::HashMap;
use std::path::Path;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::config::SecretStore;
use anyhow::{bail, Context as _, Result};
use serde::{Deserialize, Serialize};
use sqlx::any::{install_default_drivers, AnyConnectOptions};
use sqlx::AnyPool;
use tokio::sync::OnceCell;

/// Supported database kinds. (MSSQL/Oracle: roadmap — sqlx 0.9 dropped the
/// MSSQL driver and no maintained pure-Rust Oracle driver exists.)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DbKind {
    Postgres,
    Mysql,
    Sqlite,
}

impl DbKind {
    pub fn label(self) -> &'static str {
        match self {
            DbKind::Postgres => "PostgreSQL",
            DbKind::Mysql => "MySQL / MariaDB",
            DbKind::Sqlite => "SQLite",
        }
    }

    pub fn default_port(self) -> u16 {
        match self {
            DbKind::Postgres => 5432,
            DbKind::Mysql => 3306,
            DbKind::Sqlite => 0,
        }
    }

    /// Loose parser: "postgresql"/"pg"/"postgres", "mysql"/"mariadb",
    /// "sqlite"/"sqlite3"/"db".
    pub fn from_loose(s: &str) -> Option<Self> {
        match s.trim().to_lowercase().as_str() {
            "postgres" | "postgresql" | "pg" | "psql" => Some(DbKind::Postgres),
            "mysql" | "mariadb" | "my" => Some(DbKind::Mysql),
            "sqlite" | "sqlite3" | "db" | "file" => Some(DbKind::Sqlite),
            _ => None,
        }
    }

    pub fn version_query(self) -> &'static str {
        match self {
            DbKind::Postgres => "SELECT version()",
            DbKind::Mysql => "SELECT VERSION()",
            DbKind::Sqlite => "SELECT sqlite_version()",
        }
    }

    /// Quote an identifier for the given dialect.
    pub fn quote_ident(self, id: &str) -> String {
        match self {
            DbKind::Mysql => format!("`{}`", id.replace('`', "``")),
            _ => format!("\"{}\"", id.replace('"', "\"\"")),
        }
    }

    /// Wrap a quoted column reference in a text cast so every value decodes
    /// through the sqlx `Any` driver. Declared types like SQLite
    /// `DATETIME`/`TIMESTAMP` have no `Any` mapping and abort row decoding
    /// (`Error::ColumnDecode`). The rule engine consumes text anyway —
    /// `cell_to_string` stringifies every value — so this changes the
    /// representation, not the analysis semantics. MySQL has no `TEXT` cast
    /// target; `CHAR` is its text type.
    pub fn cast_text(self, col_sql: &str) -> String {
        match self {
            DbKind::Mysql => format!("CAST({col_sql} AS CHAR)"),
            _ => format!("CAST({col_sql} AS TEXT)"),
        }
    }

    /// Reject identifiers containing quotes/control characters (defensive;
    /// identifiers normally come from the DB catalog itself).
    pub fn validate_ident(self, id: &str) -> Result<()> {
        if id.is_empty() {
            bail!("identifier must not be empty");
        }
        if id
            .chars()
            .any(|c| c.is_control() || matches!(c, '"' | '`' | '\\'))
        {
            bail!("unsafe identifier: {id:?}");
        }
        Ok(())
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConnectionConfig {
    /// Empty for brand-new connections (the UI omits `id`; the app mints a
    /// uuid on save). `#[serde(default)]` keeps IPC/JSON without `id` valid.
    #[serde(default)]
    pub id: String,
    /// User-facing label shown in the explorer tree.
    pub name: String,
    pub kind: DbKind,
    #[serde(default)]
    pub host: Option<String>,
    #[serde(default)]
    pub port: Option<u16>,
    #[serde(default)]
    pub username: Option<String>,
    /// Runtime-only credential (B2/M5): persisted to the OS keychain via
    /// [`crate::config::SecretStore`], never written to `connections.json`.
    /// Still deserialized from JSON so legacy plaintext passwords can be
    /// migrated into the keychain on first load.
    #[serde(default, skip_serializing)]
    pub password: Option<String>,
    /// PostgreSQL database / MySQL schema name.
    #[serde(default)]
    pub database: Option<String>,
    /// SQLite file path (must be absolute; enforced in `to_url`).
    #[serde(default)]
    pub sqlite_path: Option<String>,
    #[serde(default)]
    pub created_at: String,
}

impl ConnectionConfig {
    pub fn new(name: impl Into<String>, kind: DbKind) -> Self {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            name: name.into(),
            kind,
            host: None,
            port: None,
            username: None,
            password: None,
            database: None,
            sqlite_path: None,
            created_at: format!("epoch:{now}"),
        }
    }

    /// Build a sqlx `any` connection URL.
    pub fn to_url(&self) -> Result<String> {
        match self.kind {
            DbKind::Sqlite => {
                let p = self
                    .sqlite_path
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .context("SQLite connection requires a database file path")?;
                if !Path::new(p).is_absolute() {
                    bail!("SQLite path must be absolute (got {p:?})");
                }
                // S3: piiscan only ever SCANs existing SQLite files — open
                // read-only so a scan can never create or mutate the database.
                // Use the `sqlite:` form rather than `sqlite://`: the latter
                // interprets a Windows drive letter as an authority/port and
                // can fail URL parsing with `InvalidPort`.
                Ok(sqlite_connection_url(p))
            }
            kind => {
                let host = self
                    .host
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .context("host is required")?;
                let port = self.port.unwrap_or_else(|| kind.default_port());
                let db = self.database.as_deref().filter(|s| !s.is_empty());
                let mut url = match kind {
                    DbKind::Postgres => "postgres://".to_string(),
                    DbKind::Mysql => "mysql://".to_string(),
                    DbKind::Sqlite => unreachable!(),
                };
                if let Some(u) = self.username.as_deref().filter(|s| !s.is_empty()) {
                    url.push_str(&url_encode(u));
                    if let Some(p) = self.password.as_deref() {
                        url.push(':');
                        url.push_str(&url_encode(p));
                    }
                    url.push('@');
                }
                url.push_str(&url_encode(host));
                url.push(':');
                url.push_str(&port.to_string());
                if let Some(db) = db {
                    url.push('/');
                    url.push_str(&url_encode(db));
                }
                Ok(url)
            }
        }
    }

    /// Credential-free display string for logs/UI.
    pub fn masked_display(&self) -> String {
        match self.kind {
            DbKind::Sqlite => format!(
                "{} [{}] {}",
                self.name,
                self.kind.label(),
                self.sqlite_path.as_deref().unwrap_or("?")
            ),
            _ => format!(
                "{} [{}] ***@{}:{}/{}",
                self.name,
                self.kind.label(),
                self.host.as_deref().unwrap_or("?"),
                self.port.unwrap_or_else(|| self.kind.default_port()),
                self.database.as_deref().unwrap_or("?"),
            ),
        }
    }
}

/// Password-free projection of [`ConnectionConfig`] for IPC/CLI output
/// (S2/S6). The full config — password included — is used only internally
/// and for `connections.json` persistence; it must never cross a process
/// boundary in serialized form.
#[derive(Debug, Clone, Serialize)]
pub struct ConnectionSummary {
    pub id: String,
    pub name: String,
    pub kind: DbKind,
    pub host: Option<String>,
    pub port: Option<u16>,
    pub username: Option<String>,
    pub database: Option<String>,
    /// Not a secret; the GUI needs it to round-trip SQLite connections.
    pub sqlite_path: Option<String>,
    /// Whether a credential is actually stored (keychain or fallback file).
    /// Lets the UI warn instead of surfacing a cryptic server auth error.
    pub has_password: bool,
}

impl ConnectionConfig {
    pub fn summary(&self) -> ConnectionSummary {
        ConnectionSummary {
            id: self.id.clone(),
            name: self.name.clone(),
            kind: self.kind,
            host: self.host.clone(),
            port: self.port,
            username: self.username.clone(),
            database: self.database.clone(),
            sqlite_path: self.sqlite_path.clone(),
            has_password: self.password.is_some(),
        }
    }
}
/// `pub(crate)`: the HF hub client reuses this for repo/path URL segments (B4).
pub(crate) fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Build a SQLite URL without treating a Windows drive letter as a host/port.
/// SQLx percent-decodes the database portion after removing `sqlite:`, so the
/// original path (including `?`, `#`, spaces, and backslashes) is restored.
fn sqlite_connection_url(path: &str) -> String {
    format!("sqlite:{}?mode=ro", url_encode(path))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TestResult {
    pub ok: bool,
    pub server_version: Option<String>,
    pub latency_ms: u128,
    pub error: Option<String>,
}

static DRIVERS: OnceCell<()> = OnceCell::const_new();

pub(crate) async fn ensure_drivers() {
    DRIVERS
        .get_or_init(|| async {
            install_default_drivers();
        })
        .await;
}

/// Scrub a raw error chain before it leaves the process: PII-shaped text
/// (emails/numbers) via redact_for_log, plus the configured username.
fn scrub_error(cfg: &ConnectionConfig, text: &str) -> String {
    let mut t = crate::privacy::redact_for_log(text);
    if let Some(u) = cfg.username.as_deref().filter(|u| !u.is_empty()) {
        t = t.replace(u, "***");
    }
    t
}

/// Connect once and run the dialect's version query (10s timeout).
pub async fn test_connection(cfg: &ConnectionConfig) -> TestResult {
    let start = Instant::now();
    let finish = |ok, server_version, error| TestResult {
        ok,
        server_version,
        latency_ms: start.elapsed().as_millis(),
        error,
    };
    ensure_drivers().await;
    let url = match cfg.to_url() {
        Ok(u) => u,
        Err(e) => return finish(false, None, Some(scrub_error(cfg, &e.to_string()))),
    };
    let opts = match url.parse::<AnyConnectOptions>() {
        Ok(o) => o,
        Err(e) => {
            return finish(
                false,
                None,
                Some(scrub_error(cfg, &format!("URL parse failed: {e}"))),
            )
        }
    };
    let fut = async {
        let pool = AnyPool::connect_with(opts)
            .await
            .context("connection failed")?;
        let version: String = sqlx::query_scalar(cfg.kind.version_query())
            .fetch_one(&pool)
            .await
            .context("version query failed")?;
        Ok::<String, anyhow::Error>(version)
    };
    match tokio::time::timeout(Duration::from_secs(10), fut).await {
        Ok(Ok(v)) => finish(true, Some(v), None),
        Ok(Err(e)) => finish(false, None, Some(scrub_error(cfg, &format!("{e:#}")))),
        Err(_) => finish(false, None, Some("timeout after 10s".into())),
    }
}

/// Process-wide pool cache keyed by connection id. `AnyPool` is cheap to clone.
#[derive(Default)]
pub struct PoolCache {
    pools: tokio::sync::Mutex<HashMap<String, AnyPool>>,
}

impl PoolCache {
    pub fn new() -> Self {
        Self::default()
    }

    /// Evict the cached pool for a connection id (after remove/update, so
    /// stale credentials/pools are not reused until the next access).
    pub async fn drop(&self, id: &str) {
        self.pools.lock().await.remove(id);
    }

    pub async fn pool(&self, cfg: &ConnectionConfig) -> Result<AnyPool> {
        {
            let guard = self.pools.lock().await;
            if let Some(p) = guard.get(&cfg.id) {
                return Ok(p.clone());
            }
        }
        ensure_drivers().await;
        let url = cfg.to_url()?;
        let opts = url
            .parse::<AnyConnectOptions>()
            .with_context(|| format!("invalid connection URL for '{}'", cfg.name))?;
        let pool = AnyPool::connect_with(opts)
            .await
            .with_context(|| format!("failed to connect to '{}'", cfg.name))?;
        self.pools.lock().await.insert(cfg.id.clone(), pool.clone());
        Ok(pool)
    }

    pub async fn drop_pool(&self, id: &str) {
        self.pools.lock().await.remove(id);
    }
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct ConnectionStore {
    #[serde(default)]
    pub connections: Vec<ConnectionConfig>,
}

impl ConnectionStore {
    pub fn load(path: &Path) -> Self {
        crate::config::read_json_file(path).unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        crate::config::write_json_atomic(path, self)
    }

    pub fn get(&self, id: &str) -> Option<&ConnectionConfig> {
        self.connections.iter().find(|c| c.id == id)
    }

    pub fn upsert(&mut self, cfg: ConnectionConfig) {
        match self.connections.iter_mut().find(|c| c.id == cfg.id) {
            Some(slot) => *slot = cfg,
            None => self.connections.push(cfg),
        }
    }

    pub fn remove(&mut self, id: &str) -> bool {
        let before = self.connections.len();
        self.connections.retain(|c| c.id != id);
        self.connections.len() != before
    }

    /// Load `connections.json` and reconcile credentials against the secret
    /// store (B2/M5):
    /// - keychain hit → the stored secret wins (in-memory `password`);
    /// - keychain miss + legacy plaintext in JSON → migrate into the keychain
    ///   and atomically rewrite `connections.json` without the password;
    /// - keychain unavailable → warn and keep the legacy file-stored value
    ///   (fallback); the JSON is left untouched.
    pub fn load_with_secrets(path: &Path, secrets: &dyn SecretStore) -> Self {
        let mut store = Self::load(path);
        let mut needs_rewrite = false;
        for cfg in store.connections.iter_mut() {
            let legacy = cfg.password.take();
            match secrets.get(&cfg.id) {
                Ok(Some(secret)) => {
                    cfg.password = Some(secret);
                    if legacy.is_some() {
                        // Strip a stale legacy plaintext copy from the JSON.
                        needs_rewrite = true;
                    }
                }
                Ok(None) => {
                    if let Some(legacy) = legacy {
                        match secrets.set(&cfg.id, &legacy) {
                            Ok(()) => {
                                cfg.password = Some(legacy);
                                needs_rewrite = true;
                                tracing::info!(
                                    "migrated legacy plaintext password for '{}' into the OS keychain",
                                    cfg.id
                                );
                            }
                            Err(e) => {
                                cfg.password = Some(legacy);
                                tracing::warn!(
                                    "keychain unavailable ({e}); keeping legacy plaintext credential for '{conn}'",
                                    conn = cfg.id
                                );
                            }
                        }
                    }
                }
                Err(e) => {
                    cfg.password = legacy;
                    tracing::warn!(
                        "keychain unavailable ({e}); falling back to file-stored credential for '{conn}'",
                        conn = cfg.id
                    );
                }
            }
        }
        if needs_rewrite && store.save(path).is_err() {
            tracing::warn!(
                "failed to rewrite {} after keychain migration; legacy plaintext may remain",
                path.display()
            );
        }
        store
    }

    /// Push every in-memory credential into the secret store, then persist
    /// `connections.json` (password-free when the keychain works). If the
    /// keychain is unavailable, fall back to the legacy plaintext form
    /// (atomic 0600 write) so credentials survive without it. Secret values
    /// are never logged.
    pub fn save_with_secrets(&self, path: &Path, secrets: &dyn SecretStore) -> Result<()> {
        let mut keychain_ok = true;
        for cfg in &self.connections {
            if let Some(secret) = cfg.password.as_deref() {
                if secrets.set(&cfg.id, secret).is_err() {
                    keychain_ok = false;
                    tracing::warn!(
                        "keychain set failed for '{conn}'; falling back to file-stored credential",
                        conn = cfg.id
                    );
                }
            }
        }
        if keychain_ok {
            return self.save(path);
        }
        // Fallback: re-inject the plaintext password fields the serializer
        // now skips, writing through the same 0600 atomic path.
        let mut value = serde_json::to_value(self)?;
        if let Some(rows) = value.get_mut("connections").and_then(|v| v.as_array_mut()) {
            for (i, cfg) in self.connections.iter().enumerate() {
                if let (Some(secret), Some(row)) = (
                    cfg.password.as_deref(),
                    rows.get_mut(i).and_then(|v| v.as_object_mut()),
                ) {
                    row.insert("password".to_string(), serde_json::Value::from(secret));
                }
            }
        }
        crate::config::write_json_atomic(path, &value)
    }

    /// Remove a connection and delete its keychain entry (warn-only on
    /// failure — an orphaned secret must not block the removal).
    pub fn remove_with_secrets(&mut self, id: &str, secrets: &dyn SecretStore) -> bool {
        let removed = self.remove(id);
        if removed {
            if let Err(e) = secrets.delete(id) {
                tracing::warn!(
                    "keychain delete failed for '{conn}' ({e}); an orphaned secret may remain",
                    conn = id
                );
            }
        }
        removed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summary_serialization_omits_password() {
        let mut cfg = ConnectionConfig::new("demo", DbKind::Postgres);
        cfg.host = Some("db.internal".into());
        cfg.port = Some(5432);
        cfg.username = Some("scanner".into());
        cfg.password = Some("s3cr3t".into());
        cfg.database = Some("app".into());
        let json = serde_json::to_string(&cfg.summary()).expect("serialize summary");
        // exact-key check: `has_password` (the new flag) must not be mistaken
        // for a leaked credential key
        assert!(
            !json.contains("\"password\":"),
            "password key leaked: {json}"
        );
        assert!(!json.contains("s3cr3t"), "password value leaked: {json}");
        assert!(
            json.contains("\"has_password\":true"),
            "has_password flag missing: {json}"
        );
        assert!(json.contains("\"name\":\"demo\""));
        assert!(json.contains("\"host\":\"db.internal\""));
        assert!(json.contains("\"username\":\"scanner\""));
        assert!(json.contains("\"database\":\"app\""));
        assert!(json.contains("\"port\":5432"));
    }

    #[test]
    fn full_config_serialization_omits_password() {
        // B2/M5: credentials never cross into connections.json anymore;
        // they live in the OS keychain via SecretStore.
        let mut cfg = ConnectionConfig::new("demo", DbKind::Postgres);
        cfg.password = Some("s3cr3t".into());
        let json = serde_json::to_string(&cfg).expect("serialize config");
        assert!(!json.contains("password"), "password key leaked: {json}");
        assert!(!json.contains("s3cr3t"), "password value leaked: {json}");
    }

    #[test]
    fn legacy_password_field_still_deserializes() {
        let json = r#"{"id":"legacy-1","name":"old","kind":"postgres","password":"hunter2"}"#;
        let cfg: ConnectionConfig = serde_json::from_str(json).expect("deserialize legacy");
        assert_eq!(cfg.password.as_deref(), Some("hunter2"));
    }

    /// Secret store that always fails — simulates an unavailable keychain.
    struct FailingStore;
    impl SecretStore for FailingStore {
        fn get(&self, _account: &str) -> Result<Option<String>, String> {
            Err("keychain locked".to_string())
        }
        fn set(&self, _account: &str, _secret: &str) -> Result<(), String> {
            Err("keychain locked".to_string())
        }
        fn delete(&self, _account: &str) -> Result<(), String> {
            Err("keychain locked".to_string())
        }
    }

    fn write_legacy_json(dir: &tempfile::TempDir, id: &str, password: &str) -> std::path::PathBuf {
        let path = dir.path().join("connections.json");
        let json = serde_json::json!({
            "connections": [{
                "id": id,
                "name": "legacy",
                "kind": "postgres",
                "username": "scanner",
                "password": password,
            }]
        });
        std::fs::write(&path, serde_json::to_string_pretty(&json).expect("json")).expect("write");
        path
    }

    #[test]
    fn save_with_secrets_puts_password_in_keychain_not_json() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("connections.json");
        let secrets = crate::config::MemoryStore::new();

        let mut cfg = ConnectionConfig::new("demo", DbKind::Postgres);
        let id = cfg.id.clone();
        cfg.password = Some("s3cr3t".into());
        let mut store = ConnectionStore::default();
        store.upsert(cfg);

        store
            .save_with_secrets(&path, &secrets)
            .expect("save_with_secrets");

        assert_eq!(secrets.get(&id).expect("get").as_deref(), Some("s3cr3t"));
        let json = std::fs::read_to_string(&path).expect("read");
        assert!(!json.contains("password"), "password key leaked: {json}");
        assert!(!json.contains("s3cr3t"), "password value leaked: {json}");
    }

    #[test]
    fn load_with_secrets_migrates_legacy_plaintext_and_rewrites_json() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = write_legacy_json(&dir, "legacy-1", "hunter2");
        let secrets = crate::config::MemoryStore::new();

        let store = ConnectionStore::load_with_secrets(&path, &secrets);

        assert_eq!(
            secrets.get("legacy-1").expect("get").as_deref(),
            Some("hunter2"),
            "legacy password must land in the keychain"
        );
        let cfg = store.get("legacy-1").expect("connection");
        assert_eq!(cfg.password.as_deref(), Some("hunter2"));
        let json = std::fs::read_to_string(&path).expect("read");
        assert!(
            !json.contains("password") && !json.contains("hunter2"),
            "rewritten JSON must drop the legacy password: {json}"
        );
    }

    #[test]
    fn load_with_secrets_falls_back_to_file_when_keychain_fails() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = write_legacy_json(&dir, "legacy-1", "hunter2");

        let store = ConnectionStore::load_with_secrets(&path, &FailingStore);

        let cfg = store.get("legacy-1").expect("connection");
        assert_eq!(
            cfg.password.as_deref(),
            Some("hunter2"),
            "fallback must keep the legacy plaintext credential"
        );
        let json = std::fs::read_to_string(&path).expect("read");
        assert!(
            json.contains("hunter2"),
            "fallback must leave connections.json untouched: {json}"
        );
    }

    #[tokio::test]
    async fn sqlite_ro_connect_succeeds_on_existing_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = dir.path().join("ro.db");
        // Fixture via a WRITABLE pool (bypasses the mode=ro scan URL).
        let writable = sqlx::sqlite::SqlitePool::connect_with(
            sqlx::sqlite::SqliteConnectOptions::new()
                .filename(&db)
                .create_if_missing(true),
        )
        .await
        .expect("writable fixture pool");
        sqlx::query("CREATE TABLE t (x TEXT)")
            .execute(&writable)
            .await
            .expect("create");
        sqlx::query("INSERT INTO t (x) VALUES ('hello')")
            .execute(&writable)
            .await
            .expect("insert");
        writable.close().await;

        let mut cfg = ConnectionConfig::new("ro", DbKind::Sqlite);
        cfg.sqlite_path = Some(db.to_str().expect("utf8").to_string());
        let url = cfg.to_url().expect("url");
        assert!(
            url.ends_with("?mode=ro"),
            "sqlite URL must be read-only: {url}"
        );
        let r = test_connection(&cfg).await;
        assert!(r.ok, "read-only connect failed: {:?}", r.error);
        assert!(r.server_version.is_some());
    }

    #[tokio::test]
    async fn sqlite_ro_missing_file_errors_without_creating_it() {
        let dir = tempfile::tempdir().expect("tempdir");
        let missing = dir.path().join("nope.db");
        let mut cfg = ConnectionConfig::new("missing", DbKind::Sqlite);
        cfg.sqlite_path = Some(missing.to_str().expect("utf8").to_string());
        let r = PoolCache::new().pool(&cfg).await;
        assert!(r.is_err(), "read-only connect must fail on a missing db");
        assert!(
            !missing.exists(),
            "read-only connect must not create the file"
        );
    }

    #[test]
    fn sqlite_url_handles_windows_drive_unc_and_special_characters() {
        for path in [
            r"C:\Users\Test User\db#1%.sqlite",
            r"\\server\share\db #1%.sqlite",
        ] {
            let url = sqlite_connection_url(path);
            let any = url
                .parse::<AnyConnectOptions>()
                .expect("Windows SQLite URL must parse");
            let sqlite = sqlx::sqlite::SqliteConnectOptions::try_from(&any)
                .expect("SQLx must convert the SQLite URL");
            assert_eq!(sqlite.get_filename().to_string_lossy(), path);
            assert!(url.ends_with("?mode=ro"));
        }
    }

    #[cfg(windows)]
    #[test]
    fn sqlite_windows_absolute_path_to_url() {
        let path = r"C:\Users\Test User\db#1%.sqlite";
        let mut cfg = ConnectionConfig::new("windows", DbKind::Sqlite);
        cfg.sqlite_path = Some(path.into());
        let url = cfg
            .to_url()
            .expect("Windows absolute path must be accepted");
        assert!(url.ends_with("?mode=ro"));
        let any = url.parse::<AnyConnectOptions>().expect("URL must parse");
        let sqlite = sqlx::sqlite::SqliteConnectOptions::try_from(&any)
            .expect("SQLx must convert the SQLite URL");
        assert_eq!(sqlite.get_filename().to_string_lossy(), path);
    }

    #[tokio::test]
    async fn sqlite_ro_connect_preserves_special_characters_in_filename() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = dir.path().join("ro #?%한글.db");
        let writable = sqlx::sqlite::SqlitePool::connect_with(
            sqlx::sqlite::SqliteConnectOptions::new()
                .filename(&db)
                .create_if_missing(true),
        )
        .await
        .expect("writable fixture pool");
        sqlx::query("CREATE TABLE t (x TEXT)")
            .execute(&writable)
            .await
            .expect("create");
        writable.close().await;

        let mut cfg = ConnectionConfig::new("special", DbKind::Sqlite);
        cfg.sqlite_path = Some(db.to_str().expect("utf8").to_string());
        let result = test_connection(&cfg).await;
        assert!(result.ok, "read-only connect failed: {:?}", result.error);
    }

    #[test]
    fn deserialize_config_without_id_defaults_empty() {
        // The UI sends new connections without `id` (ConnectionView omits it);
        // IPC deserialization must not fail — the save command mints the uuid.
        let json = serde_json::json!({
            "name": "demo",
            "kind": "sqlite",
            "sqlite_path": "/tmp/x.db",
        });
        let cfg: ConnectionConfig = serde_json::from_value(json).expect("deserialize without id");
        assert_eq!(cfg.id, "");
    }

    #[test]
    fn concurrent_json_writes_stay_valid() {
        // S4 remainder: two writers (GUI + CLI analog) hammering the same path
        // must serialize via the write lock and leave a valid file.
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("store.json");
        let a = {
            let p = path.clone();
            std::thread::spawn(move || {
                for i in 0..20 {
                    crate::config::write_json_atomic(&p, &serde_json::json!({"i": i})).expect("w1");
                }
            })
        };
        let b = {
            let p = path.clone();
            std::thread::spawn(move || {
                for i in 100..120 {
                    crate::config::write_json_atomic(&p, &serde_json::json!({"i": i})).expect("w2");
                }
            })
        };
        a.join().expect("thread a");
        b.join().expect("thread b");
        let json = std::fs::read_to_string(&path).expect("read");
        serde_json::from_str::<serde_json::Value>(&json).expect("final file must be valid JSON");
        assert!(
            !path.with_extension("lock").exists(),
            "lock must be released"
        );
    }
}
