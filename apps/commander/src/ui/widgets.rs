//! Buttons, fields and other small parts, styled like app.css.
use gpui::{
    AnyView, App, Div, Entity, Context, FocusHandle, KeyDownEvent, MouseButton, Role, SharedString, Stateful, Window,
    div, prelude::*, px,
};

use super::input::TextInput;
use crate::icons::icon;
use crate::theme::theme;

/// A button or checkbox was used, by mouse or keyboard.
pub struct Press;

/// Calls `on` for a click, and for Enter or Space while `focus` is held. Unlike GPUI's own keyboard
/// click this acts on key down and ignores auto-repeat, so a key held since the previous dialog
/// never approves the next one.
fn pressable(
    el: Stateful<Div>,
    focus: &FocusHandle,
    on: impl Fn(&Press, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let on = std::rc::Rc::new(on);
    let by_key = on.clone();
    el.track_focus(focus)
        .capture_key_down(move |e: &KeyDownEvent, window, cx| {
            let key = e.keystroke.key.as_str();
            if e.keystroke.modifiers.modified() || !matches!(key, "enter" | "space") {
                return;
            }
            window.prevent_default();
            cx.stop_propagation();
            if !e.is_held {
                by_key(&Press, window, cx);
            }
        })
        .on_click(move |_, window, cx| on(&Press, window, cx))
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Kind {
    #[default]
    Normal,
    /// The button Enter is expected to press.
    Primary,
}

/// `on` is usually `cx.listener(|this, _: &Press, window, cx| ...)`.
pub fn button(
    id: &'static str,
    label: impl Into<SharedString>,
    kind: Kind,
    disabled: bool,
    focus: &FocusHandle,
    on: impl Fn(&Press, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let c = theme();
    let label = label.into();
    let el = div()
        .id(id)
        .role(Role::Button)
        .aria_label(label.clone())
        .flex()
        .flex_none()
        .items_center()
        .gap(px(5.))
        .h(px(28.))
        .px(px(14.))
        .border_1()
        .border_color(c.field_line)
        .rounded(px(4.))
        .bg(c.raised)
        .when(kind == Kind::Primary, |el| {
            el.bg(c.accent).border_color(c.accent).text_color(c.accent_text)
        })
        .child(label);
    if disabled {
        return el.opacity(0.5);
    }
    let ring = if kind == Kind::Primary { c.text } else { c.accent };
    pressable(el, focus, on)
        .hover(|s| s.border_color(if kind == Kind::Primary { c.text } else { c.accent }))
        .focus(move |s| {
            s.border_color(ring).shadow(vec![gpui::BoxShadow {
                color: ring.into(),
                offset: gpui::point(px(0.), px(0.)),
                blur_radius: px(0.),
                spread_radius: px(1.),
                inset: false,
            }])
        })
}

pub fn checkbox(
    id: &'static str,
    label: impl Into<SharedString>,
    checked: bool,
    focus: &FocusHandle,
    on: impl Fn(&Press, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let c = theme();
    let label = label.into();
    let el = div()
        .id(id)
        .role(Role::CheckBox)
        .aria_label(label.clone())
        .flex()
        .flex_none()
        .items_center()
        .gap(px(6.))
        .px(px(3.))
        .rounded(px(3.))
        .border_1()
        .border_color(gpui::transparent_black())
        .child(check_box(checked))
        .child(label);
    pressable(el, focus, on).focus(|s| s.border_color(c.accent))
}

/// Only the square.
pub fn check_box(checked: bool) -> Div {
    let c = theme();
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(14.))
        .border_1()
        .border_color(c.field_line)
        .rounded(px(2.))
        .when(checked, |el| el.child(icon("check", 11., c.text)))
}

/// Never takes the focus. Add `.id(..)` and `.on_click(..)`.
pub fn icon_button(name: &'static str, side: f32) -> Div {
    let c = theme();
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(24.))
        .rounded(px(3.))
        .hover(|s| s.bg(c.cursor))
        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
        .child(icon(name, side, c.dim))
}

/// The box around a text input in a dialog.
pub fn field(input: &Entity<TextInput>, window: &Window, cx: &App) -> Div {
    let c = theme();
    let focused = input.read(cx).focus.is_focused(window);
    div()
        .flex()
        .flex_none()
        .h(px(28.))
        .bg(c.panel)
        .rounded(px(4.))
        .map(|el| {
            if focused {
                el.border_2().border_color(c.accent)
            } else {
                el.border_1().p(px(1.)).border_color(c.field_line)
            }
        })
        .child(input.clone())
}

/// One line that ends in "…" when it does not fit.
pub fn cut(text: impl Into<SharedString>) -> Div {
    div().min_w_0().truncate().child(text.into())
}

/// For `.tooltip(tip("…"))` at the bottom of the window. The room around the text makes GPUI show it
/// above the pointer, clear of the buttons beside it.
pub fn tip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text = text.into();
    move |_, cx| cx.new(|_| Tip(text.clone())).into()
}

struct Tip(SharedString);

impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let c = theme();
        let text = div()
            .px(px(8.))
            .py(px(4.))
            .bg(c.raised)
            .text_color(c.text)
            .text_size(px(12.))
            .border_1()
            .border_color(c.field_line)
            .rounded(px(4.))
            .child(self.0.clone());
        div().pt(px(30.)).pb(px(18.)).child(text)
    }
}
