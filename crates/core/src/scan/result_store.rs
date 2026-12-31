//! SQLite sidecar result store for P1.
//! Raw keys and cell values are never written to this store or its logs.
use std::path::{Path, PathBuf};

use anyhow::{bail, Context as _, Result};
use serde::{Deserialize, Serialize};
use sqlx::sqlite::{SqliteConnectOptions, SqlitePool, SqlitePoolOptions};
use sqlx::Row as _;

use crate::config::{create_dir_private, AppPaths};
use crate::privacy::{redact_for_log, truncate_chars};
use crate::rules::{Finding, PiiType, VerdictSource};

use super::{
    LocatedFinding, ScanOptions, ScanResult, ScanStats, ScanStatus, ScanSummary, ScanTableResult,
};

const COMPAT_MAX_TABLES: usize = 200;
const COMPAT_MAX_FINDINGS_TOTAL: usize = 1_000;
const COMPAT_MAX_FINDINGS_PER_TABLE: usize = 1_000;
const COMPAT_MAX_TEXT_CHARS: usize = 512;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Page<T> {
    pub items: Vec<T>,
    pub has_more: bool,
    pub next_offset: Option<u64>,
}

impl<T> Page<T> {
    fn from_rows(mut rows: Vec<T>, limit: usize, offset: u64) -> Self {
        let has_more = rows.len() > limit;
        rows.truncate(limit);
        Self {
            items: rows,
            has_more,
            next_offset: has_more.then_some(offset + limit as u64),
        }
    }
}

/// Client-requested ordering. Column names are checked against a fixed allowlist
/// before being interpolated into SQL; values are never interpolated.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResultSort {
    pub column: String,
    pub descending: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredScanRun {
    pub summary: ScanSummary,
    pub database_info: String,
    pub scan_options: ScanOptions,
    pub rule_version: String,
    pub coverage: ScanStats,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredScanPlan {
    pub table_id: String,
    pub selected_strategy: String,
    pub estimated_rows: Option<i64>,
    pub estimated_bytes: Option<i64>,
    pub cursor_strategy: String,
    pub sampling_rate: f64,
    pub resume_supported: bool,
    pub reason: String,
    pub risks: Vec<String>,
    pub status: Option<String>,
    pub rows_analyzed: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TableSummaryRecord {
    pub scan_id: String,
    pub table_id: String,
    pub schema: String,
    pub table: String,
    pub status: String,
    pub rows_fetched: u64,
    pub rows_sampled: u64,
    pub rows_analyzed: u64,
    pub total_findings: u64,
    pub affected_rows: u64,
    pub risk_summary: String,
    pub error: Option<String>,
    pub checkpoint: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ColumnSummaryRecord {
    pub scan_id: String,
    pub table_id: String,
    pub column_id: String,
    pub pii_type: String,
    pub findings_count: u64,
    pub affected_rows: u64,
    pub confidence: f64,
    pub risk_level: String,
    #[serde(default)]
    pub data_type: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FindingSampleRecord {
    pub id: i64,
    pub scan_id: String,
    pub table_id: String,
    pub column_id: String,
    pub pii_type: String,
    pub masked_value: String,
    pub fingerprint: String,
    pub evidence: String,
    pub row_no: i64,
    pub row_key: String,
    pub confidence: f64,
    pub created_at: String,
    #[serde(default)]
    pub schema: String,
    #[serde(default)]
    pub table: String,
    #[serde(default)]
    pub data_type: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScanErrorRecord {
    pub id: i64,
    pub scan_id: String,
    pub table_id: String,
    pub error_type: String,
    pub error_message: String,
    pub occurred_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TableProgressRecord {
    pub scan_id: String,
    pub table_id: String,
    pub rows_fetched: u64,
    pub rows_sampled: u64,
    pub rows_analyzed: u64,
    pub last_cursor: Option<String>,
    pub status: String,
    pub updated_at: String,
}

#[derive(Debug, Clone)]
pub struct ResultStore {
    pool: SqlitePool,
    path: PathBuf,
}

/// Internal event used by the streaming aggregator. It contains no raw value.
#[derive(Debug, Clone)]
pub struct FindingEvent {
    pub row_no: u64,
    pub row_key: String,
    pub column: String,
    pub data_type: String,
    pub pii_type: PiiType,
    pub confidence: f64,
}

impl ResultStore {
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub async fn open(path: PathBuf) -> Result<Self> {
        if let Some(parent) = path.parent() {
            create_dir_private(parent)?;
        }
        if !path.exists() {
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            options
                .open(&path)
                .with_context(|| format!("failed to create result store {}", path.display()))?;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
        }
        let options = SqliteConnectOptions::new()
            .filename(&path)
            .create_if_missing(true);
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options)
            .await
            .with_context(|| format!("failed to open result store {}", path.display()))?;
        sqlx::query("PRAGMA foreign_keys = ON")
            .execute(&pool)
            .await?;
        sqlx::query("PRAGMA busy_timeout = 5000")
            .execute(&pool)
            .await?;
        for statement in SCHEMA_STATEMENTS {
            sqlx::query(*statement).execute(&pool).await?;
        }
        Ok(Self { pool, path })
    }

    fn run_path(paths: &AppPaths, run_id: &str) -> Result<PathBuf> {
        if run_id.is_empty()
            || !run_id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        {
            bail!("invalid run id");
        }
        Ok(paths.runs_dir().join(format!("{run_id}.sqlite")))
    }

    pub async fn open_for_run(paths: &AppPaths, run_id: &str) -> Result<Self> {
        paths.ensure_dirs()?;
        Self::open(Self::run_path(paths, run_id)?).await
    }

    /// Open an existing run without creating a sidecar for an unknown ID.
    /// This is used by read-only Tauri queries after a handle has been evicted.
    pub async fn open_existing_for_run(paths: &AppPaths, run_id: &str) -> Result<Self> {
        let path = Self::run_path(paths, run_id)?;
        if !path.is_file() {
            bail!("unknown persisted run: {run_id}");
        }
        let store = Self::open(path).await?;
        let row = sqlx::query("SELECT scan_id FROM scan_runs WHERE scan_id=?1")
            .bind(run_id)
            .fetch_optional(&store.pool)
            .await?;
        if row.is_none() {
            bail!("unknown persisted run: {run_id}");
        }
        Ok(store)
    }

    pub async fn create_run(
        &self,
        summary: &ScanSummary,
        options: &ScanOptions,
        database_info: &str,
        rule_version: &str,
        plans: &[super::planner::ScanPlan],
    ) -> Result<()> {
        let summary_json = serde_json::to_string(summary)?;
        let options_json = serde_json::to_string(options)?;
        let coverage_json = serde_json::to_string(&summary.stats)?;
        let mut tx = self.pool.begin().await?;
        sqlx::query(
            "INSERT INTO scan_runs
             (scan_id, database_info, scan_options, rule_version, started_at, completed_at,
              status, coverage, summary)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        )
        .bind(&summary.run_id)
        .bind(database_info)
        .bind(options_json)
        .bind(rule_version)
        .bind(&summary.started_at)
        .bind(&summary.finished_at)
        .bind(status_name(summary.status))
        .bind(coverage_json)
        .bind(summary_json)
        .execute(&mut *tx)
        .await?;
        for plan in plans {
            sqlx::query(
                "INSERT INTO scan_plans
                 (scan_id, table_id, selected_strategy, estimated_rows, estimated_bytes,
                  cursor_strategy, sampling_rate, resume_supported, reason, risks)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            )
            .bind(&summary.run_id)
            .bind(&plan.table_id)
            .bind(plan.strategy.as_str())
            .bind(plan.estimated_rows)
            .bind(plan.estimated_bytes)
            .bind(&plan.cursor_strategy)
            .bind(plan.sampling_rate)
            .bind(plan.resume_supported)
            .bind(&plan.reason)
            .bind(serde_json::to_string(&plan.risks)?)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    pub async fn set_database_type(&self, run_id: &str, database_type: &str) -> Result<()> {
        sqlx::query(
            "INSERT INTO scan_run_metadata (scan_id, database_type) VALUES (?1, ?2)
             ON CONFLICT(scan_id) DO UPDATE SET database_type=excluded.database_type",
        )
        .bind(run_id)
        .bind(database_type)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn database_type(&self, run_id: &str) -> Result<String> {
        let row = sqlx::query("SELECT database_type FROM scan_run_metadata WHERE scan_id=?1")
            .bind(run_id)
            .fetch_optional(&self.pool)
            .await?;
        Ok(row
            .map(|row| {
                row.try_get::<String, _>(0)
                    .unwrap_or_else(|_| "unknown".into())
            })
            .unwrap_or_else(|| "unknown".into()))
    }

    pub async fn estimated_totals(&self, run_id: &str) -> Result<(Option<i64>, Option<i64>)> {
        let row = sqlx::query(
            "SELECT SUM(estimated_rows), SUM(estimated_bytes) FROM scan_plans WHERE scan_id=?1",
        )
        .bind(run_id)
        .fetch_one(&self.pool)
        .await?;
        Ok((
            row.try_get::<Option<i64>, _>(0)?,
            row.try_get::<Option<i64>, _>(1)?,
        ))
    }

    pub async fn plans(
        &self,
        run_id: &str,
        limit: usize,
        offset: u64,
    ) -> Result<Page<StoredScanPlan>> {
        let limit = page_limit(limit);
        let rows = sqlx::query(
            "SELECT p.table_id, p.selected_strategy, p.estimated_rows, p.estimated_bytes,
                    p.cursor_strategy, p.sampling_rate, p.resume_supported, p.reason, p.risks,
                    t.status, t.rows_analyzed
             FROM scan_plans p
             LEFT JOIN table_summary t ON t.scan_id=p.scan_id AND t.table_id=p.table_id
             WHERE p.scan_id=?1 ORDER BY p.table_id LIMIT ?2 OFFSET ?3",
        )
        .bind(run_id)
        .bind(limit as i64 + 1)
        .bind(offset as i64)
        .fetch_all(&self.pool)
        .await?;
        let mut items = Vec::with_capacity(rows.len());
        for row in rows {
            items.push(StoredScanPlan {
                table_id: row.try_get(0)?,
                selected_strategy: row.try_get(1)?,
                estimated_rows: row.try_get(2)?,
                estimated_bytes: row.try_get(3)?,
                cursor_strategy: row.try_get(4)?,
                sampling_rate: row.try_get(5)?,
                resume_supported: row.try_get::<i64, _>(6)? != 0,
                reason: row.try_get(7)?,
                risks: serde_json::from_str(&row.try_get::<String, _>(8)?)?,
                status: row.try_get(9)?,
                rows_analyzed: row.try_get(10)?,
            });
        }
        Ok(Page::from_rows(items, limit, offset))
    }

    /// Counts used by reports are computed by SQLite, not by materializing all
    /// table/column rows in Rust. A column is affected when it has at least one
    /// finding event for any PII type.
    pub async fn report_counts(&self, run_id: &str) -> Result<(u64, u64)> {
        let row = sqlx::query(
            "SELECT
               (SELECT COUNT(*) FROM table_summary
                 WHERE scan_id=?1 AND total_findings>0),
               (SELECT COUNT(*) FROM (
                  SELECT table_id, column_id FROM column_summary
                  WHERE scan_id=?1 GROUP BY table_id, column_id
               ))",
        )
        .bind(run_id)
        .fetch_one(&self.pool)
        .await?;
        Ok((
            row.try_get::<i64, _>(0)? as u64,
            row.try_get::<i64, _>(1)? as u64,
        ))
    }

    /// Read one bounded table snapshot at a time for streaming exports. The
    /// snapshot contains masked findings only and is capped when written.
    pub async fn table_snapshot(
        &self,
        run_id: &str,
        table_id: &str,
    ) -> Result<Option<super::ScanTableResult>> {
        let row =
            sqlx::query("SELECT result_json FROM table_snapshots WHERE scan_id=?1 AND table_id=?2")
                .bind(run_id)
                .bind(table_id)
                .fetch_optional(&self.pool)
                .await?;
        row.map(|row| {
            let json = row.try_get::<String, _>(0)?;
            Ok(serde_json::from_str::<super::ScanTableResult>(&json)?)
        })
        .transpose()
    }

    /// Read only the bounded metadata-risk portion of a table snapshot. The
    /// snapshot is capped when written; no cell finding vector is returned here.
    pub async fn meta_risks(&self, run_id: &str, table_id: &str) -> Result<Vec<super::MetaRisk>> {
        let row =
            sqlx::query("SELECT result_json FROM table_snapshots WHERE scan_id=?1 AND table_id=?2")
                .bind(run_id)
                .bind(table_id)
                .fetch_optional(&self.pool)
                .await?;
        let Some(row) = row else {
            return Ok(Vec::new());
        };
        let snapshot =
            serde_json::from_str::<super::ScanTableResult>(&row.try_get::<String, _>(0)?)?;
        Ok(snapshot.meta_risks)
    }

    pub async fn finish_run(&self, summary: &ScanSummary) -> Result<()> {
        sqlx::query(
            "UPDATE scan_runs SET completed_at=?2, status=?3, coverage=?4, summary=?5
             WHERE scan_id=?1",
        )
        .bind(&summary.run_id)
        .bind(&summary.finished_at)
        .bind(status_name(summary.status))
        .bind(serde_json::to_string(&summary.stats)?)
        .bind(serde_json::to_string(summary)?)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn get_run(&self, run_id: &str) -> Result<Option<StoredScanRun>> {
        let row = sqlx::query(
            "SELECT database_info, scan_options, rule_version, coverage, summary
             FROM scan_runs WHERE scan_id=?1",
        )
        .bind(run_id)
        .fetch_optional(&self.pool)
        .await?;
        let Some(row) = row else { return Ok(None) };
        Ok(Some(StoredScanRun {
            summary: serde_json::from_str(&row.try_get::<String, _>(4)?)?,
            database_info: row.try_get(0)?,
            scan_options: serde_json::from_str(&row.try_get::<String, _>(1)?)?,
            rule_version: row.try_get(2)?,
            coverage: serde_json::from_str(&row.try_get::<String, _>(3)?)?,
        }))
    }

    /// Build a bounded, masked `ScanResult` for the legacy report renderer.
    /// This is a compatibility snapshot, not a full-result materialization.
    pub async fn compatibility_result(&self, run_id: &str) -> Result<Option<ScanResult>> {
        let Some(stored) = self.get_run(run_id).await? else {
            return Ok(None);
        };
        let table_page = self
            .table_summaries(run_id, None, COMPAT_MAX_TABLES, 0)
            .await?;
        let mut tables = Vec::new();
        let mut remaining = COMPAT_MAX_FINDINGS_TOTAL;
        let mut truncated = table_page.has_more;
        for record in table_page.items {
            let table_id = record.table_id.clone();
            let snapshot = sqlx::query(
                "SELECT result_json FROM table_snapshots WHERE scan_id=?1 AND table_id=?2",
            )
            .bind(run_id)
            .bind(&table_id)
            .fetch_optional(&self.pool)
            .await?;
            let mut table = if let Some(row) = snapshot {
                let json: String = row.try_get(0)?;
                serde_json::from_str::<ScanTableResult>(&json)?
            } else {
                let mut fallback = fallback_table(&record);
                let mut offset = 0;
                while fallback.findings.len() < COMPAT_MAX_FINDINGS_PER_TABLE {
                    let page = self
                        .finding_samples(run_id, Some(&table_id), None, None, None, 200, offset)
                        .await?;
                    let has_more = page.has_more;
                    let next_offset = page.next_offset;
                    for sample in page.items {
                        fallback.findings.push(sample_to_finding(sample)?);
                    }
                    if !has_more {
                        break;
                    }
                    offset = next_offset.unwrap_or(offset + 200);
                }
                if fallback.findings.len() < record.total_findings as usize {
                    truncated = true;
                }
                fallback
            };

            let kept = table.findings.len().min(remaining);
            if kept < table.findings.len() {
                truncated = true;
            }
            table.findings.truncate(kept);
            remaining = remaining.saturating_sub(kept);
            table.row_analysis.clear();
            table.error = table.error.as_deref().map(safe_error);
            table.pagination_note = table
                .pagination_note
                .as_deref()
                .map(|note| bounded_text(&crate::privacy::redact_for_log(note)));
            for finding in &mut table.findings {
                finding.masked_preview = bounded_text(&finding.masked_preview);
                finding.finding.detail = bounded_text(&safe_error(&finding.finding.detail));
            }
            for risk in &mut table.meta_risks {
                risk.reason = bounded_text(&crate::privacy::redact_for_log(&risk.reason));
                if let Some(comment) = &mut risk.comment {
                    *comment = bounded_text(&crate::privacy::redact_for_log(comment));
                }
            }
            tables.push(table);
        }

        let mut summary = stored.summary;
        summary.persistence_notes.push(
            "legacy report uses a bounded masked compatibility snapshot; use paged APIs for complete details"
                .into(),
        );
        if truncated {
            summary.persistence_notes.push(
                "report snapshot omitted tables or finding details beyond the compatibility limit"
                    .into(),
            );
        }
        Ok(Some(ScanResult { summary, tables }))
    }

    pub async fn list_runs(&self, limit: usize, offset: u64) -> Result<Page<StoredScanRun>> {
        let limit = page_limit(limit);
        let rows = sqlx::query(
            "SELECT database_info, scan_options, rule_version, coverage, summary
             FROM scan_runs ORDER BY started_at DESC, scan_id DESC LIMIT ?1 OFFSET ?2",
        )
        .bind(limit as i64 + 1)
        .bind(offset as i64)
        .fetch_all(&self.pool)
        .await?;
        let mut items = Vec::with_capacity(rows.len());
        for row in rows {
            items.push(StoredScanRun {
                summary: serde_json::from_str(&row.try_get::<String, _>(4)?)?,
                database_info: row.try_get(0)?,
                scan_options: serde_json::from_str(&row.try_get::<String, _>(1)?)?,
                rule_version: row.try_get(2)?,
                coverage: serde_json::from_str(&row.try_get::<String, _>(3)?)?,
            });
        }
        Ok(Page::from_rows(items, limit, offset))
    }

    pub async fn table_summaries(
        &self,
        run_id: &str,
        table_id: Option<&str>,
        limit: usize,
        offset: u64,
    ) -> Result<Page<TableSummaryRecord>> {
        self.table_summaries_sorted(run_id, table_id, limit, offset, None)
            .await
    }

    pub async fn table_summaries_sorted(
        &self,
        run_id: &str,
        table_id: Option<&str>,
        limit: usize,
        offset: u64,
        sort: Option<ResultSort>,
    ) -> Result<Page<TableSummaryRecord>> {
        let limit = page_limit(limit);
        let order = order_by(
            sort.as_ref(),
            &[
                "table_id",
                "status",
                "rows_fetched",
                "rows_sampled",
                "rows_analyzed",
                "total_findings",
                "affected_rows",
            ],
            "table_id",
        )?;
        let sql = if table_id.is_some() {
            format!(
                "SELECT scan_id, table_id, schema_name, table_name, status, rows_fetched,
                        rows_sampled, rows_analyzed, total_findings, affected_rows,
                        risk_summary, error, checkpoint
                 FROM table_summary WHERE scan_id=?1 AND table_id=?2
                 ORDER BY {order}, table_id ASC LIMIT ?3 OFFSET ?4"
            )
        } else {
            format!(
                "SELECT scan_id, table_id, schema_name, table_name, status, rows_fetched,
                        rows_sampled, rows_analyzed, total_findings, affected_rows,
                        risk_summary, error, checkpoint
                 FROM table_summary WHERE scan_id=?1
                 ORDER BY {order}, table_id ASC LIMIT ?2 OFFSET ?3"
            )
        };
        // `order` is selected only from the fixed allowlist in `order_by`.
        let mut query = sqlx::query(sqlx::AssertSqlSafe(sql)).bind(run_id);
        if let Some(id) = table_id {
            query = query.bind(id);
        }
        query = query.bind(limit as i64 + 1).bind(offset as i64);
        let rows = query.fetch_all(&self.pool).await?;
        let items = rows
            .into_iter()
            .map(|row| {
                Ok(TableSummaryRecord {
                    scan_id: row.try_get(0)?,
                    table_id: row.try_get(1)?,
                    schema: row.try_get(2)?,
                    table: row.try_get(3)?,
                    status: row.try_get(4)?,
                    rows_fetched: row.try_get::<i64, _>(5)? as u64,
                    rows_sampled: row.try_get::<i64, _>(6)? as u64,
                    rows_analyzed: row.try_get::<i64, _>(7)? as u64,
                    total_findings: row.try_get::<i64, _>(8)? as u64,
                    affected_rows: row.try_get::<i64, _>(9)? as u64,
                    risk_summary: row.try_get(10)?,
                    error: row.try_get(11)?,
                    checkpoint: row.try_get(12)?,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(Page::from_rows(items, limit, offset))
    }

    pub async fn column_summaries(
        &self,
        run_id: &str,
        table_id: &str,
        pii_type: Option<&str>,
        search: Option<&str>,
        limit: usize,
        offset: u64,
    ) -> Result<Page<ColumnSummaryRecord>> {
        self.column_summaries_sorted(run_id, table_id, pii_type, search, limit, offset, None)
            .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn column_summaries_sorted(
        &self,
        run_id: &str,
        table_id: &str,
        pii_type: Option<&str>,
        search: Option<&str>,
        limit: usize,
        offset: u64,
        sort: Option<ResultSort>,
    ) -> Result<Page<ColumnSummaryRecord>> {
        let limit = page_limit(limit);
        let order = order_by(
            sort.as_ref(),
            &[
                "column_id",
                "pii_type",
                "findings_count",
                "affected_rows",
                "confidence",
                "risk_level",
            ],
            "column_id",
        )?;
        let sql = format!(
            "SELECT scan_id, table_id, column_id, pii_type, findings_count,
                    affected_rows, confidence, risk_level,
                    COALESCE((SELECT data_type FROM column_metadata cm
                      WHERE cm.scan_id=column_summary.scan_id
                        AND cm.table_id=column_summary.table_id
                        AND cm.column_id=column_summary.column_id), 'unknown')
             FROM column_summary
             WHERE scan_id=?1 AND table_id=?2
               AND (?3 IS NULL OR pii_type=?3)
               AND (?4 IS NULL OR column_id LIKE ?4)
             ORDER BY {order}, column_id ASC, pii_type ASC LIMIT ?5 OFFSET ?6"
        );
        let rows = sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(run_id)
            .bind(table_id)
            .bind(pii_type)
            .bind(search.map(|s| format!("%{s}%")))
            .bind(limit as i64 + 1)
            .bind(offset as i64)
            .fetch_all(&self.pool)
            .await?;
        let items = rows
            .into_iter()
            .map(|row| {
                Ok(ColumnSummaryRecord {
                    scan_id: row.try_get(0)?,
                    table_id: row.try_get(1)?,
                    column_id: row.try_get(2)?,
                    pii_type: row.try_get(3)?,
                    findings_count: row.try_get::<i64, _>(4)? as u64,
                    affected_rows: row.try_get::<i64, _>(5)? as u64,
                    confidence: row.try_get(6)?,
                    risk_level: row.try_get(7)?,
                    data_type: row.try_get(8)?,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(Page::from_rows(items, limit, offset))
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn finding_samples(
        &self,
        run_id: &str,
        table_id: Option<&str>,
        column_id: Option<&str>,
        pii_type: Option<&str>,
        search: Option<&str>,
        limit: usize,
        offset: u64,
    ) -> Result<Page<FindingSampleRecord>> {
        self.finding_samples_sorted(
            run_id, table_id, column_id, pii_type, search, limit, offset, None,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn finding_samples_sorted(
        &self,
        run_id: &str,
        table_id: Option<&str>,
        column_id: Option<&str>,
        pii_type: Option<&str>,
        search: Option<&str>,
        limit: usize,
        offset: u64,
        sort: Option<ResultSort>,
    ) -> Result<Page<FindingSampleRecord>> {
        let limit = page_limit(limit);
        let order = order_by(
            sort.as_ref(),
            &[
                "id",
                "table_id",
                "column_id",
                "pii_type",
                "row_no",
                "confidence",
                "created_at",
            ],
            "id",
        )?;
        let sql = format!(
            "SELECT id, scan_id, table_id, column_id, pii_type, masked_value,
                    fingerprint, evidence, row_no, row_key, confidence, created_at,
                    COALESCE((SELECT schema_name FROM table_summary ts
                      WHERE ts.scan_id=finding_samples.scan_id
                        AND ts.table_id=finding_samples.table_id), '') AS schema_name,
                    COALESCE((SELECT table_name FROM table_summary ts
                      WHERE ts.scan_id=finding_samples.scan_id
                        AND ts.table_id=finding_samples.table_id), '') AS table_name,
                    COALESCE((SELECT data_type FROM column_metadata cm
                      WHERE cm.scan_id=finding_samples.scan_id
                        AND cm.table_id=finding_samples.table_id
                        AND cm.column_id=finding_samples.column_id), 'unknown') AS data_type
             FROM finding_samples
             WHERE scan_id=?1
               AND (?2 IS NULL OR table_id=?2)
               AND (?3 IS NULL OR column_id=?3)
               AND (?4 IS NULL OR pii_type=?4)
               AND (?5 IS NULL OR masked_value LIKE ?5 OR evidence LIKE ?5)
             ORDER BY {order}, id ASC LIMIT ?6 OFFSET ?7"
        );
        let rows = sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(run_id)
            .bind(table_id)
            .bind(column_id)
            .bind(pii_type)
            .bind(search.map(|s| format!("%{s}%")))
            .bind(limit as i64 + 1)
            .bind(offset as i64)
            .fetch_all(&self.pool)
            .await?;
        let items = rows
            .into_iter()
            .map(|row| {
                Ok(FindingSampleRecord {
                    id: row.try_get(0)?,
                    scan_id: row.try_get(1)?,
                    table_id: row.try_get(2)?,
                    column_id: row.try_get(3)?,
                    pii_type: row.try_get(4)?,
                    masked_value: row.try_get(5)?,
                    fingerprint: row.try_get(6)?,
                    evidence: row.try_get(7)?,
                    row_no: row.try_get(8)?,
                    row_key: row.try_get(9)?,
                    confidence: row.try_get(10)?,
                    created_at: row.try_get(11)?,
                    schema: row.try_get(12)?,
                    table: row.try_get(13)?,
                    data_type: row.try_get(14)?,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(Page::from_rows(items, limit, offset))
    }

    pub async fn errors(
        &self,
        run_id: &str,
        table_id: Option<&str>,
        limit: usize,
        offset: u64,
    ) -> Result<Page<ScanErrorRecord>> {
        let limit = page_limit(limit);
        let sql = if table_id.is_some() {
            "SELECT id, scan_id, table_id, error_type, error_message, occurred_at
             FROM scan_errors WHERE scan_id=?1 AND table_id=?2
             ORDER BY id LIMIT ?3 OFFSET ?4"
        } else {
            "SELECT id, scan_id, table_id, error_type, error_message, occurred_at
             FROM scan_errors WHERE scan_id=?1 ORDER BY id LIMIT ?2 OFFSET ?3"
        };
        let mut query = sqlx::query(sql).bind(run_id);
        if let Some(id) = table_id {
            query = query.bind(id);
        }
        let rows = query
            .bind(limit as i64 + 1)
            .bind(offset as i64)
            .fetch_all(&self.pool)
            .await?;
        let items = rows
            .into_iter()
            .map(|row| {
                Ok(ScanErrorRecord {
                    id: row.try_get(0)?,
                    scan_id: row.try_get(1)?,
                    table_id: row.try_get(2)?,
                    error_type: row.try_get(3)?,
                    error_message: row.try_get(4)?,
                    occurred_at: row.try_get(5)?,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(Page::from_rows(items, limit, offset))
    }

    pub async fn progress(
        &self,
        run_id: &str,
        limit: usize,
        offset: u64,
    ) -> Result<Page<TableProgressRecord>> {
        let limit = page_limit(limit);
        let rows = sqlx::query(
            "SELECT scan_id, table_id, rows_fetched, rows_sampled, rows_analyzed,
                    last_cursor, status, updated_at
             FROM table_progress WHERE scan_id=?1
             ORDER BY table_id LIMIT ?2 OFFSET ?3",
        )
        .bind(run_id)
        .bind(limit as i64 + 1)
        .bind(offset as i64)
        .fetch_all(&self.pool)
        .await?;
        let items = rows
            .into_iter()
            .map(|row| {
                Ok(TableProgressRecord {
                    scan_id: row.try_get(0)?,
                    table_id: row.try_get(1)?,
                    rows_fetched: row.try_get::<i64, _>(2)? as u64,
                    rows_sampled: row.try_get::<i64, _>(3)? as u64,
                    rows_analyzed: row.try_get::<i64, _>(4)? as u64,
                    last_cursor: row.try_get(5)?,
                    status: row.try_get(6)?,
                    updated_at: row.try_get(7)?,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(Page::from_rows(items, limit, offset))
    }

    pub(crate) async fn write_events(
        &self,
        run_id: &str,
        table_id: &str,
        events: &[FindingEvent],
    ) -> Result<()> {
        if events.is_empty() {
            return Ok(());
        }
        let mut tx = self.pool.begin().await?;
        for event in events {
            sqlx::query(
                "INSERT INTO finding_events
                 (scan_id, table_id, column_id, pii_type, row_key, finding_count, confidence)
                 VALUES (?1, ?2, ?3, ?4, ?5, 1, ?6)
                 ON CONFLICT(scan_id, table_id, column_id, pii_type, row_key) DO UPDATE SET
                   finding_count = finding_count + excluded.finding_count,
                   confidence = MAX(confidence, excluded.confidence)",
            )
            .bind(run_id)
            .bind(table_id)
            .bind(&event.column)
            .bind(pii_name(event.pii_type))
            .bind(&event.row_key)
            .bind(event.confidence)
            .execute(&mut *tx)
            .await?;
            sqlx::query(
                "INSERT INTO column_metadata (scan_id, table_id, column_id, data_type)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(scan_id, table_id, column_id) DO UPDATE SET
                   data_type=excluded.data_type",
            )
            .bind(run_id)
            .bind(table_id)
            .bind(&event.column)
            .bind(&event.data_type)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    pub(crate) async fn write_table_summary(
        &self,
        run_id: &str,
        result: &ScanTableResult,
        checkpoint: Option<String>,
    ) -> Result<()> {
        let table_id = table_id(result);
        let analyzed = if result.stats.rows_analyzed == 0 {
            result.rows_scanned
        } else {
            result.stats.rows_analyzed
        };
        let findings = result.stats.findings_count.max(result.findings.len()) as u64
            + result.meta_risks.len() as u64;
        let status = if result.cancelled {
            "cancelled"
        } else if result.failed {
            "failed"
        } else {
            "done"
        };
        let risk_summary = serde_json::json!({
            "sensitive_review_required": result.sensitive_review_required,
            "meta_risks": result.meta_risks.len(),
            "findings_truncated": result.findings_truncated,
        })
        .to_string();
        let error = result.error.as_deref().map(safe_error);
        sqlx::query(
            "INSERT INTO table_summary
             (scan_id, table_id, schema_name, table_name, status, rows_fetched,
              rows_sampled, rows_analyzed, total_findings, affected_rows,
              risk_summary, error, checkpoint)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
             ON CONFLICT(scan_id, table_id) DO UPDATE SET
               status=excluded.status, rows_fetched=excluded.rows_fetched,
               rows_sampled=excluded.rows_sampled, rows_analyzed=excluded.rows_analyzed,
               total_findings=excluded.total_findings, affected_rows=excluded.affected_rows,
               risk_summary=excluded.risk_summary, error=excluded.error,
               checkpoint=excluded.checkpoint",
        )
        .bind(run_id)
        .bind(&table_id)
        .bind(&result.schema)
        .bind(&result.table)
        .bind(status)
        .bind(result.stats.rows_fetched as i64)
        .bind(result.stats.rows_sampled as i64)
        .bind(analyzed as i64)
        .bind(findings as i64)
        .bind(result.stats.rows_with_findings as i64)
        .bind(risk_summary)
        .bind(error)
        .bind(checkpoint)
        .execute(&self.pool)
        .await?;
        self.write_table_snapshot(run_id, result).await?;
        self.refresh_column_summaries(run_id, &table_id).await?;
        Ok(())
    }

    async fn write_table_snapshot(&self, run_id: &str, result: &ScanTableResult) -> Result<()> {
        let mut snapshot = result.clone();
        snapshot.row_analysis.clear();
        snapshot.error = snapshot.error.as_deref().map(safe_error);
        snapshot.pagination_note = snapshot
            .pagination_note
            .as_deref()
            .map(|note| bounded_text(&crate::privacy::redact_for_log(note)));
        if snapshot.findings.len() > COMPAT_MAX_FINDINGS_PER_TABLE {
            snapshot.findings.truncate(COMPAT_MAX_FINDINGS_PER_TABLE);
            snapshot.findings_truncated = true;
        }
        for finding in &mut snapshot.findings {
            finding.masked_preview = bounded_text(&finding.masked_preview);
            finding.finding.detail = bounded_text(&safe_error(&finding.finding.detail));
        }
        for risk in &mut snapshot.meta_risks {
            risk.reason = bounded_text(&crate::privacy::redact_for_log(&risk.reason));
            if let Some(comment) = &mut risk.comment {
                *comment = bounded_text(&crate::privacy::redact_for_log(comment));
            }
        }
        let result_json = serde_json::to_string(&snapshot)?;
        sqlx::query(
            "INSERT INTO table_snapshots (scan_id, table_id, result_json)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(scan_id, table_id) DO UPDATE SET result_json=excluded.result_json",
        )
        .bind(run_id)
        .bind(table_id(result))
        .bind(result_json)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub(crate) async fn write_samples(&self, run_id: &str, result: &ScanTableResult) -> Result<()> {
        let table_id = table_id(result);
        let now = chrono::Utc::now().to_rfc3339();
        let mut tx = self.pool.begin().await?;
        for finding in &result.findings {
            let evidence = safe_error(&finding.finding.detail);
            let fingerprint = crate::privacy::fingerprint(&format!(
                "{}:{}:{:?}",
                finding.row_key, finding.column, finding.finding.pii_type
            ));
            sqlx::query(
                "INSERT INTO finding_samples
                 (scan_id, table_id, column_id, pii_type, masked_value, fingerprint,
                  evidence, row_no, row_key, confidence, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            )
            .bind(run_id)
            .bind(&table_id)
            .bind(&finding.column)
            .bind(pii_name(finding.finding.pii_type))
            .bind(&finding.masked_preview)
            .bind(fingerprint)
            .bind(evidence)
            .bind(finding.row_no as i64)
            .bind(&finding.row_key)
            .bind(finding.finding.confidence)
            .bind(&now)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    pub(crate) async fn write_progress(
        &self,
        run_id: &str,
        result: &ScanTableResult,
        checkpoint: Option<String>,
    ) -> Result<()> {
        let status = if result.cancelled {
            "cancelled"
        } else if result.failed {
            "failed"
        } else {
            "done"
        };
        self.write_progress_values(
            run_id,
            &table_id(result),
            result.stats.rows_fetched,
            result.stats.rows_sampled,
            result.stats.rows_analyzed,
            checkpoint,
            status,
        )
        .await
    }

    /// Persist a batch-level progress marker. This is recoverable progress state,
    /// not a claim that the fingerprint checkpoint can restore a scan.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn write_progress_values(
        &self,
        run_id: &str,
        table_id: &str,
        rows_fetched: u64,
        rows_sampled: u64,
        rows_analyzed: u64,
        checkpoint: Option<String>,
        status: &str,
    ) -> Result<()> {
        sqlx::query(
            "INSERT INTO table_progress
             (scan_id, table_id, rows_fetched, rows_sampled, rows_analyzed,
              last_cursor, status, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(scan_id, table_id) DO UPDATE SET
               rows_fetched=excluded.rows_fetched, rows_sampled=excluded.rows_sampled,
               rows_analyzed=excluded.rows_analyzed, last_cursor=excluded.last_cursor,
               status=excluded.status, updated_at=excluded.updated_at",
        )
        .bind(run_id)
        .bind(table_id)
        .bind(rows_fetched as i64)
        .bind(rows_sampled as i64)
        .bind(rows_analyzed as i64)
        .bind(checkpoint)
        .bind(status)
        .bind(chrono::Utc::now().to_rfc3339())
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub(crate) async fn write_error(
        &self,
        run_id: &str,
        table_id: &str,
        error_type: &str,
        message: &str,
    ) -> Result<()> {
        sqlx::query(
            "INSERT INTO scan_errors
             (scan_id, table_id, error_type, error_message, occurred_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
        )
        .bind(run_id)
        .bind(table_id)
        .bind(error_type)
        .bind(safe_error(message))
        .bind(chrono::Utc::now().to_rfc3339())
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn refresh_column_summaries(&self, run_id: &str, table_id: &str) -> Result<()> {
        let rows = sqlx::query(
            "SELECT column_id, pii_type, SUM(finding_count) AS findings_count,
                    COUNT(DISTINCT row_key) AS affected_rows, MAX(confidence) AS confidence
             FROM finding_events
             WHERE scan_id=?1 AND table_id=?2
             GROUP BY column_id, pii_type",
        )
        .bind(run_id)
        .bind(table_id)
        .fetch_all(&self.pool)
        .await?;
        for row in rows {
            let column: String = row.try_get(0)?;
            let pii: String = row.try_get(1)?;
            let findings: i64 = row.try_get(2)?;
            let affected: i64 = row.try_get(3)?;
            let confidence: f64 = row.try_get(4)?;
            sqlx::query(
                "INSERT INTO column_summary
                 (scan_id, table_id, column_id, pii_type, findings_count,
                  affected_rows, confidence, risk_level)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                 ON CONFLICT(scan_id, table_id, column_id, pii_type) DO UPDATE SET
                   findings_count=excluded.findings_count,
                   affected_rows=excluded.affected_rows,
                   confidence=excluded.confidence, risk_level=excluded.risk_level",
            )
            .bind(run_id)
            .bind(table_id)
            .bind(column)
            .bind(&pii)
            .bind(findings)
            .bind(affected)
            .bind(confidence)
            .bind(risk_level(&pii, confidence))
            .execute(&self.pool)
            .await?;
        }
        Ok(())
    }
}

fn bounded_text(value: &str) -> String {
    truncate_chars(value, COMPAT_MAX_TEXT_CHARS).0
}

fn fallback_table(record: &TableSummaryRecord) -> ScanTableResult {
    ScanTableResult {
        schema: record.schema.clone(),
        table: record.table.clone(),
        rows_scanned: record.rows_analyzed,
        columns_scanned: 0,
        findings: Vec::new(),
        meta_risks: Vec::new(),
        error: record.error.clone(),
        duration_ms: 0,
        findings_truncated: false,
        row_analysis: Vec::new(),
        sensitive_review_required: false,
        stats: ScanStats {
            rows_fetched: record.rows_fetched,
            rows_sampled: record.rows_sampled,
            rows_analyzed: record.rows_analyzed,
            rows_with_findings: record.affected_rows,
            findings_count: record.total_findings as usize,
        },
        failed: record.status == "failed",
        cancelled: record.status == "cancelled",
        cursor_strategy: "unknown".into(),
        resume_supported: false,
        pagination_note: Some(
            "legacy store row; column count and cursor details are unavailable".into(),
        ),
        checkpoint: record.checkpoint.clone(),
    }
}

fn sample_to_finding(sample: FindingSampleRecord) -> Result<LocatedFinding> {
    let pii_type: PiiType = serde_json::from_value(serde_json::Value::String(sample.pii_type))?;
    Ok(LocatedFinding {
        row_no: sample.row_no.max(0) as u64,
        row_key: sample.row_key,
        pk_columns: Vec::new(),
        pk_previews: Vec::new(),
        column: sample.column_id,
        masked_preview: sample.masked_value,
        finding: Finding {
            pii_type,
            confidence: sample.confidence,
            source: VerdictSource::Rule,
            detail: sample.evidence,
            span: None,
        },
        ai_verdict: None,
    })
}

fn pii_name(pii: PiiType) -> String {
    let encoded = serde_json::to_string(&pii).unwrap_or_else(|_| "\"other_pii\"".into());
    encoded.trim_matches('"').to_string()
}

fn risk_level(pii: &str, confidence: f64) -> &'static str {
    if matches!(
        pii,
        "biometric"
            | "insurance_no"
            | "medical_data"
            | "criminal_history"
            | "genetic_info"
            | "sexual_life"
            | "belief"
            | "labor_union"
            | "secret_credential"
    ) {
        "sensitive"
    } else if confidence < crate::rules::CONFIRM_THRESHOLD {
        "review"
    } else {
        "confirmed"
    }
}

fn table_id(result: &ScanTableResult) -> String {
    format!("{}.{}", result.schema, result.table)
}

fn safe_error(message: &str) -> String {
    truncate_chars(&redact_for_log(message), 2_000).0
}

fn status_name(status: ScanStatus) -> &'static str {
    match status {
        ScanStatus::Pending => "pending",
        ScanStatus::Running => "running",
        ScanStatus::Paused => "paused",
        ScanStatus::Done => "done",
        ScanStatus::Partial => "partial",
        ScanStatus::Failed => "failed",
        ScanStatus::Cancelled => "cancelled",
    }
}

fn page_limit(limit: usize) -> usize {
    limit.clamp(1, 200)
}

fn order_by(sort: Option<&ResultSort>, allowed: &[&str], default: &str) -> Result<String> {
    let column = sort.map(|sort| sort.column.as_str()).unwrap_or(default);
    if !allowed.contains(&column) {
        bail!("unsupported result sort column: {column}");
    }
    let direction = if sort.is_some_and(|sort| sort.descending) {
        "DESC"
    } else {
        "ASC"
    };
    Ok(format!("{column} {direction}"))
}

const SCHEMA_STATEMENTS: &[&str] = &[
    "CREATE TABLE IF NOT EXISTS scan_runs (
        scan_id TEXT PRIMARY KEY,
        database_info TEXT NOT NULL,
        scan_options TEXT NOT NULL,
        rule_version TEXT NOT NULL,
        started_at TEXT NOT NULL,
        completed_at TEXT,
        status TEXT NOT NULL,
        coverage TEXT NOT NULL,
        summary TEXT NOT NULL
    )",
    "CREATE TABLE IF NOT EXISTS scan_run_metadata (
        scan_id TEXT PRIMARY KEY,
        database_type TEXT NOT NULL,
        FOREIGN KEY (scan_id) REFERENCES scan_runs(scan_id) ON DELETE CASCADE
    )",
    "CREATE TABLE IF NOT EXISTS scan_plans (
        scan_id TEXT NOT NULL,
        table_id TEXT NOT NULL,
        selected_strategy TEXT NOT NULL,
        estimated_rows INTEGER,
        estimated_bytes INTEGER,
        cursor_strategy TEXT NOT NULL,
        sampling_rate REAL NOT NULL,
        resume_supported INTEGER NOT NULL,
        reason TEXT NOT NULL,
        risks TEXT NOT NULL,
        PRIMARY KEY (scan_id, table_id),
        FOREIGN KEY (scan_id) REFERENCES scan_runs(scan_id) ON DELETE CASCADE
    )",
    "CREATE TABLE IF NOT EXISTS table_progress (
        scan_id TEXT NOT NULL,
        table_id TEXT NOT NULL,
        rows_fetched INTEGER NOT NULL,
        rows_sampled INTEGER NOT NULL,
        rows_analyzed INTEGER NOT NULL,
        last_cursor TEXT,
        status TEXT NOT NULL,
        updated_at TEXT NOT NULL,
        PRIMARY KEY (scan_id, table_id),
        FOREIGN KEY (scan_id) REFERENCES scan_runs(scan_id) ON DELETE CASCADE
    )",
    "CREATE TABLE IF NOT EXISTS table_summary (
        scan_id TEXT NOT NULL,
        table_id TEXT NOT NULL,
        schema_name TEXT NOT NULL,
        table_name TEXT NOT NULL,
        status TEXT NOT NULL,
        rows_fetched INTEGER NOT NULL,
        rows_sampled INTEGER NOT NULL,
        rows_analyzed INTEGER NOT NULL,
        total_findings INTEGER NOT NULL,
        affected_rows INTEGER NOT NULL,
        risk_summary TEXT NOT NULL,
        error TEXT,
        checkpoint TEXT,
        PRIMARY KEY (scan_id, table_id),
        FOREIGN KEY (scan_id) REFERENCES scan_runs(scan_id) ON DELETE CASCADE
    )",
    "CREATE TABLE IF NOT EXISTS table_snapshots (
        scan_id TEXT NOT NULL,
        table_id TEXT NOT NULL,
        result_json TEXT NOT NULL,
        PRIMARY KEY (scan_id, table_id),
        FOREIGN KEY (scan_id) REFERENCES scan_runs(scan_id) ON DELETE CASCADE
    )",
    "CREATE TABLE IF NOT EXISTS column_metadata (
        scan_id TEXT NOT NULL,
        table_id TEXT NOT NULL,
        column_id TEXT NOT NULL,
        data_type TEXT NOT NULL,
        PRIMARY KEY (scan_id, table_id, column_id),
        FOREIGN KEY (scan_id) REFERENCES scan_runs(scan_id) ON DELETE CASCADE
    )",
    "CREATE TABLE IF NOT EXISTS column_summary (
        scan_id TEXT NOT NULL,
        table_id TEXT NOT NULL,
        column_id TEXT NOT NULL,
        pii_type TEXT NOT NULL,
        findings_count INTEGER NOT NULL,
        affected_rows INTEGER NOT NULL,
        confidence REAL NOT NULL,
        risk_level TEXT NOT NULL,
        PRIMARY KEY (scan_id, table_id, column_id, pii_type),
        FOREIGN KEY (scan_id) REFERENCES scan_runs(scan_id) ON DELETE CASCADE
    )",
    "CREATE TABLE IF NOT EXISTS finding_samples (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        scan_id TEXT NOT NULL,
        table_id TEXT NOT NULL,
        column_id TEXT NOT NULL,
        pii_type TEXT NOT NULL,
        masked_value TEXT NOT NULL,
        fingerprint TEXT NOT NULL,
        evidence TEXT NOT NULL,
        row_no INTEGER NOT NULL,
        row_key TEXT NOT NULL,
        confidence REAL NOT NULL,
        created_at TEXT NOT NULL,
        FOREIGN KEY (scan_id) REFERENCES scan_runs(scan_id) ON DELETE CASCADE
    )",
    "CREATE TABLE IF NOT EXISTS finding_events (
        scan_id TEXT NOT NULL,
        table_id TEXT NOT NULL,
        column_id TEXT NOT NULL,
        pii_type TEXT NOT NULL,
        row_key TEXT NOT NULL,
        finding_count INTEGER NOT NULL,
        confidence REAL NOT NULL,
        PRIMARY KEY (scan_id, table_id, column_id, pii_type, row_key),
        FOREIGN KEY (scan_id) REFERENCES scan_runs(scan_id) ON DELETE CASCADE
    )",
    "CREATE TABLE IF NOT EXISTS scan_errors (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        scan_id TEXT NOT NULL,
        table_id TEXT NOT NULL,
        error_type TEXT NOT NULL,
        error_message TEXT NOT NULL,
        occurred_at TEXT NOT NULL,
        FOREIGN KEY (scan_id) REFERENCES scan_runs(scan_id) ON DELETE CASCADE
    )",
    "CREATE INDEX IF NOT EXISTS finding_samples_run_idx
        ON finding_samples(scan_id, table_id, column_id, pii_type, id)",
    "CREATE INDEX IF NOT EXISTS scan_errors_run_idx
        ON scan_errors(scan_id, table_id, id)",
];
