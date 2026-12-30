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
pub mod identity;
pub mod national_ids;
pub mod secret;
pub mod types;

pub use types::{hint_keywords, Category, CellContext, Finding, PiiType, VerdictSource};

/// Findings at or above this confidence count as **confirmed** PII.
pub const CONFIRM_THRESHOLD: f64 = 0.9;
/// Findings in `[REVIEW_THRESHOLD, CONFIRM_THRESHOLD)` become "needs review"
/// candidates for the AI layer / human reviewers.
pub const REVIEW_THRESHOLD: f64 = 0.5;
/// Findings below this are dropped as noise.
pub const MIN_CONFIDENCE: f64 = 0.35;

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
        detectors.extend(finance::detectors());
        detectors.extend(contact::detectors());
        detectors.extend(identity::detectors());
        detectors.extend(geo::detectors());
        detectors.extend(device::detectors());
        detectors.extend(secret::detectors());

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
}
