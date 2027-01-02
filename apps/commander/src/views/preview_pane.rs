//! The file preview with its tabs and the quick start, and the properties (UI_UX_설계계획.md, 5.4,
//! 5.5 and 10).
use std::path::Path;

use cmdr_core::Entry;
use gpui::{
    AnyElement, Context, Div, FontWeight, MouseButton, ObjectFit, Role, Stateful, Window, div, img, prelude::*, px,
};

use super::mono_font;
use super::nav::head;
use crate::app::Commander;
use crate::format::{format_date, format_size, group};
use crate::i18n::{pick, tf};
use crate::icons::icon;
use crate::paths::split_ext;
use crate::state::file_preview::{Content, Subject};
use crate::theme::theme;
use crate::ui::list::{ROW, virtual_list};
use crate::ui::widgets::{cut, icon_button};

/// Width of a character cell of the mono font at 12 px.
const CELL: f32 = 7.25;

impl Commander {
    /// `width`: None fills the main area (preset 4).
    pub(super) fn render_file_preview(
        &mut self,
        width: Option<f32>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let c = theme();
        let focused = self.panels.preview_focus.is_focused(window);
        let room = width.unwrap_or(f32::from(window.viewport_size().width) - 8.);
        let at = self.panels.tab;
        // Line numbers, padding and the scrollbar.
        self.panels.tabs[at].fit(((room - 44. - 8. - 17.) / CELL).max(10.) as usize);
        let body = if self.has_quick_start() { self.render_start(focused, cx) } else { self.render_content(at, cx) };
        div()
            .id("file-preview")
            .role(Role::Group)
            .aria_label(pick("프리뷰", "Preview"))
            .track_focus(&self.panels.preview_focus)
            .flex()
            .flex_col()
            .min_h_0()
            .min_w_0()
            .map(|el| match width {
                Some(width) => el.flex_none().w(px(width)),
                None => el.flex_1(),
            })
            .bg(c.panel)
            .border_1()
            .border_color(if focused { c.accent } else { c.line })
            .child(self.render_preview_tabs(cx))
            .child(body)
            .children(self.render_preview_foot(at, cx))
    }

    fn render_preview_tabs(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let c = theme();
        let tabs = self.panels.tabs.iter().enumerate().map(|(i, tab)| {
            let shown = i == self.panels.tab;
            let name = match (&tab.entry, i) {
                (_, 0) => pick("프리뷰", "Preview").to_string(),
                (Some(e), _) => e.name.clone(),
                (None, _) => String::new(),
            };
            div()
                .flex()
                .items_center()
                .h_full()
                .min_w_0()
                .max_w(px(150.))
                .border_r_1()
                .border_color(c.line)
                .text_color(if shown { c.accent } else { c.dim })
                .when(shown, |el| el.bg(c.panel).font_weight(FontWeight::SEMIBOLD))
                .child(
                    div()
                        .id(("preview-tab", i))
                        .role(Role::Tab)
                        .aria_label(name.clone())
                        .aria_selected(shown)
                        .flex()
                        .items_center()
                        .min_w_0()
                        .h_full()
                        .px(px(8.))
                        .child(cut(name))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.panels.tab = i;
                            cx.notify();
                        })),
                )
                .when(i > 0, |el| {
                    el.child(icon_button("close", 10.).size(px(18.)).id(("close-preview", i)).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.close_preview_tab(i);
                            cx.notify();
                        },
                    )))
                })
        });
        div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(26.))
            .bg(c.bg)
            .child(div().flex().h_full().min_w_0().overflow_hidden().children(tabs.collect::<Vec<_>>()))
            .child(icon_button("plus", 12.).id("pin").on_click(cx.listener(|this, _, _, cx| this.pin_preview(cx))))
    }

    fn render_content(&self, at: usize, cx: &mut Context<Self>) -> AnyElement {
        let c = theme();
        if at == 0 && let Subject::Many(n, bytes) = self.subject() {
            return note(tf("status.selected", &[("n", (*n).into()), ("size", format_size(*bytes).into())]));
        }
        let tab = &self.panels.tabs[at];
        match &tab.content {
            Content::Loading => note(pick("읽는 중…", "Reading…")),
            Content::Binary => note(pick("바이너리 파일입니다.", "This is a binary file.")),
            Content::CloudOnly => div()
                .flex()
                .flex_col()
                .flex_1()
                .items_start()
                .gap(px(10.))
                .p(px(12.))
                .text_color(c.dim)
                .child(pick(
                    "온라인 전용 파일이라 내려받지 않았습니다.",
                    "This file is only in the cloud and was not downloaded.",
                ))
                .child(
                    small_button("download", pick("내려받아 보기", "Download and show"))
                        .on_click(cx.listener(|this, _, _, cx| this.download_preview(cx))),
                )
                .into_any_element(),
            Content::Failed(e) => note(e.clone()),
            Content::Image(path) => div()
                .flex()
                .flex_1()
                .min_h_0()
                .p(px(8.))
                .child(img(path.clone()).size_full().object_fit(ObjectFit::ScaleDown))
                .into_any_element(),
            Content::Picture(picture) => div()
                .flex()
                .flex_1()
                .min_h_0()
                .p(px(8.))
                .child(img(picture.clone()).size_full().object_fit(ObjectFit::ScaleDown))
                .into_any_element(),
            Content::Folder(dirs, files, names) => {
                let packed = tab.entry.as_ref().is_some_and(|e| !e.is_dir);
                let size = match tab.size {
                    Some(size) if packed => {
                        pick(&format!("압축을 풀면 {}", format_size(size)), &format!("{} when extracted", format_size(size))).to_string()
                    }
                    Some(size) => format_size(size),
                    None => pick("크기 계산 중…", "measuring…").into(),
                };
                let names = names.clone();
                let rows = virtual_list(("folder-names", at), names.len(), &tab.list, move |range, _, _| {
                    let row = |ix: usize| {
                        div().flex().items_center().h(ROW).px(px(8.)).child(cut(names[ix].clone())).into_any_element()
                    };
                    range.map(row).collect()
                });
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .child(
                        div()
                            .flex_none()
                            .px(px(8.))
                            .py(px(6.))
                            .text_color(c.dim)
                            .child(tf("status.total", &[("d", (*dirs).into()), ("f", (*files).into())]))
                            .child(size),
                    )
                    .child(rows)
                    .into_any_element()
            }
            Content::Text { cut: cut_off, .. } => {
                let Some((_, rows)) = &tab.rows else { return note("") };
                let rows = rows.clone();
                let list = virtual_list(("text", at), rows.len(), &tab.list, move |range, _, _| {
                    let row = |ix: usize| {
                        let (number, text) = &rows[ix];
                        div()
                            .flex()
                            .items_center()
                            .h(ROW)
                            .font(mono_font())
                            .text_size(px(12.))
                            .child(
                                div()
                                    .flex_none()
                                    .w(px(44.))
                                    .pr(px(8.))
                                    .text_right()
                                    .text_color(theme().dim)
                                    .children(number.map(|n| n.to_string())),
                            )
                            .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().child(text.clone()))
                            .into_any_element()
                    };
                    range.map(row).collect()
                });
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .child(list)
                    .when(*cut_off, |el| {
                        el.child(
                            div()
                                .flex_none()
                                .px(px(8.))
                                .py(px(4.))
                                .text_color(c.dim)
                                .child(pick("앞부분 256KB만 표시했습니다.", "Only the first 256 KB are shown.")),
                        )
                    })
                    .into_any_element()
            }
        }
    }

    /// Name, size and date, and the way to the whole viewer.
    fn render_preview_foot(&self, at: usize, cx: &mut Context<Self>) -> Option<Div> {
        let c = theme();
        if at == 0 && !matches!(self.subject(), Subject::One(..)) {
            return None;
        }
        let e = self.panels.tabs[at].entry.as_ref()?;
        let facts = if e.is_dir { format_date(e.modified_ms) } else { format!("{}  {}", format_size(e.size), format_date(e.modified_ms)) };
        Some(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(8.))
                .px(px(8.))
                .py(px(6.))
                .border_t_1()
                .border_color(c.line)
                .bg(c.raised)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .child(cut(e.name.clone()))
                        .child(cut(facts).text_color(c.dim)),
                )
                .when(!e.is_dir, |el| {
                    el.child(
                        small_button("view-all", pick("전체 보기", "View all"))
                            .on_click(cx.listener(|this, _, window, cx| this.view_preview(window, cx))),
                    )
                }),
        )
    }

    /// Recent files and folders, in place of an empty preview.
    fn render_start(&self, focused: bool, cx: &mut Context<Self>) -> AnyElement {
        let c = theme();
        let items = self.start_items();
        let title = |text: &'static str| {
            div().px(px(12.)).pt(px(12.)).pb(px(4.)).font_weight(FontWeight::SEMIBOLD).text_color(c.dim).child(text)
        };
        let row = |ix: usize, (dir, path): &(bool, String)| {
            div()
                .id(("start", ix))
                .role(Role::Button)
                .aria_label(path.clone())
                .when(ix == self.panels.start_row, |el| el.aria_active_descendant())
                .flex()
                .items_center()
                .gap(px(6.))
                .h(px(26.))
                .mx(px(6.))
                .px(px(6.))
                .rounded(px(3.))
                .when(focused && ix == self.panels.start_row, |el| el.bg(c.cursor))
                .hover(|s| s.bg(c.cursor))
                .child(icon(if *dir { "folder" } else { "file" }, 14., if *dir { c.accent } else { c.dim }))
                .child(cut(self.favorite_name(path).to_string()).flex_none().max_w(px(140.)))
                .child(cut(path.clone()).text_color(c.dim))
                .on_click(cx.listener(move |this, _, window, cx| this.open_start_row(ix, window, cx)))
        };
        let files = items.iter().filter(|(dir, _)| !dir).count();
        let all: Vec<_> = items.iter().enumerate().map(|(ix, item)| row(ix, item)).collect();
        let mut all = all.into_iter();
        let recent = !self.layout.recent_files.is_empty() || self.layout.recent.iter().any(|p| *p != self.tab().path);
        let none = |text: &str| div().px(px(12.)).text_color(c.dim).child(crate::commands::with_keys(text));
        div()
            .id("quick-start")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .child(title(pick("최근 파일", "Recent files")))
            .when(files == 0, |el| el.child(none(pick("파일을 열거나 보면 여기에 나옵니다.", "Files you open or view appear here."))))
            .children(all.by_ref().take(files).collect::<Vec<_>>())
            .child(title(pick("즐겨찾기와 최근 폴더", "Favorites and recent folders")))
            .when(files == items.len(), |el| el.child(none(pick("다른 폴더를 열면 여기에 나옵니다.", "Folders you open appear here."))))
            .children(all.collect::<Vec<_>>())
            .when(recent, |el| {
                el.child(
                    div().flex().px(px(12.)).pt(px(8.)).child(
                        small_button("clear-recent", pick("최근 기록 지우기", "Clear recent"))
                            .on_click(cx.listener(|this, _, _, cx| this.clear_recent(cx))),
                    ),
                )
            })
            .child(title(pick("단축키", "Keys")))
            .child(none(pick(
                "{layout.list2} 듀얼페인, {layout.nav} 사이드바, {app.palette} 명령 찾기",
                "{layout.list2} two lists, {layout.nav} sidebar, {app.palette} commands",
            )))
            .child(none(pick(
                "{layout.nextPane} 다음 페인, 페인 안에서 Ctrl+Shift+←/→ 폭 조절",
                "{layout.nextPane} next pane, Ctrl+Shift+Left/Right resizes the pane",
            )))
            .into_any_element()
    }

    pub(super) fn render_props(&self, window: &Window, _: &mut Context<Self>) -> impl IntoElement + use<> {
        let c = theme();
        let focused = self.panels.props_focus.is_focused(window);
        let none = pick("선택한 항목이 없습니다.", "Nothing is selected.");
        let body = match self.subject() {
            Subject::Nothing => vec![div().text_color(c.dim).child(none)],
            Subject::Many(n, bytes) => vec![
                fact(pick("선택한 항목", "Selected"), group(*n as u64)),
                fact(pick("크기 합계", "Total size"), format_size(*bytes)),
            ],
            Subject::One(..) => self.tab().current().map(|e| self.facts(e)).unwrap_or_default(),
        };
        div()
            .id("props")
            .role(Role::Group)
            .aria_label(pick("속성", "Properties"))
            .track_focus(&self.panels.props_focus)
            .flex()
            .flex_col()
            .flex_none()
            .w(px(self.panels.shown.props_width))
            .min_h_0()
            .bg(c.panel)
            .border_1()
            .border_color(if focused { c.accent } else { c.line })
            .child(head(pick("속성", "Properties")))
            .child(
                div()
                    .id("facts")
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.panels.props_scroll)
                    .p(px(10.))
                    .children(body),
            )
    }

    fn facts(&self, e: &Entry) -> Vec<Div> {
        let kind = match (e.is_symlink, e.is_dir) {
            (true, _) => pick("링크", "Link").to_string(),
            (_, true) => pick("폴더", "Folder").to_string(),
            _ => match split_ext(&e.name, false).1 {
                "" => pick("파일", "File").to_string(),
                ext => pick(&format!("{} 파일", ext.to_uppercase()), &format!("{} file", ext.to_uppercase())).to_string(),
            },
        };
        // The preview loads it for the same entry; while it does, nothing is known yet.
        let tab = &self.panels.tabs[0];
        let loaded = tab.entry.as_ref().is_some_and(|l| l.path == e.path);
        let size = match (e.is_dir, tab.size.filter(|_| loaded)) {
            (false, _) => format!("{} ({} B)", format_size(e.size), group(e.size)),
            (true, Some(size)) => format_size(size),
            (true, None) if e.is_symlink => "-".into(),
            (true, None) => pick("계산 중…", "measuring…").into(),
        };
        let mut flags = Vec::new();
        if loaded && self.panels.read_only {
            flags.push(pick("읽기 전용", "read-only"));
        }
        if e.hidden {
            flags.push(pick("숨김", "hidden"));
        }
        if e.is_symlink {
            flags.push(pick("링크", "link"));
        }
        let folder = Path::new(&e.path).parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        let target = self.panels.link_target.clone().filter(|_| loaded && e.is_symlink);
        let mut facts = vec![
            fact(pick("이름", "Name"), e.name.clone()),
            fact(pick("위치", "Folder"), folder),
            fact(pick("종류", "Kind"), kind),
            fact(pick("크기", "Size"), size),
            fact(pick("수정한 날짜", "Modified"), format_date(e.modified_ms)),
            fact(pick("속성", "Attributes"), if flags.is_empty() { "-".into() } else { flags.join(", ") }),
        ];
        if let Some(target) = target {
            facts.insert(3, fact(pick("가리키는 곳", "Target"), target));
        }
        facts
    }
}

fn small_button(id: &'static str, label: &'static str) -> Stateful<Div> {
    let c = theme();
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label)
        .flex_none()
        .px(px(8.))
        .py(px(3.))
        .border_1()
        .border_color(c.field_line)
        .rounded(px(4.))
        .text_color(c.text)
        .hover(|s| s.border_color(c.accent))
        .child(label)
        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
}

fn note(text: impl Into<gpui::SharedString>) -> AnyElement {
    div().flex_1().min_h_0().p(px(12.)).text_color(theme().dim).child(text.into()).into_any_element()
}

fn fact(name: &'static str, value: String) -> Div {
    div().flex().flex_col().child(div().text_color(theme().dim).child(name)).child(div().child(value))
}
