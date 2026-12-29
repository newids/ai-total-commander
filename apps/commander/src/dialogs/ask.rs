use futures::channel::oneshot::Sender;
use gpui::{AnyElement, App, Context, DismissEvent, EventEmitter, FocusHandle, Window, div, prelude::*, px};

use crate::i18n::t;
use crate::ui::modal::{Frame, Modal};
use crate::ui::widgets::{Kind, Press, button};

/// A question with OK and Cancel.
pub struct AskDialog {
    title: String,
    body: String,
    ok: String,
    reply: Option<Sender<()>>,
    focus: [FocusHandle; 2],
}

impl AskDialog {
    pub fn new(title: String, body: String, ok: String, reply: Sender<()>, cx: &mut Context<Self>) -> Self {
        Self { title, body, ok, reply: Some(reply), focus: [cx.focus_handle(), cx.focus_handle()] }
    }
}

impl EventEmitter<DismissEvent> for AskDialog {}

impl Modal for AskDialog {
    fn frame(&self, _: &App) -> Frame {
        Frame::new(self.title.clone())
    }

    fn stops(&self, _: &App) -> Vec<FocusHandle> {
        self.focus.to_vec()
    }

    fn body(&mut self, _: &mut Window, _: &mut Context<Self>) -> AnyElement {
        div().children(self.body.lines().map(|line| div().child(line.to_string()))).into_any_element()
    }

    fn footer(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let ok = cx.listener(|this, _: &Press, _, cx| {
            if let Some(reply) = this.reply.take() {
                reply.send(()).ok();
            }
            cx.emit(DismissEvent);
        });
        let cancel = cx.listener(|_, _: &Press, _, cx| cx.emit(DismissEvent));
        let row = div()
            .flex()
            .gap(px(8.))
            .child(button("ok", self.ok.clone(), Kind::Primary, false, &self.focus[0], ok))
            .child(button("cancel", t("btn.cancel"), Kind::Normal, false, &self.focus[1], cancel));
        Some(row.into_any_element())
    }
}
