//! Contact detectors: email addresses and phone numbers (KR-focused + basics).
use super::checksums::bounded_find_iter;
use super::types::{hint_keywords, CellContext, Finding, PiiType, VerdictSource};

fn mk(pii: PiiType, confidence: f64, detail: &str, span: Option<(usize, usize)>) -> Finding {
    Finding {
        pii_type: pii,
        confidence,
        source: VerdictSource::Rule,
        detail: detail.to_string(),
        span,
    }
}

/// Email addresses. Full-cell match is decisive; embedded matches slightly
/// less so.
pub struct EmailDetector;

impl super::Detector for EmailDetector {
    fn id(&self) -> &'static str {
        "email"
    }
    fn pii_type(&self) -> PiiType {
        PiiType::EmailAddress
    }
    fn detect(&self, value: &str, ctx: &CellContext) -> Vec<Finding> {
        static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
        let re = RE.get_or_init(|| {
            regex::Regex::new(r"[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}").unwrap()
        });
        let hinted = ctx.column_matches(hint_keywords(PiiType::EmailAddress));
        let trimmed = value.trim();
        let mut out = Vec::new();
        if re.is_match(trimmed)
            && trimmed.matches('@').count() == 1
            && !trimmed.contains(' ')
        {
            let conf = if hinted { 0.97 } else { 0.95 };
            out.push(mk(
                PiiType::EmailAddress,
                conf,
                "full_match",
                Some((0, trimmed.len())),
            ));
            return out;
        }
        for m in re.find_iter(value) {
            let conf = if hinted { 0.92 } else { 0.9 };
            out.push(mk(
                PiiType::EmailAddress,
                conf,
                "embedded",
                Some((m.start(), m.end())),
            ));
        }
        out
    }
}
/// Phone numbers. Korean mobile/landline/service numbers are high-confidence;
/// bare digit runs only count with a phone-like column hint.
pub struct PhoneDetector;

impl super::Detector for PhoneDetector {
    fn id(&self) -> &'static str {
        "phone"
    }
    fn pii_type(&self) -> PiiType {
        PiiType::PhoneNumber
    }
    fn detect(&self, value: &str, ctx: &CellContext) -> Vec<Finding> {
        static PATTERNS: std::sync::OnceLock<Vec<(regex::Regex, f64, &'static str)>> =
            std::sync::OnceLock::new();
        let patterns = PATTERNS.get_or_init(|| {
            vec![
                (
                    regex::Regex::new(r"01[016789]-?\d{3,4}-?\d{4}").unwrap(),
                    0.9,
                    "kr_mobile",
                ),
                (
                    regex::Regex::new(r"02-\d{3,4}-?\d{4}").unwrap(),
                    0.88,
                    "kr_seoul",
                ),
                (
                    regex::Regex::new(r"0[3-6]\d-\d{3,4}-?\d{4}").unwrap(),
                    0.85,
                    "kr_regional",
                ),
                (
                    regex::Regex::new(r"1[5-8]\d{2}-\d{4}").unwrap(),
                    0.8,
                    "kr_service",
                ),
                (
                    regex::Regex::new(r"\+82[- ]?\d{1,4}[- ]?\d{3,4}[- ]?\d{4}").unwrap(),
                    0.9,
                    "intl_82",
                ),
                (
                    regex::Regex::new(r"\+?1[- ]?\d{3}[- ]\d{3}[- ]\d{4}").unwrap(),
                    0.85,
                    "nanp",
                ),
            ]
        });
        let hinted = ctx.column_matches(hint_keywords(PiiType::PhoneNumber));
        let mut out = Vec::new();
        for (re, base, tag) in patterns {
            // Look-around replacement: reject matches adjacent to other digits.
            for m in bounded_find_iter(re, value, |c| c.is_ascii_digit()) {
                let mut conf = *base;
                let mut detail = tag.to_string();
                if hinted {
                    conf = (conf + 0.05).min(0.98);
                    detail.push_str("+column_hint");
                }
                out.push(mk(
                    PiiType::PhoneNumber,
                    conf,
                    &detail,
                    Some((m.start(), m.end())),
                ));
            }
        }
        out
    }
}

/// Convenience registration list.
pub fn detectors() -> Vec<Box<dyn super::Detector>> {
    vec![Box::new(EmailDetector), Box::new(PhoneDetector)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::Detector;

    #[test]
    fn emails() {
        let d = EmailDetector;
        let ctx = CellContext::new("t", "email");
        assert_eq!(d.detect("gomin90@example.com", &ctx)[0].confidence, 0.97);
        assert_eq!(
            d.detect("contact me at a.b@x.co.kr ok", &ctx)[0].confidence,
            0.92
        );
        assert!(d.detect("not-an-email", &ctx).is_empty());
    }

    #[test]
    fn phones() {
        let d = PhoneDetector;
        let ctx = CellContext::new("t", "휴대폰");
        let f = d.detect("010-1234-5678", &ctx);
        assert_eq!(f.len(), 1);
        assert!(f[0].confidence >= 0.9);
        let f2 = d.detect("01012345678", &CellContext::default());
        assert!(!f2.is_empty()); // no separators still matches kr_mobile
        assert!(d.detect("12345678901", &CellContext::new("t", "seq")).is_empty());
    }
}