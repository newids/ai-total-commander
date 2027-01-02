//! The plan preview: rows in place of a pane (PlanRows.svelte), and the bar below (PlanBar.svelte).
use cmdr_core::{OpKind, Origin, Risk, list_dir};
use gpui::{
    AnyElement, Context, FontWeight, KeyDownEvent, MouseButton, MouseDownEvent, Role, Window, div,
    prelude::*, px,
};

use crate::app::Commander;
use crate::i18n::{pick, issue_text, t, tf};
use crate::features::rules::has_steps;
use crate::icons::icon;
use crate::keymap::chord_of;
use crate::paths::dirname;
use crate::plan::reasons;
use crate::state::preview::Mark;
use crate::theme::theme;
use crate::ui::list::{ROW, virtual_list};
use crate::ui::widgets::{Kind, Press, button, check_box, cut};

impl Commander {
    /// Returns whether the key was used.
    pub fn plan_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(preview) = &mut self.preview else { return false };
        let chord = chord_of(e);
        if matches!(chord.as_str(), "Tab" | "Shift+Tab") {
            let usable = [true, preview.can_run(), true, true, preview.as_tree, has_steps(&preview.plan)];
            let n = self.plan_focus.len();
            let at = self.plan_focus.iter().position(|f| f.is_focused(window)).unwrap_or(0);
            let step = if chord == "Tab" { 1 } else { n - 1 };
            let mut next = (at + step) % n;
            while !usable[next] {
                next = (next + step) % n;
            }
            self.plan_focus[next].focus(window, cx);
            return true;
        }
        if !self.plan_focus[0].is_focused(window) {
            if chord == "Escape" && self.plan_focus.iter().any(|f| f.is_focused(window)) {
                self.cancel_preview(window, cx);
                return true;
            }
            return false;
        }
        let (at, page) = (preview.cursor as isize, preview.list.page_rows() as isize);
        match chord.as_str() {
            "Up" => preview.move_to(at - 1),
            "Down" => preview.move_to(at + 1),
            "PageUp" => preview.move_to(at - page),
            "PageDown" => preview.move_to(at + page),
            "Home" => preview.move_to(0),
            "End" => preview.move_to(isize::MAX),
            "Left" => preview.collapse(true),
            "Right" => preview.collapse(false),
            "Space" => self.plan_toggle(cx),
            "Enter" if e.is_held => {}
            "Enter" => self.run_preview(window, cx),
            "Escape" if e.is_held => {}
            "Escape" => self.cancel_preview(window, cx),
            _ => return false,
        }
        cx.notify();
        true
    }

    fn plan_toggle(&mut self, cx: &mut Context<Self>) {
        if self.preview.as_mut().is_some_and(|p| p.toggle()) {
            self.recheck_preview(cx);
        }
        cx.notify();
    }

    fn toggle_existing(&mut self, cx: &mut Context<Self>) {
        let Some(preview) = &mut self.preview else { return };
        if preview.show_existing {
            preview.set_existing(None);
            return cx.notify();
        }
        let (id, root) = (preview.plan.id.clone(), preview.tree.nodes[0].path.clone());
        let listing = cx.background_spawn(async move { list_dir(&root) });
        cx.spawn(async move |this, cx| {
            // The folder itself may not exist yet.
            let entries = listing.await.map(|l| l.entries).unwrap_or_default();
            this.update(cx, |this, cx| {
                if let Some(preview) = this.preview.as_mut().filter(|p| p.plan.id == id) {
                    preview.set_existing(Some(entries));
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn render_plan(&self, window: &Window, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let c = theme();
        let preview = self.preview.as_ref()?;
        let focus = &self.plan_focus[0];
        let this = cx.entity();
        let rows = virtual_list("plan-rows", preview.rows.len(), &preview.list, move |range, _, cx| {
            this.update(cx, |this, cx| range.filter_map(|row| this.render_plan_row(row, cx)).collect())
        });
        let focused = focus.is_focused(window);
        Some(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .flex_basis(px(0.))
                .min_w_0()
                .min_h_0()
                .bg(c.panel)
                .border_1()
                .border_color(c.accent)
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(10.))
                        .h(px(29.))
                        .px(px(10.))
                        .border_b_1()
                        .border_color(c.line)
                        .bg(c.raised)
                        .child(div().flex_none().font_weight(FontWeight::SEMIBOLD).child(t("plan.title")))
                        .child(
                            div()
                                .flex_none()
                                .px(px(6.))
                                .border_1()
                                .border_dashed()
                                .border_color(c.field_line)
                                .rounded(px(3.))
                                .text_color(c.dim)
                                .child(t("plan.virtual")),
                        )
                        .child(cut(preview.tree.nodes[0].path.clone()).text_color(c.dim)),
                )
                .child(
                    div()
                        .id("plan")
                        .role(Role::Tree)
                        .aria_label(t("plan.title"))
                        .track_focus(focus)
                        .flex()
                        .flex_1()
                        .min_h_0()
                        .border_1()
                        .border_color(if focused { c.accent } else { c.panel })
                        .child(rows),
                ),
        )
    }

    fn render_plan_row(&self, row: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let c = theme();
        let preview = self.preview.as_ref()?;
        let node = preview.node(row)?;
        let op = preview.op(node);
        let mark = preview.mark(node);
        let cursor = row == preview.cursor;
        let (mark_color, label_color) = match mark {
            Mark::Kind(OpKind::Mkdir) => (c.ok, c.text),
            Mark::Kind(OpKind::Trash) | Mark::Blocked => (c.bad, c.text),
            Mark::Kind(_) => (c.accent, c.text),
            Mark::Conflict => (c.warn, c.text),
            Mark::Excluded | Mark::Existing => (c.dim, c.dim),
        };
        let why = match preview.issue(node) {
            Some(issue) => issue_text(issue),
            None => op.and_then(|o| o.reason.clone()).unwrap_or_default(),
        };
        let label = |text: String| {
            cut(text).text_color(label_color).when(mark == Mark::Excluded, |el| el.line_through())
        };
        let twist = (!node.children.is_empty()).then(|| {
            icon(if preview.is_collapsed(node) { "right" } else { "down" }, 12., c.dim)
        });
        let press = move |act: fn(&mut Self, &mut Context<Self>)| {
            move |this: &mut Self, _: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>| {
                window.prevent_default();
                cx.stop_propagation();
                this.plan_focus[0].focus(window, cx);
                if let Some(preview) = &mut this.preview {
                    preview.move_to(row as isize);
                }
                act(this, cx);
                cx.notify();
            }
        };
        let box_press = press(Self::plan_toggle);
        let twist_press = press(|this, _| {
            if let Some(preview) = &mut this.preview {
                let open = preview.node(preview.cursor).is_some_and(|node| !preview.is_collapsed(node));
                preview.collapse(open);
            }
        });
        let name = div().flex().flex_1().items_center().gap(px(5.)).min_w_0();
        let name = match op.and_then(|o| Some((o.kind, o.source.clone()?, o.target.as_ref()?))) {
            Some((kind, source, _)) if !preview.as_tree => {
                let root = preview.tree.nodes[0].path.len();
                let dir = dirname(&node.path).and_then(|dir| dir.get(root..)).filter(|dir| !dir.is_empty());
                let to = match kind {
                    OpKind::Rename => node.name.clone(),
                    _ => format!("{} / {}", dir.unwrap_or("."), node.name),
                };
                name.child(cut(source).text_color(c.dim)).child(div().text_color(c.dim).child("→")).child(label(to))
            }
            _ => name
                .when(preview.as_tree, |el| {
                    el.pl(px(node.depth.saturating_sub(1) as f32 * 16.)).child(
                        div()
                            .flex_none()
                            .w(px(14.))
                            .when(twist.is_some(), |el| {
                                el.on_mouse_down(MouseButton::Left, cx.listener(twist_press))
                            })
                            .children(twist),
                    )
                })
                .child(label(node.name.clone()))
                .children(preview.origin(node).map(|from| cut(format!("← {from}")).text_color(c.dim))),
        };
        Some(
            div()
                .relative()
                .flex()
                .items_center()
                .gap(px(6.))
                .w_full()
                .h(ROW)
                .pr(px(6.))
                .when(cursor, |el| {
                    el.bg(c.cursor).child(div().absolute().inset_0().border_1().border_color(c.accent))
                })
                .on_mouse_down(MouseButton::Left, cx.listener(press(|_, _| ())))
                .child(
                    div().flex().flex_none().items_center().justify_center().w(px(26.)).h_full().when(
                        op.is_some(),
                        |el| {
                            el.child(check_box(mark != Mark::Excluded))
                                .on_mouse_down(MouseButton::Left, cx.listener(box_press))
                        },
                    ),
                )
                .child(name)
                .child(cut(why).flex_shrink_0().max_w(px(220.)).text_color(c.dim))
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(5.))
                        .w(px(92.))
                        .text_color(mark_color)
                        .child(icon(mark.key(), 13., mark_color))
                        .child(t(&format!("mark.{}", mark.key()))),
                )
                .into_any_element(),
        )
    }

    pub(super) fn render_plan_bar(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let c = theme();
        let preview = self.preview.as_ref()?;
        let s = preview.stats();
        let some = |key: &str, n: usize| (n > 0).then(|| tf(key, &[("n", n.into())]));
        let summary: Vec<_> = [
            some("plan.mkdir", s.mkdir),
            some("plan.move", s.moved),
            some("plan.copy", s.copy),
            some("plan.extract", s.extract),
            some("plan.pack", s.pack),
            some("plan.rename", s.rename),
            some("plan.trash", s.trash).or_else(|| Some(t("plan.noTrash"))),
            some("plan.conflicts", s.conflicts).or_else(|| Some(t("plan.noConflicts"))),
            some("plan.excluded", s.excluded),
        ]
        .into_iter()
        .flatten()
        .collect();
        let origin = t(match preview.plan.origin {
            Origin::User => "origin.user",
            Origin::Ai => "origin.ai",
            Origin::Mcp => "origin.mcp",
        });
        let high = preview.report.risk == Risk::High;
        let risk = t(match preview.report.risk {
            Risk::Low => "plan.risk.low",
            Risk::Medium => "plan.risk.medium",
            Risk::High => "plan.risk.high",
        });
        let violations = preview.open_violations();
        let blocked = violations.first().map(|first| {
            let text = format!("{}: {} ({})", t("confirm.blocked"), issue_text(first), violations.len());
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .text_color(c.bad)
                .child(icon("blocked", 14., c.bad))
                .child(text)
        });
        let [_, run, cancel, view, existing, rule] = &self.plan_focus;
        let line = || div().flex().items_center().gap(px(8.));
        Some(
            div()
                .flex()
                .flex_none()
                .flex_col()
                .gap(px(6.))
                .px(px(12.))
                .py(px(8.))
                .border_1()
                .border_color(c.accent)
                .bg(c.raised)
                .child(
                    line()
                        .child(div().flex_none().font_weight(FontWeight::BOLD).child(t("plan.bar")))
                        .child(
                            div()
                                .flex_none()
                                .px(px(6.))
                                .border_1()
                                .border_color(c.field_line)
                                .rounded(px(3.))
                                .child(origin),
                        )
                        .child(cut(summary.join(", ")).flex_1())
                        .child(
                            div()
                                .flex()
                                .flex_none()
                                .items_center()
                                .gap(px(5.))
                                .text_color(if high { c.warn } else { c.dim })
                                .when(high, |el| {
                                    el.font_weight(FontWeight::SEMIBOLD).child(icon("conflict", 14., c.warn))
                                })
                                .child(risk),
                        ),
                )
                .children(preview.plan.command.as_ref().map(|command| {
                    cut(format!("{}: {command}", t("plan.command"))).text_color(c.dim)
                }))
                .when(high, |el| {
                    let why = format!("{}: {}", pick("위험도가 높은 이유", "Why the risk is high"), reasons(&preview.report));
                    el.child(cut(why).text_color(c.dim))
                })
                .children(preview.note.as_ref().map(|note| div().child(note.clone())))
                .children(blocked)
                .child(
                    line()
                        .child(button(
                            "run",
                            t("btn.run"),
                            Kind::Primary,
                            !preview.can_run(),
                            run,
                            cx.listener(|this, _: &Press, window, cx| this.run_preview(window, cx)),
                        ))
                        .child(button(
                            "cancel",
                            t("btn.cancel"),
                            Kind::Normal,
                            false,
                            cancel,
                            cx.listener(|this, _: &Press, window, cx| this.cancel_preview(window, cx)),
                        ))
                        .child(button(
                            "view",
                            t(if preview.as_tree { "plan.asList" } else { "plan.asTree" }),
                            Kind::Normal,
                            false,
                            view,
                            cx.listener(|this, _: &Press, _, cx| {
                                if let Some(preview) = &mut this.preview {
                                    preview.set_tree(!preview.as_tree);
                                }
                                cx.notify();
                            }),
                        ))
                        .child({
                            let mark = if preview.show_existing { "✓ " } else { "" };
                            button(
                                "existing",
                                format!("{mark}{}", t("plan.showExisting")),
                                Kind::Normal,
                                !preview.as_tree,
                                existing,
                                cx.listener(|this, _: &Press, _, cx| this.toggle_existing(cx)),
                            )
                        })
                        .child(button(
                            "rule",
                            pick("규칙으로 저장", "Save as rule"),
                            Kind::Normal,
                            !has_steps(&preview.plan),
                            rule,
                            cx.listener(|this, _: &Press, window, cx| this.run("rules.fromPlan", window, cx)),
                        ))
                        .child(cut(t("plan.keys")).flex_1().text_right().text_color(c.dim)),
                ),
        )
    }
}

