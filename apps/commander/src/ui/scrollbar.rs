//! The scrollbar of a view that only holds a part of what it shows. It looks like the one of `list`.
use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    App, Bounds, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Window, canvas, div, fill, point,
    prelude::*, px, size,
};

use super::list::SCROLLBAR_W;
use crate::theme::theme;

/// Where the thumb is held, from its top, and where the track was last drawn. Keep it in the owner.
#[derive(Clone, Default)]
pub struct Grab(Rc<Cell<Option<Pixels>>>, Rc<Cell<Bounds<Pixels>>>);

/// Height of the thumb. `shown` is the part of everything that is visible.
fn thumb_height(track: Pixels, shown: f64) -> Pixels {
    (track * shown.clamp(0., 1.) as f32).max(px(20.)).min(track)
}

/// `at` is the scroll position from 0 to 1, `shown` the part of everything that is visible. There is
/// no thumb when that is all. `on` gets the new position.
pub fn scrollbar(
    at: f64,
    shown: f64,
    grab: &Grab,
    on: impl Fn(f64, &mut Window, &mut App) + 'static,
) -> gpui::Div {
    let on = Rc::new(on);
    let to = move |grab: &Grab, y: Pixels| {
        let (held, track) = (grab.0.get()?, grab.1.get());
        let room = track.size.height - thumb_height(track.size.height, shown);
        let part = (y - track.origin.y - held) / room.max(px(1.));
        Some(f64::from(part).clamp(0., 1.))
    };
    let (press, paint, drag) = (grab.clone(), grab.clone(), on.clone());
    div()
        .w(SCROLLBAR_W)
        .h_full()
        .flex_none()
        .on_mouse_down(MouseButton::Left, move |e: &MouseDownEvent, window, cx| {
            if shown >= 1. {
                return;
            }
            let track = press.1.get();
            let height = thumb_height(track.size.height, shown);
            let top = (track.size.height - height) * at as f32;
            let y = e.position.y - track.origin.y;
            let on_thumb = y >= top && y <= top + height;
            press.0.set(Some(if on_thumb { y - top } else { height / 2. }));
            if let Some(part) = to(&press, e.position.y).filter(|_| !on_thumb) {
                on(part, window, cx);
            }
            window.prevent_default();
            cx.stop_propagation();
            window.refresh();
        })
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    paint.1.set(bounds);
                    if paint.0.get().is_some() {
                        let moved = paint.clone();
                        window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
                            if !phase.bubble() {
                            } else if !e.dragging() {
                                moved.0.set(None);
                            } else if let Some(part) = to(&moved, e.position.y) {
                                drag(part, window, cx);
                            }
                        });
                        window.on_mouse_event(move |_: &MouseUpEvent, _, _, _| paint.0.set(None));
                    }
                    if shown >= 1. {
                        return;
                    }
                    window.paint_quad(fill(bounds, theme().scroll_track));
                    let height = thumb_height(bounds.size.height, shown);
                    let top = (bounds.size.height - height) * at.clamp(0., 1.) as f32;
                    let thumb = Bounds::new(
                        point(bounds.origin.x + px(4.), bounds.origin.y + top),
                        size(px(7.), height),
                    );
                    window.paint_quad(fill(thumb, theme().scroll_thumb).corner_radii(px(3.5)));
                },
            )
            .size_full(),
        )
}
