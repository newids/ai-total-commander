use gpui::{Context, Div, FontWeight, MouseButton, Role, Stateful, Svg, Window, div, prelude::*, px, relative};

use crate::app::Commander;
use crate::commands::by_id;
use crate::i18n::pick;
use crate::icons::icon;
use crate::keymap::chord_label;
use crate::theme::theme;
use crate::ui::widgets::{cut, tip};

const KEYS: [&str; 5] = ["file.view", "file.copy", "file.move", "file.mkdir", "file.trash"];

impl Commander {
    /// The command line, and at its end the buttons for the layout and the settings.
    pub(super) fn render_command_line(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let c = theme();
        let focused = self.cmdline.read(cx).focus.is_focused(window);
        let line = div()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .h_full()
            .pl(px(8.))
            .pr(px(4.))
            .border_1()
            .border_color(if focused { c.accent } else { c.line })
            .bg(c.panel)
            .on_key_down(cx.listener(Self::cmdline_key))
            .child(cut(format!("{}>", self.tab().path)).max_w(relative(0.4)).text_color(c.dim))
            .child(self.cmdline.clone());
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.))
            .h(px(28.))
            .child(line)
            .child(self.render_presets(window, cx))
            .child(self.bottom_button("app.settings", icon("settings", 16., c.dim), false, cx).border_1().border_color(c.line).rounded(px(3.)))
    }

    /// One button for each arrangement of the main area.
    fn render_presets(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let c = theme();
        let now = self.layout.preset();
        let wide = window.viewport_size().width >= px(900.);
        let choice = |n: u8, id: &'static str, name: &'static str| {
            let on = now == Some(n);
            let image = icon(name, 18., if on { c.accent_text } else { c.dim });
            let button = self.bottom_button(id, image, on, cx);
            button.role(Role::RadioButton).aria_selected(on)
        };
        div()
            .id("presets")
            .role(Role::RadioGroup)
            .aria_label(pick("화면 배치", "Layout"))
            .flex()
            .flex_none()
            .items_center()
            .h_full()
            .border_1()
            .border_color(c.line)
            .rounded(px(3.))
            .overflow_hidden()
            .bg(c.raised)
            .when(wide, |el| el.child(div().px(px(8.)).text_color(c.dim).child(pick("배치", "Layout"))))
            .child(choice(1, "layout.preset1", "preset1"))
            .child(choice(2, "layout.preset2", "preset2"))
            .child(choice(3, "layout.preset3", "preset3"))
            .child(choice(4, "layout.preset4", "preset4"))
    }

    /// An icon that runs a command and says which one.
    fn bottom_button(&self, id: &'static str, image: Svg, on: bool, cx: &Context<Self>) -> Stateful<Div> {
        let c = theme();
        let label = by_id(id).map_or("", |command| command.label());
        div()
            .id(id)
            .role(Role::Button)
            .aria_label(label)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .w(px(30.))
            .h_full()
            .map(|el| if on { el.bg(c.accent) } else { el.bg(c.raised).hover(|s| s.bg(c.cursor)) })
            .tooltip(tip(label))
            .child(image)
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .on_click(cx.listener(move |this, _, window, cx| {
                this.focus_main(window, cx);
                this.run(id, window, cx);
            }))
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
                        .children(command.chords().first().map(|key| chord_label(key))),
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
