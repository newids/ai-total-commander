//! Folders first, then by name. Approximates the web UI's
//! `Intl.Collator(['ko', 'en'], { numeric: true, sensitivity: 'base' })`: case-insensitive, digit
//! runs by value, punctuation < digits < Hangul < Latin. Accented letters are not folded.
use std::cmp::Ordering;
use std::iter::Peekable;
use std::str::Chars;

use cmdr_core::Entry;

pub fn sort_entries(entries: &mut [Entry]) {
    entries.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| by_name(&a.name, &b.name)));
}

fn by_name(a: &str, b: &str) -> Ordering {
    let (mut a, mut b) = (a.chars().peekable(), b.chars().peekable());
    loop {
        let (x, y) = match (a.peek(), b.peek()) {
            (Some(&x), Some(&y)) => (x, y),
            (x, y) => return x.is_some().cmp(&y.is_some()),
        };
        let order = if x.is_ascii_digit() && y.is_ascii_digit() {
            by_number(&mut a, &mut b)
        } else {
            a.next();
            b.next();
            rank(x).cmp(&rank(y))
        };
        if order.is_ne() {
            return order;
        }
    }
}

/// Consumes one digit run from each side.
fn by_number(a: &mut Peekable<Chars>, b: &mut Peekable<Chars>) -> Ordering {
    while a.next_if_eq(&'0').is_some() {}
    while b.next_if_eq(&'0').is_some() {}
    let mut first = Ordering::Equal;
    loop {
        match (a.next_if(char::is_ascii_digit), b.next_if(char::is_ascii_digit)) {
            (Some(x), Some(y)) => first = first.then(x.cmp(&y)),
            (None, None) => return first,
            // The longer run is the larger number.
            (x, y) => return x.is_some().cmp(&y.is_some()),
        }
    }
}

fn rank(c: char) -> (u8, u32) {
    const PUNCTUATION: &str = " _-,;:!?.'\"()[]{}@*/\\&#%`^+<=>|~$";
    match c {
        '0'..='9' => (2, c as u32),
        '\u{ac00}'..='\u{d7a3}' | '\u{3131}'..='\u{318e}' | '\u{1100}'..='\u{11ff}' => (3, c as u32),
        'a'..='z' => (4, c as u32),
        'A'..='Z' => (4, c.to_ascii_lowercase() as u32),
        _ => match PUNCTUATION.find(c) {
            Some(i) => (0, i as u32),
            None if !c.is_alphanumeric() => (1, c as u32),
            None => (5, c.to_lowercase().next().unwrap_or(c) as u32),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orders_like_the_web_ui() {
        // Produced by Intl.Collator with the options above.
        let sorted = ["_x", ".git", "$a", "2", "10", "가1", "가10", "나", "a", "a2", "A10", "B"];
        for (i, a) in sorted.iter().enumerate() {
            for b in &sorted[i + 1..] {
                assert_eq!(by_name(a, b), Ordering::Less, "{a} < {b}");
            }
        }
        assert_eq!(by_name("File01", "file1"), Ordering::Equal);
    }
}
