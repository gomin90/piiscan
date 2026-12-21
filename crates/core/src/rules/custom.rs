//! User-defined custom rules loaded from a JSON file (air-gap friendly:
//! organizations can adapt detection without code changes).
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::types::PiiType;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CustomRule {
    /// Unique rule id, e.g. `corp_card_v2`.
    pub id: String,
    /// Human-readable label shown in reports/UI.
    #[serde(default)]
    pub label: Option<String>,
    /// Rust `regex` pattern applied to cell values.
    pub pattern: String,
    /// PII type to report; defaults to `other_pii`.
    #[serde(default)]
    pub pii_type: Option<PiiType>,
    /// Confidence assigned to matches (default 0.7).
    #[serde(default = "default_confidence")]
    pub confidence: f64,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

fn default_confidence() -> f64 {
    0.7
}
fn default_true() -> bool {
    true
}

#[derive(Debug, Default, Deserialize)]
pub struct CustomRulesFile {
    #[serde(default)]
    pub rules: Vec<CustomRule>,
}

/// Load custom rules from `custom_rules.json`. Missing file → empty list.
/// Invalid entries are skipped (logged by the caller via tracing).
pub fn load_custom_rules(path: &Path) -> Vec<CustomRule> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let parsed: CustomRulesFile = serde_json::from_str(&text).unwrap_or_default();
    parsed
        .rules
        .into_iter()
        .filter(|r| r.enabled && !r.pattern.trim().is_empty())
        .collect()
}

/// Validate + compile a rule's pattern. Returns None when invalid.
pub fn compile_pattern(rule: &CustomRule) -> Option<regex::Regex> {
    regex::Regex::new(&rule.pattern).ok()
}

// Example file content (written by docs/tooling, not automatically):
// ```json
// { "rules": [ { "id": "corp_email", "label": "사내 이메일",
//   "pattern": "[A-Za-z0-9._%+-]+@company\\.co\\.kr",
//   "pii_type": "email_address", "confidence": 0.9 } ] }
// ```
