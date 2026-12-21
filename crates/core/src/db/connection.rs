//! Database connections: kinds, configs, URL building, credential store,
//! and a process-wide connection pool cache.
use std::collections::HashMap;
use std::path::Path;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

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
    /// Stored in plain JSON under the user data dir (documented limitation;
    /// OS keychain integration is on the roadmap).
    #[serde(default)]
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
                Ok(format!("sqlite://{}?mode=ro", p))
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
                "{} [{}] {}@{}:{}/{}",
                self.name,
                self.kind.label(),
                self.username.as_deref().unwrap_or("-"),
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
        Err(e) => return finish(false, None, Some(e.to_string())),
    };
    let opts = match url.parse::<AnyConnectOptions>() {
        Ok(o) => o,
        Err(e) => return finish(false, None, Some(format!("URL parse failed: {e}"))),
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
        Ok(Err(e)) => finish(false, None, Some(format!("{e:#}"))),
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
        assert!(!json.contains("password"), "password key leaked: {json}");
        assert!(!json.contains("s3cr3t"), "password value leaked: {json}");
        assert!(json.contains("\"name\":\"demo\""));
        assert!(json.contains("\"host\":\"db.internal\""));
        assert!(json.contains("\"username\":\"scanner\""));
        assert!(json.contains("\"database\":\"app\""));
        assert!(json.contains("\"port\":5432"));
    }

    #[test]
    fn full_config_serialization_keeps_password_for_persistence() {
        let mut cfg = ConnectionConfig::new("demo", DbKind::Postgres);
        cfg.password = Some("s3cr3t".into());
        let json = serde_json::to_string(&cfg).expect("serialize config");
        assert!(
            json.contains("\"password\":\"s3cr3t\""),
            "connections.json persistence regression: {json}"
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
}
