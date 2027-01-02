use cmdr_core::Entry;
use gpui::{
    AnyElement, Context, Div, MouseButton, MouseDownEvent, Pixels, Rgba, Role, SharedString, Window, div,
    prelude::*, px,
};

use crate::app::{Commander, Side};
use crate::format::{format_date, format_size};
use crate::i18n::{pick, t, tf};
use crate::icons::icon;
use crate::paths::split_ext;
use crate::sort::SortKey;
use crate::state::file_preview::is_zip;
use crate::state::layout::{ViewMode, columns};
use crate::state::saved::Widths;
use crate::theme::theme;
use crate::ui::list::{ROW, SCROLLBAR_W, virtual_list};
use crate::ui::widgets::cut;

/// A cell of the icon view.
pub const CELL_W: f32 = 96.;
pub const CELL_H: Pixels = px(84.);

impl Commander {
    /// The columns that fit, 0 for the others.
    fn fitting(&self) -> Widths {
        columns(self.panels.shown.list_width, self.widths)
    }

    pub(super) fn render_list(&self, side: Side, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let c = theme();
        let tab = self.panes[side].tab();
        let empty = tab.listing.is_some() && tab.visible_len() == 0;
        let note = if tab.filter().is_empty() && tab.is_filtered() {
            pick("조건에 맞는 항목이 없습니다. Esc로 조건을 지웁니다.", "Nothing fits the conditions. Press Esc to clear them.").into()
        } else if tab.filter().is_empty() {
            t("list.empty")
        } else {
            tf("list.noMatch", &[("q", tab.filter().into())])
        };
        let this = cx.entity();
        // The id has the tab in it, because the scroll position belongs to the tab.
        let icons = self.layout.views[side] == ViewMode::Icons;
        let count = tab.count().div_ceil(tab.cells.max(1));
        let id = (if icons { "cells" } else { "rows" }, tab.id as usize);
        let rows = virtual_list(id, count, &tab.list, move |range, _, cx| {
            this.update(cx, |this, cx| match icons {
                true => range.map(|row| this.render_cells(side, row, cx)).collect(),
                false => range.map(|ix| this.render_row(side, ix, cx)).collect(),
            })
        });
        div()
            .id(("list", side))
            .role(Role::ListBox)
            .aria_label(tab.path.clone())
            .aria_size_of_set(tab.count())
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    window.prevent_default();
                    this.activate(side, window, cx);
                }),
            )
            .child(self.render_head(side, cx))
            .child(rows)
            .when(self.is_linked(side) && tab.listing.is_none() && !tab.loading, |el| {
                let text = pick(
                    "파일목록1에서 폴더에 커서를 두면 그 안의 내용이 여기에 나옵니다.",
                    "Put the cursor of the first list on a folder to see what is in it here.",
                );
                el.child(div().absolute().top(px(40.)).left(px(24.)).right(px(24.)).text_color(c.dim).child(text))
            })
            .when(empty, |el| {
                el.child(div().absolute().top(px(60.)).left(px(24.)).right(px(24.)).text_color(c.dim).child(note))
            })
            .child(self.render_filter(side))
    }

    /// The input is always painted, or it could not have the focus.
    fn render_filter(&self, side: Side) -> Div {
        let c = theme();
        let input = self.list_inputs[side].clone();
        let shown = !self.panes[side].tab().filter().is_empty();
        let place = div().absolute().left(px(8.)).bottom(px(8.));
        if !shown {
            return place.size(px(1.)).overflow_hidden().opacity(0.).child(input);
        }
        place
            .flex()
            .items_center()
            .h(px(28.))
            .pl(px(8.))
            .border_1()
            .border_color(c.accent)
            .rounded(px(4.))
            .bg(c.panel)
            .shadow_md()
            .child(icon("search", 12., c.text))
            .child(div().pl(px(6.)).flex_none().text_color(c.dim).child(t("list.filter")))
            .child(div().flex().w(px(196.)).h_full().child(input))
    }

    fn render_head(&self, side: Side, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let c = theme();
        let tab = self.panes[side].tab();
        let fit = self.fitting();
        let columns = [
            (SortKey::Name, "col.name", 0.),
            (SortKey::Ext, "col.ext", fit.ext),
            (SortKey::Size, "col.size", fit.size),
            (SortKey::Date, "col.date", fit.date),
        ];
        let columns = columns.into_iter().filter(|(key, _, width)| *key == SortKey::Name || *width > 0.);
        let columns = columns.map(|(key, label, width)| {
            div()
                .id(label)
                .relative()
                .flex()
                .items_center()
                .gap(px(4.))
                .h_full()
                .px(px(6.))
                .map(|el| {
                    if key == SortKey::Name {
                        el.flex_1().min_w_0()
                    } else {
                        el.flex_none().w(px(width)).border_l_1().border_color(c.line)
                    }
                })
                .hover(|s| s.text_color(c.text))
                .child(cut(t(label)))
                .when(tab.sort_key == key, |el| {
                    el.child(icon(if tab.sort_asc { "up" } else { "sorted-down" }, 10., c.dim))
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.panes[side].tab_mut().sort_by(key);
                    cx.notify();
                }))
                .when(key != SortKey::Name, |el| {
                    el.child(
                        div()
                            .id("grip")
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .left(px(-4.))
                            .w(px(8.))
                            .cursor_col_resize()
                            .occlude()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                                    this.start_resize(key, e.position.x);
                                    window.prevent_default();
                                    cx.stop_propagation();
                                    cx.notify();
                                }),
                            ),
                    )
                })
        });
        div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(24.))
            .pr(SCROLLBAR_W)
            .border_b_1()
            .border_color(c.line)
            .bg(c.raised)
            .text_color(c.dim)
            .children(columns.collect::<Vec<_>>())
    }

    fn render_row(&self, side: Side, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let c = theme();
        let tab = self.panes[side].tab();
        let active = self.active == side;
        let entry = tab.row_at(ix);
        let selected = entry.is_some_and(|e| tab.is_selected(e));
        let cursor = ix == tab.cursor;
        div()
            .id(ix)
            .role(Role::ListBoxOption)
            .aria_label(entry.map_or_else(|| "..".to_string(), |e| e.name.clone()))
            .aria_selected(selected)
            .aria_position_in_set(ix + 1)
            .aria_size_of_set(tab.count())
            .relative()
            .flex()
            .items_center()
            .w_full()
            .h(ROW)
            .when(cursor && active && !selected, |el| el.bg(c.cursor))
            .when(selected, |el| el.bg(c.selected).text_color(c.selected_text))
            .map(|el| match entry {
                Some(e) => self.render_entry(el, side, e, selected, cx),
                None => el.child(
                    name_cell().child(div().w(px(13.)).flex_none()).child(icon("up", 14., c.text)).child(".."),
                ),
            })
            // An overlay, because a border on the row itself would shift its content.
            .when(cursor, |el| {
                el.child(
                    div()
                        .absolute()
                        .inset_0()
                        .border(px(if active { 1.5 } else { 1. }))
                        .border_color(if active { c.accent } else { c.line }),
                )
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e, window, cx| this.row_down(side, ix, e, window, cx)),
            )
            .into_any_element()
    }

    /// One row of the icon view.
    fn render_cells(&self, side: Side, row: usize, cx: &mut Context<Self>) -> AnyElement {
        let c = theme();
        let tab = self.panes[side].tab();
        let active = self.active == side;
        let first = row * tab.cells;
        let cells = (first..(first + tab.cells).min(tab.count())).map(|ix| {
            let entry = tab.row_at(ix);
            let selected = entry.is_some_and(|e| tab.is_selected(e));
            let cursor = ix == tab.cursor;
            let (glyph, name) = match entry {
                None => ("up", "..".to_string()),
                Some(e) => (if e.is_symlink { "link" } else if e.is_dir { "folder" } else if is_zip(e) { "archive" } else { "file" }, e.name.clone()),
            };
            let color = if selected {
                c.selected_text
            } else if glyph == "file" {
                c.dim
            } else {
                c.accent
            };
            div()
                .id(ix)
                .role(Role::ListBoxOption)
                .aria_label(name.clone())
                .aria_selected(selected)
                .aria_position_in_set(ix + 1)
                .aria_size_of_set(tab.count())
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(6.))
                .w(px(CELL_W))
                .h(CELL_H)
                .px(px(4.))
                .border_1()
                .border_color(if !cursor { c.panel } else if active { c.accent } else { c.line })
                .rounded(px(4.))
                .when(cursor && active && !selected, |el| el.bg(c.cursor))
                .when(selected, |el| el.bg(c.selected).text_color(c.selected_text))
                .child(icon(glyph, 34., color))
                .child(cut(name).max_w_full())
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, e, window, cx| this.row_down(side, ix, e, window, cx)),
                )
        });
        div().flex().h(CELL_H).children(cells.collect::<Vec<_>>()).into_any_element()
    }

    fn render_entry<E: ParentElement>(
        &self,
        row: E,
        side: Side,
        e: &Entry,
        selected: bool,
        cx: &mut Context<Self>,
    ) -> E {
        let c = theme();
        let (base, ext) = split_ext(&e.name, e.is_dir);
        let tint = |normal| if selected { c.selected_text } else { normal };
        let glyph = match (e.is_symlink, e.is_dir) {
            (true, _) => "link",
            (_, true) => "folder",
            _ if is_zip(e) => "archive",
            _ => "file",
        };
        let size: SharedString = match (e.is_symlink, e.is_dir) {
            (true, _) => t("list.link").into(),
            (_, true) => t("list.dir").into(),
            _ => format_size(e.size).into(),
        };
        let renaming = self.renaming.as_ref().filter(|(entry, edit)| edit.side == side && entry.path == e.path);
        let dim = tint(c.dim);
        let fit = self.fitting();
        let tab = self.panes[side].tab();
        let nested = self.layout.views[side] == ViewMode::Tree;
        let depth = if nested { tab.depth(e) } else { 0 };
        let twist = nested.then(|| {
            let entry = e.clone();
            div().id("twist").flex_none().w(px(12.)).when(e.is_dir, |el| {
                el.child(icon(if tab.is_open(e) { "down" } else { "right" }, 12., c.dim)).on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                        this.toggle_inside(side, &entry, cx);
                    }),
                )
            })
        });
        row.child(
            name_cell()
                .pl(px(2. + 16. * depth as f32))
                .when(e.hidden, |el| el.opacity(0.72))
                .child(
                    div()
                        .w(px(13.))
                        .flex_none()
                        .when(selected, |el| el.child(icon("check", 12., c.selected_text))),
                )
                .children(twist)
                .child(icon(glyph, 14., tint(if e.is_dir { c.accent } else { c.dim })))
                .map(|el| match renaming {
                    Some((_, edit)) => el.child(
                        div()
                            .flex()
                            .flex_1()
                            .min_w_0()
                            .h(px(21.))
                            .bg(c.panel)
                            .border_1()
                            .border_color(c.accent)
                            .rounded(px(2.))
                            .on_key_down(cx.listener(Self::rename_key))
                            // Or the row would take the focus back.
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .child(edit.input.clone()),
                    ),
                    None => el.child(cut(base.to_string())),
                }),
        )
        .children((fit.ext > 0.).then(|| cell(px(fit.ext), dim).child(ext.to_string())))
        .children((fit.size > 0.).then(|| cell(px(fit.size), dim).text_right().child(size)))
        .children((fit.date > 0.).then(|| cell(px(fit.date), dim).text_right().child(format_date(e.modified_ms))))
    }

    fn row_down(
        &mut self,
        side: Side,
        ix: usize,
        e: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.prevent_default();
        cx.stop_propagation();
        self.activate(side, window, cx);
        if self.preview.is_some() || self.busy {
            return;
        }
        let anchor = self.anchor;
        let tab = self.panes[side].tab_mut();
        if e.modifiers.shift {
            tab.select_range(anchor, ix);
        } else {
            if (e.modifiers.control || e.modifiers.platform) && e.click_count == 1 {
                tab.toggle(ix);
            }
            self.anchor = ix;
        }
        self.panes[side].tab_mut().move_to(ix as isize);
        if e.click_count == 2 {
            self.run("nav.open", window, cx);
        }
        cx.notify();
    }
}

fn name_cell() -> Div {
    div().flex().flex_1().items_center().gap(px(5.)).min_w_0().pl(px(2.)).pr(px(6.))
}

fn cell(width: Pixels, color: Rgba) -> Div {
    div().w(width).flex_none().px(px(6.)).truncate().text_color(color)
}
