//! Dialogs. A dialog is an entity that implements [`Modal`]; `Commander::open_modal` shows it over
//! the panes. This file draws the frame and does what all dialogs share: the focus stays inside, Tab
//! goes round, Escape and the close button dismiss it, and the focus returns when it is gone.
//!
//! Text inputs swallow the Enter and Escape that end an input-method composition, so a dialog only
//! ever sees the ones that are meant for it.
use gpui::{
    AnyElement, AnyView, App, BoxShadow, Context, DismissEvent, Entity, EntityId, EventEmitter,
    FocusHandle, FontWeight, KeyDownEvent, MouseButton, Role, SharedString, Subscription, Window,
    div, point, prelude::*, px,
};

use super::widgets::{cut, icon_button};
use crate::app::{Commander, Side};
use crate::theme::theme;

pub struct Frame {
    pub title: SharedString,
    pub width: f32,
    /// Fixed height as a part of the window's. None fits the content.
    pub height: Option<f32>,
    /// Over that pane instead of the middle of the window.
    pub side: Option<Side>,
    /// Escape and the close button work.
    pub closable: bool,
    /// Darkens what is behind it.
    pub shade: bool,
}

impl Frame {
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self { title: title.into(), width: 460., height: None, side: None, closable: true, shade: true }
    }

    pub fn width(self, width: f32) -> Self {
        Self { width, ..self }
    }
}

/// To close itself, a dialog calls `cx.emit(DismissEvent)`.
pub trait Modal: EventEmitter<DismissEvent> + Sized + 'static {
    fn frame(&self, cx: &App) -> Frame;

    /// What can be focused, in Tab order. Leave out disabled buttons.
    fn stops(&self, cx: &App) -> Vec<FocusHandle>;

    /// Focused when the dialog opens. The first stop by default.
    fn initial_focus(&self, cx: &App) -> Option<FocusHandle> {
        self.stops(cx).into_iter().next()
    }

    /// Laid out as a column; scrolls when it is too high.
    fn body(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement;

    /// Buttons on the right, primary one first.
    fn footer(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<AnyElement> {
        None
    }

    /// A key that the focused field or button did not use. Return true if it was used; otherwise
    /// Escape closes the dialog and Tab moves the focus. Do not return true for other keys: a used
    /// key types no character.
    fn key(&mut self, _: &KeyDownEvent, _: &mut Window, _: &mut Context<Self>) -> bool {
        false
    }
}

struct ModalView<M> {
    modal: Entity<M>,
    root: FocusHandle,
}

/// An open dialog, as kept by [`Commander`].
pub struct OpenModal {
    pub id: EntityId,
    pub view: AnyView,
    root: FocusHandle,
    /// The last focus inside, for when another dialog above this one closes.
    pub last_focus: FocusHandle,
    _dismiss: Subscription,
}

impl OpenModal {
    pub fn has_focus(&self, window: &Window, cx: &App) -> bool {
        self.root.contains_focused(window, cx)
    }
}

impl Commander {
    /// Shows a dialog on top of everything and returns its entity.
    pub fn open_modal<M: Modal>(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        build: impl FnOnce(&mut Window, &mut Context<M>) -> M,
    ) -> Entity<M> {
        let modal = cx.new(|cx| build(window, cx));
        self.show_modal(&modal, window, cx);
        modal
    }

    /// Shows a dialog that was made before, as it was left.
    pub fn show_modal<M: Modal>(&mut self, modal: &Entity<M>, window: &mut Window, cx: &mut Context<Self>) {
        if let (Some(top), Some(focus)) = (self.modals.last_mut(), window.focused(cx)) {
            top.last_focus = focus;
        }
        let modal = modal.clone();
        let id = modal.entity_id();
        let root = cx.focus_handle();
        let focus = modal.read(cx).initial_focus(cx).unwrap_or_else(|| root.clone());
        let view = cx.new(|cx| {
            cx.observe(&modal, |_, _, cx| cx.notify()).detach();
            ModalView { modal: modal.clone(), root: root.clone() }
        });
        let dismiss = cx.subscribe_in(&modal, window, move |this, _, _: &DismissEvent, window, cx| {
            this.close_modal(id, window, cx);
        });
        self.modals.push(OpenModal {
            id,
            view: view.into(),
            root,
            last_focus: focus.clone(),
            _dismiss: dismiss,
        });
        focus.focus(window, cx);
        cx.notify();
    }

    pub fn close_modal(&mut self, id: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(at) = self.modals.iter().position(|m| m.id == id) else { return };
        self.modals.remove(at);
        // Closing one that lies below another leaves the focus alone.
        if at == self.modals.len() {
            match self.modals.last() {
                Some(top) => top.last_focus.clone().focus(window, cx),
                None => self.focus_main(window, cx),
            }
        }
        cx.notify();
    }
}

impl<M: Modal> ModalView<M> {
    fn key_down(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let m = e.keystroke.modifiers;
        let used = self.modal.update(cx, |modal, cx| {
            if modal.key(e, window, cx) {
                return true;
            }
            match e.keystroke.key.as_str() {
                "escape" => {
                    if modal.frame(cx).closable && !e.is_held {
                        cx.emit(DismissEvent);
                    }
                    true
                }
                "tab" if !m.control && !m.alt => {
                    let stops = modal.stops(cx);
                    if stops.is_empty() {
                        return true;
                    }
                    let at = stops.iter().position(|stop| stop.is_focused(window));
                    let next = match (at, m.shift) {
                        (Some(at), false) => (at + 1) % stops.len(),
                        (Some(at), true) => (at + stops.len() - 1) % stops.len(),
                        (None, false) => 0,
                        (None, true) => stops.len() - 1,
                    };
                    stops[next].focus(window, cx);
                    true
                }
                _ => false,
            }
        });
        if used {
            cx.stop_propagation();
            cx.notify();
        }
    }
}

impl<M: Modal> Render for ModalView<M> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = theme();
        let frame = self.modal.read(cx).frame(cx);
        let (body, footer) = self.modal.update(cx, |modal, cx| {
            // A button that just became disabled, or was removed, may have had the focus.
            let stops = modal.stops(cx);
            if window.focused(cx).is_none_or(|f| f != self.root && !stops.contains(&f))
                && self.root.contains_focused(window, cx)
                && let Some(first) = modal.initial_focus(cx)
            {
                first.focus(window, cx);
            }
            (modal.body(window, cx), modal.footer(window, cx))
        });
        let room = window.viewport_size();
        let modal = self.modal.clone();
        div()
            .id("backdrop")
            .track_focus(&self.root)
            .absolute()
            .inset_0()
            .flex()
            .map(|el| match frame.side {
                None => el.items_center().justify_center(),
                Some(side) => el.items_start().pt(px(60.)).pl(if side == 0 {
                    px(12.)
                } else {
                    room.width / 2. + px(6.)
                }),
            })
            .when(frame.shade, |el| el.bg(c.shade))
            .occlude()
            .on_key_down(cx.listener(Self::key_down))
            // A click beside the fields leaves the focus where it is.
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            .child(
                div()
                    .id("dialog")
                    .role(Role::Dialog)
                    .aria_label(frame.title.clone())
                    .flex()
                    .flex_col()
                    .w(px(frame.width).min(room.width - px(32.)))
                    .max_h(room.height - px(64.))
                    .when_some(frame.height, |el, part| el.h(room.height * part))
                    .overflow_hidden()
                    .bg(c.panel)
                    .border_1()
                    .border_color(c.field_line)
                    .rounded(px(6.))
                    .shadow(vec![BoxShadow {
                        color: c.shadow.into(),
                        offset: point(px(0.), px(8.)),
                        blur_radius: px(28.),
                        spread_radius: px(0.),
                        inset: false,
                    }])
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_between()
                            .h(px(41.))
                            .pl(px(16.))
                            .pr(px(8.))
                            .border_b_1()
                            .border_color(c.line)
                            .child(cut(frame.title).font_weight(FontWeight::SEMIBOLD))
                            .when(frame.closable, |el| {
                                el.child(icon_button("close", 14.).id("close").on_click(move |_, _, cx| {
                                    modal.update(cx, |_, cx| cx.emit(DismissEvent));
                                }))
                            }),
                    )
                    .child(
                        div()
                            .id("dialog-body")
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .px(px(16.))
                            .py(px(14.))
                            .child(body),
                    )
                    .children(footer.map(|footer| {
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_end()
                            .gap(px(8.))
                            .px(px(16.))
                            .py(px(10.))
                            .border_t_1()
                            .border_color(c.line)
                            .bg(c.raised)
                            .child(footer)
                    })),
            )
    }
}
