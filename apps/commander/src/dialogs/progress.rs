use std::sync::{Arc, Mutex};
use std::time::Duration;

use cmdr_core::Cancel;
use gpui::{
    AnyElement, App, Context, DismissEvent, EventEmitter, FocusHandle, KeyDownEvent, Window, div, prelude::*, px,
    relative,
};

use crate::i18n::{t, tf};
use crate::theme::theme;
use crate::ui::modal::{Frame, Modal};
use crate::ui::widgets::{Kind, Press, button, cut};

#[derive(Clone, Default)]
pub struct Current {
    pub done: usize,
    /// 0 while it is unknown.
    pub total: usize,
    pub current: Option<String>,
}

/// Shown while a plan runs. It cannot be closed, only asked to stop.
pub struct ProgressDialog {
    title: String,
    progress: Arc<Mutex<Current>>,
    cancel: Cancel,
    stop: FocusHandle,
}

impl ProgressDialog {
    pub fn new(title: String, progress: Arc<Mutex<Current>>, cancel: Cancel, cx: &mut Context<Self>) -> Self {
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
        Self { title, progress, cancel, stop: cx.focus_handle() }
    }
}

impl EventEmitter<DismissEvent> for ProgressDialog {}

impl Modal for ProgressDialog {
    fn frame(&self, _: &App) -> Frame {
        Frame { closable: false, ..Frame::new(self.title.clone()) }
    }

    fn stops(&self, _: &App) -> Vec<FocusHandle> {
        if self.cancel.requested() { Vec::new() } else { vec![self.stop.clone()] }
    }

    /// The dialog appears on its own, so a key meant for something else must not stop the work.
    fn initial_focus(&self, _: &App) -> Option<FocusHandle> {
        None
    }

    fn footer(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let stopping = self.cancel.requested();
        let label = t(if stopping { "progress.stopping" } else { "progress.stop" });
        let stop = cx.listener(|this, _: &Press, _, cx| {
            this.cancel.request();
            cx.notify();
        });
        Some(button("stop", label, Kind::Normal, stopping, &self.stop, stop).into_any_element())
    }

    fn key(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) -> bool {
        let escape = e.keystroke.key == "escape" && !e.keystroke.modifiers.modified() && !e.is_held;
        if escape {
            self.cancel.request();
            cx.notify();
        }
        escape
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
