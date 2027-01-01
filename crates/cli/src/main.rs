//! piiscan-cli — secondary command-line interface.
//! The desktop GUI (crates/app) is the primary experience; this CLI mirrors
//! the same core capabilities for scripting/automation.
use std::collections::HashMap;
use std::io::Write;
use std::sync::Arc;

use anyhow::{bail, Context as _, Result};
use clap::{Args, Parser, Subcommand};
use piiscan_core::ai::AiEngine;
use piiscan_core::config::{AppPaths, DisabledSecretStore};
use piiscan_core::db::{test_connection, ConnectionConfig, ConnectionStore, DbKind, SslMode};
use piiscan_core::models::ModelManager;
use piiscan_core::rules::RuleEngine;
use piiscan_core::scan::result_store::{PruneReport, ResultStore};
use piiscan_core::scan::{
    retention_protected_run_ids, run_scan_once, ScanContext, ScanMode, ScanOptions,
};

#[derive(Parser)]
#[command(
    name = "piiscan-cli",
    version,
    about = "piiscan database PII scanner (CLI)"
)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
    /// Machine-readable JSON output where applicable.
    #[arg(long, global = true)]
    json: bool,
}

/// Runtime-only credential injection. None of these values is written to
/// connections.json; use an environment variable for subsequent invocations.
#[derive(Args, Clone, Default)]
struct SecretInjection {
    /// Runtime password for this invocation (legacy compatible; not persisted).
    #[arg(long)]
    password: Option<String>,
    /// Read one password line from stdin for this invocation.
    #[arg(long)]
    password_stdin: bool,
    /// Environment variable name to use for this invocation (or save on add).
    #[arg(long)]
    password_env: Option<String>,
}

#[derive(Subcommand)]
enum Cmd {
    /// Manage database connections.
    Conn {
        #[command(subcommand)]
        cmd: ConnCmd,
    },
    /// Run a scan.
    Scan {
        /// Connection id or name.
        #[arg(long)]
        conn: String,
        /// meta = schema/columns only (no cell reads); full = stream cells.
        #[arg(long, default_value = "full")]
        mode: String,
        /// Comma-separated "schema.table" or table allowlist (empty = all).
        #[arg(long, default_value = "")]
        tables: String,
        /// Cap scanned rows (0 = unlimited).
        #[arg(long, default_value_t = 0)]
        max_rows: u64,
        /// Deterministic sampling rate (1.0 = every row).
        #[arg(long, default_value_t = 1.0)]
        sample_rate: f64,
        /// Rows per DB round-trip.
        #[arg(long, default_value_t = 5_000)]
        batch_size: usize,
        /// Request the (optional) AI review pass.
        #[arg(long)]
        ai: bool,
        #[command(flatten)]
        secrets: SecretInjection,
    },
    /// Manage persisted scan runs and sidecar retention.
    Runs {
        #[command(subcommand)]
        cmd: RunsCmd,
    },
    /// Manage Hugging Face models.
    Models {
        #[command(subcommand)]
        cmd: ModelsCmd,
    },
    /// Show effective settings.
    Settings,
}

#[derive(Subcommand)]
#[allow(clippy::large_enum_variant)] // clap command payload; keep the public flags flat.
enum ConnCmd {
    /// Add or update a connection.
    Add {
        #[arg(long)]
        name: String,
        /// postgres | mysql | sqlite
        #[arg(long)]
        kind: String,
        #[arg(long)]
        host: Option<String>,
        #[arg(long)]
        port: Option<u16>,
        #[arg(long)]
        user: Option<String>,
        #[arg(long)]
        database: Option<String>,
        /// Absolute path to the SQLite file.
        #[arg(long)]
        sqlite_path: Option<String>,
        /// TLS mode: disable/allow/prefer/require/verify-ca/verify-full.
        #[arg(long)]
        ssl_mode: Option<String>,
        /// CA/root certificate path (PG sslrootcert, MySQL sslca).
        #[arg(long)]
        ssl_root_cert: Option<String>,
        /// Client certificate path.
        #[arg(long)]
        ssl_client_cert: Option<String>,
        /// Client private key path.
        #[arg(long)]
        ssl_client_key: Option<String>,
        #[command(flatten)]
        secrets: SecretInjection,
    },
    /// List connections.
    List,
    /// Test connectivity for a connection id or name.
    Test {
        target: String,
        #[command(flatten)]
        secrets: SecretInjection,
    },
    /// Remove a connection by id.
    Remove { id: String },
}

#[derive(Subcommand)]
enum RunsCmd {
    /// List persisted runs.
    List {
        #[arg(long, default_value_t = 50)]
        limit: usize,
        #[arg(long, default_value_t = 0)]
        offset: u64,
    },
    /// Delete a persisted run sidecar.
    Delete { run_id: String },
    /// Apply settings.json sidecar retention now.
    Prune,
}

#[derive(Subcommand)]
enum ModelsCmd {
    /// List the recommendation catalog and installed models.
    List,
    /// Download a catalog model by key.
    Download { key: String },
    /// Remove an installed model by key.
    Remove { key: String },
    /// Search the Hugging Face hub.
    Search { query: String },
}

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn")),
        )
        .with_writer(std::io::stderr)
        .init();
    if let Err(e) = run().await {
        eprintln!("error: {e:#}");
        std::process::exit(1);
    }
}

async fn run() -> Result<()> {
    let cli = Cli::parse();
    let paths = AppPaths::resolve();
    paths.ensure_dirs()?;

    match cli.cmd {
        Cmd::Conn { cmd } => conn_cmd(cli.json, &paths, cmd).await,
        Cmd::Scan {
            conn,
            mode,
            tables,
            max_rows,
            sample_rate,
            batch_size,
            ai,
            secrets,
        } => {
            scan_cmd(
                cli.json,
                &paths,
                &conn,
                &mode,
                &tables,
                max_rows,
                sample_rate,
                batch_size,
                ai,
                &secrets,
            )
            .await
        }
        Cmd::Runs { cmd } => runs_cmd(cli.json, &paths, cmd).await,
        Cmd::Models { cmd } => models_cmd(cli.json, &paths, cmd).await,
        Cmd::Settings => {
            let settings = piiscan_core::load_settings(&paths);
            println!("{}", serde_json::to_string_pretty(&settings)?);
            Ok(())
        }
    }
}

fn secret_store() -> DisabledSecretStore {
    DisabledSecretStore
}

fn load_store(paths: &AppPaths) -> ConnectionStore {
    let mut store = ConnectionStore::load_with_secrets(&paths.connections_file(), &secret_store());
    store.apply_runtime_secrets(&HashMap::new());
    store
}

fn read_stdin_password() -> Result<String> {
    let mut line = String::new();
    std::io::stdin()
        .read_line(&mut line)
        .context("failed to read password from stdin")?;
    while line.ends_with('\n') || line.ends_with('\r') {
        line.pop();
    }
    if line.is_empty() {
        bail!("stdin password must not be empty");
    }
    Ok(line)
}

/// Apply command-line runtime secrets without persisting their values. The
/// environment variable *name* is metadata and may be saved by `conn add`.
fn apply_secret_injection(cfg: &mut ConnectionConfig, secrets: &SecretInjection) -> Result<()> {
    if secrets.password_stdin && secrets.password.is_some() {
        bail!("use only one of --password and --password-stdin");
    }
    if let Some(env) = secrets.password_env.as_deref() {
        if env.trim().is_empty() {
            bail!("--password-env must name an environment variable");
        }
        cfg.password_env = Some(env.to_string());
        // An explicit environment override must not be masked by a credential
        // resolved earlier from the connection's previous environment name.
        if !secrets.password_stdin && secrets.password.is_none() {
            cfg.password = None;
        }
    }
    if secrets.password_stdin {
        cfg.password = Some(read_stdin_password()?);
    } else if let Some(password) = secrets.password.as_deref() {
        cfg.password = Some(password.to_string());
    }
    Ok(())
}

fn find_conn(store: &ConnectionStore, target: &str) -> Result<ConnectionConfig> {
    if let Some(c) = store.get(target) {
        return Ok(c.clone());
    }
    store
        .connections
        .iter()
        .find(|c| c.name.eq_ignore_ascii_case(target))
        .cloned()
        .with_context(|| format!("no connection matching {target:?} (by id or name)"))
}
async fn conn_cmd(json: bool, paths: &AppPaths, cmd: ConnCmd) -> Result<()> {
    match cmd {
        ConnCmd::Add {
            name,
            kind,
            host,
            port,
            user,
            database,
            sqlite_path,
            ssl_mode,
            ssl_root_cert,
            ssl_client_cert,
            ssl_client_key,
            secrets,
        } => {
            let kind =
                DbKind::from_loose(&kind).with_context(|| format!("unknown db kind {kind:?}"))?;
            let mut cfg = ConnectionConfig::new(name, kind);
            cfg.host = host;
            cfg.port = port;
            cfg.username = user;
            cfg.database = database;
            cfg.sqlite_path = sqlite_path;
            cfg.ssl_mode = ssl_mode
                .as_deref()
                .map(|value| {
                    SslMode::from_loose(value)
                        .ok_or_else(|| anyhow::anyhow!("unknown ssl mode {value:?}"))
                })
                .transpose()?;
            cfg.ssl_root_cert = ssl_root_cert;
            cfg.ssl_client_cert = ssl_client_cert;
            cfg.ssl_client_key = ssl_client_key;
            apply_secret_injection(&mut cfg, &secrets)?;
            cfg.to_url()?; // validate early
            let mut store = load_store(paths);
            store.upsert(cfg.clone());
            store.save_with_secrets(&paths.connections_file(), &secret_store())?;
            if cfg.password.is_some() {
                eprintln!("warning: runtime password was not saved; use --password-env or an environment variable for later commands");
            }
            if json {
                // Redacted DTO — the full config (password) must never be
                // serialized across the CLI boundary (S2/S6).
                println!("{}", serde_json::to_string_pretty(&cfg.summary())?);
            } else {
                println!("saved connection {} [id={}]", cfg.masked_display(), cfg.id);
            }
            Ok(())
        }
        ConnCmd::List => {
            let store = load_store(paths);
            if json {
                let summaries: Vec<_> = store.connections.iter().map(|c| c.summary()).collect();
                println!("{}", serde_json::to_string_pretty(&summaries)?);
            } else {
                for c in &store.connections {
                    println!("{}  [{}]", c.id, c.masked_display());
                }
            }
            Ok(())
        }
        ConnCmd::Test { target, secrets } => {
            let mut cfg = find_conn(&load_store(paths), &target)?;
            apply_secret_injection(&mut cfg, &secrets)?;
            let r = test_connection(&cfg).await;
            if json {
                println!("{}", serde_json::to_string_pretty(&r)?);
            } else if r.ok {
                println!(
                    "OK  {} ({} ms, server: {})",
                    cfg.masked_display(),
                    r.latency_ms,
                    r.server_version.as_deref().unwrap_or("?")
                );
            } else {
                bail!("FAILED: {}", r.error.as_deref().unwrap_or("unknown"));
            }
            Ok(())
        }
        ConnCmd::Remove { id } => {
            let mut store = load_store(paths);
            let secrets = secret_store();
            if store.remove_with_secrets(&id, &secrets) {
                store.save_with_secrets(&paths.connections_file(), &secrets)?;
                println!("removed {id}");
            } else {
                bail!("no connection with id {id:?}");
            }
            Ok(())
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn scan_cmd(
    json: bool,
    paths: &AppPaths,
    conn: &str,
    mode: &str,
    tables: &str,
    max_rows: u64,
    sample_rate: f64,
    batch_size: usize,
    ai: bool,
    secrets: &SecretInjection,
) -> Result<()> {
    let store = load_store(paths);
    let mut cfg = find_conn(&store, conn)?;
    apply_secret_injection(&mut cfg, secrets)?;
    let kind = cfg.kind;
    let pool = piiscan_core::db::PoolCache::new()
        .pool(&cfg)
        .await
        .context("failed to connect")?;

    let settings = piiscan_core::load_settings(paths);
    let models = ModelManager::new(paths);
    let ctx = Arc::new(ScanContext {
        pool,
        kind,
        engine: Arc::new(RuleEngine::with_paths(paths)),
        ai: Arc::new(AiEngine::new(&settings, &models, paths)),
        _models: Arc::new(models),
        options: ScanOptions {
            mode: match mode {
                "meta" => ScanMode::MetaOnly,
                "full" => ScanMode::Full,
                other => bail!("unknown mode {other:?} (meta|full)"),
            },
            tables: tables
                .split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect(),
            batch_size,
            max_rows,
            sample_rate,
            ai_review: ai,
            include_clean: false,
        },
        label: cfg.masked_display(),
    });

    let result = run_scan_once(ctx).await;
    if json {
        println!("{}", serde_json::to_string_pretty(&result)?);
        return Ok(());
    }
    let s = &result.summary;
    println!(
        "scan {} — {} | tables {}/{} | rows {} | findings {} | {} ms",
        s.run_id,
        s.connection_label,
        s.tables_done,
        s.tables_total,
        s.rows_scanned,
        s.findings_total,
        s.duration_ms
    );
    for note in &s.ai_notes {
        println!("  ai: {note}");
    }
    for t in &result.tables {
        let n = t.findings.len() + t.meta_risks.len();
        if let Some(err) = &t.error {
            println!("  [{n}] {}.{} — error: {err}", t.schema, t.table);
            continue;
        }
        if n == 0 {
            continue;
        }
        println!(
            "  {}.{} — {} cell findings, {} meta risks",
            t.schema,
            t.table,
            t.findings.len(),
            t.meta_risks.len()
        );
        for f in t.findings.iter().take(10) {
            println!(
                "    row {} col {} — {} ({:.2}, {})",
                f.row_no,
                f.column,
                f.finding.pii_type.label_en(),
                f.finding.confidence,
                f.finding.detail
            );
        }
        for r in t.meta_risks.iter().take(10) {
            println!(
                "    col {} — {} ({:.2}, {})",
                r.column,
                r.pii_type.label_en(),
                r.confidence,
                r.reason
            );
        }
    }
    Ok(())
}
async fn runs_cmd(json: bool, paths: &AppPaths, cmd: RunsCmd) -> Result<()> {
    match cmd {
        RunsCmd::List { limit, offset } => {
            let page = ResultStore::list_persisted_runs(paths, limit, offset).await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&page)?);
            } else {
                for run in &page.items {
                    println!(
                        "{}  {}  {}  rows={} findings={}",
                        run.summary.run_id,
                        run.summary.connection_label,
                        format_args!("{:?}", run.summary.status),
                        run.summary.rows_scanned,
                        run.summary.findings_total
                    );
                }
                if page.has_more {
                    println!(
                        "next offset: {}",
                        page.next_offset.unwrap_or(offset + limit as u64)
                    );
                }
            }
            Ok(())
        }
        RunsCmd::Delete { run_id } => {
            let removed = ResultStore::delete_run(paths, &run_id)?;
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(
                        &serde_json::json!({ "removed": removed, "run_id": run_id })
                    )?
                );
            } else if removed {
                println!("removed {run_id}");
            } else {
                bail!("no persisted run with id {run_id:?}");
            }
            Ok(())
        }
        RunsCmd::Prune => {
            let settings = piiscan_core::config::try_load_settings(paths)?;
            let report: PruneReport = ResultStore::prune_runs(
                paths,
                &settings.sidecar_retention(),
                &retention_protected_run_ids(),
            )?;
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                println!(
                    "removed {} runs ({} bytes); remaining {} runs ({} bytes)",
                    report.removed_run_ids.len(),
                    report.removed_bytes,
                    report.remaining_runs,
                    report.remaining_bytes
                );
                for run_id in &report.failed_run_ids {
                    eprintln!("warning: failed to remove {run_id}");
                }
            }
            if !report.failed_run_ids.is_empty() {
                bail!(
                    "failed to remove sidecars: {}",
                    report.failed_run_ids.join(", ")
                );
            }
            Ok(())
        }
    }
}

async fn models_cmd(json: bool, paths: &AppPaths, cmd: ModelsCmd) -> Result<()> {
    let models = ModelManager::new(paths);
    match cmd {
        ModelsCmd::List => {
            let installed: HashMap<String, _> = models
                .installed()
                .into_iter()
                .map(|m| (m.key.clone(), m))
                .collect();
            if json {
                let mut out = Vec::new();
                for c in piiscan_core::models::catalog::catalog() {
                    let mut v = serde_json::to_value(&c)?;
                    if let Some(o) = v.as_object_mut() {
                        o.insert(
                            "installed".into(),
                            serde_json::json!(installed.contains_key(c.key)),
                        );
                    }
                    out.push(v);
                }
                println!("{}", serde_json::to_string_pretty(&out)?);
            } else {
                println!("RECOMMENDED CATALOG");
                for c in piiscan_core::models::catalog::catalog() {
                    let mark = if installed.contains_key(c.key) {
                        " [installed]"
                    } else {
                        ""
                    };
                    println!(
                        "  {:<38} {:<42} {:>8}  {}{}",
                        c.key,
                        c.display_name,
                        c.size_hint,
                        c.kind.label_en(),
                        mark
                    );
                    println!("      {} — {}", c.purpose_ko, c.url());
                }
                let non_catalog: Vec<_> = installed
                    .values()
                    .filter(|m| {
                        !piiscan_core::models::catalog::catalog()
                            .iter()
                            .any(|c| c.key == m.key)
                    })
                    .collect();
                if !non_catalog.is_empty() {
                    println!("\nINSTALLED (non-catalog)");
                    for m in non_catalog {
                        println!("  {} — {} ({})", m.key, m.display_name, m.repo);
                    }
                }
            }
            Ok(())
        }
        ModelsCmd::Download { key } => {
            eprintln!("downloading {key} …");
            let m = models
                .download_catalog_model(&key, &|p| {
                    let pct = p
                        .total
                        .map(|t| format!(" {:.1}%", p.downloaded as f64 * 100.0 / t as f64))
                        .unwrap_or_default();
                    eprint!("\r  {}{}          ", p.file, pct);
                    let _ = std::io::stderr().flush();
                })
                .await?;
            eprintln!();
            println!(
                "installed {} ({} bytes, sha256={})",
                m.key,
                m.size_bytes,
                m.sha256.as_deref().unwrap_or("-")
            );
            Ok(())
        }
        ModelsCmd::Remove { key } => {
            if models.remove(&key)? {
                println!("removed {key}");
            } else {
                bail!("no installed model with key {key:?}");
            }
            Ok(())
        }
        ModelsCmd::Search { query } => {
            let results = models.search_hf(&query, 15).await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&results)?);
            } else {
                for m in results {
                    println!(
                        "{:<60} downloads={:<9} likes={}",
                        m.id, m.downloads, m.likes
                    );
                }
            }
            Ok(())
        }
    }
}
