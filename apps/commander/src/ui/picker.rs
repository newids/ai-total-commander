//! A dialog with a search field and a list to choose from (Picker.svelte).
use gpui::{
    AnyElement, App, Context, DismissEvent, Entity, EventEmitter, FocusHandle, KeyDownEvent,
    MouseButton, ScrollHandle, SharedString, Subscription, Window, div, prelude::*, px, relative,
};

use super::input::{InputChanged, TextInput};
use super::modal::{Frame, Modal};
use super::widgets::{cut, field};
use crate::app::{Commander, Side};
use crate::i18n::t;
use crate::theme::theme;

#[derive(Clone)]
pub struct PickItem {
    pub id: String,
    pub label: SharedString,
    pub hint: SharedString,
}

type Search = Box<dyn Fn(&str) -> Vec<PickItem>>;
/// Called with the item under the cursor.
type Moved = Box<dyn Fn(&str, &mut Commander, &mut Context<Commander>)>;
type Pick = Box<dyn Fn(&str, &mut Commander, &mut Window, &mut Context<Commander>)>;

pub struct Picker {
    title: SharedString,
    side: Option<Side>,
    width: f32,
    input: Entity<TextInput>,
    search: Search,
    pick: Pick,
    moved: Option<Moved>,
    items: Vec<PickItem>,
    index: usize,
    scroll: ScrollHandle,
    _changed: Subscription,
}

impl Picker {
    /// `search` gets what was typed. `pick` runs after the dialog has closed. `placeholder` is a
    /// text key.
    pub fn new(
        title: impl Into<SharedString>,
        placeholder: &'static str,
        search: impl Fn(&str) -> Vec<PickItem> + 'static,
        pick: impl Fn(&str, &mut Commander, &mut Window, &mut Context<Commander>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let title = title.into();
        let label = title.clone();
        let input = cx.new(|cx| TextInput::new(label, placeholder, window, cx));
        let changed = cx.subscribe(&input, |this, input, _: &InputChanged, cx| {
            this.items = (this.search)(input.read(cx).text());
            this.go(0, cx);
        });
        Self {
            title,
            side: None,
            width: 520.,
            input,
            items: search(""),
            search: Box::new(search),
            pick: Box::new(pick),
            moved: None,
            index: 0,
            scroll: ScrollHandle::new(),
            _changed: changed,
        }
    }

    /// Opens over one pane instead of the middle of the window.
    pub fn over(self, side: Side, width: f32) -> Self {
        Self { side: Some(side), width, ..self }
    }

    pub fn wide(self, width: f32) -> Self {
        Self { width, ..self }
    }

    /// Starts at an item.
    pub fn at(mut self, id: &str) -> Self {
        self.index = self.items.iter().position(|item| item.id == id).unwrap_or(0);
        self.scroll.scroll_to_item(self.index);
        self
    }

    /// Shows the item under the cursor in the app, which is not darkened for it.
    pub fn on_move(self, moved: impl Fn(&str, &mut Commander, &mut Context<Commander>) + 'static) -> Self {
        Self { moved: Some(Box::new(moved)), ..self }
    }

    fn go(&mut self, index: usize, cx: &mut Context<Self>) {
        self.index = index;
        if let (Some(moved), Some(item)) = (&self.moved, self.items.get(index)) {
            Commander::handle(cx).update(cx, |app, cx| moved(&item.id, app, cx));
        }
        self.scroll.scroll_to_item(index);
        cx.notify();
    }

    fn choose(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.items.get(index).map(|item| item.id.clone()) else { return };
        cx.emit(DismissEvent);
        let this = cx.entity();
        let app = Commander::handle(cx);
        window.defer(cx, move |window, cx| {
            app.update(cx, |app, cx| {
                // Taken out for the call, because it may open another picker.
                let pick = this.update(cx, |this, _| std::mem::replace(&mut this.pick, Box::new(|_, _, _, _| ())));
                pick(&id, app, window, cx);
            });
        });
    }
}

impl EventEmitter<DismissEvent> for Picker {}

impl Modal for Picker {
    fn frame(&self, _: &App) -> Frame {
        Frame { side: self.side, shade: self.moved.is_none(), ..Frame::new(self.title.clone()).width(self.width) }
    }

    fn stops(&self, cx: &App) -> Vec<FocusHandle> {
        vec![self.input.read(cx).focus.clone()]
    }

    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let n = self.items.len();
        if n == 0 {
            return false;
        }
        match e.keystroke.key.as_str() {
            "down" => self.go((self.index + 1) % n, cx),
            "up" => self.go((self.index + n - 1) % n, cx),
            "pagedown" => self.go((self.index + 10).min(n - 1), cx),
            "pageup" => self.go(self.index.saturating_sub(10), cx),
            "enter" if !e.is_held => self.choose(self.index, window, cx),
            _ => return false,
        }
        true
    }

    fn body(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let c = theme();
        let rows = self.items.iter().enumerate().map(|(i, item)| {
            div()
                .id(i)
                .flex()
                .flex_none()
                .items_center()
                .justify_between()
                .gap(px(16.))
                .h(px(26.))
                .px(px(7.))
                .border_1()
                .rounded(px(3.))
                .map(|el| {
                    if i == self.index {
                        el.bg(c.cursor).border_color(c.accent)
                    } else {
                        el.border_color(gpui::transparent_black()).hover(|s| s.bg(c.raised))
                    }
                })
                .map(|el| {
                    let (label, hint) = (cut(item.label.clone()), cut(item.hint.clone()).text_color(c.dim));
                    // A path gives way to the name; a key or a state is always shown whole.
                    if item.hint.chars().count() > 30 {
                        el.child(label.flex_none().max_w(relative(0.6))).child(hint)
                    } else {
                        el.child(label).child(hint.flex_none())
                    }
                })
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .on_click(cx.listener(move |this, _, window, cx| this.choose(i, window, cx)))
        });
        let rows: Vec<_> = rows.collect();
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(field(&self.input, window, cx))
            .child(
                div()
                    .id("picker-list")
                    .flex()
                    .flex_col()
                    .h(px(410.).min(window.viewport_size().height * 0.6))
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .when(rows.is_empty(), |el| {
                        el.child(div().p(px(8.)).text_color(c.dim).child(t("palette.none")))
                    })
                    .children(rows),
            )
            .into_any_element()
    }
}
