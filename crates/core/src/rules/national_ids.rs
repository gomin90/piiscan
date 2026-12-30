//! National / government identifier detectors (part 1: KR identifiers).
use super::checksums::{
    bounded_find, bounded_find_iter, rrn_check_ok, ssn_plausible, yymmdd_plausible,
};
use super::types::{hint_keywords, CellContext, Finding, PiiType, VerdictSource};

pub(crate) fn mk(
    pii: PiiType,
    confidence: f64,
    detail: &str,
    span: Option<(usize, usize)>,
) -> Finding {
    Finding {
        pii_type: pii,
        confidence,
        source: VerdictSource::Rule,
        detail: detail.to_string(),
        span,
    }
}

/// Korean resident registration number (주민등록번호): 6-digit birth + 7-digit
/// region/gender/checksum, optional single separator. Checksum is decisive.
pub struct SrnDetector;

impl super::Detector for SrnDetector {
    fn id(&self) -> &'static str {
        "kr_rrn"
    }
    fn pii_type(&self) -> PiiType {
        PiiType::Srn
    }
    fn detect(&self, value: &str, _ctx: &CellContext) -> Vec<Finding> {
        static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
        let re = RE.get_or_init(|| regex::Regex::new(r"\d{6}-?\d{7}").unwrap());
        let mut out = Vec::new();
        // Look-around replacement: reject matches adjacent to other digits.
        for m in bounded_find_iter(re, value, |c| c.is_ascii_digit()) {
            let digits: String = m.as_str().chars().filter(|c| c.is_ascii_digit()).collect();
            let (first12, check) = digits.split_at(12);
            let check: u8 = check.parse().unwrap_or(255);
            // Date validity applies to the YYMMDD part (first 6 digits).
            let date_ok = yymmdd_plausible(digits.get(..6).unwrap_or(""));
            if !rrn_check_ok(first12, check) {
                continue; // no checksum → not an RRN
            }
            let (base, detail) = if date_ok {
                (0.95, "checksum_ok+date_ok")
            } else {
                (0.72, "checksum_ok+date_implausible")
            };
            out.push(mk(PiiType::Srn, base, detail, Some((m.start(), m.end()))));
        }
        out
    }
}

/// Alien registration number (외국인등록번호): legacy shape `YY<A>XXXXXXX`
/// (e.g. `85M1234567`). Pattern-only (no published checksum) → review grade.
pub struct ForeignerRegDetector;

impl super::Detector for ForeignerRegDetector {
    fn id(&self) -> &'static str {
        "kr_foreigners"
    }
    fn pii_type(&self) -> PiiType {
        PiiType::ForeignerRegNo
    }
    fn detect(&self, value: &str, ctx: &CellContext) -> Vec<Finding> {
        static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
        let re = RE.get_or_init(|| regex::Regex::new(r"(?i)\d{2}[A-Z]\d{7}").unwrap());
        let hinted = ctx.column_matches(hint_keywords(PiiType::ForeignerRegNo));
        let mut out = Vec::new();
        // Reject matches embedded in longer alphanumeric runs.
        if let Some(m) = bounded_find(re, value, |c| c.is_ascii_alphanumeric()) {
            out.push(mk(
                PiiType::ForeignerRegNo,
                if hinted { 0.8 } else { 0.6 },
                "shape_match",
                Some((m.start(), m.end())),
            ));
        }
        out
    }
}

/// Korean driver's license (운전면허번호): grouped `NN-NN-NNNNNN-NN`.
/// Format varies by issue era → heuristic + column hint.
pub struct DriverLicenseDetector;

impl super::Detector for DriverLicenseDetector {
    fn id(&self) -> &'static str {
        "kr_driver_license"
    }
    fn pii_type(&self) -> PiiType {
        PiiType::DriverLicenseNo
    }
    fn detect(&self, value: &str, ctx: &CellContext) -> Vec<Finding> {
        static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
        let re = RE.get_or_init(|| regex::Regex::new(r"\d{2}-\d{2}-\d{6}-\d{1,2}").unwrap());
        let hinted = ctx.column_matches(hint_keywords(PiiType::DriverLicenseNo));
        let mut out = Vec::new();
        for m in bounded_find_iter(re, value, |c| c.is_ascii_digit()) {
            out.push(mk(
                PiiType::DriverLicenseNo,
                if hinted { 0.8 } else { 0.55 },
                "shape_match",
                Some((m.start(), m.end())),
            ));
        }
        out
    }
}
/// US Social Security Number with program validity rules.
pub struct UsSsnDetector;

impl super::Detector for UsSsnDetector {
    fn id(&self) -> &'static str {
        "us_ssn"
    }
    fn pii_type(&self) -> PiiType {
        PiiType::UsSsn
    }
    fn detect(&self, value: &str, _ctx: &CellContext) -> Vec<Finding> {
        static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
        let re = RE.get_or_init(|| regex::Regex::new(r"\d{3}-\d{2}-\d{4}").unwrap());
        let mut out = Vec::new();
        for m in bounded_find_iter(re, value, |c| c.is_ascii_digit()) {
            let digits: String = m.as_str().chars().filter(|c| c.is_ascii_digit()).collect();
            if ssn_plausible(&digits) {
                out.push(mk(
                    PiiType::UsSsn,
                    0.9,
                    "ssn_rules_ok",
                    Some((m.start(), m.end())),
                ));
            }
        }
        out
    }
}

/// Korean business registration number (사업자등록번호): `NNN-NN-NNNNN`.
/// Heuristic only in v1 (no checksum); strongest with column/table hints.
pub struct BizRegDetector;

impl super::Detector for BizRegDetector {
    fn id(&self) -> &'static str {
        "kr_biz_reg"
    }
    fn pii_type(&self) -> PiiType {
        PiiType::BizRegNo
    }
    fn detect(&self, value: &str, ctx: &CellContext) -> Vec<Finding> {
        static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
        let re = RE.get_or_init(|| regex::Regex::new(r"\d{3}-?\d{2}-?\d{5}").unwrap());
        let col_hint = ctx.column_matches(hint_keywords(PiiType::BizRegNo));
        let tbl_hint = ctx
            .table
            .as_deref()
            .map(|t| {
                let t = t.to_lowercase();
                t.contains("biz")
                    || t.contains("seller")
                    || t.contains("vendor")
                    || t.contains("사업자")
            })
            .unwrap_or(false);
        let value_hint = ["사업자", "사업자등록", "법인", "등록번호"]
            .iter()
            .any(|keyword| value.contains(keyword));
        // A bare 10-digit run is also common in phone numbers, budgets, and
        // opaque identifiers. Do not label it a business registration number
        // without column, table, or explicit value context.
        if !col_hint && !tbl_hint && !value_hint {
            return Vec::new();
        }
        let mut out = Vec::new();
        for m in bounded_find_iter(re, value, |c| c.is_ascii_digit()) {
            let digits: String = m.as_str().chars().filter(|c| c.is_ascii_digit()).collect();
            if digits.len() != 10 {
                continue;
            }
            let conf = if col_hint {
                0.75
            } else if tbl_hint {
                0.65
            } else {
                0.5
            };
            out.push(mk(
                PiiType::BizRegNo,
                conf,
                if col_hint {
                    "shape+column_hint"
                } else {
                    "shape"
                },
                Some((m.start(), m.end())),
            ));
        }
        out
    }
}
/// Korean passport number: `MS<digits>` / `PP<P><digits>` style, or bare
/// 8–9 alphanumerics only with a passport column hint.
pub struct PassportDetector;

impl super::Detector for PassportDetector {
    fn id(&self) -> &'static str {
        "passport"
    }
    fn pii_type(&self) -> PiiType {
        PiiType::PassportNo
    }
    fn detect(&self, value: &str, ctx: &CellContext) -> Vec<Finding> {
        static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
        let re = RE.get_or_init(|| {
            // Korean passports: `MS`/`M`/`P`/`MP` prefix + 7–8 digits.
            regex::Regex::new(r"(?i)(?:MS|[MP])\d{7,8}").unwrap()
        });
        let hinted = ctx.column_matches(hint_keywords(PiiType::PassportNo));
        let mut out = Vec::new();
        for m in bounded_find_iter(re, value, |c| c.is_ascii_alphanumeric()) {
            out.push(mk(
                PiiType::PassportNo,
                0.85,
                "passport_prefix",
                Some((m.start(), m.end())),
            ));
        }
        if hinted && out.is_empty() {
            let trimmed = value.trim();
            let ok_len = trimmed.len() == 8 || trimmed.len() == 9;
            if ok_len && trimmed.chars().all(|c| c.is_ascii_alphanumeric()) {
                out.push(mk(
                    PiiType::PassportNo,
                    0.6,
                    "column_hint+shape",
                    Some((0, trimmed.len())),
                ));
            }
        }
        out
    }
}

/// Convenience: all national-id detectors in registration order.
pub fn detectors() -> Vec<Box<dyn super::Detector>> {
    vec![
        Box::new(SrnDetector),
        Box::new(ForeignRegNoAlias),
        Box::new(DriverLicenseDetector),
        Box::new(UsSsnDetector),
        Box::new(BizRegDetector),
        Box::new(PassportDetector),
    ]
}

// Alias wrapper so `detectors()` can register ForeignerRegDetector.
struct ForeignRegNoAlias;
impl super::Detector for ForeignRegNoAlias {
    fn id(&self) -> &'static str {
        "kr_foreigners"
    }
    fn pii_type(&self) -> PiiType {
        PiiType::ForeignerRegNo
    }
    fn detect(&self, value: &str, ctx: &CellContext) -> Vec<Finding> {
        ForeignerRegDetector.detect(value, ctx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::Detector;

    fn ctx_col(col: &str) -> CellContext {
        CellContext::new("t", col)
    }

    #[test]
    fn rrn_detected_with_checksum() {
        let first12 = "800101123456";
        const W: [u32; 12] = [2, 3, 4, 5, 6, 7, 8, 9, 2, 3, 4, 5];
        let sum: u32 = first12
            .bytes()
            .enumerate()
            .map(|(i, b)| W[i] * (b - b'0') as u32)
            .sum();
        let r = sum % 11;
        let c = ((11 - r) % 10) as u8;
        let value = format!("800101-123456{c}");
        let d = SrnDetector;
        let f = d.detect(&value, &ctx_col("unknown"));
        assert_eq!(f.len(), 1, "value={value}");
        assert!(f[0].confidence >= 0.9);
        // Wrong checksum → no finding (unless it collides with the r==0
        // alternative convention, which is impossible here since r != 0 path).
        let wrong = (c + 3) % 10;
        if wrong != c && (r != 0 || wrong != 0) {
            let bad = format!("800101-123456{wrong}");
            assert!(d.detect(&bad, &ctx_col("x")).is_empty(), "bad={bad}");
        }
    }

    #[test]
    fn ssn_and_biz() {
        let d = UsSsnDetector;
        assert_eq!(d.detect("123-45-6789", &ctx_col("x")).len(), 1);
        assert!(d.detect("123-00-6789", &ctx_col("x")).is_empty());
        let b = BizRegDetector;
        let f = b.detect("124-81-00989", &ctx_col("사업자등록번호"));
        assert_eq!(f.len(), 1);
        assert!(f[0].confidence > 0.7);
    }

    #[test]
    fn foreigner_and_passport() {
        let d = ForeignerRegDetector;
        assert_eq!(d.detect("85M1234567", &ctx_col("x")).len(), 1);
        assert!(d.detect("hello world", &ctx_col("x")).is_empty());
        let p = PassportDetector;
        assert_eq!(p.detect("MS12345671", &ctx_col("x")).len(), 1);
        assert_eq!(p.detect("AB1234567", &ctx_col("여권번호")).len(), 1);
    }

    #[test]
    fn business_number_requires_context() {
        let d = BizRegDetector;
        assert!(d.detect("124-81-00989", &ctx_col("x")).is_empty());
        assert!(!d
            .detect("사업자등록번호 124-81-00989", &ctx_col("notes"))
            .is_empty());
    }
}
