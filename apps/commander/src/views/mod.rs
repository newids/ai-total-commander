//! Drawing of the main window. The dialogs draw themselves.
mod bottom_bar;
mod file_list;
mod pane;
mod plan_view;

use gpui::{
    Context, Font, FontFallbacks, MouseButton, MouseMoveEvent, Window, div, font, prelude::*, px,
};

use crate::app::Commander;
use crate::theme::theme;

/// Same families as --font in app.css.
pub fn ui_font() -> Font {
    Font {
        fallbacks: Some(FontFallbacks::from_fonts(vec!["Malgun Gothic".into()])),
        ..font("Segoe UI")
    }
}

/// Same families as --mono in app.css, for file contents.
#[allow(dead_code, reason = "for features")]
pub fn mono_font() -> Font {
    Font {
        fallbacks: Some(FontFallbacks::from_fonts(vec!["Consolas".into(), "Malgun Gothic".into()])),
        ..font("Cascadia Mono")
    }
}

impl Render for Commander {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = theme();
        div()
            .id("app")
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(4.))
            .p(px(4.))
            .bg(c.bg)
            .text_color(c.text)
            .font(ui_font())
            .text_size(px(13.))
            .line_height(px(18.2))
            .capture_key_down(cx.listener(Self::key_down))
            .when(self.resizing.is_some(), |el| {
                el.on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                    if e.dragging() {
                        this.resize_column(e.position.x, cx);
                    } else {
                        this.resizing = None;
                    }
                }))
                .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, _| this.resizing = None))
            })
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .gap(px(4.))
                    .child(self.render_side(0, window, cx))
                    .child(self.render_side(1, window, cx)),
            )
            .children(self.render_plan_bar(cx))
            .child(self.render_command_line(window, cx))
            .child(self.render_keys(cx))
            .children(self.modals.iter().map(|modal| modal.view.clone()))
    }
}
