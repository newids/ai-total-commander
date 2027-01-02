//! The icon bar and the folder tree (UI_UX_설계계획.md, 5.1 and 5.2).
use gpui::{AnyElement, Context, Div, MouseButton, Role, Stateful, Toggled, Window, div, prelude::*, px};

use crate::app::Commander;
use crate::i18n::{pick, t};
use crate::icons::icon;
use crate::state::layout::BAR;
use crate::theme::theme;
use crate::ui::list::{ROW, virtual_list};
use crate::ui::widgets::{cut, tip};

impl Commander {
    pub(super) fn render_bar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let c = theme();
        let go_home = cx.listener(|this: &mut Self, _: &gpui::ClickEvent, _, cx| {
            if this.preview.is_none() {
                this.load(this.active, this.home.clone(), None, cx).detach();
            }
        });
        let drives = cx.listener(|this: &mut Self, _: &gpui::ClickEvent, window, cx| {
            if this.preview.is_none() && !this.busy {
                this.pick_root(this.active, window, cx);
            }
        });
        let folders = |favorites: bool| {
            cx.listener(move |this: &mut Self, _: &gpui::ClickEvent, window, cx| {
                if this.preview.is_none() {
                    this.pick_folder(favorites, window, cx);
                }
            })
        };
        div()
            .id("bar")
            .role(Role::Group)
            .aria_label(pick("사이드바", "Sidebar"))
            .flex()
            .flex_col()
            .flex_none()
            .w(px(BAR))
            .bg(c.panel)
            .border_1()
            .border_color(c.line)
            .child(bar_button("bar-home", "home", pick("홈", "Home"), false).on_click(go_home))
            .child(bar_button("bar-drives", "drive", pick("드라이브", "Drives"), false).on_click(drives))
            .child(bar_button("bar-favorites", "star", pick("즐겨찾기", "Starred"), false).on_click(folders(true)))
            .child(bar_button("bar-recent", "clock", pick("최근", "Recent"), false).on_click(folders(false)))
            .child(div().flex_1())
            .child(
                bar_toggle("bar-tree", "tree", pick("트리", "Tree"), self.panels.shown.tree)
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_tree(window, cx))),
            )
            .child(
                bar_toggle("bar-preview", "eye", pick("프리뷰", "Preview"), self.panels.shown.preview)
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_preview(window, cx))),
            )
            .child(
                bar_toggle("bar-props", "props", pick("속성", "Info"), self.panels.shown.props)
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_props(window, cx))),
            )
    }

    pub(super) fn render_tree(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let c = theme();
        let focused = self.panels.tree_focus.is_focused(window);
        let this = cx.entity();
        let tree = &self.panels.tree;
        // Deep folders get less of an indent, so that there is room for their names.
        let deepest = tree.rows.iter().map(|node| node.depth).max().unwrap_or(0).max(1);
        let indent = ((self.panels.shown.tree_width - 120.) / deepest as f32).clamp(4., 12.);
        let rows = virtual_list("folder-tree", tree.rows.len(), &tree.list, move |range, window, cx| {
            this.update(cx, |this, cx| range.map(|ix| this.render_tree_row(ix, indent, window, cx)).collect())
        });
        div()
            .id("tree-pane")
            .role(Role::Tree)
            .aria_label(pick("폴더 트리", "Folder tree"))
            .track_focus(&self.panels.tree_focus)
            .flex()
            .flex_col()
            .flex_none()
            .w(px(self.panels.shown.tree_width))
            .min_h_0()
            .bg(c.panel)
            .border_1()
            .border_color(if focused { c.accent } else { c.line })
            .child(head(pick("폴더", "Folders")))
            .child(rows)
    }

    fn render_tree_row(&self, ix: usize, indent: f32, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let c = theme();
        let Some(node) = self.panels.tree.rows.get(ix) else { return div().into_any_element() };
        let focused = self.panels.tree_focus.is_focused(window);
        let here = node.folder.path == self.tree_folder();
        let cursor = ix == self.panels.tree.cursor;
        let open = node.open;
        div()
            .id(ix)
            .role(Role::TreeItem)
            .aria_label(node.folder.name.clone())
            .aria_level(node.depth + 1)
            .aria_expanded(open)
            .aria_selected(here)
            .when(cursor, |el| el.aria_active_descendant())
            .tooltip(tip(node.folder.path.clone()))
            .relative()
            .flex()
            .items_center()
            .gap(px(4.))
            .w_full()
            .h(ROW)
            .pl(px(4. + indent * node.depth as f32))
            .pr(px(4.))
            .when(here, |el| el.bg(c.cursor))
            .child(
                div()
                    .id("twist")
                    .flex_none()
                    .child(icon(if open { "down" } else { "right" }, 12., c.dim))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.open_tree_row(ix, !open, cx);
                    })),
            )
            .child(icon("folder", 14., c.accent))
            .child(cut(node.folder.name.clone()).when(node.folder.hidden, |el| el.opacity(0.72)))
            .when(cursor && focused, |el| {
                el.child(div().absolute().inset_0().border(px(1.5)).border_color(c.accent))
            })
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .on_click(cx.listener(move |this, _, window, cx| {
                if this.preview.is_none() && !this.busy {
                    this.go_to_tree_row(ix, cx);
                    this.focus_main(window, cx);
                } else {
                    this.say(t("plan.busy"), false, cx);
                }
            }))
            .into_any_element()
    }
}

/// Shows and hides a pane.
fn bar_toggle(id: &'static str, name: &'static str, label: &'static str, on: bool) -> Stateful<Div> {
    bar_button(id, name, label, on).aria_toggled(if on { Toggled::True } else { Toggled::False })
}

fn bar_button(id: &'static str, name: &'static str, label: &'static str, on: bool) -> Stateful<Div> {
    let c = theme();
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label)
        .flex()
        .flex_col()
        .flex_none()
        .items_center()
        .justify_center()
        .h(px(44.))
        .m(px(2.))
        .rounded(px(4.))
        .text_size(px(10.))
        .line_height(px(13.))
        .text_color(if on { c.accent } else { c.dim })
        .when(on, |el| el.bg(c.cursor))
        .hover(|s| s.bg(c.cursor))
        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
        .child(icon(name, 16., if on { c.accent } else { c.dim }))
        .child(label)
}

/// The title row of a side pane.
pub(super) fn head(title: &'static str) -> Div {
    let c = theme();
    div()
        .flex()
        .flex_none()
        .items_center()
        .h(px(26.))
        .px(px(8.))
        .bg(c.bg)
        .border_b_1()
        .border_color(c.line)
        .text_color(c.dim)
        .child(title)
}
