//! Core PII type taxonomy, findings, and cell context shared by all detectors.
use serde::{Deserialize, Serialize};

/// PII categories detected by the rule engine (Function A) and the metadata
/// heuristics (Function B). Labels are localized for the UI/reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PiiType {
    /// 주민등록번호 (Korean resident registration number, 13-digit family)
    Srn,
    /// 외국인등록번호 (alien registration number)
    ForeignerRegNo,
    /// 여권번호
    PassportNo,
    /// 운전면허번호
    DriverLicenseNo,
    /// 미국 사회보장번호
    UsSsn,
    /// 사업자등록번호 (heuristic; corporate identifier of a sole proprietor)
    BizRegNo,
    /// 신용카드/체크카드 번호
    CreditCardNumber,
    /// 은행계좌번호
    BankAccountNumber,
    /// 건강보험번호 (13-digit family, shares shape with Srn)
    InsuranceNo,
    /// 전화번호 (휴대폰/유선/대표번호)
    PhoneNumber,
    /// 이메일 주소
    EmailAddress,
    /// 이름 (한글/영문 성명)
    FullName,
    /// 상세주소
    StreetAddress,
    /// 생년월일
    DateOfBirth,
    /// 위도/경도
    GeoLocation,
    /// IMEI (휴대단말기 식별자)
    DeviceIdentifier,
    /// IMSI (이동통신 가입자 식별자)
    TelecomIdentifier,
    /// API key / token / password 등 자격증명
    SecretCredential,
    /// 기타/미분류
    OtherPii,
}

impl PiiType {
    pub fn label_ko(self) -> &'static str {
        use PiiType::*;
        match self {
            Srn => "주민등록번호",
            ForeignerRegNo => "외국인등록번호",
            PassportNo => "여권번호",
            DriverLicenseNo => "운전면허번호",
            UsSsn => "미국 SSN",
            BizRegNo => "사업자등록번호",
            CreditCardNumber => "카드번호",
            BankAccountNumber => "계좌번호",
            InsuranceNo => "건강보험번호",
            PhoneNumber => "전화번호",
            EmailAddress => "이메일",
            FullName => "이름",
            StreetAddress => "상세주소",
            DateOfBirth => "생년월일",
            GeoLocation => "위도/경도",
            DeviceIdentifier => "IMEI",
            TelecomIdentifier => "IMSI",
            SecretCredential => "자격증명(키/토큰)",
            OtherPii => "기타 개인정보",
        }
    }

    pub fn label_en(self) -> &'static str {
        use PiiType::*;
        match self {
            Srn => "Korean RRN",
            ForeignerRegNo => "Alien registration no.",
            PassportNo => "Passport no.",
            DriverLicenseNo => "Driver's license no.",
            UsSsn => "US SSN",
            BizRegNo => "Business registration no.",
            CreditCardNumber => "Card number",
            BankAccountNumber => "Bank account no.",
            InsuranceNo => "Health insurance no.",
            PhoneNumber => "Phone number",
            EmailAddress => "Email address",
            FullName => "Full name",
            StreetAddress => "Street address",
            DateOfBirth => "Date of birth",
            GeoLocation => "Geo location",
            DeviceIdentifier => "IMEI",
            TelecomIdentifier => "IMSI",
            SecretCredential => "Secret credential",
            OtherPii => "Other PII",
        }
    }

    pub fn category(self) -> Category {
        use PiiType::*;
        match self {
            Srn | ForeignerRegNo | PassportNo | DriverLicenseNo | UsSsn | BizRegNo => {
                Category::NationalId
            }
            CreditCardNumber | BankAccountNumber | InsuranceNo => Category::Financial,
            PhoneNumber | EmailAddress => Category::Contact,
            FullName | DateOfBirth | StreetAddress | GeoLocation => Category::Identity,
            DeviceIdentifier | TelecomIdentifier => Category::Device,
            SecretCredential => Category::Credential,
            OtherPii => Category::Other,
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    NationalId,
    Financial,
    Contact,
    Identity,
    Device,
    Credential,
    Other,
}

/// Where a verdict came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VerdictSource {
    Rule,
    Ai,
    RuleAndAi,
    CustomRule,
}

/// A single detection produced for one cell value.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Finding {
    pub pii_type: PiiType,
    /// 0.0..=1.0
    pub confidence: f64,
    pub source: VerdictSource,
    /// Machine-readable evidence, e.g. "checksum_ok", "luhn_ok", "column_hint".
    pub detail: String,
    /// Byte span inside the (possibly truncated) cell value, for highlighting.
    pub span: Option<(usize, usize)>,
}

/// Per-cell context used to boost/attenuate detector confidence.
#[derive(Debug, Clone, Default)]
pub struct CellContext {
    pub table: Option<String>,
    pub column: Option<String>,
    pub column_type: Option<String>,
}

impl CellContext {
    pub fn new(table: impl Into<String>, column: impl Into<String>) -> Self {
        Self {
            table: Some(table.into()),
            column: Some(column.into()),
            column_type: None,
        }
    }

    /// True when the column name contains any of the given keywords
    /// (case-insensitive, Korean or English).
    pub fn column_matches(&self, keywords: &[&str]) -> bool {
        let Some(col) = &self.column else {
            return false;
        };
        let lower = col.to_lowercase();
        keywords.iter().any(|k| lower.contains(k))
    }
}

/// Column-name keyword hints per PII type (lowercase; Korean + English).
pub fn hint_keywords(pii: PiiType) -> &'static [&'static str] {
    use PiiType::*;
    match pii {
        Srn => &["주민등록", "rrn", "resident"],
        ForeignerRegNo => &["외국인", "alien", "foreigner"],
        PassportNo => &["여권", "passport"],
        DriverLicenseNo => &["면허", "license", "licence", "drivers"],
        UsSsn => &["ssn", "사회보장"],
        BizRegNo => &["사업자", "business", "biz", "고유번호"],
        CreditCardNumber => &["카드", "card", "credit", "pan"],
        BankAccountNumber => &["계좌", "account", "bank", "accno", "acc_no"],
        InsuranceNo => &["보험", "insurance", "건보", "health"],
        PhoneNumber => &["전화", "phone", "mobile", "휴대", "tel", "연락처", "hp"],
        EmailAddress => &["이메일", "email", "e_mail", "mail"],
        FullName => &[
            "이름",
            "성명",
            "name",
            "custname",
            "full_name",
            "username",
            "user_name",
        ],
        StreetAddress => &["주소", "address", "addr", "도로명", "지번"],
        DateOfBirth => &["생년", "birth", "dob", "birthday", "생일"],
        GeoLocation => &[
            "위도", "경도", "lat", "lon", "좌표", "coord", "gps", "location",
        ],
        DeviceIdentifier => &["imei", "단말", "device"],
        TelecomIdentifier => &["imsi", "msisdn", "telecom"],
        SecretCredential => &[
            "비밀",
            "secret",
            "token",
            "apikey",
            "api_key",
            "password",
            "passwd",
            "pwd",
            "credential",
            "access_key",
            "private_key",
            "암호",
            "비밀번호",
        ],
        OtherPii => &[],
    }
}

/// Column-type hints: numeric/text types that make some detections stronger.
pub fn column_type_boost(ctx: &CellContext, pii: PiiType) -> f64 {
    let Some(ct) = &ctx.column_type else {
        return 1.0;
    };
    let ct = ct.to_lowercase();
    let is_numeric = ct.contains("int")
        || ct.contains("numeric")
        || ct.contains("decimal")
        || ct.contains("float")
        || ct.contains("double")
        || ct.contains("real");
    match pii {
        PiiType::EmailAddress
        | PiiType::FullName
        | PiiType::StreetAddress
        | PiiType::SecretCredential
        | PiiType::GeoLocation => {
            if is_numeric {
                0.8
            } else {
                1.0
            }
        }
        PiiType::Srn
        | PiiType::CreditCardNumber
        | PiiType::BankAccountNumber
        | PiiType::PhoneNumber
        | PiiType::UsSsn
        | PiiType::BizRegNo
        | PiiType::DeviceIdentifier
        | PiiType::TelecomIdentifier
        | PiiType::InsuranceNo
        | PiiType::DateOfBirth => {
            if is_numeric || !ct.is_empty() {
                1.0
            } else {
                0.9
            }
        }
        _ => 1.0,
    }
}
