//! The settings menu: commands that change how the app looks and works, in one list.
use gpui::{Context, Window};

use crate::app::Commander;
use crate::commands::{self, Command, by_id};
use crate::i18n::{Lang, lang, pick};
use crate::matching::fuzzy;
use crate::theme::Theme;
use crate::ui::picker::{PickItem, Picker};

pub const COMMANDS: &[Command] = &[Command::new("app.settings", ("설정", "Settings"), &["Ctrl+,"], open).safe()];

const ITEMS: [&str; 15] = [
    "theme.pick",
    "view.themeSystem",
    "theme.folder",
    "theme.export",
    "view.language",
    "ai.settings",
    "ai.embedding",
    "ai.folders",
    "ai.log",
    "agents.connect",
    "agents.record",
    "layout.linked",
    "layout.classic",
    "app.importWincmd",
    "app.resetKeys",
];

fn open(app: &mut Commander, window: &mut Window, cx: &mut Context<Commander>) {
    let now = |id: &str, app: &Commander| match id {
        "view.themeSystem" if app.theme == Theme::System => pick("사용 중", "on").to_string(),
        "view.language" => pick("한국어", "English").to_string(),
        "ai.settings" if app.ai.enabled => pick("켜짐", "on").to_string(),
        "ai.settings" => pick("꺼짐", "off").to_string(),
        "agents.connect" if app.agents.settings.enabled => pick("연결됨", "connected").to_string(),
        "agents.connect" => pick("연결 안 함", "off").to_string(),
        "app.resetKeys" => match (commands::custom_keys().len(), lang()) {
            (0, _) => pick("기본값 사용 중", "default").to_string(),
            (n, Lang::Ko) => format!("바꾼 키 {n}개"),
            (n, Lang::En) => format!("{n} changed"),
        },
        "layout.linked" if app.layout.linked => pick("연결 목록", "linked").to_string(),
        "layout.linked" => pick("독립 목록", "independent").to_string(),
        _ => String::new(),
    };
    let commands = ITEMS.iter().filter_map(|id| by_id(id));
    let items: Vec<_> = commands
        .map(|c| PickItem { id: c.id.into(), label: c.label().into(), hint: now(c.id, app).into() })
        .collect();
    app.open_modal(window, cx, |window, cx| {
        let search = move |query: &str| {
            let hit = |item: &&PickItem| query.is_empty() || fuzzy(query, &item.label).is_some();
            items.iter().filter(hit).cloned().collect()
        };
        let run = |id: &str, app: &mut Commander, window: &mut Window, cx: &mut Context<Commander>| {
            app.run(id, window, cx);
        };
        let title = pick("설정", "Settings");
        Picker::new(title, "settings.search", search, run, window, cx)
    });
}
