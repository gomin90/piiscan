//! PII masking / fingerprinting / log redaction.
//!
//! Privacy rule: raw personal values never leave the scan engine. Results,
//! reports, and logs carry masked previews and salted fingerprints only.
use crate::rules::types::PiiType;
use sha2::{Digest, Sha256};
use std::sync::OnceLock;

/// Salted fingerprint (first 12 hex chars of SHA-256) for grouping equal
/// values across cells without storing the value. Salt is per-process, so
/// fingerprints are not linkable across runs/installs.
pub fn fingerprint(value: &str) -> String {
    use std::sync::OnceLock;
    static SALT: OnceLock<String> = OnceLock::new();
    let salt = SALT.get_or_init(|| uuid::Uuid::new_v4().to_string());
    let mut h = Sha256::new();
    h.update(salt.as_bytes());
    h.update(value.as_bytes());
    hex::encode(&h.finalize()[..6])
}

/// Replace every alphanumeric char with '*' while keeping separators,
/// so the shape (e.g. `950101-1******`) stays recognizable.
fn mask_keep_shape(value: &str) -> String {
    value
        .chars()
        .map(|c| if c.is_alphanumeric() { '*' } else { c })
        .collect()
}

/// Masked preview for display/reports. Never returns the raw value.
pub fn mask_value(value: &str, pii: PiiType) -> String {
    let t = value.trim();
    if t.is_empty() {
        return String::new();
    }
    let digits: String = t.chars().filter(|c| c.is_ascii_digit()).collect();
    match pii {
        // Card: industry-standard BIN display (first 4 / last 2).
        PiiType::CreditCardNumber if digits.len() >= 8 => {
            let mut out = String::new();
            let mut digit_idx = 0usize;
            for c in t.chars() {
                let mask = c.is_ascii_digit()
                    && digit_idx >= 4
                    && digit_idx < digits.len().saturating_sub(2);
                if c.is_ascii_digit() {
                    digit_idx += 1;
                }
                out.push(if mask { '*' } else { c });
            }
            out
        }
        // Phone: keep area/code prefix, mask the rest.
        PiiType::PhoneNumber => {
            let head: String = t.chars().take(3).collect();
            format!("{head}{}", "*".repeat(t.chars().count().saturating_sub(3)))
        }
        // Email: keep local-part initial and the full domain.
        PiiType::EmailAddress => match t.split_once('@') {
            Some((local, domain)) => {
                let head: String = local.chars().take(1).collect();
                format!("{head}***@{domain}")
            }
            None => mask_keep_shape(t),
        },
        // Name: keep the first character only.
        PiiType::FullName => {
            let head: String = t.chars().take(1).collect();
            format!(
                "{head}{}*",
                "*".repeat(t.chars().count().saturating_sub(1).min(3))
            )
        }
        // Address: keep the leading region tokens, truncate the detail.
        PiiType::StreetAddress => {
            let head: String = t.chars().take(8).collect();
            format!("{head}…")
        }
        _ => mask_keep_shape(t),
    }
}

/// Redact anything that looks like a phone/email/long-digit run from free
/// text before it reaches logs.
pub fn redact_for_log(text: &str) -> String {
    static EMAIL: OnceLock<regex::Regex> = OnceLock::new();
    static LONGNUM: OnceLock<regex::Regex> = OnceLock::new();
    static PHONE: OnceLock<regex::Regex> = OnceLock::new();
    let email = EMAIL.get_or_init(|| {
        regex::Regex::new(r"[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}").unwrap()
    });
    let longnum = LONGNUM.get_or_init(|| regex::Regex::new(r"\d[\d\- ]{7,}\d").unwrap());
    let phone = PHONE
        .get_or_init(|| regex::Regex::new(r"(?:\+82|0\d{2,3})[-.) ]?\d{3,4}[-.) ]?\d{4}").unwrap());
    let s = email.replace_all(text, "[EMAIL]").into_owned();
    let s = phone.replace_all(&s, "[PHONE]").into_owned();
    longnum.replace_all(&s, "[NUM]").into_owned()
}

/// Truncate to at most `max_chars` characters (char-boundary safe).
/// Returns (truncated_text, was_truncated).
pub fn truncate_chars(s: &str, max_chars: usize) -> (String, bool) {
    if s.chars().count() <= max_chars {
        return (s.to_string(), false);
    }
    let out: String = s.chars().take(max_chars).collect();
    (out, true)
}

/// Max characters of a DB column comment kept in scan results (Function B).
/// Comments are rendered verbatim in the UI, so they must be sanitized first.
pub const MAX_COMMENT_CHARS: usize = 200;

/// Sanitize a DB column comment before it reaches results/reports: redact
/// anything that looks like a phone/email/long digit run, then truncate.
/// DB comments are free text and may embed real PII (e.g. a sample email or
/// phone written by the schema author).
pub fn sanitize_comment(comment: &str, max_chars: usize) -> String {
    let redacted = redact_for_log(comment);
    let (truncated, _) = truncate_chars(&redacted, max_chars);
    truncated
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fingerprint_is_12_lowercase_hex_chars() {
        let fp = fingerprint("950101-1234567");
        assert_eq!(fp.len(), 12, "fingerprint must be 12 hex chars: {fp}");
        assert!(fp.chars().all(|c| c.is_ascii_hexdigit()), "not hex: {fp}");
        // Same value → same fingerprint (grouping); different → different.
        assert_eq!(fp, fingerprint("950101-1234567"));
        assert_ne!(fp, fingerprint("950101-1234568"));
        // Raw value must not appear in the fingerprint.
        assert!(!fp.contains("950101"));
    }

    #[test]
    fn sanitize_comment_redacts_pii_and_truncates() {
        let raw = "sample contact: alice@example.com or 010-1234-5678, rrn 950101-1234567";
        let out = sanitize_comment(raw, MAX_COMMENT_CHARS);
        assert!(!out.contains("alice@example.com"), "email leaked: {out}");
        assert!(out.contains("[EMAIL]"));
        assert!(!out.contains("010-1234-5678"), "phone leaked: {out}");
        assert!(!out.contains("950101-1234567"), "long number leaked: {out}");
        assert!(out.contains("[PHONE]") || out.contains("[NUM]"));

        // Length cap is enforced (char-boundary safe).
        let long = "가".repeat(500);
        let out2 = sanitize_comment(&long, MAX_COMMENT_CHARS);
        assert_eq!(out2.chars().count(), MAX_COMMENT_CHARS);

        // Short, clean comments pass through unchanged.
        assert_eq!(
            sanitize_comment("user email column", 200),
            "user email column"
        );
    }

    #[test]
    fn mask_value_never_returns_raw() {
        let raw = "950101-1234567";
        let masked = mask_value(raw, PiiType::Srn);
        assert!(!masked.contains(raw));
        assert!(masked.contains('*'));
        let email = "gomin@example.com";
        let m = mask_value(email, PiiType::EmailAddress);
        assert!(!m.contains("gomin@"));
        assert!(m.ends_with("@example.com"));
    }

    #[test]
    fn technical_identifier_previews_are_masked() {
        for (raw, pii) in [
            ("192.168.0.23", PiiType::IpAddress),
            ("01:23:45:67:89:ab", PiiType::MacAddress),
            ("123e4567-e89b-12d3-a456-426614174000", PiiType::Uuid),
            ("12-345678-9012", PiiType::InsuranceNo),
            ("당뇨", PiiType::MedicalData),
            ("지문", PiiType::Biometric),
            ("전과", PiiType::CriminalHistory),
        ] {
            let masked = mask_value(raw, pii);
            assert!(!masked.contains(raw), "raw value leaked: {masked}");
            assert!(masked.contains('*'), "preview was not masked: {masked}");
        }
    }
}
