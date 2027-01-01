//! Metadata-only preflight and scan planning for P1.
//! No source-table COUNT(*) is used: estimates come from DB catalogs.
use std::time::Duration;

use anyhow::Result;
use serde::{Deserialize, Serialize};
use sqlx::Row as _;

use crate::db::connection::DbKind;
use crate::db::metadata::{list_columns, TableInfo};

use super::{ScanContext, ScanMode};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScanStrategy {
    Full,
    Sample,
    Partition,
    Chunked,
    Incremental,
    Metadata,
}

impl ScanStrategy {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Full => "full",
            Self::Sample => "sample",
            Self::Partition => "partition",
            Self::Chunked => "chunked",
            Self::Incremental => "incremental",
            Self::Metadata => "metadata",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PreflightColumn {
    pub name: String,
    pub data_type: String,
    pub is_primary_key: bool,
    pub is_nullable: bool,
    pub is_binary: bool,
    pub excluded: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TablePreflight {
    pub table_id: String,
    pub schema: String,
    pub table: String,
    pub kind: String,
    pub columns: Vec<PreflightColumn>,
    pub indexes: usize,
    pub partitioned: bool,
    pub estimated_rows: Option<i64>,
    pub estimated_bytes: Option<i64>,
    pub estimate_source: String,
    pub change_column: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScanPlan {
    pub scan_id: String,
    pub table_id: String,
    pub schema: String,
    pub table: String,
    pub strategy: ScanStrategy,
    pub reason: String,
    pub risks: Vec<String>,
    pub estimated_rows: Option<i64>,
    pub estimated_bytes: Option<i64>,
    pub estimate_source: String,
    pub cursor_strategy: String,
    pub sampling_rate: f64,
    pub resume_supported: bool,
    pub partitioned: bool,
    pub incremental_supported: bool,
    pub preflight: TablePreflight,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PlanReport {
    pub plans: Vec<ScanPlan>,
    pub errors: Vec<String>,
}

pub async fn preflight_table(ctx: &ScanContext, table: &TableInfo) -> Result<TablePreflight> {
    let columns = list_columns(ctx.kind, &ctx.pool, &table.schema, &table.name).await?;
    let preflight_columns: Vec<PreflightColumn> = columns
        .iter()
        .map(|column| {
            let binary = is_binary(&column.data_type);
            PreflightColumn {
                name: column.name.clone(),
                data_type: column.data_type.clone(),
                is_primary_key: column.is_primary_key,
                is_nullable: column.is_nullable,
                is_binary: binary,
                excluded: binary && !column.is_primary_key,
            }
        })
        .collect();
    let (estimated_rows, estimated_bytes, estimate_source) = estimate_table(ctx, table).await;
    let indexes = index_count(ctx, table).await.unwrap_or(0);
    let partitioned = partitioned(ctx, table).await.unwrap_or(false);
    let change_column = preflight_columns
        .iter()
        .find(|column| {
            matches!(
                column.name.to_ascii_lowercase().as_str(),
                "updated_at" | "modified_at" | "change_ts" | "last_modified"
            ) && matches!(
                column.data_type.to_ascii_lowercase().as_str(),
                "timestamp" | "datetime" | "timestamptz" | "date"
            )
        })
        .map(|column| column.name.clone());
    Ok(TablePreflight {
        table_id: format!("{}.{}", table.schema, table.name),
        schema: table.schema.clone(),
        table: table.name.clone(),
        kind: table.kind.clone(),
        columns: preflight_columns,
        indexes,
        partitioned,
        estimated_rows,
        estimated_bytes,
        estimate_source,
        change_column,
    })
}

async fn estimate_table(
    ctx: &ScanContext,
    table: &TableInfo,
) -> (Option<i64>, Option<i64>, String) {
    match ctx.kind {
        DbKind::Sqlite => {
            let pages = sqlx::query_scalar::<sqlx::Any, i64>("PRAGMA page_count")
                .fetch_one(&ctx.pool)
                .await
                .ok();
            let page_size = sqlx::query_scalar::<sqlx::Any, i64>("PRAGMA page_size")
                .fetch_one(&ctx.pool)
                .await
                .ok();
            let bytes = pages.zip(page_size).map(|(p, s)| p.saturating_mul(s));
            let stat = sqlx::query("SELECT stat FROM sqlite_stat1 WHERE tbl=?1")
                .bind(&table.name)
                .fetch_optional(&ctx.pool)
                .await
                .ok()
                .flatten();
            let rows = stat
                .and_then(|row| row.try_get::<String, _>(0).ok())
                .and_then(|value| value.split_whitespace().next()?.parse::<i64>().ok());
            let source = if rows.is_some() {
                "sqlite_stat1 + database pages (estimated)"
            } else {
                "database pages only; row estimate unavailable (estimated)"
            };
            (rows, bytes, source.into())
        }
        DbKind::Postgres => {
            let schema_placeholder = ctx.kind.placeholder(1);
            let table_placeholder = ctx.kind.placeholder(2);
            let sql = format!(
                "SELECT c.reltuples, pg_catalog.pg_total_relation_size(c.oid)
                 FROM pg_catalog.pg_class c
                 JOIN pg_catalog.pg_namespace n ON n.oid=c.relnamespace
                 WHERE n.nspname={schema_placeholder} AND c.relname={table_placeholder}"
            );
            let row = sqlx::query(sqlx::AssertSqlSafe(sql))
                .bind(&table.schema)
                .bind(&table.name)
                .fetch_optional(&ctx.pool)
                .await
                .ok()
                .flatten();
            let rows = row.as_ref().and_then(|row| {
                // pg_class.reltuples is REAL (float4), not DOUBLE. PostgreSQL
                // uses -1 for "statistics not collected"; surface that as an
                // unavailable estimate rather than a negative row count.
                row.try_get::<Option<f32>, _>(0)
                    .ok()
                    .flatten()
                    .map(|value| value.round() as i64)
                    .filter(|value| *value >= 0)
            });
            let bytes = row
                .as_ref()
                .and_then(|row| row.try_get::<Option<i64>, _>(1).ok().flatten());
            (
                rows,
                bytes,
                "pg_class.reltuples + pg_total_relation_size (estimated)".into(),
            )
        }
        DbKind::Mysql => {
            let schema_placeholder = ctx.kind.placeholder(1);
            let table_placeholder = ctx.kind.placeholder(2);
            let sql = format!(
                "SELECT table_rows, data_length + index_length
                 FROM information_schema.tables
                 WHERE table_schema={schema_placeholder} AND table_name={table_placeholder}"
            );
            let row = sqlx::query(sqlx::AssertSqlSafe(sql))
                .bind(&table.schema)
                .bind(&table.name)
                .fetch_optional(&ctx.pool)
                .await
                .ok()
                .flatten();
            let rows = row
                .as_ref()
                .and_then(|row| row.try_get::<Option<i64>, _>(0).ok().flatten());
            let bytes = row
                .as_ref()
                .and_then(|row| row.try_get::<Option<i64>, _>(1).ok().flatten());
            (
                rows,
                bytes,
                "information_schema table_rows + data/index lengths (estimated)".into(),
            )
        }
    }
}

async fn index_count(ctx: &ScanContext, table: &TableInfo) -> Option<usize> {
    let future = async {
        match ctx.kind {
            DbKind::Sqlite => {
                let quoted = ctx.kind.quote_ident(&table.name);
                let rows = sqlx::query(sqlx::AssertSqlSafe(format!("PRAGMA index_list({quoted})")))
                    .fetch_all(&ctx.pool)
                    .await?;
                Ok::<usize, anyhow::Error>(rows.len())
            }
            DbKind::Postgres => {
                let schema_placeholder = ctx.kind.placeholder(1);
                let table_placeholder = ctx.kind.placeholder(2);
                let sql = format!(
                    "SELECT i.indexrelid::text FROM pg_catalog.pg_index i
                     JOIN pg_catalog.pg_class c ON c.oid=i.indrelid
                     JOIN pg_catalog.pg_namespace n ON n.oid=c.relnamespace
                     WHERE n.nspname={schema_placeholder} AND c.relname={table_placeholder}"
                );
                let rows = sqlx::query(sqlx::AssertSqlSafe(sql))
                    .bind(&table.schema)
                    .bind(&table.name)
                    .fetch_all(&ctx.pool)
                    .await?;
                Ok(rows.len())
            }
            DbKind::Mysql => {
                let schema_placeholder = ctx.kind.placeholder(1);
                let table_placeholder = ctx.kind.placeholder(2);
                let sql = format!(
                    "SELECT DISTINCT index_name FROM information_schema.statistics
                     WHERE table_schema={schema_placeholder} AND table_name={table_placeholder}"
                );
                let rows = sqlx::query(sqlx::AssertSqlSafe(sql))
                    .bind(&table.schema)
                    .bind(&table.name)
                    .fetch_all(&ctx.pool)
                    .await?;
                Ok(rows.len())
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(5), future)
        .await
        .ok()?
        .ok()
}

async fn partitioned(ctx: &ScanContext, table: &TableInfo) -> Option<bool> {
    let future = async {
        match ctx.kind {
            DbKind::Sqlite => Ok::<bool, anyhow::Error>(false),
            DbKind::Postgres => {
                let schema_placeholder = ctx.kind.placeholder(1);
                let table_placeholder = ctx.kind.placeholder(2);
                let sql = format!(
                    "SELECT EXISTS (
                       SELECT 1 FROM pg_catalog.pg_partitioned_table p
                       WHERE p.partrelid=c.oid
                     )
                     FROM pg_catalog.pg_class c
                     JOIN pg_catalog.pg_namespace n ON n.oid=c.relnamespace
                     WHERE n.nspname={schema_placeholder} AND c.relname={table_placeholder}"
                );
                let value = sqlx::query_scalar::<sqlx::Any, bool>(sqlx::AssertSqlSafe(sql))
                    .bind(&table.schema)
                    .bind(&table.name)
                    .fetch_one(&ctx.pool)
                    .await?;
                Ok(value)
            }
            DbKind::Mysql => {
                let schema_placeholder = ctx.kind.placeholder(1);
                let table_placeholder = ctx.kind.placeholder(2);
                let sql = format!(
                    "SELECT partition_name FROM information_schema.partitions
                     WHERE table_schema={schema_placeholder} AND table_name={table_placeholder}
                       AND partition_name IS NOT NULL LIMIT 1"
                );
                let row = sqlx::query(sqlx::AssertSqlSafe(sql))
                    .bind(&table.schema)
                    .bind(&table.name)
                    .fetch_optional(&ctx.pool)
                    .await?;
                Ok(row.is_some())
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(5), future)
        .await
        .ok()?
        .ok()
}

fn is_binary(data_type: &str) -> bool {
    let value = data_type.to_ascii_lowercase();
    [
        "bytea",
        "blob",
        "binary",
        "varbinary",
        "longblob",
        "mediumblob",
        "tinyblob",
        "image",
    ]
    .iter()
    .any(|kind| value.contains(kind))
}

pub async fn plan_tables(ctx: &ScanContext, run_id: &str, tables: &[TableInfo]) -> PlanReport {
    let mut report = PlanReport::default();
    for table in tables {
        match preflight_table(ctx, table).await {
            Ok(preflight) => report.plans.push(make_plan(
                run_id,
                preflight,
                ctx.options.mode,
                ctx.options.sample_rate,
            )),
            Err(error) => {
                let message = format!("preflight {}.{}: {error:#}", table.schema, table.name);
                report.errors.push(message.clone());
                let preflight = TablePreflight {
                    table_id: format!("{}.{}", table.schema, table.name),
                    schema: table.schema.clone(),
                    table: table.name.clone(),
                    kind: table.kind.clone(),
                    columns: Vec::new(),
                    indexes: 0,
                    partitioned: false,
                    estimated_rows: None,
                    estimated_bytes: None,
                    estimate_source: "preflight failed".into(),
                    change_column: None,
                };
                let mut plan =
                    make_plan(run_id, preflight, ctx.options.mode, ctx.options.sample_rate);
                plan.risks.push(message);
                report.plans.push(plan);
            }
        }
    }
    report
}

pub async fn plan_run(ctx: &ScanContext, run_id: &str) -> PlanReport {
    let (tables, selection_errors) = super::table_scan::select_tables_detailed(ctx).await;
    let mut report = plan_tables(ctx, run_id, &tables).await;
    report.errors.extend(selection_errors);
    report
}

fn make_plan(
    run_id: &str,
    preflight: TablePreflight,
    mode: ScanMode,
    sample_rate: f64,
) -> ScanPlan {
    let sample_rate = sample_rate.clamp(0.0, 1.0);
    let primary_keys: Vec<_> = preflight
        .columns
        .iter()
        .filter(|column| column.is_primary_key)
        .collect();
    let keyset = !primary_keys.is_empty()
        && primary_keys
            .iter()
            .all(|column| !column.is_nullable && !column.is_binary);
    let strategy = match mode {
        ScanMode::MetaOnly => ScanStrategy::Metadata,
        ScanMode::Full if sample_rate < 1.0 => ScanStrategy::Sample,
        ScanMode::Full if keyset => ScanStrategy::Chunked,
        ScanMode::Full => ScanStrategy::Full,
    };
    // The executor chooses keyset whenever a safe PK exists, including Sample
    // scans. Strategy describes coverage, not the cursor implementation.
    let cursor_strategy = if mode == ScanMode::MetaOnly {
        "metadata"
    } else if keyset {
        "keyset"
    } else {
        "offset"
    }
    .to_string();
    let mut risks = Vec::new();
    if !keyset && strategy != ScanStrategy::Metadata {
        risks.push("Stable non-nullable PK cursor unavailable; OFFSET fallback is not automatically resumable.".into());
    }
    if preflight.columns.iter().any(|column| column.excluded) {
        risks.push("Binary/non-text columns are excluded from cell analysis.".into());
    }
    if preflight.estimated_rows.is_none() {
        risks.push(
            "Exact row estimate is unavailable; catalog estimate is not a coverage guarantee."
                .into(),
        );
    }
    if preflight.partitioned {
        risks.push("Partition metadata found, but partition-specific execution is not enabled; the current reader strategy is used.".into());
    }
    if preflight.change_column.is_some() {
        risks.push("A change column exists, but incremental scan requires a trusted previous watermark and schema validation.".into());
    }
    if keyset && strategy != ScanStrategy::Metadata {
        risks.push("Keyset pagination is available, but persistent resume is not wired; the checkpoint is a fingerprint, not a restorable cursor.".into());
    }
    let reason = match strategy {
        ScanStrategy::Metadata => "metadata-only scan; no cell reads".into(),
        ScanStrategy::Sample => "requested deterministic row sampling".into(),
        ScanStrategy::Chunked => "non-nullable PK supports keyset chunks".into(),
        ScanStrategy::Full => "no safe keyset cursor; full scan with bounded batches".into(),
        ScanStrategy::Partition | ScanStrategy::Incremental => {
            "not selected without a supported executor and trusted checkpoint".into()
        }
    };
    ScanPlan {
        scan_id: run_id.into(),
        table_id: preflight.table_id.clone(),
        schema: preflight.schema.clone(),
        table: preflight.table.clone(),
        strategy,
        reason,
        risks,
        estimated_rows: preflight.estimated_rows,
        estimated_bytes: preflight.estimated_bytes,
        estimate_source: preflight.estimate_source.clone(),
        cursor_strategy,
        sampling_rate: sample_rate,
        // A fingerprint is not enough to restore a cursor. Do not advertise
        // persistent resume until raw cursor restoration and schema validation
        // are implemented; keyset remains visible through cursor_strategy.
        resume_supported: false,
        partitioned: preflight.partitioned,
        // No automatic incremental resume is claimed without a previous
        // checkpoint and a trustworthy change watermark.
        incremental_supported: false,
        preflight,
    }
}
