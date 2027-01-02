//! Cuts a text into passages of a few sentences, which is what a vector can stand for.

/// Characters.
const USUAL: usize = 600;
/// Of one document. What comes after is left out.
pub const MOST: usize = 100;

/// Also says whether something was left out.
pub fn passages(text: &str) -> (Vec<String>, bool) {
    let mut out: Vec<String> = Vec::new();
    let mut now = String::new();
    let mut length = 0;
    for line in text.lines() {
        let words: Vec<_> = line.split_whitespace().collect();
        let line = words.join(" ");
        for piece in pieces(&line) {
            let n = piece.chars().count();
            if length > 0 && length + n > USUAL {
                out.push(std::mem::take(&mut now));
                length = 0;
                if out.len() == MOST {
                    return (out, true);
                }
            }
            if length > 0 {
                now.push('\n');
            }
            now.push_str(piece);
            length += n;
        }
    }
    if length > 0 {
        out.push(now);
    }
    (out, false)
}

/// Lines that are too long, at the ends of sentences, or else between words, or else anywhere.
fn pieces(line: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = line;
    while let Some((limit, _)) = rest.char_indices().nth(USUAL) {
        let head = &rest[..limit];
        let end = ['.', '?', '!', '。']
            .iter()
            .filter_map(|end| {
                head.match_indices(&format!("{end} "))
                    .last()
                    .map(|(at, _)| at + end.len_utf8())
            })
            .max();
        let at = end
            .or_else(|| head.rfind(' '))
            .filter(|at| *at > 0)
            .unwrap_or(limit);
        out.push(&rest[..at]);
        rest = rest[at..].trim_start();
    }
    if !rest.is_empty() {
        out.push(rest);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_lines_stay_together() {
        let (all, cut) = passages("제목\n\n  첫   문단입니다.\n둘째 문단입니다.\n");
        assert_eq!(all, ["제목\n첫 문단입니다.\n둘째 문단입니다."]);
        assert!(!cut);
        assert!(passages(" \n\t\n").0.is_empty());
    }

    #[test]
    fn long_lines_end_with_a_sentence() {
        let text = "가나다라마바사 아자차카타파하. ".repeat(100);
        let (all, _) = passages(&text);
        assert!(all.len() > 2);
        assert!(
            all.iter()
                .all(|p| p.ends_with('.') && p.chars().count() <= USUAL)
        );
        let joined: String = all.concat().split_whitespace().collect();
        assert_eq!(joined, text.split_whitespace().collect::<String>());
        // Without any blank it is cut between characters.
        let (all, _) = passages(&"가".repeat(1500));
        assert_eq!(
            all.iter().map(|p| p.chars().count()).collect::<Vec<_>>(),
            [600, 600, 300]
        );
    }

    #[test]
    fn very_long_documents_are_cut() {
        let (all, cut) = passages(&"가".repeat(USUAL * (MOST + 5)));
        assert_eq!((all.len(), cut), (MOST, true));
    }
}
