use std::collections::HashMap;

use cmdr_core::{BatchResult, OpStatus};
use gpui::{AnyElement, App, Context, DismissEvent, EventEmitter, FocusHandle, Window, div, prelude::*, px};

use crate::flow::summary;
use crate::i18n::{result_text, t};
use crate::icons::icon;
use crate::theme::theme;
use crate::ui::list::{ListState, ROW, virtual_list};
use crate::ui::modal::{Frame, Modal};
use crate::ui::widgets::{Kind, Press, button, cut};

struct Row {
    failed: bool,
    name: String,
    message: String,
}

/// What a plan did not do, and why.
pub struct ResultDialog {
    summary: String,
    rows: Vec<Row>,
    list: ListState,
    close: FocusHandle,
}

impl ResultDialog {
    /// `names` by operation id.
    pub fn new(result: BatchResult, names: HashMap<String, String>, cx: &mut Context<Self>) -> Self {
        let left = result.results.iter().filter(|r| r.status != OpStatus::Done);
        let mut rows: Vec<_> = left
            .map(|r| Row {
                failed: r.status == OpStatus::Failed,
                name: names.get(&r.op_id).cloned().unwrap_or_default(),
                message: result_text(r.message.as_deref()),
            })
            .collect();
        rows.sort_by_key(|row| !row.failed);
        Self { summary: summary(&result), rows, list: ListState::new(), close: cx.focus_handle() }
    }
}

impl EventEmitter<DismissEvent> for ResultDialog {}

impl Modal for ResultDialog {
    fn frame(&self, _: &App) -> Frame {
        Frame::new(t("result.title")).width(640.)
    }

    fn stops(&self, _: &App) -> Vec<FocusHandle> {
        vec![self.close.clone()]
    }

    fn body(&mut self, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let c = theme();
        let this = cx.entity();
        let rows = virtual_list("results", self.rows.len(), &self.list, move |range, _, cx| {
            let c = theme();
            let rows = &this.read(cx).rows[range];
            rows.iter()
                .map(|row| {
                    let (glyph, state, color) = if row.failed {
                        ("blocked", "result.failed", c.bad)
                    } else {
                        ("excluded", "result.skipped", c.text)
                    };
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .w_full()
                        .h(ROW)
                        .px(px(10.))
                        .child(
                            div()
                                .flex()
                                .flex_none()
                                .items_center()
                                .gap(px(5.))
                                .w(px(84.))
                                .text_color(color)
                                .child(icon(glyph, 14., color))
                                .child(t(state)),
                        )
                        .child(cut(row.name.clone()).flex_basis(px(200.)).flex_grow_1())
                        .child(cut(row.message.clone()).flex_basis(px(280.)).flex_grow_1().text_color(c.dim))
                        .into_any_element()
                })
                .collect()
        });
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(self.summary.clone())
            .child(
                div()
                    .flex()
                    .h(ROW * self.rows.len().min(12) as f32 + px(2.))
                    .border_1()
                    .border_color(c.line)
                    .rounded(px(4.))
                    .child(rows),
            )
            .into_any_element()
    }

    fn footer(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let close = cx.listener(|_, _: &Press, _, cx| cx.emit(DismissEvent));
        Some(button("close", t("btn.close"), Kind::Primary, false, &self.close, close).into_any_element())
    }
}
