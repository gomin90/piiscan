//! Device identifier detectors: IMEI and IMSI.
use super::checksums::{bounded_find_iter, digits_only, luhn_ok};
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

/// IMEI: 15 digits with Luhn check (0.95); bare 14-digit runs only with a
/// device-like column hint.
pub struct ImeiDetector;

impl super::Detector for ImeiDetector {
    fn id(&self) -> &'static str {
        "imei"
    }
    fn pii_type(&self) -> PiiType {
        PiiType::DeviceIdentifier
    }
    fn detect(&self, value: &str, ctx: &CellContext) -> Vec<Finding> {
        static RE15: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
        let re15 = RE15.get_or_init(|| regex::Regex::new(r"\d{15}").unwrap());
        let hinted = ctx.column_matches(hint_keywords(PiiType::DeviceIdentifier));
        let mut out = Vec::new();
        // Look-around replacement: reject matches adjacent to other digits.
        for m in bounded_find_iter(re15, value, |c| c.is_ascii_digit()) {
            if luhn_ok(m.as_str()) {
                let conf = if hinted { 0.97 } else { 0.95 };
                out.push(mk(
                    PiiType::DeviceIdentifier,
                    conf,
                    "imei15_luhn_ok",
                    Some((m.start(), m.end())),
                ));
            }
        }
        if out.is_empty() && hinted {
            static RE14: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
            let re14 =
                RE14.get_or_init(|| regex::Regex::new(r"\d{14}").unwrap());
            for m in bounded_find_iter(re14, value, |c| c.is_ascii_digit()) {
                let digits = digits_only(m.as_str());
                // IMEI without check digit: luhn over 14 digits + assumed 0.
                let mut with0 = digits.clone();
                with0.push('0');
                if luhn_ok(&with0) {
                    out.push(mk(
                        PiiType::DeviceIdentifier,
                        0.7,
                        "imei14_plus_hint",
                        Some((m.start(), m.end())),
                    ));
                }
            }
        }
        out
    }
}

/// IMSI: 15 digits beginning with a valid Mobile Country Code. Korean MCCs
/// (450xx) are high-confidence; other known MCCs medium.
pub struct ImsiDetector;

impl super::Detector for ImsiDetector {
    fn id(&self) -> &'static str {
        "imsi"
    }
    fn pii_type(&self) -> PiiType {
        PiiType::TelecomIdentifier
    }
    fn detect(&self, value: &str, ctx: &CellContext) -> Vec<Finding> {
        static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
        let re = RE.get_or_init(|| regex::Regex::new(r"\d{15}").unwrap());
        let hinted = ctx.column_matches(hint_keywords(PiiType::TelecomIdentifier));
        // MCC prefixes: Korea 450 (02,04,06,08,11), plus a few common ones.
        const KR_MCC: &[&str] = &["45002", "45004", "45006", "45008", "45011"];
        const OTHER_MCC: &[&str] = &[
            "410", "440", "441", "460", "461", "466", "470", "310", "311", "312", "240", "250",
        ];
        let mut out = Vec::new();
        for m in bounded_find_iter(re, value, |c| c.is_ascii_digit()) {
            let d = m.as_str();
            let mcc5 = &d[..5];
            let mcc3 = &d[..3];
            let conf: f64 = if KR_MCC.contains(&mcc5) {
                0.85
            } else if OTHER_MCC.contains(&mcc3) {
                0.6
            } else {
                continue;
            };
            let conf = if hinted { (conf + 0.1).min(0.95) } else { conf };
            // Distinguish from IMEI: IMSI rarely passes Luhn; keep both
            // possibilities but prefer IMEI when Luhn-valid (engine dedupes).
            let detail = if luhn_ok(d) {
                "imsi15_mcc_known_luhn_ok"
            } else {
                "imsi15_mcc_known"
            };
            out.push(mk(PiiType::TelecomIdentifier, conf, detail, Some((m.start(), m.end()))));
        }
        out
    }
}

pub fn detectors() -> Vec<Box<dyn super::Detector>> {
    vec![Box::new(ImeiDetector), Box::new(ImsiDetector)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::Detector;

    /// Build a Luhn-valid 15-digit IMEI-like number from a 14-digit prefix.
    fn luhn_complete(prefix14: &str) -> String {
        let mut s = prefix14.to_string();
        for _ in 0..10 {
            let candidate = format!("{s}0"); // placeholder, fixed below
            let _ = candidate;
            break;
        }
        // brute force the check digit
        for c in 0..=9u8 {
            let mut t = prefix14.to_string();
            t.push((b'0' + c) as char);
            if luhn_ok(&t) {
                return t;
            }
        }
        s.push('0');
        s
    }

    #[test]
    fn imei_luhn() {
        let d = ImeiDetector;
        let imei = luhn_complete("35693803564380");
        assert_eq!(imei.len(), 15);
        let f = d.detect(&imei, &CellContext::new("t", "imei"));
        assert_eq!(f.len(), 1);
        assert!(f[0].confidence >= 0.95);
    }

    #[test]
    fn imsi_korean_mcc() {
        let d = ImsiDetector;
        let f = d.detect("450021234567890", &CellContext::new("t", "imsi"));
        assert_eq!(f.len(), 1);
        assert!(f[0].confidence >= 0.85);
        assert!(d.detect("123456789012345", &CellContext::default()).is_empty());
    }
}