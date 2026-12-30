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
        let re = RE.get_or_init(|| regex::Regex::new(r"\d(?:[ -]?\d){12,18}").unwrap());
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

/// True when a candidate digit run overlaps an ISO-like date/time token.
/// Bank-account shapes must not be extracted from timestamps such as
/// `2025-09-22 19:56:31.603727`.
fn overlaps_datetime(value: &str, start: usize, end: usize) -> bool {
    static DATETIME: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = DATETIME.get_or_init(|| {
        regex::Regex::new(r"\d{4}[-./]\d{1,2}[-./]\d{1,2}[ T]\d{1,2}(?::\d{2})?").unwrap()
    });
    re.find_iter(value)
        .any(|m| start < m.end() && m.start() < end)
}

/// Clearly numeric business columns are not evidence of a bank account. An
/// explicit account column or an account label in the value still takes
/// precedence over this guard.
fn is_non_account_numeric_context(ctx: &CellContext) -> bool {
    if ctx.column_matches(hint_keywords(PiiType::BankAccountNumber)) {
        return false;
    }
    ctx.column_matches(&[
        "budget", "amount", "price", "quantity", "count", "total", "sum",
    ])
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
        let re = RE.get_or_init(|| regex::Regex::new(r"\d{2,4}(?:[ -]?\d){8,12}").unwrap());
        let hinted = ctx.column_matches(hint_keywords(PiiType::BankAccountNumber));
        let phone_hint = ctx.column_matches(hint_keywords(PiiType::PhoneNumber));
        let lower = value.to_lowercase();
        let value_hint = value.contains("계좌")
            || lower.contains("bank account")
            || lower.contains("account number")
            || lower.contains("account:");
        if is_non_account_numeric_context(ctx) && !value_hint {
            return Vec::new();
        }
        let mut out = Vec::new();
        for m in bounded_find_iter(re, value, |c| c.is_ascii_digit()) {
            if overlaps_datetime(value, m.start(), m.end()) || (phone_hint && !hinted) {
                continue;
            }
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
        assert!(d
            .detect("4111-1111-1111-1112", &CellContext::default())
            .is_empty());
        // 16 digits luhn-valid but unknown prefix.
        let f2 = d.detect("1234567890123456", &CellContext::default());
        if !f2.is_empty() {
            assert!(f2[0].confidence < 0.97);
        }
    }

    #[test]
    fn mastercard_2_series_is_high_confidence() {
        let detector = CreditCardDetector;
        let findings = detector.detect("2221000000000009", &CellContext::default());
        assert_eq!(findings.len(), 1);
        assert!(findings[0].confidence >= 0.97);
    }

    #[test]
    fn account_hint_matters() {
        let d = BankAccountDetector;
        let weak = d.detect("100200300400", &CellContext::new("t", "seq"));
        let strong = d.detect("100200300400", &CellContext::new("t", "계좌번호"));
        assert!(!weak.is_empty() && !strong.is_empty());
        assert!(strong[0].confidence > weak[0].confidence);
    }

    #[test]
    fn numeric_business_columns_are_not_accounts() {
        let d = BankAccountDetector;
        for column in [
            "budget", "amount", "price", "quantity", "count", "total", "sum",
        ] {
            assert!(
                d.detect("100200300400", &CellContext::new("t", column))
                    .is_empty(),
                "column={column} must not be an account"
            );
        }
        assert!(!d
            .detect("100200300400", &CellContext::new("t", "bank_account"))
            .is_empty());
        assert!(!d
            .detect("계좌: 100200300400", &CellContext::new("t", "budget"))
            .is_empty());
    }

    #[test]
    fn timestamps_and_phone_columns_are_not_accounts() {
        let d = BankAccountDetector;
        for value in [
            "2025-09-22 19:56:31.603727",
            "2025-09-22T19:56:31",
            "2025-09-22 19",
        ] {
            assert!(
                d.detect(value, &CellContext::new("t", "created_at"))
                    .is_empty(),
                "value={value}"
            );
        }
        assert!(d
            .detect("010-1234-5678", &CellContext::new("t", "contact_phone"))
            .is_empty());
        let mixed = d.detect(
            "created 2025-09-22 19:56:31 account 100200300400",
            &CellContext::new("t", "memo"),
        );
        assert_eq!(mixed.len(), 1, "only the account should remain: {mixed:?}");
    }
}
