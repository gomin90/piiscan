//! Conservative metadata-hint detectors for sensitive and auxiliary identifiers.
//!
//! Free-text medical, biometric and belief content cannot be classified safely
//! by a regular expression. These detectors therefore fire only when the column
//! name or comment explicitly names the data category, and always return a
//! review-grade finding. The cell value itself is never used as evidence.
use super::types::{hint_keywords, CellContext, Finding, PiiType, VerdictSource};

/// A detector for one type whose semantics are supplied by column metadata.
pub struct MetadataHintDetector {
    pii: PiiType,
}

impl MetadataHintDetector {
    pub fn new(pii: PiiType) -> Self {
        Self { pii }
    }
}

impl super::Detector for MetadataHintDetector {
    fn id(&self) -> &'static str {
        match self.pii {
            PiiType::Biometric => "biometric_metadata",
            PiiType::MedicalData => "medical_metadata",
            PiiType::CriminalHistory => "criminal_history_metadata",
            PiiType::GeneticInfo => "genetic_metadata",
            PiiType::SexualLife => "sexual_life_metadata",
            PiiType::Belief => "belief_metadata",
            PiiType::LaborUnion => "labor_union_metadata",
            PiiType::PostalCode => "postal_code_metadata",
            PiiType::SerialNumber => "serial_number_metadata",
            PiiType::CustomIdentifier => "custom_identifier_metadata",
            _ => "metadata_hint",
        }
    }

    fn pii_type(&self) -> PiiType {
        self.pii
    }

    fn detect(&self, value: &str, ctx: &CellContext) -> Vec<Finding> {
        if value.trim().is_empty() || !ctx.metadata_matches(hint_keywords(self.pii)) {
            return Vec::new();
        }
        let detail = if self.pii.is_sensitive() {
            "sensitive_column_hint"
        } else {
            "identifier_column_hint"
        };
        vec![Finding {
            pii_type: self.pii,
            // Metadata alone never settles a sensitive/content verdict.
            confidence: 0.55,
            source: VerdictSource::Rule,
            detail: detail.to_string(),
            span: Some((0, value.len())),
        }]
    }
}

/// Types with no reliable universal value regex. Custom rules can still be
/// used for organization-specific patterns.
pub fn detectors() -> Vec<Box<dyn super::Detector>> {
    [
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
    .into_iter()
    .map(|pii| Box::new(MetadataHintDetector::new(pii)) as Box<dyn super::Detector>)
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::Detector;

    #[test]
    fn sensitive_column_hint_is_review_grade() {
        let detector = MetadataHintDetector::new(PiiType::MedicalData);
        let findings = detector.detect("당뇨", &CellContext::new("patients", "diagnosis"));
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].pii_type, PiiType::MedicalData);
        assert!(findings[0].confidence < 0.9);
        assert_eq!(findings[0].detail, "sensitive_column_hint");
    }

    #[test]
    fn comment_hint_and_unrelated_column_behavior() {
        let detector = MetadataHintDetector::new(PiiType::CriminalHistory);
        let ctx = CellContext::new("t", "notes").with_comment("전과 기록");
        assert_eq!(detector.detect("기록", &ctx).len(), 1);
        assert!(detector
            .detect("기록", &CellContext::new("t", "notes"))
            .is_empty());
    }

    #[test]
    fn auxiliary_identifiers_require_explicit_hints() {
        let detector = MetadataHintDetector::new(PiiType::PostalCode);
        assert!(detector.detect("12345", &CellContext::default()).is_empty());
        assert_eq!(
            detector
                .detect("12345", &CellContext::new("t", "postal_code"))
                .len(),
            1
        );
    }
}
