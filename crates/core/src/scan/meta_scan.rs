//! Function B — metadata-only analysis: schema + column names/comments/types
//! suggest which columns *may* contain PII, without reading any cell data.
//! This is the safe first pass for large/production tables.
use crate::db::metadata::{list_columns, TableInfo};
use crate::rules::{hint_keywords, hint_text_matches, PiiType};

use super::ScanContext;

/// Analyze one table's metadata. Returns (risks, columns_analyzed).
/// Never fails hard: the table-level error is returned for the result record.
pub async fn analyze_table(
    ctx: &ScanContext,
    table: &TableInfo,
) -> anyhow::Result<(Vec<super::MetaRisk>, usize)> {
    let cols = list_columns(ctx.kind, &ctx.pool, &table.schema, &table.name).await?;
    let mut risks = Vec::new();
    for c in &cols {
        // Candidates: column name + comment text.
        let mut haystack = String::new();
        haystack.push_str(&c.name);
        haystack.push(' ');
        if let Some(cm) = &c.comment {
            haystack.push_str(cm);
        }
        let lower = haystack.to_lowercase();
        let column_lower = c.name.to_lowercase();
        for &pii in pii_candidates() {
            if hint_keywords(pii)
                .iter()
                .any(|k| hint_text_matches(&lower, k))
            {
                let reason = if hint_keywords(pii)
                    .iter()
                    .any(|k| hint_text_matches(&column_lower, k))
                {
                    "column_name".to_string()
                } else {
                    "column_comment".to_string()
                };
                risks.push(super::MetaRisk {
                    schema: table.schema.clone(),
                    table: table.name.clone(),
                    column: c.name.clone(),
                    data_type: c.data_type.clone(),
                    // Privacy: DB comments are free text that may embed real
                    // PII and are rendered verbatim in the UI — redact + cap.
                    comment: c.comment.as_ref().map(|cm| {
                        crate::privacy::sanitize_comment(cm, crate::privacy::MAX_COMMENT_CHARS)
                    }),
                    pii_type: pii,
                    reason,
                    // Metadata hints are intentionally conservative.
                    confidence: 0.6,
                });
            }
        }
    }
    Ok((risks, cols.len()))
}

/// PII types whose keyword lists make sense for metadata hints
/// (excludes purely pattern-based types like checksum numbers).
fn pii_candidates() -> &'static [PiiType] {
    &[
        PiiType::Srn,
        PiiType::ForeignerRegNo,
        PiiType::PassportNo,
        PiiType::DriverLicenseNo,
        PiiType::UsSsn,
        PiiType::BizRegNo,
        PiiType::CreditCardNumber,
        PiiType::BankAccountNumber,
        PiiType::InsuranceNo,
        PiiType::PhoneNumber,
        PiiType::EmailAddress,
        PiiType::FullName,
        PiiType::StreetAddress,
        PiiType::DateOfBirth,
        PiiType::GeoLocation,
        PiiType::DeviceIdentifier,
        PiiType::TelecomIdentifier,
        PiiType::IpAddress,
        PiiType::MacAddress,
        PiiType::Uuid,
        PiiType::SecretCredential,
        PiiType::Biometric,
        PiiType::MedicalData,
        PiiType::CriminalHistory,
        PiiType::GeneticInfo,
        PiiType::SexualLife,
        PiiType::Belief,
        PiiType::LaborUnion,
        PiiType::PostalCode,
        PiiType::SerialNumber,
        PiiType::CustomIdentifier,
    ]
}
