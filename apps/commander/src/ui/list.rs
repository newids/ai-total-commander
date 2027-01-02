//! A virtualized list of 23 px rows with its own scrollbar (VirtualList.svelte).
use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, Div, ElementId, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, ScrollStrategy, UniformListScrollHandle, Window, canvas, div, fill, point,
    prelude::*, px, size, uniform_list,
};

use crate::theme::theme;

pub const ROW: Pixels = px(23.);
pub const SCROLLBAR_W: Pixels = px(15.);

/// Scroll position of one list. Keep it in the owner's state; clones share the position.
#[derive(Clone, Default)]
pub struct ListState {
    scroll: UniformListScrollHandle,
    /// Where the scrollbar thumb is held, from its top.
    grab: Rc<Cell<Option<Pixels>>>,
}

impl ListState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Scrolls just far enough to show the row.
    pub fn reveal(&self, ix: usize) {
        self.scroll.scroll_to_item(ix, ScrollStrategy::Nearest);
    }

    /// Scrolls so that there are rows on both sides, unless the row is shown already.
    pub fn reveal_centered(&self, ix: usize) {
        self.scroll.scroll_to_item(ix, ScrollStrategy::Center);
    }

    /// How far PageUp and PageDown move.
    pub fn page_rows(&self) -> usize {
        self.page_rows_of(ROW)
    }

    /// The same for rows of another height.
    pub fn page_rows_of(&self, row: Pixels) -> usize {
        let height = self.scroll.0.borrow().base_handle.bounds().size.height;
        ((height / row).floor() as usize).saturating_sub(1).max(1)
    }

    /// Scrolls without a cursor, by rows.
    pub fn scroll_by(&self, rows: isize) {
        let handle = self.scroll.0.borrow().base_handle.clone();
        let y = handle.offset().y - ROW * rows as f32;
        handle.set_offset(point(px(0.), y.clamp(-handle.max_offset().y, px(0.))));
    }

    /// Scrollbar track, and top and height of the thumb in it. None while everything fits.
    fn thumb(&self) -> Option<(Bounds<Pixels>, Pixels, Pixels)> {
        let state = self.scroll.0.borrow();
        let track = state.base_handle.bounds();
        let max = state.base_handle.max_offset().y;
        let view = track.size.height;
        if max <= px(0.) || view <= px(0.) {
            return None;
        }
        let height = (view * (view / (view + max))).max(px(20.)).min(view);
        let part = (-state.base_handle.offset().y / max).clamp(0., 1.);
        Some((track, (view - height) * part, height))
    }

    fn drag_to(&self, y: Pixels) {
        let (Some(grab), Some((track, _, height))) = (self.grab.get(), self.thumb()) else { return };
        let part = (y - track.origin.y - grab) / (track.size.height - height);
        let handle = self.scroll.0.borrow().base_handle.clone();
        handle.set_offset(point(px(0.), -(handle.max_offset().y * part.clamp(0., 1.))));
    }
}

/// Fills its parent. `rows` draws the rows of the given range, each [`ROW`] high.
pub fn virtual_list(
    id: impl Into<ElementId>,
    count: usize,
    state: &ListState,
    rows: impl Fn(Range<usize>, &mut Window, &mut App) -> Vec<AnyElement> + 'static,
) -> Div {
    let (press, paint) = (state.clone(), state.clone());
    div()
        .flex()
        .flex_1()
        .min_h_0()
        .min_w_0()
        .child(uniform_list(id, count, rows).track_scroll(&state.scroll).flex_1().min_w_0().h_full())
        .child(
            div()
                .w(SCROLLBAR_W)
                .h_full()
                .flex_none()
                .on_mouse_down(MouseButton::Left, move |e: &MouseDownEvent, window, cx| {
                    let Some((track, top, height)) = press.thumb() else { return };
                    let y = e.position.y - track.origin.y;
                    let on_thumb = y >= top && y <= top + height;
                    press.grab.set(Some(if on_thumb { y - top } else { height / 2. }));
                    press.drag_to(e.position.y);
                    window.prevent_default();
                    cx.stop_propagation();
                    window.refresh();
                })
                // Painted after the list, so it sees this frame's scroll position.
                .child(canvas(|_, _, _| (), move |bounds, _, window, _| paint.paint(bounds, window)).size_full()),
        )
}

impl ListState {
    fn paint(self, bounds: Bounds<Pixels>, window: &mut Window) {
        if self.grab.get().is_some() {
            let state = self.clone();
            window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, _| {
                if phase.bubble() {
                    if e.dragging() {
                        state.drag_to(e.position.y);
                    } else {
                        state.grab.set(None);
                    }
                    window.refresh();
                }
            });
            let state = self.clone();
            window.on_mouse_event(move |_: &MouseUpEvent, _, _, _| state.grab.set(None));
        }
        let Some((_, top, height)) = self.thumb() else { return };
        window.paint_quad(fill(bounds, theme().scroll_track));
        let thumb = Bounds::new(
            point(bounds.origin.x + px(4.), bounds.origin.y + top),
            size(px(7.), height),
        );
        window.paint_quad(fill(thumb, theme().scroll_thumb).corner_radii(px(3.5)));
    }
}
