//! The text of a file as wrapped rows. A large file is read in parts while the person scrolls.
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use cmdr_core::{CoreError, FileBytes};
use gpui::{
    App, Context, HighlightStyle, IndentAdjustment, LineFragment, MouseDownEvent, Pixels, Point, StyledText, Task,
    TextLayout, div, prelude::*, px,
};

use super::{FONT, LINE, ViewerDialog};
use crate::i18n::{core_error, pick};
use crate::theme::theme;
use crate::ui::scrollbar::Grab;
use crate::views::mono_font;

/// Read at once.
const PART: usize = 256 * 1024;
/// As many as stay in memory, or more when they are selected.
const PARTS: usize = 6;
const PARTS_SELECTED: usize = 64;
/// How many rows before the end of a part the next one is read.
const AHEAD: f64 = 400.;
/// Columns between tab stops, as in a browser.
const TAB: f32 = 8.;

/// Text prepared for drawing: line ends are "\n" and tabs are spaces up to the next stop.
struct Document {
    text: String,
    /// Where the tabs were, for copying.
    tabs: Vec<Range<usize>>,
    /// What each row shows, without the line end.
    rows: Vec<Range<usize>>,
}

impl Document {
    /// `advance` gives the width of a character.
    fn new(source: &str, mut advance: impl FnMut(char) -> f32) -> Self {
        let space = advance(' ').max(1.);
        let stop = space * TAB;
        let (mut text, mut tabs, mut x) = (String::with_capacity(source.len()), Vec::new(), 0.);
        let mut chars = source.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                '\r' | '\n' => {
                    if c == '\r' {
                        chars.next_if_eq(&'\n');
                    }
                    text.push('\n');
                    x = 0.;
                }
                '\t' => {
                    let spaces = ((stop - x % stop) / space).round().max(1.);
                    let start = text.len();
                    text.extend(std::iter::repeat_n(' ', spaces as usize));
                    tabs.push(start..text.len());
                    x += spaces * space;
                }
                c => {
                    text.push(c);
                    x += advance(c);
                }
            }
        }
        Self { text, tabs, rows: Vec::new() }
    }

    /// Makes the rows. `breaks` gives the offsets where a line continues on the next row.
    fn wrap(&mut self, mut breaks: impl FnMut(&str) -> Vec<usize>) {
        self.rows.clear();
        let mut start = 0;
        for line in self.text.split_terminator('\n') {
            let mut from = start;
            for at in breaks(line) {
                self.rows.push(from..start + at);
                from = start + at;
            }
            self.rows.push(from..start + line.len());
            start += line.len() + 1;
        }
    }

    fn row_of(&self, offset: usize) -> usize {
        self.rows.partition_point(|row| row.start <= offset).saturating_sub(1)
    }

    /// The text of a range as it was in the file, except for the line ends.
    fn copy(&self, range: Range<usize>) -> String {
        let mut out = String::new();
        let mut from = range.start;
        let first = self.tabs.partition_point(|tab| tab.end <= range.start);
        for tab in self.tabs[first..].iter().take_while(|tab| tab.start < range.end) {
            out.push_str(&self.text[from..tab.start.max(from)]);
            out.push('\t');
            from = tab.end.min(range.end);
        }
        out.push_str(&self.text[from..range.end]);
        if cfg!(windows) { out.replace('\n', "\r\n") } else { out }
    }
}

struct Part {
    start: u64,
    end: u64,
    document: Document,
}

/// A part, by its start, and an offset in its text.
type Place = (u64, usize);

#[derive(Clone, Copy, PartialEq)]
enum Load {
    /// The part after or before the ones that are there.
    Next(u64),
    Before(u64),
    /// Instead of the ones that are there.
    At(u64),
    End,
}

pub struct Text {
    file: Arc<FileBytes>,
    parts: VecDeque<Part>,
    /// What is above the view, in pixels, counting from the first part that is there.
    top: f64,
    width: Pixels,
    height: Pixels,
    loading: Option<Task<()>>,
    /// Nothing more is read until the person goes somewhere else.
    pub problem: Option<String>,
    /// Where the selection starts and where the pointer left it.
    selection: Option<(Place, Place)>,
    /// Rows of the last frame, for the pointer.
    shown: Rc<RefCell<Vec<(usize, TextLayout)>>>,
    pub grab: Grab,
}

fn line() -> f64 {
    f64::from(LINE)
}

fn read(file: &FileBytes, what: Load, mut advance: impl FnMut(char) -> f32) -> Result<Part, CoreError> {
    let size = file.readable();
    let part = match what {
        Load::Next(at) => file.text_from(at, PART),
        Load::Before(at) => file.text_before(at, PART),
        Load::At(at) => file.text_at(at, PART),
        Load::End => file.text_before(size, PART),
    }?;
    Ok(Part { start: part.start, end: part.end, document: Document::new(&part.text, &mut advance) })
}

impl Text {
    pub fn new(file: Arc<FileBytes>, cx: &mut Context<ViewerDialog>) -> Self {
        let mut this = Self::empty(file);
        this.load(Load::At(0), cx);
        this
    }

    fn empty(file: Arc<FileBytes>) -> Self {
        Self {
            file,
            parts: VecDeque::new(),
            top: 0.,
            width: px(0.),
            height: px(0.),
            loading: None,
            problem: None,
            selection: None,
            shown: Rc::default(),
            grab: Grab::default(),
        }
    }

    pub fn is_loading(&self) -> bool {
        self.parts.is_empty() && self.loading.is_some()
    }

    /// Replaces a read that is still going on.
    fn load(&mut self, what: Load, cx: &mut Context<ViewerDialog>) {
        let (file, fonts) = (self.file.clone(), cx.text_system().clone());
        let read = cx.background_spawn(async move {
            let font = fonts.resolve_font(&mono_font());
            // Measuring one character is slow.
            let mut widths = HashMap::new();
            read(&file, what, |c| *widths.entry(c).or_insert_with(|| fonts.layout_width(font, FONT, c).into()))
        });
        self.problem = None;
        self.loading = Some(cx.spawn(async move |this, cx| {
            let result = read.await;
            this.update(cx, |this, cx| {
                let Some(text) = &mut this.text else { return };
                text.loading = None;
                match result {
                    Ok(part) => text.put(what, part, cx),
                    Err(e) => text.problem = Some(core_error(&e)),
                }
                cx.notify();
            })
            .ok();
        }));
    }

    fn put(&mut self, what: Load, mut part: Part, cx: &App) {
        if part.start == part.end && self.file.readable() > 0 && matches!(what, Load::Next(_) | Load::Before(_)) {
            self.problem = Some(pick("파일이 짧아졌습니다.", "The file has become shorter.").into());
            return;
        }
        if self.width > px(0.) {
            wrap(&mut part.document, self.width, cx);
        }
        match what {
            Load::Next(_) => self.parts.push_back(part),
            Load::Before(_) => {
                self.top += part.document.rows.len() as f64 * line();
                self.parts.push_front(part);
            }
            Load::At(_) | Load::End => {
                self.parts = [part].into();
                self.selection = None;
                // `prepare` corrects it.
                self.top = if what == Load::End { f64::MAX } else { 0. };
            }
        }
        self.forget();
    }

    /// Lets go of parts that are far away.
    fn forget(&mut self) {
        while self.parts.len() > PARTS {
            let middle = self.top_part();
            let front = middle * 2 > self.parts.len();
            let end = if front { self.parts.front() } else { self.parts.back() };
            let selected = end.is_some_and(|part| {
                self.selected().is_some_and(|(from, to)| (from.0..=to.0).contains(&part.start))
            });
            if selected {
                if self.parts.len() <= PARTS_SELECTED {
                    return;
                }
                self.selection = None;
            }
            if !front {
                self.parts.pop_back();
            } else if let Some(part) = self.parts.pop_front() {
                self.top -= part.document.rows.len() as f64 * line();
            }
        }
    }

    fn top_part(&self) -> usize {
        self.find((self.top / line()) as usize).map_or(0, |(part, _)| part)
    }

    fn rows(&self) -> usize {
        self.parts.iter().map(|part| part.document.rows.len()).sum()
    }

    /// The part that a row is in, and which row of it that is.
    fn find(&self, row: usize) -> Option<(usize, usize)> {
        let mut row = row;
        for (at, part) in self.parts.iter().enumerate() {
            let rows = part.document.rows.len();
            if row < rows {
                return Some((at, row));
            }
            row -= rows;
        }
        None
    }

    fn max_top(&self) -> f64 {
        (self.rows() as f64 * line() - f64::from(self.height)).max(0.)
    }

    fn starts(&self) -> bool {
        self.parts.front().is_none_or(|part| part.start == 0)
    }

    fn ends(&self) -> bool {
        self.parts.back().is_none_or(|part| part.end >= self.file.readable())
    }

    /// Fits the rows to the size of the view, and reads what will be needed next.
    pub fn prepare(&mut self, width: Pixels, height: Pixels, cx: &mut Context<ViewerDialog>) {
        if width <= px(0.) {
            return;
        }
        self.height = height;
        if width != self.width {
            let row = (self.top / line()) as usize;
            let top = self.find(row).map(|(at, row)| (at, self.parts[at].document.rows[row].start));
            self.width = width;
            for part in &mut self.parts {
                wrap(&mut part.document, width, cx);
            }
            if let Some((at, offset)) = top.filter(|_| self.top < f64::MAX) {
                let before: usize = self.parts.iter().take(at).map(|part| part.document.rows.len()).sum();
                self.top = (before + self.parts[at].document.row_of(offset)) as f64 * line();
            }
        }
        self.top = self.top.clamp(0., self.max_top());
        if self.loading.is_some() || self.problem.is_some() {
            return;
        }
        let (above, below) = (self.top, self.max_top() - self.top);
        let need = AHEAD * line();
        let next = self.parts.back().filter(|_| below < need && !self.ends()).map(|part| Load::Next(part.end));
        let before = self.parts.front().filter(|_| above < need && !self.starts()).map(|part| Load::Before(part.start));
        let what = if above < below { before.or(next) } else { next.or(before) };
        if let Some(what) = what {
            self.load(what, cx);
        }
    }

    // ---- moving ----

    pub fn move_rows(&mut self, rows: f64) {
        self.top = (self.top + rows * line()).clamp(0., self.max_top());
        // The person tries again.
        self.problem = None;
    }

    pub fn page(&self) -> f64 {
        ((self.height / LINE).floor() as f64 - 1.).max(1.)
    }

    pub fn wheel(&mut self, by: Pixels) {
        self.move_rows(-f64::from(by) / line());
    }

    pub fn go_to_start(&mut self, cx: &mut Context<ViewerDialog>) {
        if self.starts() { self.top = 0. } else { self.load(Load::At(0), cx) }
    }

    pub fn go_to_end(&mut self, cx: &mut Context<ViewerDialog>) {
        if self.ends() { self.top = self.max_top() } else { self.load(Load::End, cx) }
    }

    /// Shows the line that is at a place in the file.
    pub fn go(&mut self, at: u64, cx: &mut Context<ViewerDialog>) {
        let mut before = 0;
        for part in &self.parts {
            let rows = part.document.rows.len();
            // In a small file the exact line, by reading it again, would throw away the rest.
            if (part.start..part.end).contains(&at) && self.starts() && self.ends() {
                let share = (at - part.start) as f64 / (part.end - part.start) as f64;
                self.top = ((before as f64 + rows as f64 * share).floor() * line()).min(self.max_top());
                return;
            }
            before += rows;
        }
        if at >= self.file.readable() { self.go_to_end(cx) } else { self.load(Load::At(at), cx) }
    }

    /// The place in the file that is at the top, as far as rows are equally long.
    pub fn offset(&self) -> u64 {
        self.offset_of(self.top / line())
    }

    fn offset_of(&self, mut row: f64) -> u64 {
        for part in &self.parts {
            let rows = part.document.rows.len() as f64;
            if row < rows {
                return part.start + ((part.end - part.start) as f64 * row / rows) as u64;
            }
            row -= rows;
        }
        self.parts.back().map_or(0, |part| part.end)
    }

    /// Scroll position and visible part, for the scrollbar.
    pub fn scroll(&self) -> (f64, f64) {
        let max = self.max_top();
        if self.starts() && self.ends() {
            let all = max + f64::from(self.height);
            return if max > 0. { (self.top / max, f64::from(self.height) / all) } else { (0., 1.) };
        }
        let size = self.file.readable() as f64;
        let (from, to) = (self.offset() as f64, self.offset_of((self.top + f64::from(self.height)) / line()) as f64);
        let shown = ((to - from) / size).min(0.99);
        ((from / (size - (to - from)).max(1.)).min(1.), shown)
    }

    pub fn scroll_to(&mut self, part: f64, cx: &mut Context<ViewerDialog>) {
        if self.starts() && self.ends() {
            self.top = self.max_top() * part;
        } else if part >= 1. {
            self.go_to_end(cx);
        } else if part <= 0. {
            self.go_to_start(cx);
        } else {
            self.load(Load::At((self.file.readable() as f64 * part) as u64), cx);
        }
    }

    // ---- selecting ----

    fn selected(&self) -> Option<(Place, Place)> {
        self.selection.map(|(a, b)| (a.min(b), a.max(b))).filter(|(a, b)| a < b)
    }

    /// Returns false when that is only what has been read so far.
    pub fn select_all(&mut self) -> bool {
        if let (Some(first), Some(last)) = (self.parts.front(), self.parts.back()) {
            self.selection = Some(((first.start, 0), (last.start, last.document.text.len())));
        }
        self.starts() && self.ends()
    }

    pub fn copy(&self) -> Option<String> {
        let (from, to) = self.selected()?;
        let parts = self.parts.iter().filter(|part| (from.0..=to.0).contains(&part.start));
        let copy = parts.map(|part| {
            let start = if part.start == from.0 { from.1 } else { 0 };
            let end = if part.start == to.0 { to.1 } else { part.document.text.len() };
            part.document.copy(start..end)
        });
        Some(copy.collect())
    }

    /// The place in the text closest to a point, measured from the top left of the view. Above or
    /// below the view it scrolls.
    fn place_at(&mut self, at: Point<Pixels>, x: Pixels) -> Option<Place> {
        let last = self.rows().checked_sub(1)?;
        if at.y < px(0.) {
            self.move_rows(-1.);
        } else if at.y > self.height {
            self.move_rows(1.);
        }
        let y = at.y.clamp(px(0.), (self.height - px(1.)).max(px(0.)));
        let row = ((self.top + f64::from(y)) / line()) as usize;
        let (part, within) = self.find(row.min(last))?;
        let part = &self.parts[part];
        let range = part.document.rows.get(within)?;
        if row > last {
            return Some((part.start, range.end));
        }
        let shown = self.shown.borrow();
        let layout = shown.iter().find(|(ix, _)| *ix == row).map(|(_, layout)| layout);
        let within = layout.map_or(0, |layout| {
            let line = layout.line_layout_for_index(0);
            line.map_or(0, |line| line.unwrapped_layout.closest_index_for_x(x - layout.bounds().left()))
        });
        Some((part.start, (range.start + within).min(range.end)))
    }

    /// `at` is measured from the top left of the view, `x` from the left of the window.
    pub fn press(&mut self, at: Point<Pixels>, x: Pixels, e: &MouseDownEvent) {
        if let Some(at) = self.place_at(at, x) {
            let from = self.selection.filter(|_| e.modifiers.shift).map_or(at, |(from, _)| from);
            self.selection = Some((from, at));
        }
    }

    pub fn follow(&mut self, at: Point<Pixels>, x: Pixels) {
        if let (Some(at), Some(selection)) = (self.place_at(at, x), &mut self.selection) {
            selection.1 = at;
        }
    }

    pub fn render(&self) -> gpui::Div {
        let first = (self.top / line()) as usize;
        let cut = (self.top - first as f64 * line()) as f32;
        let count = (self.height / LINE).ceil() as usize + 1;
        let color = theme().text_selection;
        let selected = self.selected().unwrap_or(((0, 0), (0, 0)));
        let mut layouts = self.shown.borrow_mut();
        layouts.clear();
        let rows = (first..first + count).map_while(|ix| {
            let (part, row) = self.find(ix)?;
            let part = &self.parts[part];
            let document = &part.document;
            let row = document.rows[row].clone();
            let mut text = document.text[row.clone()].to_string();
            let here = |offset: usize| (part.start, offset);
            // A selected line end shows as a space, so that empty lines are marked too.
            let mut end = row.end;
            let line_end = document.text.as_bytes().get(row.end) == Some(&b'\n');
            if line_end && (selected.0..selected.1).contains(&here(row.end)) {
                text.push(' ');
                end += 1;
            }
            let (from, to) = (selected.0.max(here(row.start)), selected.1.min(here(end)));
            let highlight = (from < to).then(|| {
                let style = HighlightStyle { background_color: Some(color.into()), ..Default::default() };
                (from.1 - row.start..to.1 - row.start, style)
            });
            let text = StyledText::new(text).with_highlights(highlight);
            layouts.push((ix, text.layout().clone()));
            Some(div().w_full().h(LINE).flex_none().whitespace_nowrap().child(text))
        });
        div().mt(px(-cut)).text_size(FONT).line_height(LINE).children(rows.collect::<Vec<_>>())
    }
}

fn wrap(document: &mut Document, width: Pixels, cx: &App) {
    let mut wrapper = cx.text_system().line_wrapper(mono_font(), FONT);
    document.wrap(|line| {
        let line = [LineFragment::text(line)];
        wrapper.wrap_line(&line, width, IndentAdjustment::NoIndent).map(|at| at.ix).collect()
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Hangul is two columns wide.
    fn document(source: &str) -> Document {
        Document::new(source, |c| if c.is_ascii() { 7. } else { 14. })
    }

    fn rows(document: &Document) -> Vec<&str> {
        document.rows.iter().map(|row| &document.text[row.clone()]).collect()
    }

    #[test]
    fn splits_and_wraps_lines() {
        let mut d = document("one\r\n\r\ntwo\rthree\n");
        d.wrap(|_| Vec::new());
        assert_eq!(rows(&d), ["one", "", "two", "three"]);
        d.wrap(|line| (2..line.len()).step_by(2).collect());
        assert_eq!(rows(&d), ["on", "e", "", "tw", "o", "th", "re", "e"]);
        assert_eq!(d.row_of(0), 0);
        assert_eq!(d.row_of(2), 1);
        assert_eq!(d.row_of(d.text.len()), 7);
        let mut empty = document("");
        empty.wrap(|_| Vec::new());
        assert!(empty.rows.is_empty());
    }

    #[test]
    fn tabs_reach_the_next_stop_and_are_copied_as_tabs() {
        let d = document("a\tb\n가나\tc\n12345678\td");
        assert_eq!(d.text, "a       b\n가나    c\n12345678        d");
        let eol = if cfg!(windows) { "\r\n" } else { "\n" };
        assert_eq!(d.copy(0..d.text.len()), format!("a\tb{eol}가나\tc{eol}12345678\td"));
        // Starts and ends inside a tab.
        assert_eq!(d.copy(3..9), "\tb");
        assert_eq!(d.copy(0..4), "a\t");
        assert_eq!(d.copy(8..9), "b");
        assert_eq!(d.copy(2..5), "\t");
    }

    fn text(content: &str) -> (tempfile::TempDir, Text) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.txt");
        std::fs::write(&path, content).unwrap();
        let file = Arc::new(FileBytes::open(path.to_str().unwrap()).unwrap());
        let mut text = Text::empty(file);
        text.height = LINE * 10.;
        (dir, text)
    }

    /// Like `load` and `put`, but without a window.
    fn load(text: &mut Text, what: Load) {
        let mut part = read(&text.file, what, |_| 7.).unwrap();
        part.document.wrap(|_| Vec::new());
        match what {
            Load::Next(_) => text.parts.push_back(part),
            Load::Before(_) => {
                text.top += part.document.rows.len() as f64 * line();
                text.parts.push_front(part);
            }
            _ => text.parts = [part].into(),
        }
        text.forget();
    }

    fn top_line(text: &Text) -> &str {
        let (part, row) = text.find((text.top / line()) as usize).unwrap();
        let document = &text.parts[part].document;
        &document.text[document.rows[row].clone()]
    }

    #[test]
    fn a_large_file_is_read_in_parts() {
        let content: String = (0..400_000).map(|n| format!("{n:09}\n")).collect();
        let (_dir, mut text) = text(&content);
        load(&mut text, Load::At(2_000_005));
        text.top = 0.;
        assert_eq!(top_line(&text), "000200000");
        assert!(!text.starts() && !text.ends());
        let start = text.parts[0].start;
        load(&mut text, Load::Before(start));
        assert_eq!(top_line(&text), "000200000");
        assert_eq!(text.offset(), 2_000_000);
        text.move_rows(-1.);
        assert_eq!(top_line(&text), "000199999");
        let (at, shown) = text.scroll();
        assert!((0.49..0.51).contains(&at) && shown < 0.01);
        // Far enough down, what is at the top is let go of.
        for _ in 0..8 {
            text.top = text.max_top();
            let line = top_line(&text).to_string();
            let end = text.parts.back().unwrap().end;
            load(&mut text, Load::Next(end));
            assert_eq!(top_line(&text), line);
        }
        assert!(text.parts.len() <= PARTS + 1);
        load(&mut text, Load::End);
        text.top = text.max_top();
        assert_eq!((top_line(&text), text.scroll().0), ("000399990", 1.));
    }

    #[test]
    fn copies_across_parts() {
        let content: String = (0..60_000).map(|n| format!("{n:09}\n")).collect();
        let (_dir, mut text) = text(&content);
        load(&mut text, Load::At(0));
        assert!(!text.select_all());
        while !text.ends() {
            let end = text.parts.back().unwrap().end;
            load(&mut text, Load::Next(end));
        }
        assert!(text.parts.len() > 1 && text.select_all());
        let copied = text.copy().unwrap();
        assert_eq!(copied.replace("\r\n", "\n"), content);
        text.selection = Some(((0, 3), (0, 3)));
        assert_eq!(text.copy(), None);
    }
}
