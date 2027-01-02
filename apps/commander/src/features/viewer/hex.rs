//! The bytes of a file. Only what is near the visible rows is in memory, so that the size of the
//! file does not matter.
use std::ops::Range;
use std::sync::Arc;

use cmdr_core::FileBytes;
use gpui::{Context, HighlightStyle, MouseDownEvent, Pixels, Point, StyledText, Task, div, prelude::*, px};

use super::{FONT, LINE, ViewerDialog};
use crate::i18n::core_error;
use crate::theme::theme;
use crate::ui::scrollbar::Grab;

/// Read at once.
const WINDOW: u64 = 64 * 1024;
/// How near to the end of what has been read the next part is read.
const MARGIN: u64 = 8 * 1024;
/// As much as can be copied as text.
pub const COPY_MAX: u64 = 1024 * 1024;

pub struct Hex {
    file: Arc<FileBytes>,
    /// Offset of the first visible row.
    pub top: u64,
    /// Bytes in a row.
    per_row: u64,
    /// Rows that fit.
    fit: u64,
    /// What has been read, and where it starts.
    window: (u64, Vec<u8>),
    /// Where reading failed is not tried again until the view moves.
    pub problem: Option<String>,
    reading: Option<Task<()>>,
    /// The first byte of the selection and the one that the pointer went to.
    pub selection: Option<(u64, u64)>,
    /// What the wheel has moved by less than a row.
    rest: Pixels,
    pub grab: Grab,
}

/// Where things are in a row, in characters.
#[derive(Clone, Copy)]
struct Columns {
    digits: usize,
    per_row: usize,
}

impl Columns {
    fn hex(self, at: usize) -> usize {
        self.digits + 2 + at * 3 + usize::from(at >= 8)
    }

    fn text(self, at: usize) -> usize {
        self.digits + 2 + self.per_row * 3 + usize::from(self.per_row > 8) + 1 + at
    }

    fn width(self) -> usize {
        self.text(self.per_row)
    }

    /// The byte closest to a column.
    fn byte_at(self, column: usize) -> usize {
        let last = self.per_row - 1;
        if column >= self.text(0).saturating_sub(1) {
            return (column.saturating_sub(self.text(0))).min(last);
        }
        (0..=last).rev().find(|at| column >= self.hex(*at)).unwrap_or(0)
    }

    fn row(self, offset: u64, bytes: &[u8]) -> String {
        let mut row = format!("{offset:0width$X}  ", width = self.digits);
        for at in 0..self.per_row {
            if at == 8 {
                row.push(' ');
            }
            match bytes.get(at) {
                Some(byte) => row += &format!("{byte:02X} "),
                None => row += "   ",
            }
        }
        row.push(' ');
        row.extend(bytes.iter().map(|b| if (0x20..0x7F).contains(b) { *b as char } else { '.' }));
        row
    }
}

fn digits(size: u64) -> usize {
    let needed = (64 - size.saturating_sub(1).leading_zeros()).div_ceil(4) as usize;
    needed.max(8)
}

impl Hex {
    pub fn new(file: Arc<FileBytes>) -> Self {
        Self {
            file,
            top: 0,
            per_row: 16,
            fit: 1,
            window: (0, Vec::new()),
            problem: None,
            reading: None,
            selection: None,
            rest: px(0.),
            grab: Grab::default(),
        }
    }

    fn columns(&self) -> Columns {
        Columns { digits: digits(self.file.readable()), per_row: self.per_row as usize }
    }

    /// The last offset that can be at the top, so that the end is at the bottom.
    fn max_top(&self) -> u64 {
        self.file.readable().div_ceil(self.per_row).saturating_sub(self.fit) * self.per_row
    }

    pub fn go(&mut self, offset: u64) {
        self.top = (offset - offset % self.per_row).min(self.max_top());
        self.problem = None;
    }

    pub fn move_rows(&mut self, rows: i64) {
        let by = rows.unsigned_abs().saturating_mul(self.per_row);
        self.go(if rows < 0 { self.top.saturating_sub(by) } else { self.top.saturating_add(by) });
    }

    pub fn page(&self) -> i64 {
        self.fit.saturating_sub(1).max(1) as i64
    }

    pub fn wheel(&mut self, by: Pixels) {
        self.rest -= by;
        let rows = (self.rest / LINE).trunc();
        self.rest -= LINE * rows;
        self.move_rows(rows as i64);
    }

    /// Scroll position and visible part, for the scrollbar.
    pub fn scroll(&self) -> (f64, f64) {
        let max = self.max_top();
        let shown = (self.fit * self.per_row) as f64 / self.file.readable().max(1) as f64;
        if max == 0 { (0., 1.) } else { (self.top as f64 / max as f64, shown.min(0.99)) }
    }

    pub fn scroll_to(&mut self, part: f64) {
        self.go((self.max_top() as f64 * part) as u64 + self.per_row / 2);
    }

    pub fn selected(&self) -> Option<Range<u64>> {
        self.selection.map(|(a, b)| a.min(b)..a.max(b) + 1)
    }

    /// Fits the rows to the size of the view, and reads what is missing.
    pub fn prepare(&mut self, width: Pixels, height: Pixels, advance: Pixels, cx: &mut Context<ViewerDialog>) {
        let wide = Columns { digits: digits(self.file.readable()), per_row: 16 };
        self.per_row = if advance * wide.width() as f32 <= width { 16 } else { 8 };
        self.fit = ((height / LINE).floor() as u64).max(1);
        self.go_quietly();
        let (from, have) = (self.window.0, self.window.1.len() as u64);
        let size = self.file.readable();
        let want = self.top.saturating_sub(MARGIN)..(self.top + self.fit * self.per_row + MARGIN).min(size);
        if (want.start >= from && want.end <= from + have) || self.reading.is_some() || self.problem.is_some() {
            return;
        }
        let start = self.top.saturating_sub(WINDOW / 2);
        let file = self.file.clone();
        let read = cx.background_spawn(async move { file.read(start, WINDOW as usize) });
        self.reading = Some(cx.spawn(async move |this, cx| {
            let result = read.await;
            this.update(cx, |this, cx| {
                let Some(hex) = &mut this.hex else { return };
                hex.reading = None;
                match result {
                    // Shorter than when it was opened.
                    Ok(bytes) if (bytes.len() as u64) < WINDOW.min(size - start) => {
                        hex.window = (start, bytes);
                        hex.problem = Some(crate::i18n::pick("파일이 짧아졌습니다.", "The file has become shorter.").into());
                    }
                    Ok(bytes) => hex.window = (start, bytes),
                    Err(e) => hex.problem = Some(core_error(&e)),
                }
                cx.notify();
            })
            .ok();
        }));
    }

    fn go_quietly(&mut self) {
        self.top = (self.top - self.top % self.per_row).min(self.max_top());
    }

    fn held(&self, range: Range<u64>) -> &[u8] {
        let (from, bytes) = &self.window;
        let at = |offset: u64| (offset.saturating_sub(*from) as usize).min(bytes.len());
        if range.start < *from { &[] } else { &bytes[at(range.start)..at(range.end)] }
    }

    /// The value of the byte where the selection ends.
    pub fn current(&self) -> Option<(u64, Option<u8>)> {
        let at = self.selection?.1;
        Some((at, self.held(at..at + 1).first().copied()))
    }

    pub fn render(&self) -> gpui::Div {
        let c = theme();
        let columns = self.columns();
        let selected = self.selected().unwrap_or(0..0);
        let size = self.file.readable();
        // One more, which may be cut off at the bottom.
        let offsets = (0..=self.fit).map(|row| self.top + row * self.per_row).take_while(|offset| *offset < size);
        let rows = offsets.map(|offset| {
            let bytes = self.held(offset..offset + self.per_row);
            let text = columns.row(offset, bytes);
            let dim = HighlightStyle { color: Some(c.dim.into()), ..Default::default() };
            let mut marks = vec![(0..columns.digits, dim)];
            let from = selected.start.max(offset);
            let to = selected.end.min(offset + bytes.len() as u64);
            if from < to {
                let (first, last) = ((from - offset) as usize, (to - offset - 1) as usize);
                let marked = HighlightStyle { background_color: Some(c.text_selection.into()), ..Default::default() };
                marks.push((columns.hex(first)..columns.hex(last) + 2, marked));
                marks.push((columns.text(first)..columns.text(last) + 1, marked));
            }
            div().h(LINE).flex_none().whitespace_nowrap().child(StyledText::new(text).with_highlights(marks))
        });
        div().text_size(FONT).line_height(LINE).children(rows)
    }

    /// The byte at a point, measured from the top left of the rows.
    pub fn byte_at(&self, at: Point<Pixels>, advance: Pixels) -> Option<u64> {
        let last = self.file.readable().checked_sub(1)?;
        let row = (at.y / LINE).floor().max(0.) as u64;
        // The pointer is between two characters half of the time.
        let column = (at.x / advance).floor().max(0.) as usize;
        Some((self.top + row * self.per_row + self.columns().byte_at(column) as u64).min(last))
    }

    pub fn press(&mut self, at: u64, e: &MouseDownEvent) {
        let from = self.selection.filter(|_| e.modifiers.shift).map_or(at, |(from, _)| from);
        self.selection = Some((from, at));
    }
}

/// "4F 6B 0A", with a line for 16 bytes.
pub fn as_text(bytes: &[u8]) -> String {
    let line = |row: &[u8]| row.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(" ");
    let lines: Vec<String> = bytes.chunks(16).map(line).collect();
    lines.join(if cfg!(windows) { "\r\n" } else { "\n" })
}

/// A place in a file: "1200", "0x4B0" or "50%".
pub fn parse_place(text: &str, size: u64) -> Option<u64> {
    let text: String = text.chars().filter(|c| !c.is_whitespace() && *c != ',' && *c != '_').collect();
    let place = if let Some(percent) = text.strip_suffix('%') {
        let part: f64 = percent.parse().ok().filter(|part| (0. ..=100.).contains(part))?;
        (size as f64 * part / 100.) as u64
    } else if let Some(hex) = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        u64::from_str_radix(hex, 16).ok()?
    } else {
        text.parse().ok()?
    };
    Some(place.min(size))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_and_columns_match() {
        for per_row in [8, 16] {
            let columns = Columns { digits: 8, per_row };
            let bytes: Vec<u8> = (0x41..0x41 + per_row as u8).collect();
            let row = columns.row(0x1F0, &bytes);
            assert!(row.starts_with("000001F0  41 42 43"));
            assert_eq!(row.len(), columns.width());
            for (at, byte) in bytes.iter().enumerate() {
                assert_eq!(&row[columns.hex(at)..columns.hex(at) + 2], format!("{byte:02X}"));
                assert_eq!(row.as_bytes()[columns.text(at)], *byte);
                for column in [columns.hex(at), columns.hex(at) + 1, columns.text(at)] {
                    assert_eq!(columns.byte_at(column), at);
                }
            }
            assert_eq!((columns.byte_at(0), columns.byte_at(999)), (0, per_row - 1));
            // The last row of a file is shorter, but its text is in the same place.
            let short = columns.row(0, &bytes[..3]);
            assert_eq!(&short[columns.text(0)..], "ABC");
        }
        assert_eq!(Columns { digits: 8, per_row: 16 }.row(0, b"\0\n\xFFa").trim_end().rsplit("  ").next(), Some("...a"));
        assert_eq!((digits(0), digits(1 << 32), digits((1 << 32) + 1), digits(50 << 30)), (8, 8, 9, 9));
    }

    #[test]
    fn places() {
        assert_eq!(parse_place("1,200", 5000), Some(1200));
        assert_eq!(parse_place(" 0x10 ", 5000), Some(16));
        assert_eq!(parse_place("50%", 5000), Some(2500));
        assert_eq!(parse_place("99999", 5000), Some(5000));
        for wrong in ["", "x", "0x", "-1", "200%", "1.5"] {
            assert_eq!(parse_place(wrong, 5000), None, "{wrong}");
        }
    }

    #[test]
    fn copies_as_lines() {
        let eol = if cfg!(windows) { "\r\n" } else { "\n" };
        assert_eq!(as_text(&[0x4F; 17]), format!("{}{eol}4F", ["4F"; 16].join(" ")));
        assert_eq!(as_text(&[]), "");
    }

    #[test]
    fn scrolls_from_end_to_end() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a");
        std::fs::write(&path, [7; 1000]).unwrap();
        let mut hex = Hex::new(Arc::new(FileBytes::open(path.to_str().unwrap()).unwrap()));
        hex.fit = 10;
        // 63 rows, the last one shorter.
        assert_eq!(hex.scroll().0, 0.);
        hex.go(u64::MAX);
        assert_eq!((hex.top, hex.scroll().0), (53 * 16, 1.));
        hex.move_rows(-1);
        assert_eq!(hex.top, 52 * 16);
        hex.move_rows(-hex.page());
        assert_eq!(hex.top, 43 * 16);
        hex.scroll_to(0.5);
        assert_eq!(hex.top, 26 * 16 + 16);
        hex.scroll_to(1.);
        assert_eq!(hex.top, 53 * 16);
        hex.go(37);
        assert_eq!(hex.top, 32);
        hex.wheel(px(-30.));
        assert_eq!(hex.top, 48);
        hex.wheel(px(-8.));
        assert_eq!(hex.top, 64);
        hex.fit = 100;
        hex.go(500);
        assert_eq!((hex.top, hex.scroll()), (0, (0., 1.)));
    }
}
