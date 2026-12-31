//! HTML and CSV exports for scan results.
//!
//! HTML and the default masked CSV are generated only from the masked result
//! DTO. An explicit raw CSV export additionally uses raw records retained inside
//! the scan handle; it never re-reads the database. CSV is UTF-8 with a BOM so
//! Korean spreadsheet applications open it correctly.

pub mod streaming;

use std::fmt::Write as _;

use crate::rules::PiiType;
use crate::scan::{LocatedFinding, RawExportRecord, ScanResult};

fn html_escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}

fn csv_field(value: &str) -> String {
    // Prevent spreadsheet formula execution when a masked value or identifier
    // starts with a formula-like character. Keep the original value after the
    // apostrophe so the export remains inspectable.
    let dangerous = value
        .trim_start()
        .chars()
        .next()
        .is_some_and(|c| matches!(c, '=' | '+' | '-' | '@' | '\t' | '\r'));
    let value = if dangerous {
        format!("'{value}")
    } else {
        value.to_string()
    };
    if value.chars().any(|c| matches!(c, ',' | '"' | '\n' | '\r')) {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value
    }
}

fn csv_row(out: &mut String, fields: &[String]) {
    for (i, field) in fields.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str(&csv_field(field));
    }
    out.push_str("\r\n");
}

fn pii_key(pii: PiiType) -> String {
    serde_json::to_value(pii)
        .ok()
        .and_then(|value| value.as_str().map(str::to_string))
        .unwrap_or_else(|| format!("{pii:?}"))
}

fn source_key(source: crate::rules::VerdictSource) -> String {
    serde_json::to_value(source)
        .ok()
        .and_then(|value| value.as_str().map(str::to_string))
        .unwrap_or_else(|| format!("{source:?}"))
}

fn pk_columns(finding: &LocatedFinding) -> String {
    finding.pk_columns.join(";")
}

fn pk_previews(finding: &LocatedFinding) -> String {
    finding.pk_previews.join(";")
}

fn span_text(span: Option<(usize, usize)>) -> String {
    span.map(|(start, end)| format!("{start}:{end}"))
        .unwrap_or_default()
}

/// Render a standalone HTML report. All dynamic values are escaped and only
/// masked previews/fingerprints from `result` are used.
pub fn render_html(result: &ScanResult) -> String {
    let summary = &result.summary;
    let mode = match summary.mode {
        crate::scan::ScanMode::Full => "전체 셀 스캔",
        crate::scan::ScanMode::MetaOnly => "메타데이터만",
    };
    let mut out = String::new();
    writeln!(
        out,
        "<!doctype html><html lang=\"ko\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><title>piiscan 보고서</title><style>@font-face{{font-family:'SeoulAlrimTTF';src:url('https://cdn.jsdelivr.net/gh/projectnoonnu/2505-1@1.0/SeoulAlrimTTF-Medium.woff2') format('woff2');font-weight:500;font-style:normal;font-display:swap}}@font-face{{font-family:'SeoulAlrimTTF';src:url('https://cdn.jsdelivr.net/gh/projectnoonnu/2505-1@1.0/SeoulAlrimTTF-Bold.woff2') format('woff2');font-weight:700;font-style:normal;font-display:swap}}@font-face{{font-family:'SeoulAlrimTTF';src:url('https://cdn.jsdelivr.net/gh/projectnoonnu/2505-1@1.0/SeoulAlrimTTF-ExtraBold.woff2') format('woff2');font-weight:800;font-style:normal;font-display:swap}}@font-face{{font-family:'SeoulAlrimTTF';src:url('https://cdn.jsdelivr.net/gh/projectnoonnu/2505-1@1.0/SeoulAlrimTTF-Heavy.woff2') format('woff2');font-weight:900;font-style:normal;font-display:swap}}body{{font:14px/1.5 'SeoulAlrimTTF',-apple-system,BlinkMacSystemFont,'Segoe UI',sans-serif;margin:32px;color:#17221c;background:#f7f9f6}}main{{max-width:1400px;margin:auto}}h1{{margin-bottom:4px}}h2{{margin-top:28px}}.meta,.note{{color:#52615a}}.note{{padding:12px 16px;background:#fff4d6;border:1px solid #e7d39a;border-radius:8px}}table{{border-collapse:collapse;width:100%;margin:12px 0;background:white}}th,td{{border:1px solid #dce4de;padding:7px 9px;text-align:left;vertical-align:top}}th{{background:#eaf1ec}}td.num{{text-align:right}}.error{{color:#a33;white-space:pre-wrap}}</style></head><body><main>"
    )
    .unwrap();
    writeln!(out, "<h1>piiscan 스캔 보고서</h1>").unwrap();
    writeln!(
        out,
        "<p class=\"meta\">실행 ID: {} · 연결: {} · 모드: {} · 상태: {:?}</p>",
        html_escape(&summary.run_id),
        html_escape(&summary.connection_label),
        mode,
        summary.status
    )
    .unwrap();
    writeln!(
        out,
        "<p class=\"meta\">시작: {} · 종료: {} · 행: {} · 검출: {} · 소요: {} ms</p>",
        html_escape(&summary.started_at),
        html_escape(summary.finished_at.as_deref().unwrap_or("—")),
        summary.rows_scanned,
        summary.findings_total,
        summary.duration_ms
    )
    .unwrap();
    writeln!(
        out,
        "<p class=\"note\">원본 PII와 PK 원값은 포함하지 않습니다. 값은 마스킹되어 있으며, 행 식별에는 PK 컬럼명·마스킹된 PK·row fingerprint만 사용합니다.</p>"
    )
    .unwrap();

    for table in &result.tables {
        let table_name = format!("{}.{}", table.schema, table.table);
        writeln!(
            out,
            "<section><h2>{}</h2><p class=\"meta\">스캔 행: {} · 컬럼: {} · 검출: {} · 메타 리스크: {}</p>",
            html_escape(&table_name),
            table.rows_scanned,
            table.columns_scanned,
            table.findings.len(),
            table.meta_risks.len()
        )
        .unwrap();
        if table.findings_truncated {
            writeln!(
                out,
                "<p class=\"note\">보존 한도로 일부 검출 정보가 생략되었습니다.</p>"
            )
            .unwrap();
        }
        if let Some(error) = &table.error {
            writeln!(out, "<p class=\"error\">{}</p>", html_escape(error)).unwrap();
        }
        if !table.findings.is_empty() {
            writeln!(out, "<table><thead><tr><th>행</th><th>PK 컬럼</th><th>마스킹 PK</th><th>row fingerprint</th><th>검출 컬럼</th><th>유형</th><th>신뢰도</th><th>근거</th><th>마스킹 값</th><th>위치</th></tr></thead><tbody>").unwrap();
            for finding in &table.findings {
                let pii = finding.finding.pii_type;
                writeln!(
                    out,
                    "<tr><td class=\"num\">{}</td><td>{}</td><td>{}</td><td class=\"mono\">{}</td><td>{}</td><td>{}</td><td class=\"num\">{:.1}%</td><td>{}</td><td>{}</td><td>{}</td></tr>",
                    finding.row_no,
                    html_escape(&pk_columns(finding)),
                    html_escape(&pk_previews(finding)),
                    html_escape(&finding.row_key),
                    html_escape(&finding.column),
                    html_escape(pii.label_ko()),
                    finding.finding.confidence * 100.0,
                    html_escape(&finding.finding.detail),
                    html_escape(&finding.masked_preview),
                    html_escape(&span_text(finding.finding.span))
                )
                .unwrap();
            }
            writeln!(out, "</tbody></table>").unwrap();
        }
        if !table.meta_risks.is_empty() {
            writeln!(out, "<h3>메타데이터 리스크 (셀 값을 읽지 않음)</h3><table><thead><tr><th>컬럼</th><th>타입</th><th>예상 유형</th><th>신뢰도</th><th>근거</th><th>설명</th></tr></thead><tbody>").unwrap();
            for risk in &table.meta_risks {
                writeln!(
                    out,
                    "<tr><td>{}</td><td>{}</td><td>{}</td><td class=\"num\">{:.1}%</td><td>{}</td><td>{}</td></tr>",
                    html_escape(&risk.column),
                    html_escape(&risk.data_type),
                    html_escape(risk.pii_type.label_ko()),
                    risk.confidence * 100.0,
                    html_escape(&risk.reason),
                    html_escape(risk.comment.as_deref().unwrap_or(""))
                )
                .unwrap();
            }
            writeln!(out, "</tbody></table>").unwrap();
        }
        writeln!(out, "</section>").unwrap();
    }
    writeln!(out, "</main></body></html>").unwrap();
    out
}

/// Render masked findings and metadata risks as CSV. The leading BOM is
/// intentional for Excel/Korean locale compatibility.
pub fn render_csv(result: &ScanResult) -> String {
    let mut out = String::from("\u{feff}");
    csv_row(
        &mut out,
        &[
            "record_type".into(),
            "schema".into(),
            "table".into(),
            "row_no".into(),
            "pk_columns".into(),
            "pk_previews".into(),
            "row_key_fingerprint".into(),
            "column".into(),
            "pii_type".into(),
            "pii_label".into(),
            "confidence".into(),
            "source".into(),
            "reason".into(),
            "masked_value".into(),
            "span".into(),
            "ai_verdict".into(),
            "data_type".into(),
            "comment".into(),
        ],
    );
    for table in &result.tables {
        for finding in &table.findings {
            let pii = finding.finding.pii_type;
            csv_row(
                &mut out,
                &[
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
                    finding.finding.detail.clone(),
                    finding.masked_preview.clone(),
                    span_text(finding.finding.span),
                    finding.ai_verdict.clone().unwrap_or_default(),
                    String::new(),
                    String::new(),
                ],
            );
        }
        for risk in &table.meta_risks {
            csv_row(
                &mut out,
                &[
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
                    risk.reason.clone(),
                    String::new(),
                    String::new(),
                    String::new(),
                    risk.data_type.clone(),
                    risk.comment.clone().unwrap_or_default(),
                ],
            );
        }
    }
    out
}

/// Render an explicitly raw PII CSV. `result` supplies the safe display fields;
/// `records` supplies raw cell/PK values retained only inside the scan handle.
/// The HTML renderer never receives `records`, so raw values cannot leak into it.
pub fn render_csv_raw(result: &ScanResult, records: &[RawExportRecord]) -> String {
    let mut out = String::from("\u{feff}");
    csv_row(
        &mut out,
        &[
            "record_type".into(),
            "schema".into(),
            "table".into(),
            "row_no".into(),
            "pk_columns".into(),
            "pk_values".into(),
            "row_key_fingerprint".into(),
            "column".into(),
            "pii_type".into(),
            "pii_label".into(),
            "confidence".into(),
            "source".into(),
            "reason".into(),
            "value".into(),
            "masked_value".into(),
            "span".into(),
            "ai_verdict".into(),
            "data_type".into(),
            "comment".into(),
        ],
    );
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
            csv_row(
                &mut out,
                &[
                    "cell".into(),
                    table.schema.clone(),
                    table.table.clone(),
                    finding.row_no.to_string(),
                    pk_columns(finding),
                    raw.map(|r| r.pk_values.join(";")).unwrap_or_default(),
                    finding.row_key.clone(),
                    finding.column.clone(),
                    pii_key(pii),
                    pii.label_ko().into(),
                    format!("{:.4}", finding.finding.confidence),
                    source_key(finding.finding.source),
                    finding.finding.detail.clone(),
                    raw.map(|r| r.value.clone()).unwrap_or_default(),
                    finding.masked_preview.clone(),
                    span_text(finding.finding.span),
                    finding.ai_verdict.clone().unwrap_or_default(),
                    String::new(),
                    String::new(),
                ],
            );
        }
        for risk in &table.meta_risks {
            csv_row(
                &mut out,
                &[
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
                    risk.reason.clone(),
                    String::new(),
                    String::new(),
                    String::new(),
                    String::new(),
                    risk.data_type.clone(),
                    risk.comment.clone().unwrap_or_default(),
                ],
            );
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::{Finding, VerdictSource};
    use crate::scan::{LocatedFinding, MetaRisk, ScanMode, ScanStatus, ScanTableResult};

    fn fixture() -> ScanResult {
        let finding = LocatedFinding {
            row_no: 7,
            row_key: "abcdef012345".into(),
            pk_columns: vec!["id".into()],
            pk_previews: vec!["*".into()],
            column: "resident_no".into(),
            masked_preview: "800101-*******".into(),
            finding: Finding {
                pii_type: PiiType::Srn,
                confidence: 0.95,
                source: VerdictSource::Rule,
                detail: "checksum_ok+date_ok".into(),
                span: Some((0, 14)),
            },
            ai_verdict: None,
        };
        ScanResult {
            summary: crate::scan::ScanSummary {
                run_id: "run-test".into(),
                connection_label: "test-db".into(),
                mode: ScanMode::Full,
                status: ScanStatus::Done,
                started_at: "2026-01-01T00:00:00Z".into(),
                finished_at: None,
                tables_total: 1,
                tables_done: 1,
                rows_scanned: 1,
                findings_total: 1,
                duration_ms: 10,
                ai_review_applied: false,
                ai_notes: Vec::new(),
                ..Default::default()
            },
            tables: vec![ScanTableResult {
                schema: "main".into(),
                table: "users".into(),
                rows_scanned: 1,
                columns_scanned: 3,
                findings: vec![finding],
                meta_risks: vec![MetaRisk {
                    schema: "main".into(),
                    table: "users".into(),
                    column: "email".into(),
                    data_type: "TEXT".into(),
                    comment: None,
                    pii_type: PiiType::EmailAddress,
                    reason: "column_name".into(),
                    confidence: 0.6,
                }],
                error: None,
                duration_ms: 10,
                findings_truncated: false,
                row_analysis: Vec::new(),
                sensitive_review_required: false,
                ..Default::default()
            }],
        }
    }

    #[test]
    fn html_and_csv_include_location_and_reason_but_not_raw_values() {
        let mut result = fixture();
        result.tables[0].findings[0].masked_preview = "<script>alert(1)</script>".into();
        let html = render_html(&result);
        assert!(html.contains("main.users"));
        assert!(html.contains("checksum_ok+date_ok"));
        assert!(html.contains("&lt;script&gt;"));
        assert!(!html.contains("<script>alert"));
        let csv = render_csv(&result);
        assert!(csv.contains("main,users,7,id,*,abcdef012345"));
        assert!(csv.contains("checksum_ok+date_ok"));
        assert!(!csv.contains("800101-1234567"));
    }

    #[test]
    fn csv_escapes_quotes_and_neutralizes_formulas() {
        let mut result = fixture();
        result.tables[0].findings[0].masked_preview = "=SUM(A1)".into();
        assert!(render_csv(&result).contains("'=SUM(A1)"));
        result.tables[0].findings[0].masked_preview = "a,b\"c".into();
        assert!(render_csv(&result).contains("\"a,b\"\"c\""));
    }

    #[test]
    fn raw_csv_is_separate_from_html_and_serialized_results() {
        let result = fixture();
        let finding = &result.tables[0].findings[0];
        let records = vec![RawExportRecord {
            schema: "main".into(),
            table: "users".into(),
            row_no: finding.row_no,
            row_key: finding.row_key.clone(),
            pk_columns: vec!["id".into()],
            pk_values: vec!["raw-pk-42".into()],
            column: finding.column.clone(),
            value: "800101-1234567".into(),
            finding: finding.finding.clone(),
        }];
        let html = render_html(&result);
        let json = serde_json::to_string(&result).expect("serialize scan result");
        assert!(!html.contains("800101-1234567"));
        assert!(!html.contains("raw-pk-42"));
        assert!(!json.contains("800101-1234567"));
        assert!(!json.contains("raw-pk-42"));
        let csv = render_csv_raw(&result, &records);
        assert!(csv.contains("800101-1234567"));
        assert!(csv.contains("raw-pk-42"));
        assert!(csv.contains("checksum_ok+date_ok"));
    }

    #[test]
    fn streaming_writers_keep_escaping_and_cancellation() {
        let mut result = fixture();
        result.tables[0].findings[0].masked_preview = "<script>alert(1)</script>".into();
        let control = streaming::ExportControl::new();
        let mut html = Vec::new();
        streaming::write_legacy_html(&result, &mut html, &control).expect("stream HTML");
        let html = String::from_utf8(html).expect("HTML UTF-8");
        assert!(html.contains("&lt;script&gt;"));
        assert!(!html.contains("<script>alert"));

        result.tables[0].findings[0].masked_preview = "=SUM(A1)".into();
        let control = streaming::ExportControl::new();
        let mut csv = Vec::new();
        streaming::write_legacy_csv(&result, &mut csv, &control).expect("stream CSV");
        let csv = String::from_utf8(csv).expect("CSV UTF-8");
        assert!(csv.contains("'=SUM(A1)"));

        let cancelled = streaming::ExportControl::new();
        cancelled.cancel();
        let mut output = Vec::new();
        assert!(streaming::write_legacy_jsonl(&result, &mut output, &cancelled).is_err());
        assert!(output.is_empty());
    }
}
