//! Command palette (PaletteDialog.svelte).
use gpui::{Context, Window};

use crate::app::Commander;
use crate::commands::{Command, search};
use crate::i18n::t;
use crate::ui::picker::{PickItem, Picker};

pub const COMMANDS: &[Command] = &[Command::new("app.palette", ("명령 팔레트", "Command palette"), &["Ctrl+Shift+P"], open).safe()];

fn open(app: &mut Commander, window: &mut Window, cx: &mut Context<Commander>) {
    app.open_modal(window, cx, |window, cx| {
        // Commands that are not allowed now are listed too; running one says why.
        let run = |id: &str, app: &mut Commander, window: &mut Window, cx: &mut Context<Commander>| {
            app.run(id, window, cx);
        };
        Picker::new(t("palette.title"), "palette.placeholder", items, run, window, cx)
    });
}

fn items(query: &str) -> Vec<PickItem> {
    let item = |c: &Command| PickItem { id: c.id.into(), label: c.label().into(), hint: c.shortcut().into() };
    search(query, false).into_iter().map(item).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn first(query: &str) -> String {
        items(query).first().map(|item| item.id.clone()).unwrap_or_default()
    }

    #[test]
    fn lists_commands_with_their_keys() {
        let all = items("");
        let hint = |id: &str| all.iter().find(|item| item.id == id).map(|item| item.hint.to_string());
        assert_eq!(hint("file.mkdir").as_deref(), Some("F7"));
        assert_eq!(hint("file.trash").as_deref(), Some("F8 / Del"));
        assert_eq!(hint("view.themeDark").as_deref(), Some(""));
        assert_eq!(hint("cursor.up"), None);
        assert_eq!(hint("dev.aiDemo"), None);
    }

    #[test]
    fn finds_by_both_languages_and_key() {
        assert_eq!(first("새 폴더"), "file.mkdir");
        assert_eq!(first("새폴"), "file.mkdir");
        assert_eq!(first("new folder"), "file.mkdir");
        assert_eq!(first("ctrl+shift+p"), "app.palette");
        assert_eq!(first("demo"), "dev.aiDemo");
        assert!(items("없는 명령").is_empty());
    }
}
