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
    "카드", "주소", "전화", "이메일", "성별", "직업", "회사", "상품", "금액", "수량", "날짜",
    "시간", "가격", "번호", "이름", "주소지", "지역", "국가", "통화", "은행", "지점", "계좌",
    "전체", "부분", "합계", "결제", "승인", "취소", "환불", "배송", "고유", "유형", "분류",
    "상태", "진행", "완료", "대기", "거부",
];

/// Full names: Hangul 2–4 syllables (with blocklist) or Latin "First Last".
/// Inherently fuzzy → strongest with a name-like column hint.
pub struct NameDetector;

impl super::Detector for NameDetector {
    fn id(&self) -> &'static str {
        "name"
    }
    fn pii_type(&self) -> PiiType {
        PiiType::FullName
    }
    fn detect(&self, value: &str, ctx: &CellContext) -> Vec<Finding> {
        let hinted = ctx.column_matches(hint_keywords(PiiType::FullName));
        let trimmed = value.trim();
        let mut out = Vec::new();

        static HANGUL: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
        let hangul = HANGUL.get_or_init(|| regex::Regex::new(r"^[가-힣]{2,4}$").unwrap());
        if hangul.is_match(trimmed) && !NAME_BLOCKLIST.contains(&trimmed) {
            let conf = if hinted { 0.85 } else { 0.5 };
            out.push(mk(
                PiiType::FullName,
                conf,
                if hinted {
                    "hangul_name+column_hint"
                } else {
                    "hangul_name_shape"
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
            let conf = if hinted { 0.75 } else { 0.4 };
            out.push(mk(
                PiiType::FullName,
                conf,
                if hinted {
                    "latin_name+column_hint"
                } else {
                    "latin_name_shape"
                },
                Some((0, trimmed.len())),
            ));
        }
        out
    }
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
        let lot =
            LOT.get_or_init(|| regex::Regex::new(r"[가-힣]+[가-힣0-9]*\s?\d+-?\d+").unwrap());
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
        let mut out = Vec::new();

        static FULL: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
        let full = FULL.get_or_init(|| {
            regex::Regex::new(
                r"(19|20)\d{2}[-./年]?(0[1-9]|1[0-2])[-./月]?(0[1-9]|[12]\d|3[01])",
            )
            .unwrap()
        });
        // Look-around replacement: reject matches adjacent to other digits.
        if let Some(m) = bounded_find(full, trimmed, |c| c.is_ascii_digit()) {
            let digits: String = m
                .as_str()
                .chars()
                .filter(|c| c.is_ascii_digit())
                .collect();
            if let Ok((y, mo, d)) = parse_ymd(&digits) {
                if valid_ymd(y, mo, d) && (1900..=2030).contains(&y) {
                    let conf = if hinted { 0.92 } else { 0.8 };
                    out.push(mk(
                        PiiType::DateOfBirth,
                        conf,
                        "full_date",
                        Some((m.start(), m.end())),
                    ));
                    return out;
                }
            }
        }

        static SHORT: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
        let short = SHORT.get_or_init(|| {
            regex::Regex::new(
                r"\d{2}[-./](0[1-9]|1[0-2])[-./](0[1-9]|[12]\d|3[01])",
            )
            .unwrap()
        });
        if let Some(m) = bounded_find(short, trimmed, |c| c.is_ascii_digit()) {
            let conf = if hinted { 0.8 } else { 0.55 };
            out.push(mk(
                PiiType::DateOfBirth,
                conf,
                "short_date",
                Some((m.start(), m.end())),
            ));
            return out;
        }

        static BARE8: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
        let bare8 = BARE8.get_or_init(|| {
            regex::Regex::new(
                r"^(19|20)\d{2}(0[1-9]|1[0-2])(0[1-9]|[12]\d|3[01])$",
            )
            .unwrap()
        });
        if bare8.is_match(trimmed) {
            if let Ok((y, mo, d)) = parse_ymd(trimmed) {
                if valid_ymd(y, mo, d) {
                    let conf = if hinted { 0.85 } else { 0.55 };
                    out.push(mk(
                        PiiType::DateOfBirth,
                        conf,
                        "bare_ymd",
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