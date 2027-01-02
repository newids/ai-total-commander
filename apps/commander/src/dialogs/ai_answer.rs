//! The answer of a model to a question about documents.
use cmdr_ai::documents::{Answered, Quote};
use gpui::{
    AnyElement, App, ClipboardItem, Context, DismissEvent, EventEmitter, FocusHandle, KeyDownEvent, Role, ScrollHandle, Window,
    div, point, prelude::*, px,
};

use crate::i18n::{pick, t};
use crate::icons::icon;
use crate::keymap::chord_of;
use crate::theme::theme;
use crate::ui::modal::{Frame, Modal};
use crate::ui::widgets::{Kind, Press, button};

pub struct AnswerDialog {
    answer: Answered,
    /// Which model answered.
    from: String,
    copied: bool,
    scroll: ScrollHandle,
    /// The text, which the arrow keys scroll.
    text: FocusHandle,
    /// Copy, close.
    buttons: [FocusHandle; 2],
}

impl AnswerDialog {
    pub fn new(answer: Answered, from: String, cx: &mut Context<Self>) -> Self {
        Self {
            answer,
            from,
            copied: false,
            scroll: ScrollHandle::new(),
            text: cx.focus_handle(),
            buttons: std::array::from_fn(|_| cx.focus_handle()),
        }
    }

    fn scroll_by(&self, rows: f32) {
        let at = self.scroll.offset();
        let lowest = -self.scroll.max_offset().y;
        self.scroll.set_offset(point(at.x, (at.y - px(rows * 18.)).clamp(lowest, px(0.))));
    }

    fn whole(&self) -> String {
        let mut text = self.answer.answer.clone();
        if !self.answer.quotes.is_empty() {
            text += &format!("\n\n{}\n", pick("근거로 든 부분", "Quotes"));
        }
        for quote in &self.answer.quotes {
            text += &format!("- {} ({}): {}\n", quote.document, state(quote), quote.text);
        }
        text
    }
}

fn state(quote: &Quote) -> &'static str {
    if quote.found {
        pick("문서에 있는 문장", "found in the document")
    } else {
        pick("문서에서 찾지 못한 문장", "not found in the document")
    }
}

impl EventEmitter<DismissEvent> for AnswerDialog {}

impl Modal for AnswerDialog {
    fn frame(&self, _: &App) -> Frame {
        Frame::new(pick("문서에 대한 AI 답변", "AI answer about the documents")).width(720.)
    }

    fn stops(&self, _: &App) -> Vec<FocusHandle> {
        vec![self.text.clone(), self.buttons[0].clone(), self.buttons[1].clone()]
    }

    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.text.is_focused(window) {
            return false;
        }
        match chord_of(e).as_str() {
            "Up" => self.scroll_by(-2.),
            "Down" => self.scroll_by(2.),
            "PageUp" => self.scroll_by(-18.),
            "PageDown" => self.scroll_by(18.),
            "Home" => self.scroll_by(-1e6),
            "End" => self.scroll_by(1e6),
            _ => return false,
        }
        cx.notify();
        true
    }

    fn body(&mut self, window: &mut Window, _: &mut Context<Self>) -> AnyElement {
        let c = theme();
        let lines = self.answer.answer.lines().map(|line| div().min_h(px(10.)).child(line.to_string()));
        let quotes = self.answer.quotes.iter().map(|quote| {
            let (name, color) = if quote.found { ("check", c.accent) } else { ("conflict", c.warn) };
            div()
                .flex()
                .gap(px(6.))
                .child(div().mt(px(3.)).child(icon(name, 14., color)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(div().text_color(c.dim).child(format!("{}: {}", quote.document, state(quote))))
                        .child(quote.text.clone()),
                )
        });
        let quotes: Vec<_> = quotes.collect();
        let heading = (!quotes.is_empty()).then(|| {
            div().mt(px(10.)).text_color(c.dim).child(pick("근거로 든 부분", "Quotes"))
        });
        let focused = self.text.is_focused(window);
        let note = pick(
            "AI가 만든 답이므로 틀릴 수 있습니다. 중요한 내용은 문서에서 확인하세요.",
            "Made by an AI and may be wrong. Check what matters in the documents.",
        );
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .id("answer")
                    .role(Role::Document)
                    .track_focus(&self.text)
                    .track_scroll(&self.scroll)
                    .max_h(window.viewport_size().height * 0.55)
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .p(px(10.))
                    .border_1()
                    .border_color(if focused { c.accent } else { c.line })
                    .rounded(px(4.))
                    .children(lines)
                    .children(heading)
                    .children(quotes),
            )
            .child(div().text_color(c.dim).child(format!("{note} ({})", self.from)))
            .into_any_element()
    }

    fn footer(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let copy = cx.listener(|this, _: &Press, _, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(this.whole()));
            this.copied = true;
            cx.notify();
        });
        let close = cx.listener(|_, _: &Press, _, cx| cx.emit(DismissEvent));
        let label = if self.copied { pick("복사했습니다", "Copied") } else { pick("답변 복사", "Copy the answer") };
        let row = div()
            .flex()
            .gap(px(8.))
            .child(button("copy", label, Kind::Normal, false, &self.buttons[0], copy))
            .child(button("close", t("btn.close"), Kind::Primary, false, &self.buttons[1], close));
        Some(row.into_any_element())
    }
}
