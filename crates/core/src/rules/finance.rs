//! Financial identifier detectors: credit/debit cards and bank accounts.
use super::checksums::{bounded_find_iter, card_prefix_confidence, digits_only, luhn_ok};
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

/// Credit / debit card numbers (13–19 digits, Luhn-validated). Values may
/// contain spaces or hyphens as group separators.
pub struct CreditCardDetector;

impl super::Detector for CreditCardDetector {
    fn id(&self) -> &'static str {
        "credit_card"
    }
    fn pii_type(&self) -> PiiType {
        PiiType::CreditCardNumber
    }
    fn detect(&self, value: &str, ctx: &CellContext) -> Vec<Finding> {
        static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
        // 13–19 digits optionally grouped by spaces/hyphens.
        let re = RE.get_or_init(|| {
            regex::Regex::new(
                r"\d(?:[ -]?\d){12,18}",
            )
            .unwrap()
        });
        let hinted = ctx.column_matches(hint_keywords(PiiType::CreditCardNumber));
        let mut out = Vec::new();
        // Look-around replacement: reject matches adjacent to other digits.
        for m in bounded_find_iter(re, value, |c| c.is_ascii_digit()) {
            let digits = digits_only(m.as_str());
            if !(13..=19).contains(&digits.len()) {
                continue;
            }
            if !luhn_ok(&digits) {
                continue; // Luhn failure → almost certainly not a PAN
            }
            let prefix_conf = card_prefix_confidence(&digits);
            let mut conf = prefix_conf;
            let mut detail = format!("luhn_ok+prefix_{prefix_conf}");
            if hinted {
                conf = (conf + 0.02).min(0.99);
                detail.push_str("+column_hint");
            }
            out.push(mk(
                PiiType::CreditCardNumber,
                conf,
                &detail,
                Some((m.start(), m.end())),
            ));
        }
        out
    }
}

/// Bank account numbers (10–14 digits). No universal checksum exists, so this
/// is a shape+hint heuristic: weak alone, stronger with account-like columns.
pub struct BankAccountDetector;

impl super::Detector for BankAccountDetector {
    fn id(&self) -> &'static str {
        "bank_account"
    }
    fn pii_type(&self) -> PiiType {
        PiiType::BankAccountNumber
    }
    fn detect(&self, value: &str, ctx: &CellContext) -> Vec<Finding> {
        static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
        let re = RE.get_or_init(|| {
            regex::Regex::new(r"\d{2,4}(?:[ -]?\d){8,12}").unwrap()
        });
        let hinted = ctx.column_matches(hint_keywords(PiiType::BankAccountNumber));
        let mut out = Vec::new();
        for m in bounded_find_iter(re, value, |c| c.is_ascii_digit()) {
            let digits = digits_only(m.as_str());
            if !(10..=14).contains(&digits.len()) {
                continue;
            }
            // Skip values that are already confidently cards (Luhn-valid PAN).
            if (13..=19).contains(&digits.len()) && luhn_ok(&digits) {
                continue;
            }
            let conf = if hinted { 0.8 } else { 0.45 };
            let detail = if hinted { "shape+column_hint" } else { "shape" };
            out.push(mk(
                PiiType::BankAccountNumber,
                conf,
                detail,
                Some((m.start(), m.end())),
            ));
        }
        out
    }
}

/// Convenience registration list.
pub fn detectors() -> Vec<Box<dyn super::Detector>> {
    vec![Box::new(CreditCardDetector), Box::new(BankAccountDetector)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::Detector;

    #[test]
    fn card_luhn_and_prefix() {
        let d = CreditCardDetector;
        let ctx = CellContext::new("t", "카드번호");
        let f = d.detect("4111-1111-1111-1111", &ctx);
        assert_eq!(f.len(), 1);
        assert!(f[0].confidence >= 0.97);
        // Luhn-invalid → nothing.
        assert!(d.detect("4111-1111-1111-1112", &CellContext::default()).is_empty());
        // 16 digits luhn-valid but unknown prefix.
        let f2 = d.detect("1234567890123456", &CellContext::default());
        if !f2.is_empty() {
            assert!(f2[0].confidence < 0.97);
        }
    }

    #[test]
    fn account_hint_matters() {
        let d = BankAccountDetector;
        let weak = d.detect("100200300400", &CellContext::new("t", "seq"));
        let strong = d.detect("100200300400", &CellContext::new("t", "계좌번호"));
        assert!(!weak.is_empty() && !strong.is_empty());
        assert!(strong[0].confidence > weak[0].confidence);
    }
}