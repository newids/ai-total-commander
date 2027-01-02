//! Choosing, editing and adding colour themes. What a theme is: see `theme.rs`.
use gpui::{Context, DismissEvent, Window};

use crate::app::Commander;
use crate::commands::Command;
use crate::i18n::pick;
use crate::matching::fuzzy;
use crate::theme::{self, ColorTheme, Theme};
use crate::ui::picker::{PickItem, Picker};

pub const COMMANDS: &[Command] = &[
    Command::new("theme.pick", ("색 테마 선택", "Choose colour theme"), &["Ctrl+K"], choose).safe(),
    Command::new("theme.folder", ("색 테마 폴더 열기", "Open colour theme folder"), &[], |app, _, cx| {
        let dir = theme::folder(&app.data_dir);
        if let Err(e) = std::fs::create_dir_all(&dir) {
            return app.say(e.to_string(), true, cx);
        }
        app.load(app.active, dir.to_string_lossy().into_owned(), None, cx).detach();
        let text = "여기에 VS Code 색 테마 파일(.json)을 넣으세요.";
        app.say(pick(text, "Put VS Code colour theme files (.json) here."), false, cx);
    }),
    Command::new("theme.export", ("현재 색 테마를 파일로 저장", "Save current colours as a theme file"), &[], |app, _, cx| {
        let dark = app.is_dark();
        match theme::export(pick("내 테마", "My theme"), dark, &app.data_dir) {
            Ok(file) => {
                use_theme(app, format!("user:{file}"), dark, cx);
                let dir = theme::folder(&app.data_dir).to_string_lossy().into_owned();
                app.load(app.active, dir, Some(file), cx).detach();
                let text = "테마 파일을 만들었습니다. 편집기에서 고치고 이 창으로 돌아오면 반영됩니다.";
                app.say(pick(text, "Theme file created. Edit it and return here to see the changes."), false, cx);
            }
            Err(e) => app.say(e.to_string(), true, cx),
        }
    }),
];

/// Takes the theme for light or dark surroundings, whichever it is made for, and shows it now.
fn use_theme(app: &mut Commander, id: String, dark: bool, cx: &mut Context<Commander>) {
    app.theme_try = None;
    if dark {
        app.themes.dark = id;
    } else {
        app.themes.light = id;
    }
    // Following the system goes on if it asks for this kind anyway.
    if app.is_dark() != dark {
        app.theme = if dark { Theme::Dark } else { Theme::Light };
    }
    app.apply_theme(cx);
}

fn label(theme: &ColorTheme) -> String {
    match theme.name.split_once(" / ") {
        Some((ko, en)) if !theme::is_user(&theme.id) => pick(ko, en).into(),
        _ => theme.name.clone(),
    }
}

/// The theme under the cursor is shown right away; closing the dialog brings the old one back.
fn choose(app: &mut Commander, window: &mut Window, cx: &mut Context<Commander>) {
    let (themes, problems) = theme::all(&app.data_dir);
    if !problems.is_empty() {
        let text = format!("{}: {}", pick("읽지 못한 테마 파일", "Theme files that cannot be read"), problems.join(", "));
        app.say(text, true, cx);
    }
    let item = |theme: &ColorTheme| {
        let kind = if theme.dark { pick("어두움", "dark") } else { pick("밝음", "light") };
        let from = if theme::is_user(&theme.id) { pick(", 사용자 파일", ", your file") } else { "" };
        PickItem { id: theme.id.clone(), label: label(theme).into(), hint: format!("{kind}{from}").into() }
    };
    let items: Vec<_> = themes.iter().map(item).collect();
    let now = app.theme_id().to_string();
    let dialog = app.open_modal(window, cx, |window, cx| {
        let search = move |query: &str| {
            let hit = |item: &&PickItem| query.is_empty() || fuzzy(query, &item.label).is_some();
            items.iter().filter(hit).cloned().collect()
        };
        let take = move |id: &str, app: &mut Commander, _: &mut Window, cx: &mut Context<Commander>| {
            if let Some(theme) = themes.iter().find(|theme| theme.id == id) {
                use_theme(app, id.into(), theme.dark, cx);
            }
        };
        let show = |id: &str, app: &mut Commander, cx: &mut Context<Commander>| {
            app.theme_try = Some(id.into());
            app.apply_theme(cx);
        };
        Picker::new(pick("색 테마", "Colour theme"), "theme.search", search, take, window, cx).at(&now).on_move(show)
    });
    cx.subscribe(&dialog, |app, _, _: &DismissEvent, cx| {
        if app.theme_try.take().is_some() {
            app.apply_theme(cx);
        }
    })
    .detach();
}
