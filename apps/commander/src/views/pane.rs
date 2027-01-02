use gpui::{
    AnyElement, Context, Div, FontWeight, MouseButton, Role, SharedString, Stateful, Window, div, prelude::*, px,
};

use crate::app::{Commander, Side, side_name};
use crate::format::format_size;
use crate::i18n::{pick, t, tf};
use crate::icons::icon;
use crate::paths::basename;
use crate::state::layout::LIST_MIN;
use crate::theme::theme;
use crate::ui::widgets::{cut, icon_button, tip};

impl Commander {
    /// A pane, or the plan preview in its place.
    pub(super) fn render_side(&self, side: Side, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        if self.preview.as_ref().is_some_and(|p| p.side == side) {
            return div().flex().flex_1().flex_basis(px(0.)).min_w_0().children(self.render_plan(window, cx)).into_any_element();
        }
        let c = theme();
        div()
            .id(("pane", side))
            .role(Role::Group)
            .aria_label(side_name(side))
            .flex()
            .flex_col()
            .flex_1()
            // Equal halves, however long the texts are.
            .flex_basis(px(0.))
            .min_w(px(LIST_MIN))
            .min_h_0()
            .bg(c.panel)
            .border_1()
            .border_color(if self.active == side && !self.in_side_pane(window) { c.accent } else { c.line })
            // The linked list looks different as a whole, not only by its title.
            .when(self.is_linked(side), |el| el.border_dashed())
            .child(match self.is_linked(side) {
                true => self.render_linked_head(cx).into_any_element(),
                false => self.render_tabs(side, cx).into_any_element(),
            })
            .child(self.render_path(side, cx))
            .children(self.render_error(side, cx))
            .child(self.render_list(side, cx))
            .children(self.render_only(side, cx))
            .child(self.render_status(side))
            .into_any_element()
    }

    fn render_tabs(&self, side: Side, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let c = theme();
        let pane = &self.panes[side];
        let active = self.active == side;
        let several = pane.tabs.len() > 1;
        let tabs = pane.tabs.iter().enumerate().map(|(i, tab)| {
            let shown = i == pane.index;
            div()
                .flex()
                .items_center()
                .h_full()
                .min_w_0()
                .max_w(px(190.))
                .border_r_1()
                .border_color(c.line)
                .text_color(if shown { c.text } else { c.dim })
                .when(shown, |el| el.bg(c.panel))
                .when(shown && active, |el| el.font_weight(FontWeight::SEMIBOLD).text_color(c.accent))
                .child(
                    div()
                        .id(("tab", tab.id as usize))
                        .role(Role::Tab)
                        .aria_label(tab.path.clone())
                        .aria_selected(shown)
                        .flex()
                        .items_center()
                        .min_w_0()
                        .h_full()
                        .px(px(10.))
                        .child(cut(basename(&tab.path).to_string()))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.activate(side, window, cx);
                            if this.preview.is_none() && this.panes[side].index != i {
                                this.show_tab(side, i, cx);
                            }
                        }))
                        .on_aux_click(cx.listener(move |this, e: &gpui::ClickEvent, _, cx| {
                            if e.is_middle_click() && this.preview.is_none() {
                                this.close_tab(side, i, cx);
                            }
                        })),
                )
                .when(several, |el| {
                    el.child(
                        icon_button("close", 10.)
                            .size(px(18.))
                            .mr(px(4.))
                            .id(("close-tab", tab.id as usize))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if this.preview.is_none() {
                                    this.close_tab(side, i, cx);
                                }
                                this.activate(side, window, cx);
                            })),
                    )
                })
        });
        let tabs: Vec<_> = tabs.collect();
        div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(26.))
            .bg(c.bg)
            .child(div().flex().h_full().min_w_0().overflow_hidden().children(tabs))
            .child(icon_button("plus", 12.).id("new-tab").on_click(cx.listener(move |this, _, window, cx| {
                if this.preview.is_none() {
                    this.new_tab(side, cx);
                }
                this.activate(side, window, cx);
            })))
            .when(self.layout.modular && side == 1, |el| el.child(div().flex_1()).child(self.render_kind(cx)))
    }

    /// The title of the linked list, in place of tabs: what it is and whose folder it shows.
    fn render_linked_head(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let c = theme();
        let tab = self.panes[1].tab();
        let text = if tab.listing.is_some() {
            format!("{}: {}", pick("파일목록1의 폴더", "Folder in the first list"), basename(&tab.path))
        } else {
            pick("파일목록1의 폴더", "Folder in the first list").to_string()
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .h(px(26.))
            .pl(px(8.))
            .bg(c.cursor)
            .child(icon("link", 14., c.accent))
            .child(
                div()
                    .flex_none()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(c.accent)
                    .child(pick("연결 목록", "Linked list")),
            )
            .child(cut(text).flex_1().text_color(c.dim))
            .child(self.render_kind(cx))
    }

    /// Which of the two lists is shown in the second place, and the way to the other one.
    fn render_kind(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let c = theme();
        let choice = |linked: bool| {
            let on = self.layout.linked == linked;
            let label = if linked { pick("연결", "Linked") } else { pick("독립", "Independent") };
            div()
                .id(label)
                .role(Role::RadioButton)
                .aria_label(label)
                .aria_selected(on)
                .flex()
                .items_center()
                .h_full()
                .px(px(8.))
                .text_color(if on { c.accent_text } else { c.dim })
                .when(on, |el| el.bg(c.accent).font_weight(FontWeight::SEMIBOLD))
                .child(label)
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .on_click(cx.listener(move |this, _, window, cx| this.set_linked(linked, window, cx)))
        };
        div()
            .id("list-kind")
            .role(Role::RadioGroup)
            .aria_label(pick("파일목록2의 종류", "Kind of the second list"))
            .flex()
            .flex_none()
            .items_center()
            .h(px(20.))
            .mx(px(4.))
            .border_1()
            .border_color(c.field_line)
            .rounded(px(3.))
            .overflow_hidden()
            .text_size(px(12.))
            .child(choice(false))
            .child(choice(true))
    }

    fn render_path(&self, side: Side, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let c = theme();
        let edit = self.path_edit.as_ref().filter(|edit| edit.side == side);
        div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(28.))
            .px(px(2.))
            .border_b_1()
            .border_color(c.line)
            .when(self.active == side, |el| el.bg(c.cursor))
            .when(!self.is_linked(side), |el| {
                el.child(icon_button("drive", 14.).id("drives").on_click(cx.listener(move |this, _, window, cx| {
                    if this.preview.is_none() && !this.busy {
                        this.pick_root(side, window, cx);
                    }
                })))
            })
            .map(|el| match edit {
                Some(edit) => el.child(
                    div()
                        .flex()
                        .flex_1()
                        .min_w_0()
                        .h(px(24.))
                        .bg(c.panel)
                        .border_1()
                        .border_color(c.accent)
                        .rounded(px(3.))
                        .on_key_down(cx.listener(Self::path_key))
                        .child(edit.input.clone()),
                ),
                None => el.child(
                    div()
                        .id("path")
                        .flex_1()
                        .min_w_0()
                        .px(px(6.))
                        .truncate()
                        .when(!self.is_linked(side), |el| el.cursor_text())
                        .child(self.panes[side].tab().path.clone())
                        .on_click(cx.listener(move |this, _, window, cx| this.edit_path(side, window, cx))),
                ),
            })
            .when(self.panes[side].tab().archive().is_some(), |el| {
                el.child(
                    div()
                        .id("archive")
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(4.))
                        .px(px(6.))
                        .border_1()
                        .border_color(c.accent)
                        .rounded(px(4.))
                        .text_color(c.accent)
                        .child(icon("archive", 13., c.accent))
                        .child(pick("압축 파일, 읽기 전용", "Archive, read-only")),
                )
            })
            .child(
                icon_button("view", 14.)
                    .id("view")
                    .role(Role::Button)
                    .aria_label(pick("보기 방식", "View"))
                    .tooltip(tip(pick("보기 방식", "View")))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if this.preview.is_none() && !this.busy {
                            this.pick_view(side, window, cx);
                        }
                    })),
            )
    }

    fn render_error(&self, side: Side, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let c = theme();
        let error = self.panes[side].tab().error.clone()?;
        Some(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(8.))
                .px(px(8.))
                .py(px(6.))
                .border_b_1()
                .border_color(c.line)
                .text_color(c.bad)
                .child(icon("conflict", 14., c.bad))
                .child(div().font_weight(FontWeight::BOLD).flex_none().child(t("pane.listError")))
                .child(div().flex_1().min_w_0().child(error))
                .child(small("retry", t("pane.retry")).on_click(cx.listener(move |this, _, window, cx| {
                    this.activate(side, window, cx);
                    this.refresh(side, None, cx).detach();
                })))
                .child(small("dismiss", t("pane.dismiss")).on_click(cx.listener(move |this, _, window, cx| {
                    this.panes[side].tab_mut().error = None;
                    this.activate(side, window, cx);
                }))),
        )
    }

    /// Says that not everything is shown, as long as conditions apply.
    fn render_only(&self, side: Side, cx: &mut Context<Self>) -> Option<Div> {
        let c = theme();
        let only = self.panes[side].tab().only()?;
        let change = cx.listener(move |this, _, window, cx| {
            this.activate(side, window, cx);
            this.run("select.conditions", window, cx);
        });
        let all = cx.listener(move |this, _, window, cx| {
            this.activate(side, window, cx);
            if this.preview.is_none() {
                this.panes[side].tab_mut().show_only(None);
            }
            cx.notify();
        });
        let conditions = only.describe();
        let text = format!("{}: {conditions}", pick("조건에 맞는 항목만 표시", "Only items that fit"));
        let row = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .px(px(8.))
            .py(px(4.))
            .border_t_1()
            .border_color(c.line)
            .bg(c.cursor)
            .child(icon("search", 12., c.text))
            .child(cut(text).flex_1().id("only").tooltip(tip(conditions)))
            .child(small("only-change", pick("고치기", "Change")).on_click(change))
            .child(small("only-clear", pick("모두 표시", "Show all")).on_click(all));
        Some(row)
    }

    fn render_status(&self, side: Side) -> Div {
        let c = theme();
        let pane = &self.panes[side];
        let tab = pane.tab();
        let (count, bytes) = tab.selection();
        let left = if count > 0 {
            let text = tf("status.selected", &[("n", count.into()), ("size", format_size(bytes).into())]);
            div().font_weight(FontWeight::BOLD).child(text)
        } else if self.is_linked(side) && tab.listing.is_none() {
            div()
        } else if tab.is_filtered() {
            let total = tab.dirs + tab.files;
            div().child(tf("status.shown", &[("n", tab.visible_len().into()), ("total", total.into())]))
        } else {
            div().child(tf("status.total", &[("d", tab.dirs.into()), ("f", tab.files.into())]))
        };
        let right = match &pane.message {
            Some(message) => cut(message.text.clone()).text_color(if message.bad { c.bad } else { c.dim }),
            None => cut(if tab.loading { t("list.loading") } else { String::new() }).text_color(c.dim),
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .gap(px(16.))
            .h(px(24.))
            .px(px(8.))
            .border_t_1()
            .border_color(c.line)
            .bg(c.raised)
            .child(left.flex_none())
            .child(right)
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
    }
}

/// A button for a line in a pane. Never takes the focus from the list.
fn small(id: &'static str, label: impl Into<SharedString>) -> Stateful<Div> {
    let c = theme();
    div()
        .id(id)
        .role(Role::Button)
        .flex_none()
        .px(px(10.))
        .py(px(2.))
        .border_1()
        .border_color(c.field_line)
        .rounded(px(4.))
        .bg(c.raised)
        .text_color(c.text)
        .hover(|s| s.border_color(c.accent))
        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
        .child(label.into())
}
