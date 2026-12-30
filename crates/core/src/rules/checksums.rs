//! Checksum & validity helpers for well-documented public algorithms.
use chrono::NaiveDate;

/// Luhn mod-10 check (credit cards, IMEI). Returns false for non-digit input.
pub fn luhn_ok(digits: &str) -> bool {
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    let mut sum = 0u32;
    let mut alt = false;
    for b in digits.bytes().rev() {
        let mut d = (b - b'0') as u32;
        if alt {
            d *= 2;
            if d > 9 {
                d -= 9;
            }
        }
        sum += d;
        alt = !alt;
    }
    sum.is_multiple_of(10)
}

/// Korean resident-registration-number check digit.
///
/// Standard algorithm: weights `[2,3,4,5,6,7,8,9,2,3,4,5]` over the first 12
/// digits, `check = (11 - sum % 11) % 10`. When the remainder is 0 the two
/// published conventions disagree (`1` vs `0`); both are accepted so recall
/// is not lost. `first12` must be exactly 12 ASCII digits.
pub fn rrn_check_ok(first12: &str, check_digit: u8) -> bool {
    if first12.len() != 12 || !first12.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    const W: [u32; 12] = [2, 3, 4, 5, 6, 7, 8, 9, 2, 3, 4, 5];
    let sum: u32 = first12
        .bytes()
        .enumerate()
        .map(|(i, b)| W[i] * (b - b'0') as u32)
        .sum();
    let r = sum % 11;
    let c1 = (11 - r) % 10;
    let c2 = if r == 0 { 0 } else { c1 };
    check_digit == c1 as u8 || check_digit == c2 as u8
}

/// `yymmdd` plausibility: month 1..=12, day 1..=31 (calendar-exact check is
/// done by [`valid_ymd`] when the century is known).
pub fn yymmdd_plausible(s: &str) -> bool {
    if s.len() != 6 || !s.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    let mm: u32 = s[2..4].parse().unwrap_or(0);
    let dd: u32 = s[4..6].parse().unwrap_or(0);
    (1..=12).contains(&mm) && (1..=31).contains(&dd)
}

pub fn valid_ymd(y: i32, m: u32, d: u32) -> bool {
    NaiveDate::from_ymd_opt(y, m, d).is_some()
}

/// Card network prefix → confidence hint (0.7 when unknown network).
pub fn card_prefix_confidence(digits: &str) -> f64 {
    let d = digits.to_ascii_lowercase();
    if d.starts_with('4') {
        return 0.97; // Visa
    }
    if d.len() >= 2 {
        let p2: u32 = d[..2].parse().unwrap_or(0);
        if (51..=55).contains(&p2) {
            return 0.97; // Mastercard
        }
    }
    if d.len() >= 4 {
        let p4: u32 = d[..4].parse().unwrap_or(0);
        if (2221..=2720).contains(&p4) {
            return 0.97; // Mastercard 2-series
        }
    }
    if d.starts_with("34") || d.starts_with("37") {
        return 0.97; // American Express
    }
    if d.starts_with("35") {
        return 0.95; // JCB
    }
    if d.starts_with("6011") || d.starts_with("65") {
        return 0.95; // Discover
    }
    if d.starts_with('9') || d.starts_with("81") {
        return 0.8; // China UnionPay & family
    }
    0.7
}

/// US SSN area/group/serial validity rules (post-2011 SSN program).
pub fn ssn_plausible(digits9: &str) -> bool {
    if digits9.len() != 9 || !digits9.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    let area: u32 = digits9[0..3].parse().unwrap_or(0);
    let group: u32 = digits9[3..5].parse().unwrap_or(0);
    let serial: u32 = digits9[5..9].parse().unwrap_or(0);
    area != 0 && area != 666 && area < 900 && group != 0 && serial != 0
}

/// Keep only ASCII digits.
pub fn digits_only(s: &str) -> String {
    s.chars().filter(|c| c.is_ascii_digit()).collect()
}

/// Shannon entropy in bits per character (for secret/credential detection).
pub fn shannon_entropy(s: &str) -> f64 {
    if s.is_empty() {
        return 0.0;
    }
    use std::collections::HashMap;
    let mut counts: HashMap<char, usize> = HashMap::new();
    for c in s.chars() {
        *counts.entry(c).or_insert(0) += 1;
    }
    let n = s.chars().count() as f64;
    // sum(p * log2 p) is <= 0; negate once (a second negation here would
    // flip the sign back and invert the ordering).
    -counts
        .values()
        .map(|&f| {
            let p = f as f64 / n;
            p * p.log2()
        })
        .sum::<f64>()
}

/// The `regex` crate does not support look-around. These helpers replace
/// `(?<!X)pat(?!X)` patterns: a match is kept only when neither neighbour
/// character of the match satisfies `bad`.
pub fn neighbour_ok(hay: &str, m: &regex::Match, bad: impl Fn(char) -> bool) -> bool {
    let before_bad = hay[..m.start()].chars().next_back().is_some_and(&bad);
    let after_bad = hay[m.end()..].chars().next().is_some_and(bad);
    !before_bad && !after_bad
}

/// `find_iter` with neighbour filtering (look-around replacement). Returns
/// a Vec (matches borrow `hay`) to keep the lifetime story simple.
pub fn bounded_find_iter<'t, F>(re: &regex::Regex, hay: &'t str, bad: F) -> Vec<regex::Match<'t>>
where
    F: Fn(char) -> bool + Copy,
{
    re.find_iter(hay)
        .filter(|m| neighbour_ok(hay, m, bad))
        .collect()
}

/// `find` with neighbour filtering (look-around replacement).
pub fn bounded_find<'t, F>(re: &regex::Regex, hay: &'t str, bad: F) -> Option<regex::Match<'t>>
where
    F: Fn(char) -> bool + Copy,
{
    re.find_iter(hay).find(|m| neighbour_ok(hay, m, bad))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn luhn_vectors() {
        assert!(luhn_ok("4111111111111111")); // classic Visa test number
        assert!(luhn_ok("79927398713")); // Wikipedia Luhn example
        assert!(!luhn_ok("4111111111111112"));
        assert!(!luhn_ok("abc"));
        assert!(!luhn_ok(""));
    }

    #[test]
    fn rrn_check_digit() {
        // Build a valid RRN with the standard algorithm and verify round-trip.
        let first12 = "800101123456";
        const W: [u32; 12] = [2, 3, 4, 5, 6, 7, 8, 9, 2, 3, 4, 5];
        let sum: u32 = first12
            .bytes()
            .enumerate()
            .map(|(i, b)| W[i] * (b - b'0') as u32)
            .sum();
        let r = sum % 11;
        let c = (11 - r) % 10;
        assert!(rrn_check_ok(first12, c as u8));
        assert!(!rrn_check_ok(first12, ((c + 1) % 10) as u8));
        assert!(!rrn_check_ok("12345", 3));
    }

    #[test]
    fn yymmdd() {
        assert!(yymmdd_plausible("800101"));
        assert!(!yymmdd_plausible("801301")); // month 13
        assert!(!yymmdd_plausible("800132")); // day 32
        assert!(!yymmdd_plausible("80010"));
    }

    #[test]
    fn ssn_rules() {
        assert!(ssn_plausible("123456789"));
        assert!(!ssn_plausible("000456789"));
        assert!(!ssn_plausible("666456789"));
        assert!(!ssn_plausible("945678999")); // area >= 900 invalid since 2011
        assert!(!ssn_plausible("123006789")); // group 00
    }

    #[test]
    fn card_prefixes() {
        assert_eq!(card_prefix_confidence("4111111111111111"), 0.97);
        assert_eq!(card_prefix_confidence("5111111111111111"), 0.97);
        assert_eq!(card_prefix_confidence("2221000000000000"), 0.97);
        assert_eq!(card_prefix_confidence("2720000000000000"), 0.97);
        assert_eq!(card_prefix_confidence("2721000000000000"), 0.7);
    }

    #[test]
    fn entropy_orders() {
        assert!(shannon_entropy("aaaaaaaa") < shannon_entropy("a1b2C3#d"));
        assert!(shannon_entropy("aaaaaaaa") < 1.0);
        assert!(shannon_entropy("a1b2C3#dXy9!") > 3.0);
    }
}
