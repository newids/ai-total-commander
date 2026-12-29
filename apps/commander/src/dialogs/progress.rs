use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui::{AnyElement, App, Context, DismissEvent, EventEmitter, FocusHandle, Window, div, prelude::*, px, relative};

use crate::i18n::{t, tf};
use crate::theme::theme;
use crate::ui::modal::{Frame, Modal};
use crate::ui::widgets::cut;

#[derive(Clone, Default)]
pub struct Current {
    pub done: usize,
    /// 0 while it is unknown.
    pub total: usize,
    pub current: Option<String>,
}

/// Shown while a plan runs. It cannot be closed.
pub struct ProgressDialog {
    title: String,
    progress: Arc<Mutex<Current>>,
}

impl ProgressDialog {
    pub fn new(title: String, progress: Arc<Mutex<Current>>, cx: &mut Context<Self>) -> Self {
        // The worker reports far more often than anyone can read, so look at it instead.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(50)).await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        })
        .detach();
        Self { title, progress }
    }
}

impl EventEmitter<DismissEvent> for ProgressDialog {}

impl Modal for ProgressDialog {
    fn frame(&self, _: &App) -> Frame {
        Frame { closable: false, ..Frame::new(self.title.clone()) }
    }

    fn stops(&self, _: &App) -> Vec<FocusHandle> {
        Vec::new()
    }

    fn body(&mut self, _: &mut Window, _: &mut Context<Self>) -> AnyElement {
        let c = theme();
        let now = self.progress.lock().map(|now| now.clone()).unwrap_or_default();
        let part = if now.total == 0 { 0. } else { now.done as f32 / now.total as f32 };
        let count = if now.total == 0 {
            t("progress.title")
        } else {
            tf("progress.of", &[("done", now.done.into()), ("total", now.total.into())])
        };
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(
                div()
                    .h(px(10.))
                    .rounded(px(5.))
                    .overflow_hidden()
                    .bg(c.line)
                    .child(div().h_full().w(relative(part)).rounded(px(5.)).bg(c.accent)),
            )
            .child(count)
            .child(cut(now.current.unwrap_or_default()).h(px(18.)).text_color(c.dim))
            .into_any_element()
    }
}
