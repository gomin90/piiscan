//! Row-level identifiability and sensitive-review summaries.
//!
//! Only already-located findings are used: row number, the salted row-key
//! fingerprint, and PII types. Raw cell values are never needed or retained.
use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::rules::{PiiType, Taxonomy, CONFIRM_THRESHOLD, REVIEW_THRESHOLD};

use super::{LocatedFinding, ScanTableResult};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RowAnalysis {
    pub row_no: u64,
    /// Salted fingerprint copied from LocatedFinding; never a raw key.
    pub row_key: String,
    pub has_pii: bool,
    /// Evidence of a direct identifier type at or above REVIEW_THRESHOLD.
    /// Check `needs_review` for the confidence level; this is not a legal final
    /// determination.
    pub has_direct_identifier: bool,
    /// Evidence of a known identifying pair at or above REVIEW_THRESHOLD.
    pub has_identifying_pair: bool,
    pub has_sensitive_data: bool,
    /// True for review-grade findings or sensitive data requiring context.
    pub needs_review: bool,
    pub pii_types: Vec<PiiType>,
    /// Stable machine-readable pair names for reports/UI.
    pub identifying_pairs: Vec<String>,
}

// Pairs are deliberately limited to attributes that can identify a person when
// combined. Technical identifiers such as IP/MAC/UUID are not used as pairs.
const IDENTIFYING_PAIRS: &[(PiiType, PiiType, &str)] = &[
    (PiiType::FullName, PiiType::PhoneNumber, "name+phone"),
    (PiiType::FullName, PiiType::EmailAddress, "name+email"),
    (PiiType::FullName, PiiType::StreetAddress, "name+address"),
    (PiiType::FullName, PiiType::DateOfBirth, "name+birth_date"),
    (
        PiiType::DateOfBirth,
        PiiType::StreetAddress,
        "birth_date+address",
    ),
    (PiiType::EmailAddress, PiiType::PhoneNumber, "email+phone"),
    (PiiType::FullName, PiiType::CreditCardNumber, "name+card"),
    (
        PiiType::FullName,
        PiiType::BankAccountNumber,
        "name+bank_account",
    ),
    (
        PiiType::StreetAddress,
        PiiType::PostalCode,
        "address+postal_code",
    ),
    (
        PiiType::DateOfBirth,
        PiiType::PhoneNumber,
        "birth_date+phone",
    ),
];

pub fn analyze_rows(findings: &[LocatedFinding]) -> Vec<RowAnalysis> {
    let mut grouped: BTreeMap<u64, Vec<&LocatedFinding>> = BTreeMap::new();
    for finding in findings {
        grouped.entry(finding.row_no).or_default().push(finding);
    }

    grouped
        .into_iter()
        .map(|(row_no, row_findings)| {
            let mut types = HashSet::new();
            let mut evidence_types = HashSet::new();
            let mut needs_review = false;
            let mut has_sensitive_data = false;
            for located in &row_findings {
                let pii = located.finding.pii_type;
                types.insert(pii);
                if located.finding.confidence >= REVIEW_THRESHOLD {
                    evidence_types.insert(pii);
                }
                has_sensitive_data |= pii.is_sensitive();
                needs_review |=
                    located.finding.confidence < CONFIRM_THRESHOLD || pii.is_sensitive();
            }
            let mut pii_types: Vec<PiiType> = types.iter().copied().collect();
            pii_types.sort();
            let identifying_pairs: Vec<String> = IDENTIFYING_PAIRS
                .iter()
                .filter(|(a, b, _)| evidence_types.contains(a) && evidence_types.contains(b))
                .map(|(_, _, label)| (*label).to_string())
                .collect();
            RowAnalysis {
                row_no,
                row_key: row_findings[0].row_key.clone(),
                has_pii: true,
                has_direct_identifier: evidence_types
                    .iter()
                    .any(|pii| pii.taxonomy() == Taxonomy::Direct),
                has_identifying_pair: !identifying_pairs.is_empty(),
                has_sensitive_data,
                needs_review,
                pii_types,
                identifying_pairs,
            }
        })
        .collect()
}

/// Recompute after rule/AI updates and include metadata-only sensitive risks.
pub fn refresh(result: &mut ScanTableResult) {
    result.row_analysis = analyze_rows(&result.findings);
    // The scanner may already have observed sensitive findings that were not
    // retained because of the detail cap. Never clear that fact here.
    result.sensitive_review_required |=
        result.row_analysis.iter().any(|row| row.has_sensitive_data)
            || result
                .meta_risks
                .iter()
                .any(|risk| risk.pii_type.is_sensitive());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::{Finding, VerdictSource};

    fn finding(row: u64, pii: PiiType, confidence: f64) -> LocatedFinding {
        LocatedFinding {
            row_no: row,
            row_key: "abcdef012345".into(),
            pk_columns: vec!["id".into()],
            pk_previews: vec!["*".into()],
            column: "value".into(),
            masked_preview: "***".into(),
            finding: Finding {
                pii_type: pii,
                confidence,
                source: VerdictSource::Rule,
                detail: "test".into(),
                span: None,
            },
            ai_verdict: None,
        }
    }

    #[test]
    fn row_pairs_direct_identifiers_and_sensitive_flags() {
        let rows = analyze_rows(&[
            finding(1, PiiType::FullName, 0.85),
            finding(1, PiiType::EmailAddress, 0.97),
            finding(2, PiiType::MedicalData, 0.55),
            finding(3, PiiType::Srn, 0.95),
        ]);
        assert_eq!(rows.len(), 3);
        assert!(rows[0].has_identifying_pair);
        assert!(rows[0].needs_review, "name evidence remains review-grade");
        assert!(rows[1].has_sensitive_data && rows[1].needs_review);
        assert!(rows[2].has_direct_identifier);
        assert!(!rows[2].needs_review);
    }

    #[test]
    fn technical_identifiers_are_not_direct_identifiers() {
        let rows = analyze_rows(&[finding(1, PiiType::IpAddress, 0.8)]);
        assert!(!rows[0].has_direct_identifier);
        assert!(rows[0].needs_review);
        assert!(!rows[0].has_sensitive_data);
    }

    #[test]
    fn low_confidence_shape_does_not_establish_an_identifying_pair() {
        let rows = analyze_rows(&[
            finding(1, PiiType::FullName, 0.4),
            finding(1, PiiType::EmailAddress, 0.97),
        ]);
        assert!(!rows[0].has_identifying_pair);
        assert!(rows[0].needs_review);
    }
}
