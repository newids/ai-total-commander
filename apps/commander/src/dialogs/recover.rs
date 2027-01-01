use cmdr_core::Interrupted;
use gpui::{AnyElement, App, Context, DismissEvent, EventEmitter, FocusHandle, Window, div, prelude::*, px};

use crate::app::Commander;
use crate::format::format_date;
use crate::i18n::{t, tf};
use crate::theme::theme;
use crate::ui::modal::{Frame, Modal};
use crate::ui::widgets::{Kind, Press, button};

/// Asks at startup what to do with a batch that was cut off. Closing it asks again next time.
pub struct RecoverDialog {
    found: Interrupted,
    /// Continue, undo, leave.
    focus: [FocusHandle; 3],
}

impl RecoverDialog {
    pub fn new(found: Interrupted, cx: &mut Context<Self>) -> Self {
        Self { found, focus: std::array::from_fn(|_| cx.focus_handle()) }
    }

    fn can_continue(&self) -> bool {
        !self.found.undoing && self.found.remaining > 0
    }
}

impl EventEmitter<DismissEvent> for RecoverDialog {}

impl Modal for RecoverDialog {
    fn frame(&self, _: &App) -> Frame {
        Frame::new(t("recover.title")).width(560.)
    }

    fn stops(&self, _: &App) -> Vec<FocusHandle> {
        let shown = [self.can_continue(), self.found.batch.undoable, true];
        self.focus.iter().zip(shown).filter(|(_, shown)| *shown).map(|(focus, _)| focus.clone()).collect()
    }

    fn body(&mut self, _: &mut Window, _: &mut Context<Self>) -> AnyElement {
        let c = theme();
        let Interrupted { batch, undoing, remaining, incomplete } = &self.found;
        let time = format_date(Some(batch.timestamp_ms));
        let left = (*remaining).into();
        let (what, counts) = if *undoing {
            ("recover.undo", tf("recover.left", &[("left", left)]))
        } else {
            let counts = [("n", batch.op_count.into()), ("done", batch.done_count.into()), ("left", left)];
            ("recover.run", tf("recover.counts", &counts))
        };
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(tf(what, &[("time", time.into())]))
            .children(batch.command.clone().map(|command| div().text_color(c.dim).child(command)))
            .child(counts)
            .children(incomplete.clone().map(|path| {
                div()
                    .child(format!("{}: {path}", t("recover.incomplete")))
                    .child(div().text_color(c.dim).child(t("recover.incompleteNote")))
            }))
            .into_any_element()
    }

    fn footer(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        // The app is told after this dialog is gone, because it opens the next one.
        let resume = cx.listener(|this, _: &Press, window, cx| {
            let id = this.found.batch.batch_id.clone();
            cx.emit(DismissEvent);
            window.defer(cx, move |window, cx| {
                Commander::handle(cx).update(cx, |app, cx| app.resume(id, window, cx));
            });
        });
        let undo = cx.listener(|this, _: &Press, window, cx| {
            let batch = this.found.batch.clone();
            cx.emit(DismissEvent);
            window.defer(cx, move |window, cx| {
                Commander::handle(cx).update(cx, |app, cx| app.undo(batch, window, cx));
            });
        });
        let leave = cx.listener(|this, _: &Press, window, cx| {
            let id = this.found.batch.batch_id.clone();
            cx.emit(DismissEvent);
            window.defer(cx, move |_, cx| {
                Commander::handle(cx).update(cx, |app, cx| app.leave_interrupted(id, cx));
            });
        });
        let undo_text = t(if self.found.undoing { "recover.goOn" } else { "recover.takeBack" });
        let row = div()
            .flex()
            .gap(px(8.))
            .when(self.can_continue(), |el| {
                el.child(button("continue", t("recover.continue"), Kind::Primary, false, &self.focus[0], resume))
            })
            .when(self.found.batch.undoable, |el| {
                el.child(button("undo", undo_text, Kind::Normal, false, &self.focus[1], undo))
            })
            .child(button("leave", t("recover.leave"), Kind::Normal, false, &self.focus[2], leave));
        Some(row.into_any_element())
    }
}
