//! Rule-based PII detection engine: detectors + user-defined custom rules.
//!
//! The engine is deterministic and always available (no model downloads
//! required). Findings carry a confidence; the scan pipeline turns them into
//! cell verdicts (confirmed / needs-review / unevaluated) and optionally
//! routes review-grade findings to the AI layer.
pub mod checksums;
pub mod contact;
pub mod custom;
pub mod device;
pub mod finance;
pub mod geo;
pub mod identifiers;
pub mod identity;
pub mod national_ids;
pub mod secret;
pub mod sensitive;
pub mod types;

pub use types::{
    hint_keywords, hint_text_matches, Category, CellContext, Finding, PiiType, Taxonomy,
    VerdictSource,
};

/// Findings at or above this confidence count as **confirmed** PII.
pub const CONFIRM_THRESHOLD: f64 = 0.9;
/// Findings in `[REVIEW_THRESHOLD, CONFIRM_THRESHOLD)` become "needs review"
/// candidates for the AI layer / human reviewers.
pub const REVIEW_THRESHOLD: f64 = 0.5;
/// Findings below this are dropped as noise.
pub const MIN_CONFIDENCE: f64 = 0.35;

fn spans_overlap(a: &Finding, b: &Finding) -> bool {
    match (a.span, b.span) {
        (Some((a_start, a_end)), Some((b_start, b_end))) => a_start < b_end && b_start < a_end,
        _ => false,
    }
}

/// One detection unit. Implementations must be thread-safe and side-effect
/// free; `detect` may return multiple findings (embedded matches).
pub trait Detector: Send + Sync {
    fn id(&self) -> &'static str;
    fn pii_type(&self) -> PiiType;
    fn detect(&self, value: &str, ctx: &CellContext) -> Vec<Finding>;
}

pub struct RuleEngine {
    detectors: Vec<Box<dyn Detector>>,
    custom: Vec<(custom::CustomRule, regex::Regex)>,
}

impl RuleEngine {
    /// Engine with custom rules loaded from the default data directory.
    pub fn new() -> Self {
        Self::with_paths(&crate::config::AppPaths::resolve())
    }

    pub fn with_paths(paths: &crate::config::AppPaths) -> Self {
        let mut detectors: Vec<Box<dyn Detector>> = Vec::new();
        detectors.extend(national_ids::detectors());
        detectors.extend(identifiers::detectors());
        detectors.extend(finance::detectors());
        detectors.extend(contact::detectors());
        detectors.extend(identity::detectors());
        detectors.extend(geo::detectors());
        detectors.extend(device::detectors());
        detectors.extend(secret::detectors());
        detectors.extend(sensitive::detectors());

        let mut custom = Vec::new();
        for rule in custom::load_custom_rules(&paths.custom_rules_file()) {
            match custom::compile_pattern(&rule) {
                Some(re) => custom.push((rule, re)),
                None => tracing::warn!(rule = %rule.id, "invalid custom rule pattern skipped"),
            }
        }
        Self { detectors, custom }
    }

    /// All registered detector ids (built-in first, then custom rules).
    pub fn detector_ids(&self) -> Vec<String> {
        let mut ids: Vec<String> = self.detectors.iter().map(|d| d.id().to_string()).collect();
        ids.extend(self.custom.iter().map(|(r, _)| r.id.clone()));
        ids
    }

    /// Scan one cell value. Returns findings deduplicated per PII type
    /// (highest confidence kept), sorted by confidence, filtered by
    /// [`MIN_CONFIDENCE`].
    pub fn scan_cell(&self, value: &str, ctx: &CellContext) -> Vec<Finding> {
        let trimmed = value.trim();
        if trimmed.is_empty() {
            return Vec::new();
        }
        let mut findings: Vec<Finding> = Vec::new();
        for d in &self.detectors {
            findings.extend(d.detect(trimmed, ctx));
        }
        for (rule, re) in &self.custom {
            for m in re.find_iter(trimmed) {
                findings.push(Finding {
                    pii_type: rule.pii_type.unwrap_or(PiiType::OtherPii),
                    confidence: rule.confidence.clamp(0.0, 0.99),
                    source: VerdictSource::CustomRule,
                    detail: format!("custom_rule:{}", rule.id),
                    span: Some((m.start(), m.end())),
                });
            }
        }
        // Column-type plausibility adjustment (rule findings only).
        for f in findings.iter_mut() {
            if f.source == VerdictSource::Rule {
                f.confidence *= types::column_type_boost(ctx, f.pii_type);
            }
        }
        // Resolve context-specific and weak shape duplicates. An explicit
        // insurance column disambiguates a 13-digit RRN-shaped value; weak
        // bank-account and generic entropy findings yield to stronger specific
        // findings while explicit account hints are preserved.
        let all_findings = findings.clone();
        let insurance_hint = ctx.column_matches(hint_keywords(PiiType::InsuranceNo));
        findings.retain(|finding| {
            let insurance_overlap = all_findings.iter().any(|other| {
                other.pii_type == PiiType::InsuranceNo && spans_overlap(finding, other)
            });
            if insurance_hint
                && insurance_overlap
                && matches!(finding.pii_type, PiiType::Srn | PiiType::CreditCardNumber)
            {
                return false;
            }
            // Eight 2-digit colon groups can be either EUI-64 or IPv6. MAC is
            // the more specific interpretation when both rules match.
            if finding.pii_type == PiiType::IpAddress
                && all_findings.iter().any(|other| {
                    other.pii_type == PiiType::MacAddress && spans_overlap(finding, other)
                })
            {
                return false;
            }
            let weak_shape = finding.pii_type == PiiType::BankAccountNumber
                || (finding.pii_type == PiiType::SecretCredential
                    && finding.detail == "high_entropy_token");
            if !weak_shape || finding.confidence >= REVIEW_THRESHOLD {
                return true;
            }
            !all_findings.iter().any(|other| {
                other.pii_type != finding.pii_type
                    && other.confidence > finding.confidence
                    && spans_overlap(finding, other)
            })
        });
        // Dedupe per type keeping the strongest finding.
        let mut best: std::collections::HashMap<PiiType, Finding> =
            std::collections::HashMap::new();
        for f in findings {
            match best.get_mut(&f.pii_type) {
                Some(cur) if f.confidence > cur.confidence => *cur = f,
                None => {
                    best.insert(f.pii_type, f);
                }
                _ => {}
            }
        }
        let mut out: Vec<Finding> = best.into_values().collect();
        out.sort_by(|a, b| {
            b.confidence
                .partial_cmp(&a.confidence)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        out.retain(|f| f.confidence >= MIN_CONFIDENCE);
        out
    }
}

impl Default for RuleEngine {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engine_finds_multiple_types_in_one_value() {
        let e = RuleEngine::new();
        // A free-text note containing an email and a Korean mobile number.
        let f = e.scan_cell(
            "문의: gomin90@example.com / 010-1234-5678",
            &CellContext::default(),
        );
        let types: Vec<PiiType> = f.iter().map(|x| x.pii_type).collect();
        assert!(types.contains(&PiiType::EmailAddress));
        assert!(types.contains(&PiiType::PhoneNumber));
    }

    #[test]
    fn empty_value_yields_nothing() {
        let e = RuleEngine::new();
        assert!(e.scan_cell("   ", &CellContext::default()).is_empty());
    }

    #[test]
    fn confirmed_threshold_behavior() {
        let e = RuleEngine::new();
        let ctx = CellContext::new("t", "email");
        let f = e.scan_cell("a@b.co", &ctx);
        assert!(!f.is_empty());
        assert!(f[0].confidence >= CONFIRM_THRESHOLD);
    }

    #[test]
    fn bank_shape_does_not_duplicate_phone() {
        let engine = RuleEngine::new();
        let findings = engine.scan_cell("010-1234-5678", &CellContext::new("t", "phone"));
        assert!(findings.iter().any(|f| f.pii_type == PiiType::PhoneNumber));
        assert!(!findings
            .iter()
            .any(|f| f.pii_type == PiiType::BankAccountNumber));
    }

    #[test]
    fn explicit_bank_account_hint_is_kept() {
        let engine = RuleEngine::new();
        let findings = engine.scan_cell("100200300400", &CellContext::new("t", "bank_account"));
        assert!(findings
            .iter()
            .any(|f| f.pii_type == PiiType::BankAccountNumber));
    }

    #[test]
    fn technical_identifier_regressions() {
        let engine = RuleEngine::new();
        let ip = engine.scan_cell("192.168.0.23", &CellContext::new("t", "client_ip"));
        assert!(ip.iter().any(|f| f.pii_type == PiiType::IpAddress));
        assert!(!ip.iter().any(|f| f.pii_type == PiiType::DateOfBirth));

        let uuid_value = "123e4567-e89b-12d3-a456-426614174000";
        let uuid = engine.scan_cell(uuid_value, &CellContext::default());
        assert!(uuid.iter().any(|f| f.pii_type == PiiType::Uuid));
        assert!(!uuid.iter().any(|f| f.pii_type == PiiType::SecretCredential));

        let mac = engine.scan_cell("01:23:45:67:89:ab:cd:ef", &CellContext::default());
        assert!(mac.iter().any(|f| f.pii_type == PiiType::MacAddress));
        assert!(!mac.iter().any(|f| f.pii_type == PiiType::IpAddress));
    }

    #[test]
    fn insurance_shape_wins_over_weak_account_shape() {
        let engine = RuleEngine::new();
        let findings = engine.scan_cell("12-345678-9012", &CellContext::default());
        assert!(findings.iter().any(|f| f.pii_type == PiiType::InsuranceNo));
        assert!(!findings
            .iter()
            .any(|f| f.pii_type == PiiType::BankAccountNumber));
    }

    #[test]
    fn insurance_hint_resolves_rrn_and_card_collisions() {
        let engine = RuleEngine::new();
        let ctx = CellContext::new("t", "insurance_no");
        let rrn = engine.scan_cell("800101-1234560", &ctx);
        assert!(rrn.iter().any(|f| f.pii_type == PiiType::InsuranceNo));
        assert!(!rrn.iter().any(|f| f.pii_type == PiiType::Srn));

        // 2221000000000 is Luhn-valid and has a Mastercard 2-series prefix.
        let card_shape = engine.scan_cell("2221000000000", &ctx);
        assert!(card_shape
            .iter()
            .any(|f| f.pii_type == PiiType::InsuranceNo));
        assert!(!card_shape
            .iter()
            .any(|f| f.pii_type == PiiType::CreditCardNumber));
    }
}
