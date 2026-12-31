//! Streaming report and export writers.
//!
//! Legacy `render_*` functions remain available for old clients. New desktop
//! exports consume bounded SQLite pages and write incrementally instead of
//! building a report-sized String.

use std::collections::BTreeSet;
use std::io::Write;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use anyhow::{bail, Context as _, Result};
use serde::{Deserialize, Serialize};

use crate::privacy::{redact_for_log, truncate_chars};
use crate::rules::PiiType;
use crate::scan::result_store::{FindingSampleRecord, ResultStore};
use crate::scan::{RawExportRecord, ScanMode, ScanResult, ScanStatus, ScanSummary};

use super::{csv_field, html_escape, pii_key, pk_columns, pk_previews, source_key, span_text};

pub const RESULT_PAGE_SIZE: usize = 200;
pub const HTML_SAMPLE_LIMIT: usize = 100;
pub const HTML_ERROR_LIMIT: usize = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExportFormat {
    Html,
    Csv,
    Jsonl,
}

impl ExportFormat {
    pub fn parse(value: &str) -> Result<Self> {
        match value {
            "html" => Ok(Self::Html),
            "csv" | "csv_masked" => Ok(Self::Csv),
            "jsonl" => Ok(Self::Jsonl),
            _ => bail!("format must be html, csv_masked, or jsonl"),
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Html => "html",
            Self::Csv => "csv",
            Self::Jsonl => "jsonl",
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ExportProgress {
    pub records_written: u64,
    pub bytes_written: u64,
    pub cancelled: bool,
}

/// Cooperative cancellation and progress for one export. Database reads are
/// checked between pages/rows; an in-flight SQLite query is not forcibly killed.
pub struct ExportControl {
    cancel: AtomicBool,
    records: AtomicU64,
    bytes: AtomicU64,
}

impl ExportControl {
    pub fn new() -> Self {
        Self {
            cancel: AtomicBool::new(false),
            records: AtomicU64::new(0),
            bytes: AtomicU64::new(0),
        }
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::SeqCst);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::SeqCst)
    }

    pub fn progress(&self) -> ExportProgress {
        ExportProgress {
            records_written: self.records.load(Ordering::Relaxed),
            bytes_written: self.bytes.load(Ordering::Relaxed),
            cancelled: self.is_cancelled(),
        }
    }

    fn check(&self) -> Result<()> {
        if self.is_cancelled() {
            bail!("export cancelled");
        }
        Ok(())
    }

    fn record(&self) {
        self.records.fetch_add(1, Ordering::Relaxed);
    }
}

impl Default for ExportControl {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReportMetadata {
    pub scan_id: String,
    pub database_info: String,
    pub database_type: String,
    pub rule_version: String,
    pub mode: String,
    pub status: String,
    pub started_at: String,
    pub finished_at: Option<String>,
    pub scan_strategy: String,
    /// `None` means the legacy result did not record scan options.
    pub sampling_rate: Option<f64>,
    pub rows_fetched: u64,
    pub rows_sampled: u64,
    pub rows_analyzed: u64,
    pub estimated_rows: Option<i64>,
    pub estimated_bytes: Option<i64>,
    pub tables_total: usize,
    pub tables_done: usize,
    pub tables_failed: usize,
    pub findings_total: u64,
    pub cell_findings: u64,
    pub affected_rows: u64,
    pub affected_tables: u64,
    pub affected_columns: u64,
    pub cancelled: bool,
    pub selection_errors: Vec<String>,
    pub persistence_notes: Vec<String>,
}

fn mode_name(mode: ScanMode) -> &'static str {
    match mode {
        ScanMode::Full => "full",
        ScanMode::MetaOnly => "meta_only",
    }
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

fn analyzed_rows(summary: &ScanSummary) -> u64 {
    if summary.stats.rows_analyzed == 0 {
        summary.rows_scanned
    } else {
        summary.stats.rows_analyzed
    }
}

impl ReportMetadata {
    pub async fn from_store(store: &ResultStore, run_id: &str) -> Result<Self> {
        let stored = store
            .get_run(run_id)
            .await?
            .ok_or_else(|| anyhow::anyhow!("unknown persisted run: {run_id}"))?;
        let database_type = store.database_type(run_id).await?;
        let (estimated_rows, estimated_bytes) = store.estimated_totals(run_id).await?;
        let (affected_tables, affected_columns) = store.report_counts(run_id).await?;

        // Consume plans page by page; only strategy names are retained.
        let mut strategies = BTreeSet::new();
        let mut offset = 0;
        loop {
            let page = store.plans(run_id, RESULT_PAGE_SIZE, offset).await?;
            for plan in page.items {
                strategies.insert(plan.selected_strategy);
            }
            if !page.has_more {
                break;
            }
            offset = page
                .next_offset
                .ok_or_else(|| anyhow::anyhow!("invalid result page offset"))?;
        }

        let summary = stored.summary;
        let options = stored.scan_options;
        let coverage = stored.coverage;
        let scan_strategy = if summary.mode == ScanMode::MetaOnly {
            "metadata".to_string()
        } else if strategies.is_empty() {
            if options.sample_rate < 1.0 {
                "sample"
            } else {
                "full"
            }
            .to_string()
        } else if strategies.len() == 1 {
            strategies.first().cloned().unwrap_or_default()
        } else {
            strategies.into_iter().collect::<Vec<_>>().join("+")
        };
        let sampling_rate = options.sample_rate;
        let rows_analyzed = if coverage.rows_analyzed == 0 {
            summary.rows_scanned
        } else {
            coverage.rows_analyzed
        };
        Ok(Self {
            scan_id: summary.run_id.clone(),
            database_info: stored.database_info,
            database_type,
            rule_version: stored.rule_version,
            mode: mode_name(summary.mode).into(),
            status: status_name(summary.status).into(),
            started_at: summary.started_at,
            finished_at: summary.finished_at,
            scan_strategy,
            sampling_rate: Some(sampling_rate),
            rows_fetched: coverage.rows_fetched,
            rows_sampled: coverage.rows_sampled,
            rows_analyzed,
            estimated_rows,
            estimated_bytes,
            tables_total: summary.tables_total,
            tables_done: summary.tables_done,
            tables_failed: summary.tables_failed,
            findings_total: summary.findings_total as u64,
            cell_findings: coverage.findings_count as u64,
            affected_rows: coverage.rows_with_findings,
            affected_tables,
            affected_columns,
            cancelled: summary.status == ScanStatus::Cancelled,
            selection_errors: summary.selection_errors,
            persistence_notes: summary.persistence_notes,
        })
    }

    pub fn from_legacy(result: &ScanResult) -> Self {
        let summary = &result.summary;
        let mut affected_tables = 0u64;
        let mut affected_columns = BTreeSet::new();
        for table in &result.tables {
            let table_id = format!("{}.{}", table.schema, table.table);
            if table.stats.findings_count > 0
                || !table.findings.is_empty()
                || !table.meta_risks.is_empty()
            {
                affected_tables += 1;
            }
            for finding in &table.findings {
                affected_columns.insert((table_id.clone(), finding.column.clone()));
            }
            for risk in &table.meta_risks {
                affected_columns.insert((table_id.clone(), risk.column.clone()));
            }
        }
        Self {
            scan_id: summary.run_id.clone(),
            database_info: summary.connection_label.clone(),
            database_type: "unknown".into(),
            rule_version: "unknown".into(),
            mode: mode_name(summary.mode).into(),
            status: status_name(summary.status).into(),
            started_at: summary.started_at.clone(),
            finished_at: summary.finished_at.clone(),
            scan_strategy: "legacy".into(),
            sampling_rate: None,
            rows_fetched: summary.stats.rows_fetched,
            rows_sampled: summary.stats.rows_sampled,
            rows_analyzed: analyzed_rows(summary),
            estimated_rows: None,
            estimated_bytes: None,
            tables_total: summary.tables_total,
            tables_done: summary.tables_done,
            tables_failed: summary.tables_failed,
            findings_total: summary.findings_total as u64,
            cell_findings: summary.stats.findings_count as u64,
            affected_rows: summary.stats.rows_with_findings,
            affected_tables,
            affected_columns: affected_columns.len() as u64,
            cancelled: summary.status == ScanStatus::Cancelled,
            selection_errors: summary.selection_errors.clone(),
            persistence_notes: summary.persistence_notes.clone(),
        }
    }
}

struct ExportWriter<'a, W: Write> {
    output: &'a mut W,
    control: &'a ExportControl,
}

impl<'a, W: Write> ExportWriter<'a, W> {
    fn write(&mut self, text: &str) -> Result<()> {
        self.control.check()?;
        self.output
            .write_all(text.as_bytes())
            .context("export write failed")?;
        self.control
            .bytes
            .fetch_add(text.len() as u64, Ordering::Relaxed);
        Ok(())
    }

    fn html(&mut self, value: &str) -> Result<()> {
        self.write(&html_escape(value))
    }

    fn csv_row(&mut self, fields: &[String]) -> Result<()> {
        self.control.check()?;
        for (index, field) in fields.iter().enumerate() {
            if index > 0 {
                self.write(",")?;
            }
            self.write(&csv_field(field))?;
        }
        self.write("\r\n")?;
        self.control.record();
        Ok(())
    }

    fn json_line<T: Serialize>(&mut self, value: &T) -> Result<()> {
        self.control.check()?;
        let mut bytes = Vec::new();
        serde_json::to_writer(&mut bytes, value).context("JSON serialization failed")?;
        bytes.push(b'\n');
        let text = String::from_utf8(bytes).context("JSON output is not UTF-8")?;
        self.write(&text)?;
        self.control.record();
        Ok(())
    }

    fn flush(&mut self) -> Result<()> {
        self.control.check()?;
        self.output.flush().context("export flush failed")
    }
}

const HTML_HEAD: &str = r#"<!doctype html><html lang="ko"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>piiscan 보고서</title><style>body{font:14px/1.5 -apple-system,BlinkMacSystemFont,'Segoe UI',sans-serif;margin:32px;color:#17221c;background:#f7f9f6}main{max-width:1400px;margin:auto}h1{margin-bottom:4px}h2{margin-top:28px}.meta,.note{color:#52615a}.note{padding:12px 16px;background:#fff4d6;border:1px solid #e7d39a;border-radius:8px}table{border-collapse:collapse;width:100%;margin:12px 0;background:white}th,td{border:1px solid #dce4de;padding:7px 9px;text-align:left;vertical-align:top}th{background:#eaf1ec}td.num{text-align:right}.error{color:#a33;white-space:pre-wrap}.meta-row{margin:4px 0}.meta-row span:first-child{display:inline-block;min-width:170px;color:#52615a}</style></head><body><main>"#;

fn html_meta<W: Write>(writer: &mut ExportWriter<'_, W>, label: &str, value: &str) -> Result<()> {
    writer.write("<div class=\"meta-row\"><span>")?;
    writer.html(label)?;
    writer.write("</span><span>")?;
    writer.html(value)?;
    writer.write("</span></div>")
}

fn sanitized_metadata(metadata: &ReportMetadata) -> ReportMetadata {
    let mut safe = metadata.clone();
    safe.selection_errors = safe
        .selection_errors
        .iter()
        .map(|value| truncate_chars(&redact_for_log(value), 2_000).0)
        .collect();
    safe.persistence_notes = safe
        .persistence_notes
        .iter()
        .map(|value| truncate_chars(&redact_for_log(value), 2_000).0)
        .collect();
    safe
}

fn write_html_start<W: Write>(
    writer: &mut ExportWriter<'_, W>,
    metadata: &ReportMetadata,
) -> Result<()> {
    let metadata = sanitized_metadata(metadata);
    writer.write(HTML_HEAD)?;
    writer.write("<h1>piiscan 스캔 보고서</h1>")?;
    writer.write("<h2>Executive Summary</h2>")?;
    html_meta(writer, "Scan ID", &metadata.scan_id)?;
    html_meta(writer, "대상 DB / 스키마", &metadata.database_info)?;
    html_meta(writer, "DB 유형", &metadata.database_type)?;
    html_meta(writer, "Rule Version", &metadata.rule_version)?;
    html_meta(
        writer,
        "시작 / 종료",
        &format!(
            "{} → {}",
            metadata.started_at,
            metadata.finished_at.as_deref().unwrap_or("—")
        ),
    )?;
    html_meta(
        writer,
        "상태 / 모드",
        &format!("{} / {}", metadata.status, metadata.mode),
    )?;
    html_meta(writer, "스캔 전략", &metadata.scan_strategy)?;
    let sampling = metadata
        .sampling_rate
        .map(|rate| format!("{rate:.4}"))
        .unwrap_or_else(|| "기록되지 않음 (legacy)".into());
    html_meta(writer, "Sampling Rate", &sampling)?;
    html_meta(
        writer,
        "실제 읽은 / 샘플 / 분석 행",
        &format!(
            "{} / {} / {}",
            metadata.rows_fetched, metadata.rows_sampled, metadata.rows_analyzed
        ),
    )?;
    let estimated_rows = metadata
        .estimated_rows
        .map(|rows| format!("{rows} (estimated)"))
        .unwrap_or_else(|| "추정 불가".into());
    html_meta(writer, "예상 전체 행 수", &estimated_rows)?;
    let estimated_bytes = metadata
        .estimated_bytes
        .map(|bytes| format!("{bytes} bytes (estimated)"))
        .unwrap_or_else(|| "추정 불가".into());
    html_meta(writer, "예상 데이터 크기", &estimated_bytes)?;
    html_meta(
        writer,
        "테이블 완료 / 전체 / 실패",
        &format!(
            "{} / {} / {}",
            metadata.tables_done, metadata.tables_total, metadata.tables_failed
        ),
    )?;
    html_meta(
        writer,
        "Finding / Cell Findings",
        &format!("{} / {}", metadata.findings_total, metadata.cell_findings),
    )?;
    html_meta(
        writer,
        "영향 행 / 테이블 / 컬럼",
        &format!(
            "{} / {} / {}",
            metadata.affected_rows, metadata.affected_tables, metadata.affected_columns
        ),
    )?;
    writer.write("<p class=\"note\">Finding Count는 개별 탐지 수, Affected Rows는 탐지 결과가 있는 행 수, Affected Columns/Tables는 각각 영향을 받은 컬럼/테이블 수입니다.estimated 값은 정확한 전체 행 수가 아닙니다. 원본 PII와 PK 원값은 포함하지 않습니다.</p>")?;
    if metadata.cancelled {
        writer.write("<p class=\"note\">스캔이 중단되었습니다. 이 보고서는 중단 시점까지 저장된 결과이며 전체 스캔 완료를 의미하지 않습니다.</p>")?;
    }
    if metadata.tables_done < metadata.tables_total {
        writer
            .write("<p class=\"note\">일부 테이블은 검사되지 않았거나 아직 진행 중입니다.</p>")?;
    }
    Ok(())
}

async fn write_persistent_tables<W: Write + Send>(
    store: &ResultStore,
    run_id: &str,
    metadata: &ReportMetadata,
    writer: &mut ExportWriter<'_, W>,
) -> Result<()> {
    writer.write("<h2>Table &amp; Column Analysis</h2>")?;
    let mut offset = 0;
    loop {
        writer.control.check()?;
        let page = store
            .table_summaries(run_id, None, RESULT_PAGE_SIZE, offset)
            .await?;
        let has_more = page.has_more;
        let next_offset = page.next_offset;
        for record in page.items {
            writer.write("<section><h3>")?;
            writer.html(&record.table_id)?;
            writer.write("</h3><p class=\"meta\">")?;
            writer.write(&format!(
                "상태: {} · 읽은 행: {} · 샘플 행: {} · 분석 행: {} · Finding: {} · 영향 행: {}",
                record.status,
                record.rows_fetched,
                record.rows_sampled,
                record.rows_analyzed,
                record.total_findings,
                record.affected_rows
            ))?;
            writer.write("</p>")?;
            if let Some(error) = &record.error {
                writer.write("<p class=\"error\">")?;
                writer.html(error)?;
                writer.write("</p>")?;
            }
            writer.write("<table><thead><tr><th>컬럼</th><th>Data Type</th><th>PII Type</th><th>Finding Count</th><th>Affected Rows</th><th>Confidence</th><th>Risk Level</th></tr></thead><tbody>")?;
            let mut column_offset = 0;
            loop {
                let column_page = store
                    .column_summaries(
                        run_id,
                        &record.table_id,
                        None,
                        None,
                        RESULT_PAGE_SIZE,
                        column_offset,
                    )
                    .await?;
                let column_has_more = column_page.has_more;
                let column_next = column_page.next_offset;
                for column in column_page.items {
                    writer.write("<tr><td>")?;
                    writer.html(&column.column_id)?;
                    writer.write("</td><td>")?;
                    writer.html(&column.data_type)?;
                    writer.write("</td><td>")?;
                    writer.html(&column.pii_type)?;
                    writer.write("</td><td class=\"num\">")?;
                    writer.write(&column.findings_count.to_string())?;
                    writer.write("</td><td class=\"num\">")?;
                    writer.write(&column.affected_rows.to_string())?;
                    writer.write("</td><td class=\"num\">")?;
                    writer.write(&format!("{:.1}%", column.confidence * 100.0))?;
                    writer.write("</td><td>")?;
                    writer.html(&column.risk_level)?;
                    writer.write("</td></tr>")?;
                    writer.control.record();
                }
                if !column_has_more {
                    break;
                }
                column_offset =
                    column_next.ok_or_else(|| anyhow::anyhow!("invalid column page offset"))?;
            }
            if metadata.mode == "meta_only" {
                for risk in store.meta_risks(run_id, &record.table_id).await? {
                    writer.write("<tr><td>")?;
                    writer.html(&risk.column)?;
                    writer.write("</td><td>")?;
                    writer.html(&risk.data_type)?;
                    writer.write("</td><td>")?;
                    writer.html(risk.pii_type.label_ko())?;
                    writer.write("</td><td>metadata</td><td>—</td><td class=\"num\">")?;
                    writer.write(&format!("{:.1}%", risk.confidence * 100.0))?;
                    writer.write("</td><td>review</td></tr>")?;
                    writer.control.record();
                }
            }
            writer.write("</tbody></table>")?;
            writer.write("</section>")?;
        }
        if !has_more {
            break;
        }
        offset = next_offset.ok_or_else(|| anyhow::anyhow!("invalid table page offset"))?;
    }
    Ok(())
}

async fn write_persistent_samples<W: Write + Send>(
    store: &ResultStore,
    run_id: &str,
    metadata: &ReportMetadata,
    writer: &mut ExportWriter<'_, W>,
) -> Result<()> {
    writer.write("<h2>Finding Investigation (masked samples only)</h2>")?;
    // Fetch one extra row to distinguish an exact 100-row page from truncation.
    let page = store
        .finding_samples(run_id, None, None, None, None, HTML_SAMPLE_LIMIT + 1, 0)
        .await?;
    let truncated = page.has_more || page.items.len() > HTML_SAMPLE_LIMIT;
    let no_samples = page.items.is_empty();
    writer.write("<table><thead><tr><th>테이블</th><th>컬럼 / 타입</th><th>행</th><th>PII Type</th><th>Confidence</th><th>근거</th><th>Fingerprint</th><th>마스킹 값</th></tr></thead><tbody>")?;
    for sample in page.items.into_iter().take(HTML_SAMPLE_LIMIT) {
        writer.write("<tr><td>")?;
        writer.html(&sample.table_id)?;
        writer.write("</td><td>")?;
        writer.html(&sample.column_id)?;
        writer.write(" / ")?;
        writer.html(&sample.data_type)?;
        writer.write("</td><td class=\"num\">")?;
        writer.write(&sample.row_no.to_string())?;
        writer.write("</td><td>")?;
        writer.html(&sample.pii_type)?;
        writer.write("</td><td class=\"num\">")?;
        writer.write(&format!("{:.1}%", sample.confidence * 100.0))?;
        writer.write("</td><td>")?;
        writer.html(&redact_for_log(&sample.evidence))?;
        writer.write("</td><td class=\"mono\">")?;
        writer.html(&sample.fingerprint)?;
        writer.write("</td><td>")?;
        writer.html(&sample.masked_value)?;
        writer.write("</td></tr>")?;
        writer.control.record();
    }
    writer.write("</tbody></table>")?;
    if truncated {
        writer.write("<p class=\"note\">HTML은 제한된 마스킹 sample만 표시합니다. 전체 상세는 CSV/JSONL로 내보내거나 페이지 API를 사용하십시오.</p>")?;
    } else if metadata.cell_findings > 0 && no_samples {
        writer.write(
            "<p class=\"note\">보존 정책상 상세 sample이 없습니다. 전체 집계는 유지됩니다.</p>",
        )?;
    }
    Ok(())
}

async fn write_persistent_errors<W: Write + Send>(
    store: &ResultStore,
    run_id: &str,
    metadata: &ReportMetadata,
    writer: &mut ExportWriter<'_, W>,
) -> Result<()> {
    writer.write("<h2>Errors &amp; Coverage Exceptions</h2>")?;
    for error in &metadata.selection_errors {
        writer.write("<p class=\"error\">selection: ")?;
        writer.html(&redact_for_log(error))?;
        writer.write("</p>")?;
    }
    let page = store.errors(run_id, None, HTML_ERROR_LIMIT + 1, 0).await?;
    let truncated = page.has_more || page.items.len() > HTML_ERROR_LIMIT;
    for error in page.items.into_iter().take(HTML_ERROR_LIMIT) {
        writer.write("<p class=\"error\">")?;
        writer.html(&error.table_id)?;
        writer.write(" [")?;
        writer.html(&error.error_type)?;
        writer.write("] ")?;
        writer.html(&redact_for_log(&error.error_message))?;
        writer.write("</p>")?;
        writer.control.record();
    }
    if truncated {
        writer.write("<p class=\"note\">오류 목록도 제한된 개수만 표시합니다. 전체 오류는 페이지 API를 사용하십시오.</p>")?;
    }
    for note in &metadata.persistence_notes {
        writer.write("<p class=\"note\">")?;
        writer.html(&redact_for_log(note))?;
        writer.write("</p>")?;
    }
    Ok(())
}

/// Write a persistent HTML report without materializing all findings. Table and
/// column rows are streamed in bounded pages; only a fixed number of masked
/// finding samples and errors are embedded in HTML.
pub async fn write_persistent_html<W: Write + Send>(
    store: &ResultStore,
    run_id: &str,
    output: &mut W,
    control: &ExportControl,
) -> Result<ExportProgress> {
    let metadata = ReportMetadata::from_store(store, run_id).await?;
    let mut writer = ExportWriter { output, control };
    write_html_start(&mut writer, &metadata)?;
    write_persistent_tables(store, run_id, &metadata, &mut writer).await?;
    write_persistent_samples(store, run_id, &metadata, &mut writer).await?;
    write_persistent_errors(store, run_id, &metadata, &mut writer).await?;
    writer.write("</main></body></html>")?;
    writer.flush()?;
    Ok(control.progress())
}

const CSV_HEADER: [&str; 18] = [
    "record_type",
    "schema",
    "table",
    "row_no",
    "pk_columns",
    "pk_previews",
    "row_key_fingerprint",
    "column",
    "pii_type",
    "pii_label",
    "confidence",
    "source",
    "reason",
    "masked_value",
    "span",
    "ai_verdict",
    "data_type",
    "comment",
];

fn write_csv_header<W: Write>(writer: &mut ExportWriter<'_, W>) -> Result<()> {
    writer.write("\u{feff}")?;
    let fields = CSV_HEADER
        .iter()
        .map(|field| field.to_string())
        .collect::<Vec<_>>();
    writer.csv_row(&fields)
}

fn write_csv_metadata<W: Write>(
    writer: &mut ExportWriter<'_, W>,
    metadata: &ReportMetadata,
) -> Result<()> {
    // Keep the legacy 18-column CSV layout. A metadata record carries the run
    // metadata as JSON in `reason`; old clients can ignore this record type.
    let mut fields = vec![String::new(); CSV_HEADER.len()];
    fields[0] = "metadata".into();
    fields[6] = metadata.scan_id.clone();
    fields[12] = serde_json::to_string(metadata)?;
    fields[16] = metadata.database_type.clone();
    writer.csv_row(&fields)
}

fn sample_location(sample: &FindingSampleRecord) -> (String, String) {
    if !sample.schema.is_empty() || !sample.table.is_empty() {
        return (sample.schema.clone(), sample.table.clone());
    }
    sample
        .table_id
        .split_once('.')
        .map(|(schema, table)| (schema.to_string(), table.to_string()))
        .unwrap_or_else(|| (String::new(), sample.table_id.clone()))
}

fn sample_pii(value: &str) -> Option<PiiType> {
    serde_json::from_value(serde_json::Value::String(value.to_string())).ok()
}

fn write_sample_csv<W: Write>(
    writer: &mut ExportWriter<'_, W>,
    sample: &FindingSampleRecord,
) -> Result<()> {
    let (schema, table) = sample_location(sample);
    let pii = sample_pii(&sample.pii_type);
    let fields = vec![
        "cell".into(),
        schema,
        table,
        sample.row_no.to_string(),
        String::new(),
        String::new(),
        sample.row_key.clone(),
        sample.column_id.clone(),
        sample.pii_type.clone(),
        pii.map(|value| value.label_ko().into())
            .unwrap_or_else(|| sample.pii_type.clone()),
        format!("{:.4}", sample.confidence),
        String::new(),
        redact_for_log(&sample.evidence),
        sample.masked_value.clone(),
        String::new(),
        String::new(),
        sample.data_type.clone(),
        String::new(),
    ];
    writer.csv_row(&fields)
}

fn write_sample_jsonl<W: Write>(
    writer: &mut ExportWriter<'_, W>,
    sample: &FindingSampleRecord,
) -> Result<()> {
    let (schema, table) = sample_location(sample);
    writer.json_line(&serde_json::json!({
        "record_type": "finding_sample",
        "scan_id": &sample.scan_id,
        "table_id": &sample.table_id,
        "schema": schema,
        "table": table,
        "column_id": &sample.column_id,
        "data_type": &sample.data_type,
        "pii_type": &sample.pii_type,
        "masked_value": &sample.masked_value,
        "fingerprint": &sample.fingerprint,
        "evidence": redact_for_log(&sample.evidence),
        "row_no": sample.row_no,
        "row_key": &sample.row_key,
        "confidence": sample.confidence,
        "created_at": &sample.created_at,
        "source": "unknown",
        "detail_scope": "retained_masked_sample_fallback",
    }))
}

async fn write_persistent_details<W: Write + Send>(
    store: &ResultStore,
    run_id: &str,
    format: ExportFormat,
    output: &mut W,
    control: &ExportControl,
) -> Result<ExportProgress> {
    if format == ExportFormat::Html {
        bail!("HTML requires write_persistent_html");
    }
    let metadata = ReportMetadata::from_store(store, run_id).await?;
    let metadata = sanitized_metadata(&metadata);
    let mut writer = ExportWriter { output, control };
    match format {
        ExportFormat::Csv => {
            write_csv_header(&mut writer)?;
            write_csv_metadata(&mut writer, &metadata)?;
        }
        ExportFormat::Jsonl => {
            writer.json_line(&serde_json::json!({
                "record_type": "run",
                "metadata": metadata,
            }))?;
        }
        ExportFormat::Html => unreachable!(),
    }

    let mut table_offset = 0;
    loop {
        writer.control.check()?;
        let page = store
            .table_summaries(run_id, None, RESULT_PAGE_SIZE, table_offset)
            .await?;
        let has_more = page.has_more;
        let next_offset = page.next_offset;
        for record in page.items {
            if let Some(table) = store.table_snapshot(run_id, &record.table_id).await? {
                // A snapshot is one bounded table, not the whole run result.
                match format {
                    ExportFormat::Csv => write_table_csv(&mut writer, &table)?,
                    ExportFormat::Jsonl => {
                        write_table_jsonl(&mut writer, &table, &metadata.scan_id)?
                    }
                    ExportFormat::Html => unreachable!(),
                }
                continue;
            }

            // Older sidecars may not have snapshots. Use an explicitly marked
            // normalized sample fallback rather than inventing missing fields.
            let mut sample_offset = 0;
            loop {
                let samples = store
                    .finding_samples(
                        run_id,
                        Some(&record.table_id),
                        None,
                        None,
                        None,
                        RESULT_PAGE_SIZE,
                        sample_offset,
                    )
                    .await?;
                let samples_have_more = samples.has_more;
                let samples_next = samples.next_offset;
                for sample in samples.items {
                    match format {
                        ExportFormat::Csv => write_sample_csv(&mut writer, &sample)?,
                        ExportFormat::Jsonl => write_sample_jsonl(&mut writer, &sample)?,
                        ExportFormat::Html => unreachable!(),
                    }
                }
                if !samples_have_more {
                    break;
                }
                sample_offset =
                    samples_next.ok_or_else(|| anyhow::anyhow!("invalid sample page offset"))?;
            }
        }
        if !has_more {
            break;
        }
        table_offset = next_offset.ok_or_else(|| anyhow::anyhow!("invalid table page offset"))?;
    }
    writer.flush()?;
    Ok(control.progress())
}

pub async fn write_persistent_csv<W: Write + Send>(
    store: &ResultStore,
    run_id: &str,
    output: &mut W,
    control: &ExportControl,
) -> Result<ExportProgress> {
    write_persistent_details(store, run_id, ExportFormat::Csv, output, control).await
}

pub async fn write_persistent_jsonl<W: Write + Send>(
    store: &ResultStore,
    run_id: &str,
    output: &mut W,
    control: &ExportControl,
) -> Result<ExportProgress> {
    write_persistent_details(store, run_id, ExportFormat::Jsonl, output, control).await
}

/// Stream a legacy in-memory result. HTML contains only a fixed number of
/// masked finding samples; detailed CSV/JSONL remains a separate export.
pub fn write_legacy_html<W: Write>(
    result: &ScanResult,
    output: &mut W,
    control: &ExportControl,
) -> Result<ExportProgress> {
    let metadata = ReportMetadata::from_legacy(result);
    let mut writer = ExportWriter { output, control };
    write_html_start(&mut writer, &metadata)?;
    writer.write("<h2>Table &amp; Column Analysis</h2>")?;
    for table in &result.tables {
        writer.write("<section><h3>")?;
        writer.html(&format!("{}.{}", table.schema, table.table))?;
        writer.write("</h3><p class=\"meta\">")?;
        writer.write(&format!(
            "스캔 행: {} · 컬럼: {} · 보존 Finding: {} · 메타 리스크: {}",
            table.rows_scanned,
            table.columns_scanned,
            table.findings.len(),
            table.meta_risks.len()
        ))?;
        writer.write("</p>")?;
        if let Some(error) = &table.error {
            writer.write("<p class=\"error\">")?;
            writer.html(&redact_for_log(error))?;
            writer.write("</p>")?;
        }
        if !table.meta_risks.is_empty() {
            writer.write("<table><thead><tr><th>컬럼</th><th>Data Type</th><th>PII Type</th><th>Confidence</th><th>근거</th><th>설명</th></tr></thead><tbody>")?;
            for risk in &table.meta_risks {
                writer.write("<tr><td>")?;
                writer.html(&risk.column)?;
                writer.write("</td><td>")?;
                writer.html(&risk.data_type)?;
                writer.write("</td><td>")?;
                writer.html(risk.pii_type.label_ko())?;
                writer.write("</td><td class=\"num\">")?;
                writer.write(&format!("{:.1}%", risk.confidence * 100.0))?;
                writer.write("</td><td>")?;
                writer.html(&redact_for_log(&risk.reason))?;
                writer.write("</td><td>")?;
                writer.html(&redact_for_log(risk.comment.as_deref().unwrap_or("")))?;
                writer.write("</td></tr>")?;
                writer.control.record();
            }
            writer.write("</tbody></table>")?;
        }
        writer.write("</section>")?;
    }

    writer.write("<h2>Finding Investigation (masked samples only)</h2>")?;
    writer.write("<table><thead><tr><th>테이블</th><th>행 / 컬럼</th><th>PII Type</th><th>Confidence</th><th>근거</th><th>Fingerprint</th><th>마스킹 값</th></tr></thead><tbody>")?;
    let mut remaining = HTML_SAMPLE_LIMIT;
    let mut omitted = false;
    for table in &result.tables {
        for finding in &table.findings {
            if remaining == 0 {
                omitted = true;
                continue;
            }
            writer.write("<tr><td>")?;
            writer.html(&format!("{}.{}", table.schema, table.table))?;
            writer.write("</td><td>")?;
            writer.write(&finding.row_no.to_string())?;
            writer.write(" / ")?;
            writer.html(&finding.column)?;
            writer.write("</td><td>")?;
            writer.html(finding.finding.pii_type.label_ko())?;
            writer.write("</td><td class=\"num\">")?;
            writer.write(&format!("{:.1}%", finding.finding.confidence * 100.0))?;
            writer.write("</td><td>")?;
            writer.html(&redact_for_log(&finding.finding.detail))?;
            writer.write("</td><td class=\"mono\">")?;
            writer.html(&finding.row_key)?;
            writer.write("</td><td>")?;
            writer.html(&finding.masked_preview)?;
            writer.write("</td></tr>")?;
            writer.control.record();
            remaining -= 1;
        }
    }
    writer.write("</tbody></table>")?;
    if omitted || result.tables.iter().any(|table| table.findings_truncated) {
        writer.write("<p class=\"note\">HTML은 제한된 마스킹 sample만 표시합니다. 상세 결과는 CSV/JSONL을 사용하십시오.</p>")?;
    }
    writer.write("<h2>Errors &amp; Coverage Exceptions</h2>")?;
    for error in &metadata.selection_errors {
        writer.write("<p class=\"error\">selection: ")?;
        writer.html(&redact_for_log(error))?;
        writer.write("</p>")?;
    }
    for note in &metadata.persistence_notes {
        writer.write("<p class=\"note\">")?;
        writer.html(&redact_for_log(note))?;
        writer.write("</p>")?;
    }
    writer.write("</main></body></html>")?;
    writer.flush()?;
    Ok(control.progress())
}

fn write_table_csv<W: Write>(
    writer: &mut ExportWriter<'_, W>,
    table: &crate::scan::ScanTableResult,
) -> Result<()> {
    for finding in &table.findings {
        let pii = finding.finding.pii_type;
        let fields = vec![
            "cell".into(),
            table.schema.clone(),
            table.table.clone(),
            finding.row_no.to_string(),
            pk_columns(finding),
            pk_previews(finding),
            finding.row_key.clone(),
            finding.column.clone(),
            pii_key(pii),
            pii.label_ko().into(),
            format!("{:.4}", finding.finding.confidence),
            source_key(finding.finding.source),
            redact_for_log(&finding.finding.detail),
            finding.masked_preview.clone(),
            span_text(finding.finding.span),
            finding.ai_verdict.clone().unwrap_or_default(),
            String::new(),
            String::new(),
        ];
        writer.csv_row(&fields)?;
    }
    for risk in &table.meta_risks {
        let fields = vec![
            "metadata".into(),
            table.schema.clone(),
            table.table.clone(),
            String::new(),
            String::new(),
            String::new(),
            String::new(),
            risk.column.clone(),
            pii_key(risk.pii_type),
            risk.pii_type.label_ko().into(),
            format!("{:.4}", risk.confidence),
            String::new(),
            redact_for_log(&risk.reason),
            String::new(),
            String::new(),
            String::new(),
            risk.data_type.clone(),
            redact_for_log(risk.comment.as_deref().unwrap_or("")),
        ];
        writer.csv_row(&fields)?;
    }
    Ok(())
}

/// Stream the legacy masked CSV layout. The metadata record is additive and
/// uses the existing `reason` column; no report-sized String is constructed.
pub fn write_legacy_csv<W: Write>(
    result: &ScanResult,
    output: &mut W,
    control: &ExportControl,
) -> Result<ExportProgress> {
    let metadata = ReportMetadata::from_legacy(result);
    let metadata = sanitized_metadata(&metadata);
    let mut writer = ExportWriter { output, control };
    write_csv_header(&mut writer)?;
    write_csv_metadata(&mut writer, &metadata)?;
    for table in &result.tables {
        for finding in &table.findings {
            let pii = finding.finding.pii_type;
            let fields = vec![
                "cell".into(),
                table.schema.clone(),
                table.table.clone(),
                finding.row_no.to_string(),
                pk_columns(finding),
                pk_previews(finding),
                finding.row_key.clone(),
                finding.column.clone(),
                pii_key(pii),
                pii.label_ko().into(),
                format!("{:.4}", finding.finding.confidence),
                source_key(finding.finding.source),
                redact_for_log(&finding.finding.detail),
                finding.masked_preview.clone(),
                span_text(finding.finding.span),
                finding.ai_verdict.clone().unwrap_or_default(),
                String::new(),
                String::new(),
            ];
            writer.csv_row(&fields)?;
        }
        for risk in &table.meta_risks {
            let fields = vec![
                "metadata".into(),
                table.schema.clone(),
                table.table.clone(),
                String::new(),
                String::new(),
                String::new(),
                String::new(),
                risk.column.clone(),
                pii_key(risk.pii_type),
                risk.pii_type.label_ko().into(),
                format!("{:.4}", risk.confidence),
                String::new(),
                redact_for_log(&risk.reason),
                String::new(),
                String::new(),
                String::new(),
                risk.data_type.clone(),
                redact_for_log(risk.comment.as_deref().unwrap_or("")),
            ];
            writer.csv_row(&fields)?;
        }
    }
    writer.flush()?;
    Ok(control.progress())
}

fn write_table_jsonl<W: Write>(
    writer: &mut ExportWriter<'_, W>,
    table: &crate::scan::ScanTableResult,
    scan_id: &str,
) -> Result<()> {
    let table_id = format!("{}.{}", table.schema, table.table);
    for finding in &table.findings {
        writer.json_line(&serde_json::json!({
            "record_type": "finding",
            "scan_id": scan_id,
            "table_id": table_id,
            "schema": &table.schema,
            "table": &table.table,
            "row_no": finding.row_no,
            "row_key": &finding.row_key,
            "pk_columns": &finding.pk_columns,
            "pk_previews": &finding.pk_previews,
            "column_id": &finding.column,
            "pii_type": pii_key(finding.finding.pii_type),
            "pii_label": finding.finding.pii_type.label_ko(),
            "confidence": finding.finding.confidence,
            "source": source_key(finding.finding.source),
            "evidence": redact_for_log(&finding.finding.detail),
            "masked_value": &finding.masked_preview,
            "span": span_text(finding.finding.span),
            "ai_verdict": &finding.ai_verdict,
            "detail_scope": "retained_masked_finding",
        }))?;
    }
    for risk in &table.meta_risks {
        writer.json_line(&serde_json::json!({
            "record_type": "metadata_risk",
            "scan_id": scan_id,
            "table_id": table_id,
            "schema": &table.schema,
            "table": &table.table,
            "column_id": &risk.column,
            "data_type": &risk.data_type,
            "pii_type": pii_key(risk.pii_type),
            "pii_label": risk.pii_type.label_ko(),
            "confidence": risk.confidence,
            "evidence": redact_for_log(&risk.reason),
            "comment": redact_for_log(risk.comment.as_deref().unwrap_or("")),
            "detail_scope": "metadata_only",
        }))?;
    }
    Ok(())
}

/// Stream legacy masked details as JSON Lines. The first line is run metadata;
/// subsequent lines are individual retained findings or metadata risks.
pub fn write_legacy_jsonl<W: Write>(
    result: &ScanResult,
    output: &mut W,
    control: &ExportControl,
) -> Result<ExportProgress> {
    let metadata = ReportMetadata::from_legacy(result);
    let metadata = sanitized_metadata(&metadata);
    let mut writer = ExportWriter { output, control };
    writer.json_line(&serde_json::json!({
        "record_type": "run",
        "metadata": metadata,
    }))?;
    for table in &result.tables {
        let table_id = format!("{}.{}", table.schema, table.table);
        for finding in &table.findings {
            writer.json_line(&serde_json::json!({
                "record_type": "finding",
                "scan_id": metadata.scan_id,
                "table_id": table_id,
                "schema": table.schema,
                "table": table.table,
                "row_no": finding.row_no,
                "row_key": finding.row_key,
                "pk_columns": finding.pk_columns,
                "pk_previews": finding.pk_previews,
                "column_id": finding.column,
                "pii_type": pii_key(finding.finding.pii_type),
                "pii_label": finding.finding.pii_type.label_ko(),
                "confidence": finding.finding.confidence,
                "source": source_key(finding.finding.source),
                "evidence": redact_for_log(&finding.finding.detail),
                "masked_value": finding.masked_preview,
                "span": span_text(finding.finding.span),
                "ai_verdict": finding.ai_verdict,
                "detail_scope": "retained_legacy_finding",
            }))?;
        }
        for risk in &table.meta_risks {
            writer.json_line(&serde_json::json!({
                "record_type": "metadata_risk",
                "scan_id": metadata.scan_id,
                "table_id": table_id,
                "schema": table.schema,
                "table": table.table,
                "column_id": risk.column,
                "data_type": risk.data_type,
                "pii_type": pii_key(risk.pii_type),
                "pii_label": risk.pii_type.label_ko(),
                "confidence": risk.confidence,
                "evidence": redact_for_log(&risk.reason),
                "comment": redact_for_log(risk.comment.as_deref().unwrap_or("")),
                "detail_scope": "metadata_only",
            }))?;
        }
    }
    writer.flush()?;
    Ok(control.progress())
}

const RAW_CSV_HEADER: [&str; 19] = [
    "record_type",
    "schema",
    "table",
    "row_no",
    "pk_columns",
    "pk_values",
    "row_key_fingerprint",
    "column",
    "pii_type",
    "pii_label",
    "confidence",
    "source",
    "reason",
    "value",
    "masked_value",
    "span",
    "ai_verdict",
    "data_type",
    "comment",
];

/// Explicit raw-PII export for legacy handles only. Persistent handles do not
/// retain raw values and must not call this function.
pub fn write_legacy_raw_csv<W: Write>(
    result: &ScanResult,
    records: &[RawExportRecord],
    output: &mut W,
    control: &ExportControl,
) -> Result<ExportProgress> {
    let metadata = ReportMetadata::from_legacy(result);
    let metadata = sanitized_metadata(&metadata);
    let mut writer = ExportWriter { output, control };
    writer.write("\u{feff}")?;
    let header = RAW_CSV_HEADER
        .iter()
        .map(|field| field.to_string())
        .collect::<Vec<_>>();
    writer.csv_row(&header)?;
    let mut metadata_fields = vec![String::new(); RAW_CSV_HEADER.len()];
    metadata_fields[0] = "metadata".into();
    metadata_fields[6] = metadata.scan_id.clone();
    metadata_fields[12] = serde_json::to_string(&metadata)?;
    metadata_fields[17] = metadata.database_type.clone();
    writer.csv_row(&metadata_fields)?;

    for table in &result.tables {
        for finding in &table.findings {
            let pii = finding.finding.pii_type;
            let raw = records.iter().find(|record| {
                record.schema == table.schema
                    && record.table == table.table
                    && record.row_no == finding.row_no
                    && record.column == finding.column
                    && record.finding.pii_type == pii
                    && record.finding.span == finding.finding.span
            });
            let fields = vec![
                "cell".into(),
                table.schema.clone(),
                table.table.clone(),
                finding.row_no.to_string(),
                pk_columns(finding),
                raw.map(|record| record.pk_values.join(";"))
                    .unwrap_or_default(),
                finding.row_key.clone(),
                finding.column.clone(),
                pii_key(pii),
                pii.label_ko().into(),
                format!("{:.4}", finding.finding.confidence),
                source_key(finding.finding.source),
                redact_for_log(&finding.finding.detail),
                raw.map(|record| record.value.clone()).unwrap_or_default(),
                finding.masked_preview.clone(),
                span_text(finding.finding.span),
                finding.ai_verdict.clone().unwrap_or_default(),
                String::new(),
                String::new(),
            ];
            writer.csv_row(&fields)?;
        }
        for risk in &table.meta_risks {
            let fields = vec![
                "metadata".into(),
                table.schema.clone(),
                table.table.clone(),
                String::new(),
                String::new(),
                String::new(),
                String::new(),
                risk.column.clone(),
                pii_key(risk.pii_type),
                risk.pii_type.label_ko().into(),
                format!("{:.4}", risk.confidence),
                String::new(),
                redact_for_log(&risk.reason),
                String::new(),
                String::new(),
                String::new(),
                String::new(),
                risk.data_type.clone(),
                redact_for_log(risk.comment.as_deref().unwrap_or("")),
            ];
            writer.csv_row(&fields)?;
        }
    }
    writer.flush()?;
    Ok(control.progress())
}
