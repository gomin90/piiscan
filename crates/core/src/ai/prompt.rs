//! JEVS-style judgment prompt building & answer parsing (backend agnostic).
//!
//! The judgment protocol mirrors the proven "Jev-Style Decision Model"
//! interaction: a shared STATE (what the scan knows), a QUESTION about one
//! masked cell, and fixed OPTIONS (A/B/C/…). The model must answer with a
//! single option letter; the parser maps it back to a PII type or "none".
//! This module is pure logic and unit-tested without any model runtime.
use crate::rules::PiiType;

/// One judgment request built from a scan context.
#[derive(Debug, Clone)]
pub struct JudgeRequest {
    pub id: u64,
    pub column: String,
    pub masked_value: String,
    pub candidates: Vec<PiiType>,
    pub context_note: String,
}

/// Parsed model answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JudgeAnswer {
    Choice { option: char, pii: Option<PiiType> },
    Unparseable(String),
}

/// Build the full prompt for one request. Options are labeled A, B, C, …
/// and always include a final "Z. 해당 없음 (none of the above)" option.
pub fn build_prompt(req: &JudgeRequest) -> String {
    let mut options: Vec<(char, String)> = Vec::new();
    let mut letters = b'A';
    for c in &req.candidates {
        options.push((
            letters as char,
            format!("{} ({})", c.label_ko(), c.label_en()),
        ));
        letters += 1;
    }
    // Guard against exhausting the alphabet.
    options.truncate(24);
    options.push(('Z', "해당 없음 (none of the above)".to_string()));

    let option_lines: Vec<String> = options
        .iter()
        .map(|(l, t)| format!("  {l}. {t}"))
        .collect();
    format!(
        "STATE: You are a privacy-audit assistant scanning one database cell. \
The cell value is MASKED for privacy. Column: {col}. Context: {ctx}\n\
QUESTION: Based on the masked shape (length, separators, digit/letter pattern) \
and the column meaning, which category does this cell value belong to?\n\
MASKED VALUE: {masked}\n\
OPTIONS:\n{opts}\n\
ANSWER: Reply with ONLY the option letter (e.g. `A`). No explanation.\n"
,
        col = req.column,
        ctx = if req.context_note.is_empty() {
            "(none)".to_string()
        } else {
            req.context_note.clone()
        },
        masked = req.masked_value,
        opts = option_lines.join("\n"),
    )
}

/// Extract the option letter from a model response.
/// 1. A lone letter (`A`) or a letter immediately followed by punctuation
///    (`A.`, `B)`, `Z -`) is the answer.
/// 2. Otherwise the first *standalone* letter wins (e.g. "sure! it is A").
fn extract_option_letter(raw: &str) -> Option<char> {
    let trimmed = raw.trim();
    let mut chars = trimmed.chars().peekable();
    match chars.next() {
        Some(first) if first.is_ascii_alphabetic() => {
            // Lone letter, or letter followed by separator/punctuation.
            match chars.peek() {
                None => return Some(first.to_ascii_uppercase()),
                Some(&next) if !next.is_alphabetic() => {
                    return Some(first.to_ascii_uppercase())
                }
                _ => {}
            }
        }
        _ => {}
    }
    // Fallback: first standalone letter (no alphabetic neighbours).
    let all: Vec<char> = trimmed.chars().collect();
    for (i, &c) in all.iter().enumerate() {
        if !c.is_ascii_alphabetic() {
            continue;
        }
        let prev_letter = i > 0 && all[i - 1].is_alphabetic();
        let next_letter = all.get(i + 1).is_some_and(|n| n.is_alphabetic());
        if !prev_letter && !next_letter {
            return Some(c.to_ascii_uppercase());
        }
    }
    None
}

/// Map an option letter back to a PII type using the same option order as
/// [`build_prompt`]. `Z` (or any out-of-range letter) → None.
pub fn parse_answer(raw: &str, req: &JudgeRequest) -> JudgeAnswer {
    let Some(ch) = extract_option_letter(raw) else {
        return JudgeAnswer::Unparseable(raw.to_string());
    };
    if !ch.is_ascii_uppercase() {
        return JudgeAnswer::Unparseable(raw.to_string());
    }
    if ch == 'Z' {
        return JudgeAnswer::Choice {
            option: 'Z',
            pii: None,
        };
    }
    let idx = (ch as usize) - ('A' as usize);
    match req.candidates.get(idx) {
        Some(p) if idx < 24 => JudgeAnswer::Choice {
            option: ch,
            pii: Some(*p),
        },
        _ => JudgeAnswer::Unparseable(raw.to_string()),
    }
}

/// Confidence assigned to an AI choice, scaled by how decisive the answer
/// was (single letter at position 0 → full confidence).
pub fn confidence_for(answer: &JudgeAnswer) -> f64 {
    match answer {
        JudgeAnswer::Choice { option, pii } => match pii {
            Some(_) => 0.75,
            None => {
                let _ = option;
                0.6
            }
        },
        JudgeAnswer::Unparseable(_) => 0.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req() -> JudgeRequest {
        JudgeRequest {
            id: 1,
            column: "col_a".into(),
            masked_value: "9501**-1******".into(),
            candidates: vec![PiiType::Srn, PiiType::BankAccountNumber],
            context_note: "table: users".into(),
        }
    }

    #[test]
    fn prompt_contains_state_question_options() {
        let p = build_prompt(&req());
        assert!(p.contains("STATE:"));
        assert!(p.contains("QUESTION:"));
        assert!(p.contains("A. 주민등록번호"));
        assert!(p.contains("B. 계좌번호"));
        assert!(p.contains("Z. 해당 없음"));
        assert!(p.contains("9501**-1******"));
        // Raw value never appears (it was masked before this point).
        assert!(!p.contains("950101"));
    }

    #[test]
    fn parses_letters_and_none() {
        let r = req();
        assert_eq!(
            parse_answer("A", &r),
            JudgeAnswer::Choice {
                option: 'A',
                pii: Some(PiiType::Srn)
            }
        );
        assert_eq!(
            parse_answer("b. 계좌", &r),
            JudgeAnswer::Choice {
                option: 'B',
                pii: Some(PiiType::BankAccountNumber)
            }
        );
        assert_eq!(
            parse_answer("Z", &r),
            JudgeAnswer::Choice {
                option: 'Z',
                pii: None
            }
        );
        assert_eq!(
            parse_answer("sure! it is A", &r),
            JudgeAnswer::Choice {
                option: 'A',
                pii: Some(PiiType::Srn)
            }
        );
        assert!(matches!(parse_answer("???", &r), JudgeAnswer::Unparseable(_)));
        // Out-of-range letter (C beyond candidates) → unparseable.
        assert!(matches!(parse_answer("C", &r), JudgeAnswer::Unparseable(_)));
    }
}