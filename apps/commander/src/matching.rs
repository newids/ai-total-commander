//! Filters and search scores (match.ts).
use regex::{Regex, RegexBuilder, escape};

use crate::paths::nfc;

const INITIALS: &str = "ㄱㄲㄴㄷㄸㄹㅁㅂㅃㅅㅆㅇㅈㅉㅊㅋㅌㅍㅎ";
/// Final consonants, split into [what stays, initial of the next syllable].
const FINALS: [&str; 28] = [
    "", "ㄱ", "ㄲ", "ㄱㅅ", "ㄴ", "ㄴㅈ", "ㄴㅎ", "ㄷ", "ㄹ", "ㄹㄱ", "ㄹㅁ", "ㄹㅂ", "ㄹㅅ", "ㄹㅌ", "ㄹㅍ",
    "ㄹㅎ", "ㅁ", "ㅂ", "ㅂㅅ", "ㅅ", "ㅆ", "ㅇ", "ㅈ", "ㅊ", "ㅋ", "ㅌ", "ㅍ", "ㅎ",
];
const FIRST: u32 = 0xac00;

fn syllable(code: u32) -> char {
    char::from_u32(code).unwrap_or('\u{fffd}')
}

/// The consonant itself or any syllable that starts with it.
fn starting_with(initial: char) -> Option<String> {
    let i = INITIALS.chars().position(|c| c == initial)? as u32;
    let start = FIRST + i * 588;
    Some(format!("[{initial}{}-{}]", syllable(start), syllable(start + 587)))
}

fn insensitive(pattern: &str) -> Option<Regex> {
    RegexBuilder::new(pattern).case_insensitive(true).build().ok()
}

/// Substring filter that keeps matching while a Hangul syllable is still being composed:
/// "ㅂ" → 보고서, "보" → 복사, "복" → 보고서. Consonants alone act as an initial-consonant search.
/// Match it against composed (NFC) names.
pub fn quick_filter(query: &str) -> Option<Regex> {
    let query = nfc(query);
    let last = query.chars().count().checked_sub(1)?;
    let pattern: String = query
        .chars()
        .enumerate()
        .map(|(i, c)| match starting_with(c) {
            Some(range) => range,
            None if i == last && ('가'..='힣').contains(&c) => still_composing(c),
            None => escape(c.encode_utf8(&mut [0; 4])),
        })
        .collect();
    insensitive(&pattern)
}

fn still_composing(c: char) -> String {
    let code = c as u32;
    let last = ((code - FIRST) % 28) as usize;
    let open = code - last as u32;
    if last == 0 {
        return format!("[{c}-{}]", syllable(open + 27));
    }
    let parts: Vec<char> = FINALS[last].chars().collect();
    let next = parts[parts.len() - 1];
    let stays = if parts.len() > 1 {
        FINALS.iter().position(|f| f.chars().eq([parts[0]])).unwrap_or(0) as u32
    } else {
        0
    };
    // "달" may still become "닭": include compound finals that start with this one.
    let finals: String = if parts.len() > 1 {
        c.to_string()
    } else {
        let compound = FINALS.iter().enumerate().filter(|(_, f)| f.starts_with(next));
        compound.map(|(k, _)| syllable(open + k as u32)).collect()
    };
    match starting_with(next) {
        Some(range) => format!("(?:[{finals}]|{}{range})", syllable(open + stays)),
        None => format!("[{finals}]"),
    }
}

/// "*.pdf; 보고서*" → anchored, case-insensitive. None when the pattern is empty.
pub fn globs(pattern: &str) -> Option<Regex> {
    let pattern = nfc(pattern);
    let alternatives: Vec<String> = pattern
        .split([';', ','])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|glob| escape(glob).replace(r"\*", ".*").replace(r"\?", "."))
        .collect();
    if alternatives.is_empty() {
        return None;
    }
    insensitive(&format!("^(?:{})$", alternatives.join("|")))
}

/// Scores from here up are subsequence matches; below it the query occurs as typed.
pub const LOOSE: usize = 100;

/// Lower is better, None is no match.
pub fn fuzzy(query: &str, text: &str) -> Option<usize> {
    let text = text.to_lowercase();
    let query = query.trim().to_lowercase();
    if let Some(at) = text.find(&query) {
        return Some(text[..at].chars().count());
    }
    let mut score = LOOSE;
    let mut rest = text.chars();
    for c in query.chars().filter(|c| !c.is_whitespace()) {
        score += rest.position(|x| x == c)? + 1;
    }
    Some(score)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_hangul_composition() {
        let hit = |query, name| quick_filter(query).unwrap().is_match(name);
        for query in ["ㅂ", "보", "복", "보고", "보고서", "ㅂㄱㅅ"] {
            assert!(hit(query, "월간 보고서"), "{query}");
        }
        assert!(hit("달", "닭"));
        assert!(hit("닭", "달걀"));
        assert!(hit("(1).t", "A(1).TXT"));
        assert!(!hit("보", "회의록"));
        assert!(quick_filter("").is_none());
    }

    #[test]
    fn matches_globs() {
        let re = globs("*.pdf; 보고서*").unwrap();
        assert!(re.is_match("a.PDF") && re.is_match("보고서 1.hwp"));
        assert!(!re.is_match("a.pdf.txt"));
        assert!(globs(" ; ").is_none());
    }

    #[test]
    fn scores() {
        assert_eq!(fuzzy("rename", "multi rename"), Some(6));
        assert!(fuzzy("mrn", "multi rename").unwrap() >= LOOSE);
        assert_eq!(fuzzy("zz", "multi"), None);
    }
}
