//! File viewer (ViewerDialog.svelte).
use gpui::{AnyElement, App, Context, DismissEvent, EventEmitter, FocusHandle, Window, div, prelude::*};

use crate::app::Commander;
use crate::commands::Command;
use crate::i18n::{pick, t};
use crate::ui::modal::{Frame, Modal};
use crate::ui::widgets::{Kind, Press, button};

pub const COMMANDS: &[Command] = &[Command::new("file.view", ("보기", "View"), &["F3"], open)];

fn open(app: &mut Commander, window: &mut Window, cx: &mut Context<Commander>) {
    app.open_modal(window, cx, |_, cx| ViewerDialog { close: cx.focus_handle() });
}

/// Placeholder.
struct ViewerDialog {
    close: FocusHandle,
}

impl EventEmitter<DismissEvent> for ViewerDialog {}

impl Modal for ViewerDialog {
    fn frame(&self, _: &App) -> Frame {
        Frame::new(pick("보기", "View"))
    }

    fn stops(&self, _: &App) -> Vec<FocusHandle> {
        vec![self.close.clone()]
    }

    fn body(&mut self, _: &mut Window, _: &mut Context<Self>) -> AnyElement {
        div().child(pick("아직 준비 중입니다", "Not ready yet")).into_any_element()
    }

    fn footer(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let close = cx.listener(|_, _: &Press, _, cx| cx.emit(DismissEvent));
        Some(button("close", t("btn.close"), Kind::Primary, false, &self.close, close).into_any_element())
    }
}
