//! Credential/secret detectors: well-known API key formats, private keys,
//! JWTs, password-like columns, and high-entropy tokens.
use super::checksums::{bounded_find_iter, shannon_entropy};
use super::types::{hint_keywords, CellContext, Finding, PiiType, VerdictSource};

fn mk(conf: f64, detail: &str, span: Option<(usize, usize)>) -> Finding {
    Finding {
        pii_type: PiiType::SecretCredential,
        confidence: conf,
        source: VerdictSource::Rule,
        detail: detail.to_string(),
        span,
    }
}

pub struct SecretDetector;

impl super::Detector for SecretDetector {
    fn id(&self) -> &'static str {
        "secret"
    }
    fn pii_type(&self) -> PiiType {
        PiiType::SecretCredential
    }
    fn detect(&self, value: &str, ctx: &CellContext) -> Vec<Finding> {
        static PREFIXED: std::sync::OnceLock<Vec<(regex::Regex, f64, &'static str)>> =
            std::sync::OnceLock::new();
        let prefixed = PREFIXED.get_or_init(|| {
            vec![
                (
                    regex::Regex::new(r"gh[pousr]_[A-Za-z0-9]{36,}").unwrap(),
                    0.95,
                    "github_token",
                ),
                (
                    regex::Regex::new(r"github_pat_[A-Za-z0-9_]{20,}").unwrap(),
                    0.95,
                    "github_pat",
                ),
                (
                    regex::Regex::new(r"xox[baprs]-[A-Za-z0-9-]{10,}").unwrap(),
                    0.9,
                    "slack_token",
                ),
                (
                    regex::Regex::new(r"sk-(ant-|proj-)?[A-Za-z0-9_-]{20,}").unwrap(),
                    0.9,
                    "openai_style_key",
                ),
                (
                    regex::Regex::new(r"hf_[A-Za-z0-9]{30,}").unwrap(),
                    0.9,
                    "huggingface_token",
                ),
                (
                    regex::Regex::new(
                        r"eyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}",
                    )
                    .unwrap(),
                    0.85,
                    "jwt",
                ),
                (
                    regex::Regex::new(r"-----BEGIN [A-Z ]*PRIVATE KEY-----").unwrap(),
                    0.97,
                    "private_key_block",
                ),
            ]
        });
        let hinted = ctx.column_matches(hint_keywords(PiiType::SecretCredential));
        let mut out = Vec::new();
        // AWS keys: boundary-checked separately (look-around replacement) —
        // neighbours must not be uppercase alphanumerics.
        static AWS: std::sync::OnceLock<Vec<(regex::Regex, f64, &'static str)>> =
            std::sync::OnceLock::new();
        let aws = AWS.get_or_init(|| {
            vec![
                (
                    regex::Regex::new(r"AKIA[0-9A-Z]{16}").unwrap(),
                    0.95,
                    "aws_access_key",
                ),
                (
                    regex::Regex::new(r"ASIA[0-9A-Z]{16}").unwrap(),
                    0.9,
                    "aws_temp_key",
                ),
            ]
        });
        for (re, base, tag) in aws {
            for m in bounded_find_iter(re, value, |c| c.is_ascii_uppercase() || c.is_ascii_digit())
            {
                let conf = if hinted {
                    (*base + 0.03).min(0.99)
                } else {
                    *base
                };
                out.push(mk(conf, tag, Some((m.start(), m.end()))));
            }
        }
        for (re, base, tag) in prefixed {
            for m in re.find_iter(value) {
                let conf = if hinted {
                    (*base + 0.03).min(0.99)
                } else {
                    *base
                };
                out.push(mk(conf, tag, Some((m.start(), m.end()))));
            }
        }

        // High-entropy generic tokens (20+ chars, mixed classes).
        static TOKENISH: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
        let tokenish =
            TOKENISH.get_or_init(|| regex::Regex::new(r"[A-Za-z0-9+/_=.:-]{20,}").unwrap());
        for m in tokenish.find_iter(value) {
            let tok = m.as_str();
            let has_digit = tok.chars().any(|c| c.is_ascii_digit());
            let has_letter = tok.chars().any(|c| c.is_ascii_alphabetic());
            // Generic high entropy is not proof of a credential: receipt
            // numbers, hashes of unrelated data, and IDs often have the same
            // shape. Known token formats above remain detectable anywhere;
            // generic entropy requires an explicit secret-like column hint.
            if !hinted || !has_digit || !has_letter || shannon_entropy(tok) < 3.5 {
                continue;
            }
            out.push(mk(0.75, "high_entropy_token", Some((m.start(), m.end()))));
        }

        // Password-like column: the value itself is a credential.
        let trimmed = value.trim();
        if ctx.column_matches(&["password", "passwd", "pwd", "비밀번호", "암호"])
            && trimmed.len() >= 6
            && !trimmed.contains(' ')
        {
            out.push(mk(0.7, "password_column", Some((0, trimmed.len()))));
        }
        out
    }
}

pub fn detectors() -> Vec<Box<dyn super::Detector>> {
    vec![Box::new(SecretDetector)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::Detector;

    #[test]
    fn generic_entropy_requires_secret_context() {
        let d = SecretDetector;
        let token = "a1b2C3d4E5f6G7h8I9j0";
        assert!(d
            .detect(token, &CellContext::new("t", "receipt_number"))
            .is_empty());
        assert!(!d
            .detect(token, &CellContext::new("t", "api_key"))
            .is_empty());
    }

    #[test]
    fn known_token_format_does_not_require_column_hint() {
        let d = SecretDetector;
        let findings = d.detect(
            "ghp_123456789012345678901234567890123456",
            &CellContext::new("t", "notes"),
        );
        assert!(findings.iter().any(|f| f.detail == "github_token"));
    }
}
