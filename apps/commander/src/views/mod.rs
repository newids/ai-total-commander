//! Drawing of the main window. The dialogs draw themselves.
mod bottom_bar;
mod file_list;
mod nav;
mod pane;
mod plan_view;
mod preview_pane;

use std::sync::OnceLock;

use gpui::{
    AnyElement, App, Context, Font, FontFallbacks, MouseButton, MouseDownEvent, MouseMoveEvent, Role, Window, div, font,
    prelude::*, px,
};

use crate::app::Commander;
use crate::i18n::pick;
use crate::state::layout::{Edge, GAP};
use crate::theme::theme;

pub use file_list::{CELL_H, CELL_W};

/// Same families as --font in app.css.
pub fn ui_font() -> Font {
    Font {
        fallbacks: Some(FontFallbacks::from_fonts(vec!["Malgun Gothic".into()])),
        ..font("Segoe UI")
    }
}

/// The first one that is installed is for file contents. There is no common one for all systems, and
/// the system would put one with letters of different widths in place of a missing one.
const MONO: [&str; 6] = ["Cascadia Mono", "Consolas", "Menlo", "DejaVu Sans Mono", "Liberation Mono", "Courier New"];

static MONO_NAME: OnceLock<&str> = OnceLock::new();

/// Call once before the first [`mono_font`].
pub fn find_mono_font(cx: &App) {
    let installed = cx.text_system().all_font_names();
    let found = MONO.into_iter().find(|name| installed.iter().any(|other| other == name));
    MONO_NAME.get_or_init(|| found.unwrap_or(MONO[0]));
}

pub fn mono_font() -> Font {
    Font {
        fallbacks: Some(FontFallbacks::from_fonts(vec!["Malgun Gothic".into()])),
        ..font(*MONO_NAME.get().unwrap_or(&MONO[0]))
    }
}

impl Render for Commander {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = theme();
        self.measure_panes(window);
        if self.focus_is_hidden(window) {
            let this = cx.entity();
            window.defer(cx, move |window, cx| this.update(cx, |this, cx| this.focus_main(window, cx)));
        }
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
            .when(self.panels.drag.is_some(), |el| {
                el.on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, window, cx| {
                    if e.dragging() {
                        this.drag_edge(e.position.x, window, cx);
                    } else {
                        this.panels.drag = None;
                    }
                }))
                .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, _| this.panels.drag = None))
            })
            .child(self.render_panes(window, cx))
            .children(self.render_plan_bar(cx))
            .children(self.agents_bar(window, cx))
            .children(self.queue_bar())
            .child(self.render_command_line(window, cx))
            .child(self.render_keys(cx))
            .children(self.modals.iter().map(|modal| modal.view.clone()))
    }
}

impl Commander {
    /// Sidebar, tree, lists, preview and properties, as far as they are shown.
    fn render_panes(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let shown = self.panels.shown;
        let gap = || div().flex_none().w(px(GAP)).into_any_element();
        let mut panes: Vec<AnyElement> = Vec::new();
        if shown.nav {
            panes.extend([self.render_bar(cx).into_any_element(), gap()]);
        }
        if shown.tree {
            panes.extend([self.render_tree(window, cx).into_any_element(), self.render_edge(Edge::Tree, cx)]);
        }
        let lists: Vec<_> = [0, 1].into_iter().filter(|&side| shown.lists[side]).collect();
        for (n, &side) in lists.iter().enumerate() {
            if n > 0 {
                panes.push(gap());
            }
            panes.push(self.render_side(side, window, cx));
        }
        if shown.preview {
            let width = (!lists.is_empty()).then_some(self.layout.preview_width);
            if width.is_some() {
                panes.push(self.render_edge(Edge::Preview, cx));
            }
            panes.push(self.render_file_preview(width, window, cx).into_any_element());
        }
        if shown.props {
            panes.extend([self.render_edge(Edge::Props, cx), self.render_props(window, cx).into_any_element()]);
        }
        div().id("panes").flex().flex_1().min_h_0().overflow_x_scroll().children(panes)
    }

    /// The space between two panes. Drag it to resize, double-click it for the default width.
    fn render_edge(&self, edge: Edge, cx: &mut Context<Self>) -> AnyElement {
        let (id, label) = match edge {
            Edge::Tree => ("edge-tree", pick("폴더 트리의 폭", "Width of the folder tree")),
            Edge::Preview => ("edge-preview", pick("프리뷰의 폭", "Width of the preview")),
            Edge::Props => ("edge-props", pick("속성의 폭", "Width of the properties")),
        };
        let c = theme();
        div()
            .id(id)
            .role(Role::Splitter)
            .aria_label(label)
            .flex_none()
            .w(px(GAP))
            .h_full()
            .cursor_col_resize()
            .hover(|s| s.bg(c.field_line))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                    if e.click_count == 2 {
                        this.layout.reset_width(edge);
                    } else {
                        let width = match edge {
                            Edge::Tree => this.panels.shown.tree_width,
                            Edge::Preview => this.layout.preview_width,
                            Edge::Props => this.panels.shown.props_width,
                        };
                        this.panels.drag = Some((edge, e.position.x, width));
                    }
                    window.prevent_default();
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .into_any_element()
    }
}
