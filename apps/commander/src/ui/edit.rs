//! The text and selection of a single-line field, without any UI. Offsets are UTF-8 bytes unless
//! named otherwise; the caret always sits on a grapheme boundary, except inside a composition.
use std::ops::Range;

use unicode_segmentation::UnicodeSegmentation;

#[derive(Default)]
pub struct EditBuffer {
    text: String,
    /// The end of the selection that stays put while it is extended.
    anchor: usize,
    /// The end that moves: the caret.
    head: usize,
    /// What the input method is still composing. It is part of `text`.
    marked: Option<Range<usize>>,
}

#[derive(Clone, Copy)]
pub enum Move {
    Left,
    Right,
    Home,
    End,
}

impl EditBuffer {
    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn head(&self) -> usize {
        self.head
    }

    pub fn is_reversed(&self) -> bool {
        self.head < self.anchor
    }

    pub fn selection(&self) -> Range<usize> {
        self.anchor.min(self.head)..self.anchor.max(self.head)
    }

    pub fn selected_text(&self) -> &str {
        &self.text[self.selection()]
    }

    pub fn marked(&self) -> Option<Range<usize>> {
        self.marked.clone()
    }

    /// Ends the composition and keeps its text.
    pub fn unmark(&mut self) {
        self.marked = None;
    }

    pub fn set_text(&mut self, text: &str) {
        *self = Self::default();
        self.insert(None, text);
    }

    /// Clamped to the text and moved back to a grapheme boundary.
    pub fn select(&mut self, range: Range<usize>) {
        self.anchor = self.snap(range.start);
        self.head = self.snap(range.end);
    }

    pub fn set_head(&mut self, offset: usize, extend: bool) {
        self.head = self.snap(offset);
        if !extend {
            self.anchor = self.head;
        }
    }

    pub fn go(&mut self, to: Move, extend: bool) {
        let selection = self.selection();
        // Without Shift, an arrow first collapses the selection to that side.
        let collapse = !extend && !selection.is_empty();
        let offset = match to {
            Move::Home => 0,
            Move::End => self.text.len(),
            Move::Left if collapse => selection.start,
            Move::Right if collapse => selection.end,
            Move::Left => self.before(self.head),
            Move::Right => self.after(self.head),
        };
        self.set_head(offset, extend);
    }

    /// Removes the selection, or the grapheme on the given side of the caret.
    pub fn delete(&mut self, side: Move) {
        if self.selection().is_empty() {
            self.go(side, true);
        }
        self.insert(None, "");
    }

    /// Replaces `range`, else the composition, else the selection. Line breaks are dropped, as in
    /// a browser's single-line field.
    pub fn insert(&mut self, range: Option<Range<usize>>, text: &str) {
        let start = self.splice(range, text);
        self.marked = None;
        self.anchor = start.end;
        self.head = start.end;
    }

    /// Like `insert`, but the new text is a composition. `caret_utf16` is relative to it.
    pub fn compose(&mut self, range: Option<Range<usize>>, text: &str, caret_utf16: Option<usize>) {
        let new = self.splice(range, text);
        let caret = caret_utf16.map_or(new.len(), |c| from_utf16(&self.text[new.clone()], c));
        self.anchor = new.start + caret;
        self.head = self.anchor;
        self.marked = (!new.is_empty()).then_some(new);
    }

    /// Returns where the new text ended up.
    fn splice(&mut self, range: Option<Range<usize>>, text: &str) -> Range<usize> {
        let range = range.or(self.marked.clone()).unwrap_or(self.selection());
        let clean: String = text.chars().filter(|c| !matches!(c, '\r' | '\n')).collect();
        self.text.replace_range(range.clone(), &clean);
        range.start..range.start + clean.len()
    }

    pub fn range_from_utf16(&self, range: &Range<usize>) -> Range<usize> {
        let start = from_utf16(&self.text, range.start);
        start..from_utf16(&self.text, range.end).max(start)
    }

    pub fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        let count = |end: usize| self.text[..end].encode_utf16().count();
        count(range.start)..count(range.end)
    }

    fn snap(&self, offset: usize) -> usize {
        if offset >= self.text.len() {
            return self.text.len();
        }
        self.boundaries().take_while(|&i| i <= offset).last().unwrap_or(0)
    }

    fn before(&self, offset: usize) -> usize {
        self.boundaries().take_while(|&i| i < offset).last().unwrap_or(0)
    }

    fn after(&self, offset: usize) -> usize {
        self.boundaries().find(|&i| i > offset).unwrap_or(self.text.len())
    }

    /// Start of every grapheme.
    fn boundaries(&self) -> impl Iterator<Item = usize> {
        self.text.grapheme_indices(true).map(|(i, _)| i)
    }
}

/// Byte offset of a UTF-16 offset, clamped to the text.
fn from_utf16(text: &str, offset: usize) -> usize {
    let mut units = 0;
    for (i, c) in text.char_indices() {
        if units >= offset {
            return i;
        }
        units += c.len_utf16();
    }
    text.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn buffer(text: &str) -> EditBuffer {
        let mut b = EditBuffer::default();
        b.set_text(text);
        b
    }

    #[test]
    fn moves_by_grapheme() {
        // Precomposed syllable, decomposed syllable, family emoji, flag.
        let parts = ["한", "\u{1112}\u{1161}\u{11ab}", "👨‍👩‍👧", "🇰🇷", "a"];
        let mut b = buffer(&parts.concat());
        for part in parts.iter().rev() {
            let end = b.head();
            b.go(Move::Left, false);
            assert_eq!(&b.text()[b.head()..end], *part);
        }
        for part in parts {
            let start = b.head();
            b.go(Move::Right, false);
            assert_eq!(&b.text()[start..b.head()], part);
        }
        b.delete(Move::Left);
        b.delete(Move::Left);
        assert_eq!(b.text(), parts[..3].concat());
    }

    #[test]
    fn selects_and_replaces() {
        let mut b = buffer("보고서.txt");
        b.go(Move::Home, false);
        b.go(Move::Right, true);
        b.go(Move::Right, true);
        assert_eq!(b.selected_text(), "보고");
        b.go(Move::Left, true);
        assert_eq!(b.selected_text(), "보");
        b.go(Move::End, false);
        b.go(Move::Left, true);
        assert!(b.is_reversed());
        assert_eq!(b.selected_text(), "t");
        // An arrow collapses to its side instead of moving on.
        b.go(Move::Right, false);
        assert_eq!(b.selection(), b.text().len()..b.text().len());
        b.select(0.."보고서".len());
        b.insert(None, "a\r\nb");
        assert_eq!((b.text(), b.head()), ("ab.txt", 2));
        b.delete(Move::Right);
        assert_eq!(b.text(), "abtxt");
    }

    #[test]
    fn snaps_into_boundaries() {
        let mut b = buffer("가🇰🇷");
        b.set_head(5, false);
        assert_eq!(b.head(), 3);
        b.set_head(99, false);
        assert_eq!(b.head(), b.text().len());
    }

    #[test]
    fn composes_hangul() {
        let mut b = buffer("ab");
        b.go(Move::Left, false);
        for step in ["ㅎ", "하", "한"] {
            b.compose(None, step, Some(1));
            assert_eq!(b.text(), format!("a{step}b"));
            assert_eq!(b.marked(), Some(1..4));
        }
        b.insert(None, "한");
        assert_eq!((b.text(), b.head(), b.marked()), ("a한b", 4, None));
        // Cancelled: only the composition goes.
        b.compose(None, "그", None);
        b.compose(None, "", None);
        assert_eq!((b.text(), b.marked()), ("a한b", None));
        // A composition replaces the selection.
        b.select(0..4);
        b.compose(None, "ㄱ", Some(1));
        assert_eq!(b.text(), "ㄱb");
    }

    #[test]
    fn converts_utf16() {
        let b = buffer("a😀한");
        assert_eq!(b.range_to_utf16(&(1..5)), 1..3);
        assert_eq!(b.range_from_utf16(&(3..4)), 5..8);
        assert_eq!(b.range_from_utf16(&(3..99)), 5..8);
    }
}
