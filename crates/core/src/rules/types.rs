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
    /// 건강보험번호 (12/13-digit family; dashed NHI shape is also supported)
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
    /// IP address (IPv4/IPv6)
    IpAddress,
    /// MAC address (48-bit or 64-bit)
    MacAddress,
    /// UUID/GUID identifier
    Uuid,
    /// API key / token / password 등 자격증명
    SecretCredential,
    /// 생체정보 (지문·홍채·얼굴·음성 등)
    Biometric,
    /// 진단·처방·검사 결과 등 의료/건강 정보
    MedicalData,
    /// 범죄경력 및 수사 관련 정보
    CriminalHistory,
    /// 유전정보·DNA·게놈 정보
    GeneticInfo,
    /// 성적 생활/성적 지향 등 민감정보
    SexualLife,
    /// 사상·종교·정치적 신념 등 민감정보
    Belief,
    /// 노동조합 가입·탈퇴 등 민감정보
    LaborUnion,
    /// 우편번호
    PostalCode,
    /// 제품/기기 일련번호
    SerialNumber,
    /// 사용자 정의 식별자 (custom_rules.json으로 보완)
    CustomIdentifier,
    /// 기타/미분류
    OtherPii,
}

/// Identification strength, kept separate from the existing domain `Category`.
/// A type can also be sensitive (for example Biometric is both direct and
/// sensitive); use `is_sensitive()` for that independent flag.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Taxonomy {
    Direct,
    Combinatory,
    Technical,
    Sensitive,
    Other,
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
            IpAddress => "IP 주소",
            MacAddress => "MAC 주소",
            Uuid => "UUID",
            SecretCredential => "자격증명(키/토큰)",
            Biometric => "생체정보",
            MedicalData => "의료·건강 정보",
            CriminalHistory => "범죄경력",
            GeneticInfo => "유전정보",
            SexualLife => "성적 생활/성적 지향",
            Belief => "사상·종교·정치적 신념",
            LaborUnion => "노동조합 가입·탈퇴",
            PostalCode => "우편번호",
            SerialNumber => "일련번호",
            CustomIdentifier => "사용자 정의 식별자",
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
            IpAddress => "IP address",
            MacAddress => "MAC address",
            Uuid => "UUID",
            SecretCredential => "Secret credential",
            Biometric => "Biometric data",
            MedicalData => "Medical/health data",
            CriminalHistory => "Criminal history",
            GeneticInfo => "Genetic information",
            SexualLife => "Sexual life/orientation",
            Belief => "Belief/religion/political opinion",
            LaborUnion => "Labor union membership",
            PostalCode => "Postal code",
            SerialNumber => "Serial number",
            CustomIdentifier => "Custom identifier",
            OtherPii => "Other PII",
        }
    }

    /// Direct identifiers can identify a person without another attribute;
    /// combinatory identifiers need row context. Technical identifiers are
    /// format evidence and are not automatically personal data.
    pub fn taxonomy(self) -> Taxonomy {
        use PiiType::*;
        match self {
            Srn | ForeignerRegNo | PassportNo | DriverLicenseNo | UsSsn | BizRegNo
            | CreditCardNumber | BankAccountNumber | InsuranceNo | DeviceIdentifier
            | TelecomIdentifier | Biometric => Taxonomy::Direct,
            PhoneNumber | EmailAddress | FullName | StreetAddress | DateOfBirth | GeoLocation
            | PostalCode | SerialNumber | CustomIdentifier => Taxonomy::Combinatory,
            IpAddress | MacAddress | Uuid => Taxonomy::Technical,
            MedicalData | CriminalHistory | GeneticInfo | SexualLife | Belief | LaborUnion
            | SecretCredential => Taxonomy::Sensitive,
            OtherPii => Taxonomy::Other,
        }
    }

    /// Sensitive information requires human/contextual review even when the
    /// column hint is strong. Biometric and insurance identifiers are also
    /// sensitive data in addition to being direct identifiers.
    pub fn is_sensitive(self) -> bool {
        use PiiType::*;
        matches!(
            self,
            Biometric
                | InsuranceNo
                | MedicalData
                | CriminalHistory
                | GeneticInfo
                | SexualLife
                | Belief
                | LaborUnion
                | SecretCredential
        )
    }

    pub fn category(self) -> Category {
        use PiiType::*;
        match self {
            Srn | ForeignerRegNo | PassportNo | DriverLicenseNo | UsSsn | BizRegNo => {
                Category::NationalId
            }
            CreditCardNumber | BankAccountNumber | InsuranceNo => Category::Financial,
            PhoneNumber | EmailAddress => Category::Contact,
            FullName | DateOfBirth | StreetAddress | GeoLocation | IpAddress | Uuid => {
                Category::Identity
            }
            DeviceIdentifier | TelecomIdentifier | MacAddress => Category::Device,
            SecretCredential => Category::Credential,
            Biometric | MedicalData | CriminalHistory | GeneticInfo | SexualLife | Belief
            | LaborUnion => Category::Sensitive,
            PostalCode | SerialNumber | CustomIdentifier => Category::Identity,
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
    Sensitive,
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
    /// Column comment is used only as metadata evidence. It is never copied
    /// into findings or masked previews.
    pub column_comment: Option<String>,
}

/// Match a metadata hint without treating short network keywords as
/// substrings of unrelated words (for example, `ip` in `script` or `mac` in
/// `machine`). Other keywords retain the existing substring behavior.
pub fn hint_text_matches(text: &str, keyword: &str) -> bool {
    if matches!(keyword, "ip" | "mac" | "guid" | "sn" | "zip") {
        return text.match_indices(keyword).any(|(start, _)| {
            let before = text[..start].chars().next_back();
            let after = text[start + keyword.len()..].chars().next();
            before.is_none_or(|c| !c.is_ascii_alphanumeric())
                && after.is_none_or(|c| !c.is_ascii_alphanumeric())
        });
    }
    text.contains(keyword)
}

impl CellContext {
    pub fn new(table: impl Into<String>, column: impl Into<String>) -> Self {
        Self {
            table: Some(table.into()),
            column: Some(column.into()),
            column_type: None,
            column_comment: None,
        }
    }

    pub fn with_comment(mut self, comment: impl Into<String>) -> Self {
        self.column_comment = Some(comment.into());
        self
    }

    /// Match both the column name and its comment. This is deliberately limited
    /// to metadata hints; it does not classify the semantic content of a cell.
    pub fn metadata_matches(&self, keywords: &[&str]) -> bool {
        if self.column_matches(keywords) {
            return true;
        }
        self.column_comment.as_deref().is_some_and(|comment| {
            let lower = comment.to_lowercase();
            keywords.iter().any(|k| hint_text_matches(&lower, k))
        })
    }

    /// True when the column name contains any of the given keywords
    /// (case-insensitive, Korean or English).
    pub fn column_matches(&self, keywords: &[&str]) -> bool {
        let Some(col) = &self.column else {
            return false;
        };
        let lower = col.to_lowercase();
        keywords.iter().any(|k| hint_text_matches(&lower, k))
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
        InsuranceNo => &[
            "보험",
            "보험번호",
            "건강보험",
            "insurance",
            "insurance_no",
            "insurance_number",
            "health_insurance",
            "nhi",
            "건보",
        ],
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
        IpAddress => &["ip", "ip_address", "ipaddr", "client_ip", "ip주소"],
        MacAddress => &["mac", "mac_address", "macaddr", "mac_addr", "mac주소"],
        Uuid => &["uuid", "guid", "고유식별자", "unique_id"],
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
        Biometric => &[
            "biometric",
            "생체",
            "지문",
            "홍채",
            "얼굴",
            "음성",
            "fingerprint",
            "iris",
            "facial",
            "voiceprint",
        ],
        MedicalData => &[
            "medical",
            "diagnosis",
            "diagnosis_code",
            "prescription",
            "lab_result",
            "진단",
            "질환",
            "처방",
            "검사결과",
            "의료",
            "병명",
        ],
        CriminalHistory => &["criminal", "crime", "investigation", "범죄", "전과", "수사"],
        GeneticInfo => &["genetic", "dna", "genome", "유전", "게놈"],
        SexualLife => &["sexual", "sex_life", "sexlife", "성적", "성생활"],
        Belief => &[
            "religion",
            "belief",
            "political",
            "thought",
            "종교",
            "사상",
            "정치",
            "이념",
        ],
        LaborUnion => &["labor_union", "labour_union", "union", "노조", "노동조합"],
        PostalCode => &["postal", "postcode", "zipcode", "zip", "우편번호", "우편"],
        SerialNumber => &[
            "serial",
            "serialno",
            "serial_no",
            "sn",
            "시리얼",
            "일련번호",
        ],
        CustomIdentifier => &[
            "custom_id",
            "custom_identifier",
            "user_defined_id",
            "커스텀식별자",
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
        | PiiType::GeoLocation
        | PiiType::IpAddress
        | PiiType::MacAddress
        | PiiType::Uuid => {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn taxonomy_layers_and_sensitive_flags_are_explicit() {
        assert_eq!(PiiType::Srn.taxonomy(), Taxonomy::Direct);
        assert_eq!(PiiType::FullName.taxonomy(), Taxonomy::Combinatory);
        assert_eq!(PiiType::IpAddress.taxonomy(), Taxonomy::Technical);
        assert_eq!(PiiType::MedicalData.taxonomy(), Taxonomy::Sensitive);
        assert!(PiiType::Biometric.is_sensitive());
        assert_eq!(
            serde_json::to_string(&PiiType::MedicalData).unwrap(),
            "\"medical_data\""
        );
    }
}
