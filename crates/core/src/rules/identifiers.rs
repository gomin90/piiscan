//! Additional identifier detectors: Korean health insurance numbers, IP/MAC
//! addresses, and UUIDs. These are deterministic, offline rule checks.
use super::checksums::bounded_find_iter;
use super::types::{hint_keywords, CellContext, Finding, PiiType, VerdictSource};
use std::net::{Ipv4Addr, Ipv6Addr};
use std::str::FromStr;
use std::sync::OnceLock;

fn mk(pii: PiiType, confidence: f64, detail: &str, span: Option<(usize, usize)>) -> Finding {
    Finding {
        pii_type: pii,
        confidence,
        source: VerdictSource::Rule,
        detail: detail.to_string(),
        span,
    }
}

/// Korean national health insurance number. The dashed NHI shape is specific
/// enough to detect without a column hint. Bare 12/13-digit values are
/// ambiguous with RRN/foreigner/account identifiers, so they require an
/// insurance-related column hint. No checksum is assumed for this type.
pub struct InsuranceNoDetector;

impl super::Detector for InsuranceNoDetector {
    fn id(&self) -> &'static str {
        "kr_health_insurance"
    }

    fn pii_type(&self) -> PiiType {
        PiiType::InsuranceNo
    }

    fn detect(&self, value: &str, ctx: &CellContext) -> Vec<Finding> {
        static DASH: OnceLock<regex::Regex> = OnceLock::new();
        static GROUPED: OnceLock<regex::Regex> = OnceLock::new();
        static BARE: OnceLock<regex::Regex> = OnceLock::new();
        static MASKED: OnceLock<regex::Regex> = OnceLock::new();
        let dash = DASH.get_or_init(|| regex::Regex::new(r"[0-9]{2}-[0-9]{6}-[0-9]{4}").unwrap());
        let grouped = GROUPED.get_or_init(|| regex::Regex::new(r"[0-9]{6}-[0-9]{7}").unwrap());
        let bare = BARE.get_or_init(|| regex::Regex::new(r"[0-9]{12,13}").unwrap());
        let masked = MASKED.get_or_init(|| {
            regex::Regex::new(r"[0-9]{2}-[0-9]{6}-[*＊]{4}|[0-9]{2}-[*＊]{6}-[0-9]{4}").unwrap()
        });
        let hinted = ctx.column_matches(hint_keywords(PiiType::InsuranceNo));
        let bad_neighbour = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | ':');
        let mut out = Vec::new();

        // Legacy NHI form: NN-NNNNNN-NNNN (12 digits with two separators).
        for m in bounded_find_iter(dash, value, bad_neighbour) {
            out.push(mk(
                PiiType::InsuranceNo,
                if hinted { 0.85 } else { 0.7 },
                if hinted {
                    "nhi_dash+insurance_column_hint"
                } else {
                    "nhi_dash_shape"
                },
                Some((m.start(), m.end())),
            ));
        }

        // A 6+7 digit grouped form shares the RRN shape; require context.
        if hinted {
            for m in bounded_find_iter(grouped, value, bad_neighbour) {
                out.push(mk(
                    PiiType::InsuranceNo,
                    0.7,
                    "grouped_6_7+insurance_column_hint",
                    Some((m.start(), m.end())),
                ));
            }
            // Bare 12/13-digit values are intentionally hint-gated.
            for m in bounded_find_iter(bare, value, bad_neighbour) {
                out.push(mk(
                    PiiType::InsuranceNo,
                    0.65,
                    "bare_12_13+insurance_column_hint",
                    Some((m.start(), m.end())),
                ));
            }
        }

        // Preserve the legacy masked NHI forms as review-grade evidence.
        for m in bounded_find_iter(masked, value, bad_neighbour) {
            out.push(mk(
                PiiType::InsuranceNo,
                if hinted { 0.75 } else { 0.65 },
                "masked_nhi_shape",
                Some((m.start(), m.end())),
            ));
        }
        out
    }
}

fn is_eui64_colon_shape(text: &str) -> bool {
    let groups: Vec<&str> = text.split(':').collect();
    groups.len() == 8
        && groups
            .iter()
            .all(|group| group.len() == 2 && group.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// Keep an IPv4 match from being a suffix of an IPv6 address, while allowing
/// the common `IP:port` form. Other neighbouring digits/dots/alphanumerics are
/// already rejected by `bounded_find_iter`.
fn ipv4_neighbour_ok(value: &str, m: &regex::Match<'_>) -> bool {
    let before = value[..m.start()].chars().next_back();
    let after = value[m.end()..].chars().next();
    if before == Some(':') && value[..m.start()].contains("::") {
        return false;
    }
    if after == Some(':') {
        let rest = &value[m.end() + 1..];
        let port_len = rest.bytes().take_while(|b| b.is_ascii_digit()).count();
        if port_len == 0 || port_len > 5 {
            return false;
        }
        if rest[port_len..]
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric() || c == ':' || c == '.')
        {
            return false;
        }
    }
    true
}

/// IPv4/IPv6 detection uses the standard library parsers rather than accepting
/// any dot/colon-shaped string. Format-only technical identifiers stay at
/// review grade because an IP address is not automatically personal data.
pub struct IpAddressDetector;

impl super::Detector for IpAddressDetector {
    fn id(&self) -> &'static str {
        "ip_address"
    }

    fn pii_type(&self) -> PiiType {
        PiiType::IpAddress
    }

    fn detect(&self, value: &str, ctx: &CellContext) -> Vec<Finding> {
        static IPV4: OnceLock<regex::Regex> = OnceLock::new();
        static IPV6: OnceLock<regex::Regex> = OnceLock::new();
        let ipv4 =
            IPV4.get_or_init(|| regex::Regex::new(r"(?:[0-9]{1,3}\.){3}[0-9]{1,3}").unwrap());
        let ipv6 = IPV6.get_or_init(|| regex::Regex::new(r"[0-9A-Fa-f:]*:[0-9A-Fa-f:.]*").unwrap());
        let hinted = ctx.column_matches(hint_keywords(PiiType::IpAddress));
        let mut out = Vec::new();

        for m in bounded_find_iter(ipv4, value, |c| c.is_ascii_alphanumeric() || c == '.') {
            if !ipv4_neighbour_ok(value, &m) || Ipv4Addr::from_str(m.as_str()).is_err() {
                continue;
            }
            let base: f64 = 0.8;
            out.push(mk(
                PiiType::IpAddress,
                if hinted {
                    (base + 0.05).min(0.95)
                } else {
                    base
                },
                if hinted {
                    "ipv4_valid+column_hint"
                } else {
                    "ipv4_valid"
                },
                Some((m.start(), m.end())),
            ));
        }

        for m in bounded_find_iter(ipv6, value, |c| {
            c.is_ascii_alphanumeric() || c == ':' || c == '.'
        }) {
            if is_eui64_colon_shape(m.as_str()) || Ipv6Addr::from_str(m.as_str()).is_err() {
                continue;
            }
            let base: f64 = 0.7;
            out.push(mk(
                PiiType::IpAddress,
                if hinted {
                    (base + 0.05).min(0.95)
                } else {
                    base
                },
                if hinted {
                    "ipv6_valid+column_hint"
                } else {
                    "ipv6_valid"
                },
                Some((m.start(), m.end())),
            ));
        }
        out
    }
}

fn mac_hex_ok(text: &str) -> bool {
    let hex: String = text.chars().filter(|c| c.is_ascii_hexdigit()).collect();
    !hex.is_empty()
        && !hex.bytes().all(|b| b == b'0')
        && !hex.bytes().all(|b| b == b'f' || b == b'F')
}

/// MAC address detector for 48-bit colon/hyphen, dotted Cisco, and 64-bit
/// EUI-64 forms. All-zero and broadcast addresses are not device identifiers.
pub struct MacAddressDetector;

impl super::Detector for MacAddressDetector {
    fn id(&self) -> &'static str {
        "mac_address"
    }

    fn pii_type(&self) -> PiiType {
        PiiType::MacAddress
    }

    fn detect(&self, value: &str, ctx: &CellContext) -> Vec<Finding> {
        static SEPARATED: OnceLock<regex::Regex> = OnceLock::new();
        static DOTTED: OnceLock<regex::Regex> = OnceLock::new();
        let separated = SEPARATED.get_or_init(|| {
            regex::Regex::new(r"[0-9A-Fa-f]{2}(?:[-:][0-9A-Fa-f]{2}){5}(?:[-:][0-9A-Fa-f]{2}){0,2}")
                .unwrap()
        });
        let dotted = DOTTED
            .get_or_init(|| regex::Regex::new(r"[0-9A-Fa-f]{4}(?:\.[0-9A-Fa-f]{4}){2}").unwrap());
        let hinted = ctx.column_matches(hint_keywords(PiiType::MacAddress));
        let bad_neighbour = |c: char| c.is_ascii_alphanumeric() || c == ':' || c == '-' || c == '.';
        let mut out = Vec::new();

        for m in bounded_find_iter(separated, value, bad_neighbour) {
            let text = m.as_str();
            let groups: Vec<&str> = text.split([':', '-']).collect();
            if !matches!(groups.len(), 6 | 8) {
                continue;
            }
            let separator = text.chars().find(|c| *c == ':' || *c == '-').unwrap();
            if text
                .chars()
                .any(|c| (c == ':' || c == '-') && c != separator)
            {
                continue;
            }
            if !mac_hex_ok(text) {
                continue;
            }
            out.push(mk(
                PiiType::MacAddress,
                if hinted { 0.85 } else { 0.8 },
                if groups.len() == 6 {
                    "mac48_valid"
                } else {
                    "mac64_valid"
                },
                Some((m.start(), m.end())),
            ));
        }

        for m in bounded_find_iter(dotted, value, bad_neighbour) {
            if !mac_hex_ok(m.as_str()) {
                continue;
            }
            out.push(mk(
                PiiType::MacAddress,
                if hinted { 0.85 } else { 0.8 },
                "mac48_dotted_valid",
                Some((m.start(), m.end())),
            ));
        }
        out
    }
}

/// Canonical UUID/GUID detector. Parsing rejects malformed hex groups and the
/// nil UUID is not treated as a unique identifier.
pub struct UuidDetector;

impl super::Detector for UuidDetector {
    fn id(&self) -> &'static str {
        "uuid"
    }

    fn pii_type(&self) -> PiiType {
        PiiType::Uuid
    }

    fn detect(&self, value: &str, ctx: &CellContext) -> Vec<Finding> {
        static UUID: OnceLock<regex::Regex> = OnceLock::new();
        let uuid_re = UUID.get_or_init(|| {
            regex::Regex::new(
                r"[0-9A-Fa-f]{8}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{12}",
            )
            .unwrap()
        });
        let hinted = ctx.column_matches(hint_keywords(PiiType::Uuid));
        let mut out = Vec::new();
        for m in bounded_find_iter(uuid_re, value, |c| c.is_ascii_alphanumeric() || c == '-') {
            let Ok(parsed) = uuid::Uuid::parse_str(m.as_str()) else {
                continue;
            };
            if parsed.is_nil() {
                continue;
            }
            out.push(mk(
                PiiType::Uuid,
                if hinted { 0.85 } else { 0.8 },
                if hinted {
                    "uuid_parse_ok+column_hint"
                } else {
                    "uuid_parse_ok"
                },
                Some((m.start(), m.end())),
            ));
        }
        out
    }
}

pub fn detectors() -> Vec<Box<dyn super::Detector>> {
    vec![
        Box::new(InsuranceNoDetector),
        Box::new(IpAddressDetector),
        Box::new(MacAddressDetector),
        Box::new(UuidDetector),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::Detector;

    #[test]
    fn insurance_shapes_and_hint_gate() {
        let detector = InsuranceNoDetector;
        let dashed = detector.detect("12-345678-9012", &CellContext::default());
        assert_eq!(dashed.len(), 1);
        assert_eq!(dashed[0].pii_type, PiiType::InsuranceNo);

        let bare = "730520654321";
        assert!(detector
            .detect(bare, &CellContext::new("t", "member_no"))
            .is_empty());
        let hinted = detector.detect(bare, &CellContext::new("t", "insurance_no"));
        assert_eq!(hinted.len(), 1);
        assert!(hinted[0].confidence >= 0.5);
        let bare13 = detector.detect("8001011234560", &CellContext::new("t", "insurance_no"));
        assert_eq!(
            bare13.len(),
            1,
            "bare 13-digit value must not duplicate grouped match"
        );
        assert!(detector
            .detect("730520654321.0", &CellContext::new("t", "insurance_no"))
            .is_empty());

        let grouped = detector.detect("730520-6543210", &CellContext::new("t", "보험번호"));
        assert_eq!(grouped.len(), 1);
        let masked = detector.detect("12-345678-****", &CellContext::default());
        assert_eq!(masked.len(), 1);
    }

    #[test]
    fn ip_parser_accepts_valid_and_rejects_invalid() {
        let detector = IpAddressDetector;
        for value in ["192.168.0.23", "255.255.255.255", "2001:db8::1", "::1"] {
            let findings = detector.detect(value, &CellContext::default());
            assert!(!findings.is_empty(), "valid IP missed: {value}");
            assert!(findings.iter().all(|f| f.pii_type == PiiType::IpAddress));
        }
        for value in ["999.1.1.1", "1.2.3.4.5", "2001:db8:::1", "12:34:56"] {
            assert!(
                detector.detect(value, &CellContext::default()).is_empty(),
                "invalid IP accepted: {value}"
            );
        }
        assert_eq!(
            detector
                .detect("192.168.0.1:8080", &CellContext::default())
                .len(),
            1
        );
        let embedded = detector.detect("client=192.168.0.23", &CellContext::default());
        assert_eq!(embedded.len(), 1);
        assert_eq!(embedded[0].span, Some((7, 19)));
        // EUI-64 is also syntactically valid IPv6; the engine gives MAC the
        // more specific verdict, and the standalone IP detector must not
        // claim it either.
        assert!(detector
            .detect("01:23:45:67:89:ab:cd:ef", &CellContext::default())
            .is_empty());
    }

    #[test]
    fn mac_forms_and_invalid_values() {
        let detector = MacAddressDetector;
        for value in [
            "01:23:45:67:89:ab",
            "01-23-45-67-89-ab",
            "0123.4567.89ab",
            "01:23:45:67:89:ab:cd:ef",
        ] {
            let findings = detector.detect(value, &CellContext::default());
            assert_eq!(findings.len(), 1, "valid MAC missed: {value}");
        }
        for value in [
            "00:00:00:00:00:00",
            "ff:ff:ff:ff:ff:ff",
            "01:23-45:67:89:ab",
            "01:23:45:67:89:zz",
        ] {
            assert!(
                detector.detect(value, &CellContext::default()).is_empty(),
                "invalid MAC accepted: {value}"
            );
        }
    }

    #[test]
    fn uuid_parse_and_nil_exclusion() {
        let detector = UuidDetector;
        let value = "123e4567-e89b-12d3-a456-426614174000";
        let findings = detector.detect(value, &CellContext::new("t", "uuid"));
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].pii_type, PiiType::Uuid);
        assert!(
            detector
                .detect(
                    "123E4567-E89B-12D3-A456-426614174000",
                    &CellContext::default()
                )
                .len()
                == 1
        );
        assert!(detector
            .detect(
                "00000000-0000-0000-0000-000000000000",
                &CellContext::default()
            )
            .is_empty());
        assert!(detector
            .detect("123e4567-e89b-12d3-a456", &CellContext::default())
            .is_empty());
    }

    #[test]
    fn short_network_hints_do_not_match_inside_words() {
        assert!(
            CellContext::new("t", "client_ip").column_matches(hint_keywords(PiiType::IpAddress))
        );
        assert!(!CellContext::new("t", "script").column_matches(hint_keywords(PiiType::IpAddress)));
        assert!(
            !CellContext::new("t", "machine").column_matches(hint_keywords(PiiType::MacAddress))
        );
    }
}
