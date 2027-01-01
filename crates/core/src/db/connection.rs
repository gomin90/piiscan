//! Database connections: kinds, configs, URL building, credential store,
//! and a process-wide connection pool cache.
use std::collections::{HashMap, HashSet};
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

    /// Native placeholder for a one-based bind position. The sqlx `Any`
    /// driver sends SQL to the underlying driver without translating it.
    pub fn placeholder(self, index: usize) -> String {
        debug_assert!(index > 0);
        match self {
            DbKind::Postgres => format!("${index}"),
            DbKind::Mysql => "?".to_string(),
            DbKind::Sqlite => format!("?{index}"),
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

/// Environment variable used when a connection has no explicit
/// `password_env` configured.
pub const DEFAULT_PASSWORD_ENV: &str = "PIISCAN_DB_PASSWORD";

/// Dialect-neutral SSL/TLS mode. Encoding maps to the exact value sqlx's
/// PostgreSQL/MySQL URL parser expects:
/// PG `disable|allow|prefer|require|verify-ca|verify-full`,
/// MySQL `DISABLED|PREFERRED|REQUIRED|VERIFY_CA|VERIFY_IDENTITY`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SslMode {
    #[serde(alias = "disabled")]
    Disable,
    /// PostgreSQL only (`sslmode=allow`); rejected for MySQL.
    Allow,
    #[default]
    #[serde(alias = "preferred")]
    Prefer,
    #[serde(alias = "required")]
    Require,
    #[serde(alias = "verify-ca")]
    VerifyCa,
    /// PostgreSQL `verify-full` / MySQL `VERIFY_IDENTITY` (CA + hostname).
    #[serde(alias = "verify-full", alias = "verify_identity")]
    VerifyFull,
}

impl SslMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Disable => "disable",
            Self::Allow => "allow",
            Self::Prefer => "prefer",
            Self::Require => "require",
            Self::VerifyCa => "verify_ca",
            Self::VerifyFull => "verify_full",
        }
    }

    /// Accept both the portable UI names and sqlx's dialect-specific spellings.
    pub fn from_loose(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "disable" | "disabled" => Some(Self::Disable),
            "allow" => Some(Self::Allow),
            "prefer" | "preferred" => Some(Self::Prefer),
            "require" | "required" => Some(Self::Require),
            "verify-ca" | "verify_ca" => Some(Self::VerifyCa),
            "verify-full" | "verify_full" | "verify_identity" => Some(Self::VerifyFull),
            _ => None,
        }
    }

    /// Value passed to sqlx's URL parser for the given database kind.
    pub fn query_value(self, kind: DbKind) -> Result<&'static str> {
        match kind {
            DbKind::Postgres => Ok(match self {
                Self::Disable => "disable",
                Self::Allow => "allow",
                Self::Prefer => "prefer",
                Self::Require => "require",
                Self::VerifyCa => "verify-ca",
                Self::VerifyFull => "verify-full",
            }),
            DbKind::Mysql => match self {
                Self::Disable => Ok("disabled"),
                Self::Allow => bail!("sslmode 'allow' is not supported for MySQL"),
                Self::Prefer => Ok("preferred"),
                Self::Require => Ok("required"),
                Self::VerifyCa => Ok("verify_ca"),
                Self::VerifyFull => Ok("verify_identity"),
            },
            DbKind::Sqlite => bail!("TLS settings are not supported for SQLite connections"),
        }
    }
}

fn validate_tls_path(label: &str, value: &str) -> Result<()> {
    if value.is_empty() {
        bail!("{label} must not be empty");
    }
    if value.chars().any(|c| c.is_control() || c == '\0') {
        bail!("{label} contains invalid control characters");
    }
    Ok(())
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
    /// Runtime-only credential (B2/M5): never written to `connections.json`.
    /// May come from a secret store, environment/stdin injection, or a
    /// session-only GUI value. Still deserialized from JSON so legacy plaintext
    /// passwords can be migrated or scrubbed on first load.
    #[serde(default, skip_serializing)]
    pub password: Option<String>,
    /// Optional environment variable name holding this connection's password.
    /// Falls back to [`DEFAULT_PASSWORD_ENV`] when unset. Never a secret value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password_env: Option<String>,
    /// PostgreSQL database / MySQL schema name.
    #[serde(default)]
    pub database: Option<String>,
    /// SQLite file path (must be absolute; enforced in `to_url`).
    #[serde(default)]
    pub sqlite_path: Option<String>,
    /// TLS mode (`None` leaves sqlx's dialect default in place).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssl_mode: Option<SslMode>,
    /// CA/root certificate path (PG `sslrootcert`, MySQL `sslca`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssl_root_cert: Option<String>,
    /// Client certificate path (PG/MySQL `sslcert`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssl_client_cert: Option<String>,
    /// Client private key path (PG/MySQL `sslkey`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssl_client_key: Option<String>,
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
            password_env: None,
            database: None,
            sqlite_path: None,
            ssl_mode: None,
            ssl_root_cert: None,
            ssl_client_cert: None,
            ssl_client_key: None,
            created_at: format!("epoch:{now}"),
        }
    }

    /// Environment variable name used to resolve this connection's password.
    pub fn password_env_name(&self) -> &str {
        self.password_env
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .unwrap_or(DEFAULT_PASSWORD_ENV)
    }

    /// Password injected through the configured environment variable, if set
    /// and non-empty. Secret values are never logged.
    pub fn env_password(&self) -> Option<String> {
        std::env::var(self.password_env_name())
            .ok()
            .filter(|value| !value.is_empty())
    }

    /// Resolve the runtime credential in precedence order:
    /// explicit per-invocation secret (stdin/session) > stored/in-memory >
    /// configured environment variable. Returns whether a credential is set.
    pub fn resolve_password(&mut self, runtime_secret: Option<&str>) -> bool {
        if let Some(secret) = runtime_secret.filter(|value| !value.is_empty()) {
            self.password = Some(secret.to_string());
            return true;
        }
        if self
            .password
            .as_deref()
            .is_some_and(|value| !value.is_empty())
        {
            return true;
        }
        if let Some(secret) = self.env_password() {
            self.password = Some(secret);
            return true;
        }
        false
    }

    fn validate_settings(&self) -> Result<()> {
        if let Some(env) = self.password_env.as_deref().map(str::trim) {
            if !env.is_empty()
                && (env.contains('=') || env.chars().any(|c| c.is_control() || c == '\0'))
            {
                bail!("invalid password environment variable name");
            }
        }
        let has_tls = self.ssl_mode.is_some()
            || self
                .ssl_root_cert
                .as_deref()
                .is_some_and(|v| !v.trim().is_empty())
            || self
                .ssl_client_cert
                .as_deref()
                .is_some_and(|v| !v.trim().is_empty())
            || self
                .ssl_client_key
                .as_deref()
                .is_some_and(|v| !v.trim().is_empty());
        if self.kind == DbKind::Sqlite {
            if has_tls {
                bail!("TLS settings are not supported for SQLite connections");
            }
            return Ok(());
        }
        if let Some(mode) = self.ssl_mode {
            mode.query_value(self.kind)?;
        }
        for (label, value) in [
            ("SSL root certificate", self.ssl_root_cert.as_deref()),
            ("SSL client certificate", self.ssl_client_cert.as_deref()),
            ("SSL client key", self.ssl_client_key.as_deref()),
        ] {
            if let Some(value) = value.map(str::trim).filter(|value| !value.is_empty()) {
                validate_tls_path(label, value)?;
            }
        }
        Ok(())
    }

    /// Build a sqlx `any` connection URL.
    pub fn to_url(&self) -> Result<String> {
        self.validate_settings()?;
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

                let mut params: Vec<(&str, String)> = Vec::new();
                if let Some(mode) = self.ssl_mode {
                    let key = match kind {
                        DbKind::Postgres => "sslmode",
                        DbKind::Mysql => "ssl-mode",
                        DbKind::Sqlite => unreachable!(),
                    };
                    params.push((key, mode.query_value(kind)?.to_string()));
                }
                if let Some(path) = self
                    .ssl_root_cert
                    .as_deref()
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                {
                    let key = match kind {
                        DbKind::Postgres => "sslrootcert",
                        DbKind::Mysql => "sslca",
                        DbKind::Sqlite => unreachable!(),
                    };
                    params.push((key, path.to_string()));
                }
                for (value, key) in [
                    (self.ssl_client_cert.as_deref(), "sslcert"),
                    (self.ssl_client_key.as_deref(), "sslkey"),
                ] {
                    if let Some(path) = value.map(str::trim).filter(|v| !v.is_empty()) {
                        params.push((key, path.to_string()));
                    }
                }
                for (index, (key, value)) in params.into_iter().enumerate() {
                    url.push(if index == 0 { '?' } else { '&' });
                    url.push_str(key);
                    url.push('=');
                    url.push_str(&url_encode(&value));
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
    /// Non-secret setting: environment variable name used for the password.
    pub password_env: Option<String>,
    /// Non-secret TLS settings, round-tripped for editing.
    pub ssl_mode: Option<SslMode>,
    pub ssl_root_cert: Option<String>,
    pub ssl_client_cert: Option<String>,
    pub ssl_client_key: Option<String>,
    /// Whether a credential is actually available at runtime (session/env/
    /// keychain). Lets the UI warn instead of surfacing a cryptic auth error.
    pub has_password: bool,
}

fn normalized_opt(value: &Option<String>) -> Option<String> {
    value
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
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
            password_env: normalized_opt(&self.password_env),
            ssl_mode: self.ssl_mode,
            ssl_root_cert: normalized_opt(&self.ssl_root_cert),
            ssl_client_cert: normalized_opt(&self.ssl_client_cert),
            ssl_client_key: normalized_opt(&self.ssl_client_key),
            has_password: self
                .password
                .as_deref()
                .is_some_and(|value| !value.is_empty())
                || self.env_password().is_some(),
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

/// Scrub a raw error chain before it leaves the process: credentials,
/// PII-shaped text (emails/numbers) via redact_for_log, and the configured
/// username. SQLx errors can include the connection URL, so both the raw and
/// percent-encoded password forms must be removed.
fn scrub_error(cfg: &ConnectionConfig, text: &str) -> String {
    let mut t = text.to_string();
    if let Some(password) = cfg.password.as_deref().filter(|value| !value.is_empty()) {
        t = t.replace(password, "***");
        let encoded = url_encode(password);
        if encoded != password {
            t = t.replace(&encoded, "***");
        }
    }
    t = crate::privacy::redact_for_log(&t);
    if let Some(u) = cfg.username.as_deref().filter(|u| !u.is_empty()) {
        let encoded = url_encode(u);
        if encoded != u {
            t = t.replace(&encoded, "***");
        }
        t = t.replace(u, "***");
    }
    t
}

fn scrub_pool_error(cfg: &ConnectionConfig, error: anyhow::Error) -> anyhow::Error {
    anyhow::anyhow!(scrub_error(cfg, &format!("{error:#}")))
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
    let mut resolved = cfg.clone();
    resolved.resolve_password(None);
    let url = match resolved.to_url() {
        Ok(u) => u,
        Err(e) => return finish(false, None, Some(scrub_error(&resolved, &e.to_string()))),
    };
    let opts = match url.parse::<AnyConnectOptions>() {
        Ok(o) => o,
        Err(e) => {
            return finish(
                false,
                None,
                Some(scrub_error(&resolved, &format!("URL parse failed: {e}"))),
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
        Ok(Err(e)) => finish(false, None, Some(scrub_error(&resolved, &format!("{e:#}")))),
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
        let mut resolved = cfg.clone();
        resolved.resolve_password(None);
        let url = resolved
            .to_url()
            .map_err(|error| scrub_pool_error(&resolved, error))?;
        let opts = url
            .parse::<AnyConnectOptions>()
            .map_err(|error| scrub_pool_error(&resolved, anyhow::Error::new(error)))?;
        let pool = AnyPool::connect_with(opts)
            .await
            .map_err(|error| scrub_pool_error(&resolved, anyhow::Error::new(error)))?;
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

    pub fn upsert(&mut self, mut cfg: ConnectionConfig) {
        match self.connections.iter_mut().find(|c| c.id == cfg.id) {
            Some(slot) => {
                // The UI uses an omitted/blank password to mean “keep the
                // existing secret”. Do not accidentally erase it on a metadata
                // edit; an explicitly supplied password still replaces it. If
                // the environment variable name changes, however, the old
                // session credential must not mask the newly selected variable.
                let env_changed =
                    normalized_opt(&cfg.password_env) != normalized_opt(&slot.password_env);
                // Both an omitted field and an empty string are the UI's
                // “keep the current secret” representation. In particular, an
                // empty value must not become a new credential or mask an env
                // change with the previous session value.
                let password_missing = cfg.password.as_deref().is_none_or(str::is_empty);
                if env_changed && password_missing {
                    cfg.password = None;
                } else if password_missing {
                    cfg.password = slot.password.clone();
                }
                *slot = cfg;
            }
            None => self.connections.push(cfg),
        }
    }

    pub fn remove(&mut self, id: &str) -> bool {
        let before = self.connections.len();
        self.connections.retain(|c| c.id != id);
        self.connections.len() != before
    }

    /// Apply session/invocation credentials and environment-injected secrets
    /// to an in-memory store. Explicit runtime secrets win; otherwise an
    /// already-resolved credential is kept; otherwise the connection's env
    /// variable (or [`DEFAULT_PASSWORD_ENV`]) is consulted.
    pub fn apply_runtime_secrets(&mut self, runtime: &HashMap<String, String>) {
        for cfg in &mut self.connections {
            let runtime_secret = runtime.get(&cfg.id).map(String::as_str);
            cfg.resolve_password(runtime_secret);
        }
    }

    /// Load `connections.json` and reconcile credentials against the secret
    /// store (B2/M5):
    /// - keychain hit → the stored secret wins (in-memory `password`);
    /// - keychain miss + legacy plaintext in JSON → migrate into the keychain
    ///   and atomically rewrite `connections.json` without the password;
    /// - keychain unavailable → keep the legacy value in memory for this
    ///   process, but still scrub the plaintext password from the JSON and
    ///   require env/stdin injection on subsequent runs.
    pub fn load_with_secrets(path: &Path, secrets: &dyn SecretStore) -> Self {
        let mut store = Self::load(path);
        let mut needs_rewrite = false;
        let persist_secrets = secrets.persists_secrets();
        // Only credentials retained as an implicit legacy fallback are
        // disabled if the scrub rewrite fails. A valid keychain credential
        // must not be discarded merely because another connection failed.
        let mut legacy_fallbacks = HashSet::new();
        for cfg in store.connections.iter_mut() {
            let legacy = cfg.password.take();
            if !persist_secrets {
                // The application is explicitly env/stdin-only. Scrub legacy
                // plaintext without attempting keychain reads or writes.
                if let Some(legacy) = legacy {
                    cfg.password = Some(legacy);
                    legacy_fallbacks.insert(cfg.id.clone());
                    needs_rewrite = true;
                }
                continue;
            }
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
                                legacy_fallbacks.insert(cfg.id.clone());
                                needs_rewrite = true;
                                tracing::warn!(
                                    "keychain unavailable ({e}); scrubbing legacy plaintext credential for '{conn}' from connections.json; inject it via env or stdin at runtime",
                                    conn = cfg.id
                                );
                            }
                        }
                    }
                }
                Err(e) => {
                    if legacy.is_some() {
                        cfg.password = legacy;
                        legacy_fallbacks.insert(cfg.id.clone());
                        needs_rewrite = true;
                        tracing::warn!(
                            "keychain unavailable ({e}); scrubbing legacy plaintext credential for '{conn}' from connections.json; inject it via env or stdin at runtime",
                            conn = cfg.id
                        );
                    }
                }
            }
        }
        if needs_rewrite {
            if let Err(error) = store.save(path) {
                // Fail closed: if the plaintext-bearing file could not be
                // rewritten, do not keep using its legacy credential as an
                // implicit fallback for this process. Callers can still inject
                // a secret explicitly through env/stdin/session storage.
                tracing::error!(
                    "failed to rewrite {} while scrubbing legacy plaintext credentials: {error:#}; legacy credentials disabled",
                    path.display()
                );
                for cfg in &mut store.connections {
                    if legacy_fallbacks.contains(&cfg.id) {
                        cfg.password = None;
                    }
                }
            }
        }
        store
    }

    /// Push in-memory credentials into the secret store when available, then
    /// persist `connections.json` **without any passwords**. If the secret
    /// store is unavailable (including `DisabledSecretStore`), the credential
    /// is simply not persisted: callers must inject it at runtime via the
    /// configured environment variable or standard input. Secret values are
    /// never logged and never written to disk.
    pub fn save_with_secrets(&self, path: &Path, secrets: &dyn SecretStore) -> Result<()> {
        if !secrets.persists_secrets() {
            // Do not attempt keychain I/O or emit keychain warnings when the
            // application has explicitly disabled persistent secret storage.
            return self.save(path);
        }
        for cfg in &self.connections {
            if let Some(secret) = cfg.password.as_deref().filter(|value| !value.is_empty()) {
                if secrets.set(&cfg.id, secret).is_err() {
                    tracing::warn!(
                        "keychain set failed for '{conn}'; credential is not persisted — inject it via env or stdin at runtime",
                        conn = cfg.id
                    );
                }
            }
        }
        self.save(path)
    }

    /// Remove a connection and delete its keychain entry (warn-only on
    /// failure — an orphaned secret must not block the removal).
    pub fn remove_with_secrets(&mut self, id: &str, secrets: &dyn SecretStore) -> bool {
        let removed = self.remove(id);
        if removed && secrets.persists_secrets() {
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
        // B2/M5: credentials never cross into connections.json anymore; they
        // are injected at runtime (env/stdin/session) or held in a secret store.
        let mut cfg = ConnectionConfig::new("demo", DbKind::Postgres);
        cfg.password = Some("s3cr3t".into());
        let json = serde_json::to_string(&cfg).expect("serialize config");
        assert!(
            !json.contains("\"password\":"),
            "password key leaked: {json}"
        );
        assert!(!json.contains("s3cr3t"), "password value leaked: {json}");
    }

    #[test]
    fn legacy_password_field_still_deserializes() {
        let json = r#"{"id":"legacy-1","name":"old","kind":"postgres","password":"hunter2"}"#;
        let cfg: ConnectionConfig = serde_json::from_str(json).expect("deserialize legacy");
        assert_eq!(cfg.password.as_deref(), Some("hunter2"));
    }

    #[test]
    fn upsert_preserves_an_omitted_password_and_accepts_an_explicit_replacement() {
        let mut store = ConnectionStore::default();
        let mut original = ConnectionConfig::new("original", DbKind::Postgres);
        original.password = Some("old-secret".into());
        let id = original.id.clone();
        store.upsert(original);

        let mut metadata_update = ConnectionConfig::new("renamed", DbKind::Postgres);
        metadata_update.id = id.clone();
        store.upsert(metadata_update);
        assert_eq!(
            store.get(&id).and_then(|cfg| cfg.password.as_deref()),
            Some("old-secret")
        );

        let mut password_update = ConnectionConfig::new("renamed", DbKind::Postgres);
        password_update.id = id.clone();
        password_update.password = Some("new-secret".into());
        store.upsert(password_update);
        assert_eq!(
            store.get(&id).and_then(|cfg| cfg.password.as_deref()),
            Some("new-secret")
        );
    }

    #[test]
    fn changing_password_env_does_not_keep_the_old_session_secret() {
        let mut store = ConnectionStore::default();
        let mut original = ConnectionConfig::new("original", DbKind::Postgres);
        original.password_env = Some("OLD_PASSWORD".into());
        original.password = Some("old-secret".into());
        let id = original.id.clone();
        store.upsert(original);

        let mut metadata_update = ConnectionConfig::new("renamed", DbKind::Postgres);
        metadata_update.id = id.clone();
        metadata_update.password_env = Some("NEW_PASSWORD".into());
        // Empty is also the form's “keep password” value, not an explicit
        // replacement credential.
        metadata_update.password = Some(String::new());
        store.upsert(metadata_update);
        assert!(store
            .get(&id)
            .and_then(|cfg| cfg.password.as_deref())
            .is_none());

        let mut explicit_update = ConnectionConfig::new("renamed", DbKind::Postgres);
        explicit_update.id = id.clone();
        explicit_update.password_env = Some("THIRD_PASSWORD".into());
        explicit_update.password = Some("new-secret".into());
        store.upsert(explicit_update);
        assert_eq!(
            store.get(&id).and_then(|cfg| cfg.password.as_deref()),
            Some("new-secret")
        );
    }

    #[test]
    fn connection_errors_redact_raw_and_encoded_passwords() {
        let mut cfg = ConnectionConfig::new("demo", DbKind::Postgres);
        cfg.username = Some("scanner".into());
        cfg.password = Some("p@ss:word".into());
        let error = scrub_error(
            &cfg,
            "failed postgres://scanner:p%40ss%3Aword@db.internal/scanner",
        );
        assert!(!error.contains("p@ss:word"));
        assert!(!error.contains("p%40ss%3Aword"));
        assert!(!error.contains("scanner"));
    }

    #[test]
    fn connection_errors_redact_percent_encoded_usernames() {
        let mut cfg = ConnectionConfig::new("demo", DbKind::Postgres);
        cfg.username = Some("scanner@example.com".into());
        cfg.password = Some("p@ss:word".into());
        let error = scrub_error(
            &cfg,
            "failed postgres://scanner%40example.com:p%40ss%3Aword@db.internal/app",
        );
        assert!(!error.contains("scanner%40example.com"));
        assert!(!error.contains("scanner@example.com"));
        assert!(!error.contains("p%40ss%3Aword"));
    }

    #[test]
    fn ssl_mode_deserialization_accepts_dialect_spellings() {
        for (value, expected) in [
            ("disabled", SslMode::Disable),
            ("preferred", SslMode::Prefer),
            ("required", SslMode::Require),
            ("verify-ca", SslMode::VerifyCa),
            ("verify_identity", SslMode::VerifyFull),
        ] {
            let json = serde_json::to_string(&value).expect("string JSON");
            let parsed: SslMode = serde_json::from_str(&json).expect("dialect SSL mode");
            assert_eq!(parsed, expected);
        }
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
    fn load_with_secrets_scrubs_legacy_plaintext_when_keychain_fails() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = write_legacy_json(&dir, "legacy-1", "hunter2");

        let store = ConnectionStore::load_with_secrets(&path, &FailingStore);

        let cfg = store.get("legacy-1").expect("connection");
        assert_eq!(
            cfg.password.as_deref(),
            Some("hunter2"),
            "the current process may still use the in-memory legacy credential"
        );
        let json = std::fs::read_to_string(&path).expect("read");
        assert!(
            !json.contains("hunter2") && !json.contains("\"password\":"),
            "plaintext credential must be scrubbed from connections.json: {json}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn failed_legacy_scrub_rewrite_disables_implicit_fallback() {
        use std::os::unix::fs::PermissionsExt as _;

        let dir = tempfile::tempdir().expect("tempdir");
        let path = write_legacy_json(&dir, "legacy-1", "hunter2");
        let mut permissions = std::fs::metadata(dir.path())
            .expect("directory metadata")
            .permissions();
        permissions.set_mode(0o500);
        std::fs::set_permissions(dir.path(), permissions).expect("make directory read-only");

        let store = ConnectionStore::load_with_secrets(&path, &FailingStore);
        assert!(
            store
                .get("legacy-1")
                .and_then(|cfg| cfg.password.as_deref())
                .is_none(),
            "an unscrubbed legacy file must not remain an implicit credential fallback"
        );

        let mut permissions = std::fs::metadata(dir.path())
            .expect("directory metadata")
            .permissions();
        permissions.set_mode(0o700);
        std::fs::set_permissions(dir.path(), permissions).expect("restore directory permissions");
    }

    #[test]
    fn disabled_secret_store_scrubs_legacy_without_keychain_io() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = write_legacy_json(&dir, "legacy-disabled", "hunter2");

        let store = ConnectionStore::load_with_secrets(&path, &crate::config::DisabledSecretStore);
        let cfg = store.get("legacy-disabled").expect("connection");
        assert_eq!(cfg.password.as_deref(), Some("hunter2"));
        let json = std::fs::read_to_string(&path).expect("read");
        assert!(!json.contains("hunter2"));
        assert!(!json.contains("\"password\":"));
    }

    #[test]
    fn disabled_secret_store_never_persists_plaintext_passwords() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("connections.json");
        let mut cfg = ConnectionConfig::new("demo", DbKind::Postgres);
        cfg.host = Some("db.internal".into());
        cfg.username = Some("scanner".into());
        cfg.password = Some("s3cr3t".into());
        let mut store = ConnectionStore::default();
        store.upsert(cfg);

        store
            .save_with_secrets(&path, &crate::config::DisabledSecretStore)
            .expect("save metadata without a secret store");
        let json = std::fs::read_to_string(&path).expect("read");
        assert!(
            !json.contains("s3cr3t") && !json.contains("\"password\":"),
            "plaintext credential leaked into connections.json: {json}"
        );
        let reloaded = ConnectionStore::load(&path);
        let cfg = reloaded.connections.first().expect("connection");
        assert!(cfg.password.is_none());
        assert!(
            !reloaded
                .connections
                .first()
                .expect("connection")
                .summary()
                .has_password
        );
    }

    #[test]
    fn runtime_secret_and_environment_injection_resolve_without_storage() {
        let env_name = format!("PIISCAN_TEST_DB_PASSWORD_{}", uuid::Uuid::new_v4().simple());
        let mut cfg = ConnectionConfig::new("env-demo", DbKind::Postgres);
        cfg.password_env = Some(env_name.clone());
        let id = cfg.id.clone();
        std::env::set_var(&env_name, "from-env");
        let mut store = ConnectionStore::default();
        store.connections.push(cfg);

        store.apply_runtime_secrets(&HashMap::new());
        assert_eq!(store.connections[0].password.as_deref(), Some("from-env"));
        assert!(store.connections[0].summary().has_password);

        // An explicit per-invocation secret wins over the environment.
        let mut runtime = HashMap::new();
        runtime.insert(id, "from-stdin".to_string());
        store.apply_runtime_secrets(&runtime);
        assert_eq!(store.connections[0].password.as_deref(), Some("from-stdin"));
        std::env::remove_var(&env_name);

        let mut session = ConnectionConfig::new("session-only", DbKind::Postgres);
        session.password = Some("explicit-session".into());
        let mut session_store = ConnectionStore::default();
        session_store.connections.push(session);
        session_store.apply_runtime_secrets(&runtime);
        assert_eq!(
            session_store.connections[0].password.as_deref(),
            Some("explicit-session")
        );
    }

    #[test]
    fn tls_settings_build_dialect_specific_urls_and_parse() {
        let mut pg = ConnectionConfig::new("pg", DbKind::Postgres);
        pg.host = Some("db.internal".into());
        pg.username = Some("scanner".into());
        pg.database = Some("app".into());
        pg.ssl_mode = Some(SslMode::VerifyFull);
        pg.ssl_root_cert = Some("/etc/ssl/ca cert #1.pem".into());
        pg.ssl_client_cert = Some("/etc/ssl/client.pem".into());
        pg.ssl_client_key = Some("/etc/ssl/client.key".into());
        let url = pg.to_url().expect("postgres TLS URL");
        assert!(url.contains("sslmode=verify-full"), "{url}");
        assert!(url.contains("sslrootcert="), "{url}");
        assert!(url.contains("sslcert="), "{url}");
        assert!(url.contains("sslkey="), "{url}");
        let any = url
            .parse::<AnyConnectOptions>()
            .expect("postgres URL parses");
        let parsed = sqlx::postgres::PgConnectOptions::try_from(&any)
            .expect("sqlx parses postgres TLS options");
        assert!(matches!(
            parsed.get_ssl_mode(),
            sqlx::postgres::PgSslMode::VerifyFull
        ));

        let mut mysql = ConnectionConfig::new("mysql", DbKind::Mysql);
        mysql.host = Some("db.internal".into());
        mysql.username = Some("scanner".into());
        mysql.database = Some("app".into());
        mysql.ssl_mode = Some(SslMode::VerifyFull);
        mysql.ssl_root_cert = Some("/etc/ssl/ca.pem".into());
        let url = mysql.to_url().expect("mysql TLS URL");
        assert!(url.contains("ssl-mode=verify_identity"), "{url}");
        assert!(url.contains("sslca="), "{url}");
        let any = url.parse::<AnyConnectOptions>().expect("mysql URL parses");
        let parsed = sqlx::mysql::MySqlConnectOptions::try_from(&any)
            .expect("sqlx parses mysql TLS options");
        assert!(matches!(
            parsed.get_ssl_mode(),
            sqlx::mysql::MySqlSslMode::VerifyIdentity
        ));

        let mut sqlite = ConnectionConfig::new("sqlite", DbKind::Sqlite);
        sqlite.sqlite_path = Some("/tmp/x.db".into());
        sqlite.ssl_mode = Some(SslMode::Require);
        assert!(sqlite.to_url().is_err(), "SQLite must reject TLS settings");

        let mut mysql_allow = ConnectionConfig::new("mysql", DbKind::Mysql);
        mysql_allow.host = Some("db.internal".into());
        mysql_allow.ssl_mode = Some(SslMode::Allow);
        assert!(
            mysql_allow.to_url().is_err(),
            "MySQL must reject PostgreSQL-only sslmode allow"
        );

        let mut bad_env = ConnectionConfig::new("bad-env", DbKind::Postgres);
        bad_env.host = Some("db.internal".into());
        bad_env.password_env = Some("BAD=NAME".into());
        assert!(bad_env.to_url().is_err());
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
