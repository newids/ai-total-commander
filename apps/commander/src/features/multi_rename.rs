//! Multi-rename (MultiRenameDialog.svelte, rename.ts).
use gpui::{AnyElement, App, Context, DismissEvent, EventEmitter, FocusHandle, Window, div, prelude::*};

use crate::app::Commander;
use crate::commands::Command;
use crate::i18n::{pick, t};
use crate::ui::modal::{Frame, Modal};
use crate::ui::widgets::{Kind, Press, button};

pub const COMMANDS: &[Command] = &[Command::new("file.multiRename", ("여러 이름 바꾸기", "Multi-rename"), &["Ctrl+M"], open)];

fn open(app: &mut Commander, window: &mut Window, cx: &mut Context<Commander>) {
    app.open_modal(window, cx, |_, cx| MultiRenameDialog { close: cx.focus_handle() });
}

/// Placeholder.
struct MultiRenameDialog {
    close: FocusHandle,
}

impl EventEmitter<DismissEvent> for MultiRenameDialog {}

impl Modal for MultiRenameDialog {
    fn frame(&self, _: &App) -> Frame {
        Frame::new(t("mr.title"))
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
