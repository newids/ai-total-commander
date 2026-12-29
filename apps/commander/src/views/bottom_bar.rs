use gpui::{Context, FontWeight, MouseButton, Window, div, prelude::*, px, relative};

use crate::app::Commander;
use crate::commands::by_id;
use crate::keymap::chord_label;
use crate::theme::theme;
use crate::ui::widgets::cut;

const KEYS: [&str; 5] = ["file.view", "file.copy", "file.move", "file.mkdir", "file.trash"];

impl Commander {
    pub(super) fn render_command_line(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let c = theme();
        let focused = self.cmdline.read(cx).focus.is_focused(window);
        div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(28.))
            .pl(px(8.))
            .pr(px(4.))
            .border_1()
            .border_color(if focused { c.accent } else { c.line })
            .bg(c.panel)
            .on_key_down(cx.listener(Self::cmdline_key))
            .child(cut(format!("{}>", self.tab().path)).max_w(relative(0.4)).text_color(c.dim))
            .child(self.cmdline.clone())
    }

    pub(super) fn render_keys(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let c = theme();
        div().flex().flex_none().gap(px(4.)).children(KEYS.iter().filter_map(|id| by_id(id)).map(|command| {
            div()
                .id(command.id)
                .flex()
                .flex_1()
                .items_center()
                .justify_center()
                .gap(px(6.))
                .h(px(26.))
                .border_1()
                .border_color(c.line)
                .rounded(px(3.))
                .bg(c.raised)
                .hover(|s| s.border_color(c.accent))
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(c.accent)
                        .children(command.keys.first().map(|key| chord_label(key))),
                )
                .child(command.label())
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.focus_main(window, cx);
                    this.run(command.id, window, cx);
                }))
        }))
    }
}
