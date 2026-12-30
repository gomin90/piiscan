//! Identity detectors: full names, Korean street addresses, dates of birth.
use super::checksums::{bounded_find, valid_ymd};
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

/// Common Korean words that look like 2–4 syllable names but are not.
const NAME_BLOCKLIST: &[&str] = &[
    "카드",
    "주소",
    "전화",
    "이메일",
    "성별",
    "직업",
    "회사",
    "상품",
    "금액",
    "수량",
    "날짜",
    "시간",
    "가격",
    "번호",
    "이름",
    "주소지",
    "지역",
    "국가",
    "통화",
    "은행",
    "지점",
    "계좌",
    "전체",
    "부분",
    "합계",
    "결제",
    "승인",
    "취소",
    "환불",
    "배송",
    "고유",
    "유형",
    "분류",
    "상태",
    "진행",
    "완료",
    "대기",
    "거부",
    "부장",
    "차장",
    "대리",
    "과장",
    "사원",
    "개발자",
    "개발팀",
    "정규직",
    "프리랜서",
    "퍼블리셔",
    "미정",
    "기획",
    "개발",
];

/// Columns whose values commonly look like short Hangul strings but are not
/// person names (positions, departments, categories, organization names, etc.).
const NON_PERSON_NAME_COLUMNS: &[&str] = &[
    "company",
    "school",
    "project",
    "menu",
    "role",
    "department",
    "position",
    "type",
    "degree",
    "category",
    "term",
    "status",
    "title",
    "description",
    "content",
    "address",
    "phone",
    "email",
    "column_name",
    "format",
    "period",
    "technology",
    "major",
    "file_name",
    "budget",
    "receipt",
    "contract",
];

/// A generic `name` column is also ambiguous in these tables. Explicit
/// person-name columns such as `customer_name` remain allowed.
const NON_PERSON_NAME_TABLES: &[&str] = &[
    "contact_groups",
    "contact_tags",
    "menus",
    "roles",
    "boards",
    "synonym_dictionary",
    "form_data",
    "form_columns",
    "form_templates",
    "documents",
    "projects",
    "project_experience",
    "education_history",
    "career_history",
];

fn is_non_person_name_context(ctx: &CellContext) -> bool {
    let column = ctx.column.as_deref().unwrap_or("").to_lowercase();
    if NON_PERSON_NAME_COLUMNS
        .iter()
        .any(|hint| column.contains(hint))
    {
        return true;
    }
    if column == "name" {
        if let Some(table) = ctx.table.as_deref() {
            let table = table.to_lowercase();
            if NON_PERSON_NAME_TABLES.contains(&table.as_str()) {
                return true;
            }
        }
    }
    false
}

fn has_name_label(value: &str) -> bool {
    let lower = value.to_lowercase();
    ["이름:", "성명:", "name:", "full name:", "full_name:"]
        .iter()
        .any(|keyword| lower.contains(keyword))
}

/// Full names: Hangul 2–4 syllables (with blocklist) or Latin "First Last".
/// Shape alone is not enough evidence; require a person-name column or an
/// explicit name label in the value.
pub struct NameDetector;

impl super::Detector for NameDetector {
    fn id(&self) -> &'static str {
        "name"
    }
    fn pii_type(&self) -> PiiType {
        PiiType::FullName
    }
    fn detect(&self, value: &str, ctx: &CellContext) -> Vec<Finding> {
        let context_ok = !is_non_person_name_context(ctx);
        let hinted = context_ok && ctx.column_matches(hint_keywords(PiiType::FullName));
        let trimmed = value.trim();
        let value_hint = has_name_label(trimmed);
        if !context_ok || (!hinted && !value_hint) {
            return Vec::new();
        }
        let mut out = Vec::new();

        // Explicit labels permit recall in free text without accepting every
        // short Hangul string. The boundary prevents `company_name:` from being
        // interpreted as a person-name label.
        if value_hint {
            static LABELLED: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
            let labelled = LABELLED.get_or_init(|| {
                regex::Regex::new(
                    r"(?i)(?:^|[\s,;])(?:이름|성명|name|full[_ ]name)\s*[:：]\s*([가-힣]{2,4}|[A-Z][A-Za-z.'-]{1,20}(?: [A-Z][A-Za-z.'-]{1,20}){1,2})",
                )
                .unwrap()
            });
            if let Some(m) = labelled.captures(value) {
                let name = m.get(1).expect("labelled name capture");
                if !NAME_BLOCKLIST.contains(&name.as_str()) {
                    let is_hangul = name.as_str().chars().all(|c| matches!(c, '가'..='힣'));
                    out.push(mk(
                        PiiType::FullName,
                        if is_hangul { 0.7 } else { 0.65 },
                        if is_hangul {
                            "hangul_name+value_hint"
                        } else {
                            "latin_name+value_hint"
                        },
                        Some((name.start(), name.end())),
                    ));
                    return out;
                }
            }
        }

        static HANGUL: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
        let hangul = HANGUL.get_or_init(|| regex::Regex::new(r"^[가-힣]{2,4}$").unwrap());
        if hangul.is_match(trimmed) && !NAME_BLOCKLIST.contains(&trimmed) {
            let conf = if hinted { 0.85 } else { 0.7 };
            out.push(mk(
                PiiType::FullName,
                conf,
                if hinted {
                    "hangul_name+column_hint"
                } else {
                    "hangul_name+value_hint"
                },
                Some((0, trimmed.len())),
            ));
            return out;
        }

        static LATIN: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
        let latin = LATIN.get_or_init(|| {
            regex::Regex::new(r"^[A-Z][a-zA-Z.'-]{1,20}(?: [A-Z][a-zA-Z.'-]{1,20}){1,2}$").unwrap()
        });
        if latin.is_match(trimmed) {
            let conf = if hinted { 0.75 } else { 0.65 };
            out.push(mk(
                PiiType::FullName,
                conf,
                if hinted {
                    "latin_name+column_hint"
                } else {
                    "latin_name+value_hint"
                },
                Some((0, trimmed.len())),
            ));
        }
        out
    }
}
/// Organization and project name columns are not address evidence by
/// themselves. Explicit address columns and values labelled with an address
/// remain detectable, as do free-text content columns.
fn is_non_address_name_context(ctx: &CellContext) -> bool {
    if ctx.column_matches(hint_keywords(PiiType::StreetAddress)) {
        return false;
    }
    let Some(column) = ctx.column.as_deref() else {
        return false;
    };
    let column = column.to_lowercase();
    [
        "company_name",
        "school_name",
        "project_name",
        "organization_name",
        "organisation_name",
        "vendor_name",
        "supplier_name",
        "department_name",
        "company",
        "school",
        "project",
        "department",
    ]
    .contains(&column.as_str())
}

/// Korean street addresses: region token + road/street name + number, or lot
/// numbers. Component-scored heuristic.
pub struct AddressDetector;

impl super::Detector for AddressDetector {
    fn id(&self) -> &'static str {
        "address"
    }
    fn pii_type(&self) -> PiiType {
        PiiType::StreetAddress
    }
    fn detect(&self, value: &str, ctx: &CellContext) -> Vec<Finding> {
        static REGION: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
        let region = REGION.get_or_init(|| {
            regex::Regex::new(
                r"(서울|부산|대구|인천|광주|대전|울산|세종|경기|강원|충북|충남|전북|전남|경북|경남|제주)",
            )
            .unwrap()
        });
        static ROAD: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
        let road =
            ROAD.get_or_init(|| regex::Regex::new(r"[가-힣0-9]{2,}(로|길)\s?\d{1,4}").unwrap());
        static LOT: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
        let lot = LOT.get_or_init(|| regex::Regex::new(r"[가-힣]+[가-힣0-9]*\s?\d+-?\d+").unwrap());
        static DETAIL: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
        let detail = DETAIL.get_or_init(|| {
            regex::Regex::new(r"(아파트|빌라|연립|오피스텔|동|호|층|번지|길|로)").unwrap()
        });

        let mut score = 0.0f64;
        let mut reasons = Vec::new();
        if region.is_match(value) {
            score += 0.35;
            reasons.push("region");
        }
        if road.is_match(value) {
            score += 0.35;
            reasons.push("road_name+number");
        }
        if lot.is_match(value) {
            score += 0.2;
            reasons.push("lot_number");
        }
        if detail.is_match(value) {
            score += 0.1;
            reasons.push("detail_token");
        }
        let hinted = ctx.column_matches(hint_keywords(PiiType::StreetAddress));
        let lower = value.to_lowercase();
        let value_hint = value.contains("주소")
            || lower.contains("address:")
            || lower.contains("street address");
        if is_non_address_name_context(ctx) && !hinted && !value_hint {
            return Vec::new();
        }
        if hinted {
            score += 0.15;
            reasons.push("column_hint");
        }
        if score < 0.5 {
            return Vec::new();
        }
        let conf = (score.min(0.95) * 100.0).round() / 100.0;
        vec![mk(
            PiiType::StreetAddress,
            conf,
            &reasons.join("+"),
            Some((0, value.len())),
        )]
    }
}
/// Exclude columns whose names describe another kind of date or an IP address.
/// An explicit birth-related column hint always takes precedence.
fn is_non_birth_context(ctx: &CellContext) -> bool {
    let Some(column) = ctx.column.as_deref() else {
        return false;
    };
    if ctx.column_matches(hint_keywords(PiiType::DateOfBirth)) {
        return false;
    }
    let column = column.to_lowercase();
    let non_birth_keywords = [
        "signup",
        "sign_up",
        "created",
        "updated",
        "modified",
        "deleted",
        "expired",
        "expiry",
        "expiration",
        "last_login",
        "login",
    ];
    if non_birth_keywords
        .iter()
        .any(|keyword| column.contains(keyword))
    {
        return true;
    }
    column == "ip" || column.ends_with("_ip") || column.contains("ip_address")
}

/// Dates of birth: full `YYYY-MM-DD` (19xx/20xx), `YY-MM-DD`, or bare 8-digit
/// date-like values. Calendar validity is checked.
pub struct DobDetector;

impl super::Detector for DobDetector {
    fn id(&self) -> &'static str {
        "dob"
    }
    fn pii_type(&self) -> PiiType {
        PiiType::DateOfBirth
    }
    fn detect(&self, value: &str, ctx: &CellContext) -> Vec<Finding> {
        let hinted = ctx.column_matches(hint_keywords(PiiType::DateOfBirth));
        let trimmed = value.trim();
        let lower = trimmed.to_lowercase();
        let value_hint = [
            "생년월일",
            "생년",
            "출생",
            "date of birth",
            "birth date",
            "dob:",
        ]
        .iter()
        .any(|keyword| lower.contains(keyword));
        // A calendar date is not necessarily a birth date. Require an explicit
        // birth column or a birth label in the value; join/upload/grant dates
        // and other ordinary timestamps must not become DOB findings.
        if is_non_birth_context(ctx) || (!hinted && !value_hint) {
            return Vec::new();
        }
        let mut out = Vec::new();

        static FULL: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
        let full = FULL.get_or_init(|| {
            regex::Regex::new(r"(19|20)\d{2}[-./年]?(0[1-9]|1[0-2])[-./月]?(0[1-9]|[12]\d|3[01])")
                .unwrap()
        });
        // Look-around replacement: reject matches adjacent to other digits.
        if let Some(m) = bounded_find(full, trimmed, |c| c.is_ascii_digit()) {
            let digits: String = m.as_str().chars().filter(|c| c.is_ascii_digit()).collect();
            if let Ok((y, mo, d)) = parse_ymd(&digits) {
                if valid_ymd(y, mo, d) && (1900..=2030).contains(&y) {
                    let conf = if hinted { 0.92 } else { 0.8 };
                    out.push(mk(
                        PiiType::DateOfBirth,
                        conf,
                        if hinted {
                            "full_date"
                        } else {
                            "full_date+value_hint"
                        },
                        Some((m.start(), m.end())),
                    ));
                    return out;
                }
            }
        }

        static SHORT: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
        let short = SHORT.get_or_init(|| {
            regex::Regex::new(r"\d{2}[-./](0[1-9]|1[0-2])[-./](0[1-9]|[12]\d|3[01])").unwrap()
        });
        if let Some(m) = bounded_find(short, trimmed, |c| c.is_ascii_digit()) {
            let conf = if hinted { 0.8 } else { 0.55 };
            out.push(mk(
                PiiType::DateOfBirth,
                conf,
                if hinted {
                    "short_date"
                } else {
                    "short_date+value_hint"
                },
                Some((m.start(), m.end())),
            ));
            return out;
        }

        static BARE8: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
        let bare8 = BARE8.get_or_init(|| {
            regex::Regex::new(r"^(19|20)\d{2}(0[1-9]|1[0-2])(0[1-9]|[12]\d|3[01])$").unwrap()
        });
        if bare8.is_match(trimmed) {
            if let Ok((y, mo, d)) = parse_ymd(trimmed) {
                if valid_ymd(y, mo, d) {
                    let conf = if hinted { 0.85 } else { 0.55 };
                    out.push(mk(
                        PiiType::DateOfBirth,
                        conf,
                        if hinted {
                            "bare_ymd"
                        } else {
                            "bare_ymd+value_hint"
                        },
                        Some((0, trimmed.len())),
                    ));
                }
            }
        }
        out
    }
}

fn parse_ymd(digits8: &str) -> anyhow::Result<(i32, u32, u32)> {
    if digits8.len() != 8 {
        anyhow::bail!("expected 8 digits");
    }
    let y: i32 = digits8[0..4].parse()?;
    let mo: u32 = digits8[4..6].parse()?;
    let d: u32 = digits8[6..8].parse()?;
    Ok((y, mo, d))
}

/// Convenience registration list.
pub fn detectors() -> Vec<Box<dyn super::Detector>> {
    vec![
        Box::new(NameDetector),
        Box::new(AddressDetector),
        Box::new(DobDetector),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::Detector;

    #[test]
    fn non_birth_columns_suppress_dob() {
        let detector = DobDetector;
        for (column, value) in [
            ("signup_at", "2024-01-01"),
            ("created_at", "2024-01-01"),
            ("client_ip", "192.168.11.23"),
        ] {
            assert!(
                detector
                    .detect(value, &CellContext::new("t", column))
                    .is_empty(),
                "column={column}"
            );
        }
        assert!(!detector
            .detect("2024-01-01", &CellContext::new("t", "birth_date"))
            .is_empty());
    }

    #[test]
    fn name_requires_person_context() {
        let d = NameDetector;
        for (table, column, value) in [
            ("basic_info", "position", "부장"),
            ("basic_info", "employee_type", "정규직"),
            ("career_history", "company_name", "개발팀"),
            ("projects", "project_name", "개발팀"),
            ("contact_tags", "name", "개발팀"),
        ] {
            assert!(
                d.detect(value, &CellContext::new(table, column)).is_empty(),
                "{table}.{column} must not be a person name"
            );
        }
        assert!(!d
            .detect("홍길동", &CellContext::new("basic_info", "name"))
            .is_empty());
        assert!(d
            .detect("홍길동", &CellContext::new("t", "notes"))
            .is_empty());
        assert!(!d
            .detect("이름: 홍길동", &CellContext::new("t", "notes"))
            .is_empty());
        assert!(d
            .detect("company_name: 개발팀", &CellContext::new("t", "notes"))
            .is_empty());
    }

    #[test]
    fn non_address_name_columns_are_not_addresses() {
        let d = AddressDetector;
        let value = "서울 강남구 아파트 123-45";
        for (table, column) in [
            ("career_history", "company_name"),
            ("education_history", "school_name"),
            ("project_experience", "project_name"),
            ("projects", "department_name"),
        ] {
            assert!(
                d.detect(value, &CellContext::new(table, column)).is_empty(),
                "{table}.{column} must not be an address"
            );
        }
        assert!(!d
            .detect(value, &CellContext::new("t", "address"))
            .is_empty());
        assert!(!d
            .detect(value, &CellContext::new("t", "content"))
            .is_empty());
        assert!(!d
            .detect(
                "회사 주소: 서울 강남구 아파트 123-45",
                &CellContext::new("t", "company_name")
            )
            .is_empty());
    }

    #[test]
    fn ordinary_dates_are_not_birth_dates() {
        let d = DobDetector;
        for column in ["join_date", "upload_date", "granted_date", "notes"] {
            assert!(
                d.detect("2024-01-01", &CellContext::new("t", column))
                    .is_empty(),
                "column={column}"
            );
        }
        assert!(!d
            .detect("생년월일: 1990-01-01", &CellContext::new("t", "notes"))
            .is_empty());
    }
}
