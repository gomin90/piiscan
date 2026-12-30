//! Model download/verification works today; model inference does not.
//! Offline, metadata-driven second-pass review.
//!
//! The AI layer never sees raw PII. This judge confirms or keeps rule verdicts
//! using ONLY column metadata (name / data type / comment) plus the candidate
//! type, so it is deterministic, privacy-safe and always available (no GGUF/ONNX
//! runtime required). A strong metadata match confirms a candidate; otherwise the
//! rule verdict stands (chosen = None).
use super::{JudgeItem, JudgeOutcome};
use crate::rules::{hint_text_matches, PiiType};

/// Column metadata fed to the judge (mirrors `db::metadata::ColumnInfo` fields
/// the judge needs). Kept separate so the AI layer does not depend on the DB.
#[derive(Debug, Clone, Default)]
pub struct ColumnMeta {
    pub name: String,
    pub data_type: String,
    pub comment: Option<String>,
}

impl ColumnMeta {
    /// Lowercased searchable haystack (name + comment).
    fn haystack(&self) -> String {
        format!("{} {}", self.name, self.comment.as_deref().unwrap_or("")).to_lowercase()
    }
}

/// Conservative keyword hints per PII type (matched as substrings, lowercased).
/// A match only ever confirms; it never invents a type.
fn hints(t: PiiType) -> &'static [&'static str] {
    use PiiType::*;
    match t {
        Srn => &["rrn", "resident", "주민", "snn"],
        ForeignerRegNo => &["foreigner", "외국인"],
        PassportNo => &["passport", "여권"],
        DriverLicenseNo => &["license", "licence", "면허", "driver"],
        UsSsn => &["ssn", "social security"],
        BizRegNo => &["business", "biz", "사업자", "corp"],
        CreditCardNumber => &["card", "카드", "credit"],
        BankAccountNumber => &["account", "계좌", "bank"],
        InsuranceNo => &[
            "insurance",
            "insurance_no",
            "insurance_number",
            "health_insurance",
            "nhi",
            "보험",
            "보험번호",
            "건강보험",
            "건보",
        ],
        PhoneNumber => &["phone", "tel", "mobile", "cell", "전화", "휴대", "연락처"],
        EmailAddress => &["email", "mail", "이메일"],
        FullName => &["full_name", "fullname", "성명", "이름"],
        StreetAddress => &["address", "addr", "주소"],
        DateOfBirth => &["birth", "born", "dob", "생년", "출생"],
        GeoLocation => &["lat", "lon", "lng", "geo", "좌표"],
        DeviceIdentifier => &["imei", "device"],
        TelecomIdentifier => &["imsi", "telecom"],
        IpAddress => &["ip", "ip_address", "ipaddr", "client_ip", "ip주소"],
        MacAddress => &["mac", "mac_address", "macaddr", "mac_addr", "mac주소"],
        Uuid => &["uuid", "guid", "고유식별자", "unique_id"],
        SecretCredential => &[
            "secret",
            "token",
            "password",
            "passwd",
            "api_key",
            "apikey",
            "credential",
        ],
        Biometric => &["biometric", "생체", "지문", "홍채", "얼굴", "음성"],
        MedicalData => &[
            "medical",
            "diagnosis",
            "진단",
            "질환",
            "처방",
            "검사결과",
            "의료",
        ],
        CriminalHistory => &["criminal", "crime", "범죄", "전과", "수사"],
        GeneticInfo => &["genetic", "dna", "genome", "유전", "게놈"],
        SexualLife => &["sexual", "sex_life", "성적", "성생활"],
        Belief => &["religion", "belief", "political", "종교", "사상", "정치"],
        LaborUnion => &["labor_union", "union", "노조", "노동조합"],
        PostalCode => &["postal", "postcode", "zipcode", "zip", "우편번호"],
        SerialNumber => &["serial", "serial_no", "sn", "시리얼", "일련번호"],
        CustomIdentifier => &["custom_id", "custom_identifier", "커스텀식별자"],
        OtherPii => &[],
    }
}

/// True when the column metadata strongly suggests this PII type.
pub fn meta_confident(meta: &ColumnMeta, t: PiiType) -> bool {
    let hay = meta.haystack();
    hints(t).iter().any(|k| hint_text_matches(&hay, k))
}

/// Run the deterministic second pass. Returns one outcome per item (same order).
pub fn judge(items: &[JudgeItem], cols: &[ColumnMeta]) -> Vec<JudgeOutcome> {
    items
        .iter()
        .map(|item| {
            let meta = cols
                .iter()
                .find(|c| c.name.eq_ignore_ascii_case(&item.column));
            let mut chosen = None;
            let mut confidence = 0.0;
            if let Some(m) = meta {
                for cand in &item.candidates {
                    if meta_confident(m, *cand) {
                        chosen = Some(*cand);
                        confidence = 0.85;
                        break;
                    }
                }
            }
            JudgeOutcome {
                id: item.id,
                chosen,
                confidence,
                raw: String::new(),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn col(name: &str) -> ColumnMeta {
        ColumnMeta {
            name: name.into(),
            data_type: "varchar".into(),
            comment: None,
        }
    }

    #[test]
    fn confirms_email_from_column_name() {
        let items = vec![JudgeItem {
            id: 1,
            column: "user_email".into(),
            masked_value: "a***@b.com".into(),
            candidates: vec![PiiType::EmailAddress],
            context_note: String::new(),
        }];
        let out = judge(&items, &[col("user_email")]);
        assert_eq!(out[0].chosen, Some(PiiType::EmailAddress));
        assert!(out[0].confidence >= 0.8);
    }

    #[test]
    fn keeps_rule_verdict_when_metadata_unrelated() {
        let items = vec![JudgeItem {
            id: 2,
            column: "status_flag".into(),
            masked_value: "1".into(),
            candidates: vec![PiiType::Srn],
            context_note: String::new(),
        }];
        let out = judge(&items, &[col("status_flag")]);
        assert_eq!(out[0].chosen, None, "unrelated column must not confirm Srn");
    }

    #[test]
    fn confirms_from_comment() {
        let items = vec![JudgeItem {
            id: 3,
            column: "x".into(),
            masked_value: "*".into(),
            candidates: vec![PiiType::PhoneNumber],
            context_note: String::new(),
        }];
        let meta = ColumnMeta {
            name: "x".into(),
            data_type: "varchar".into(),
            comment: Some("휴대폰 번호".into()),
        };
        let out = judge(&items, &[meta]);
        assert_eq!(out[0].chosen, Some(PiiType::PhoneNumber));
    }

    #[test]
    fn network_hints_are_token_aware() {
        assert!(!meta_confident(&col("script"), PiiType::IpAddress));
        assert!(meta_confident(&col("client_ip"), PiiType::IpAddress));
        assert!(!meta_confident(&col("machine"), PiiType::MacAddress));
        assert!(meta_confident(&col("mac_address"), PiiType::MacAddress));
        assert!(meta_confident(&col("uuid"), PiiType::Uuid));
        assert!(!meta_confident(&col("guideline"), PiiType::Uuid));
    }
}
