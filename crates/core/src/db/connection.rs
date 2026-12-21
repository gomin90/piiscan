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
                Ok(format!("sqlite://{}", p))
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
/// Percent-encode everything outside the RFC 3986 unreserved set.
fn url_encode(s: &str) -> String {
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
