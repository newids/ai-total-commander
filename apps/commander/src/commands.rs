//! The command registry: everything a key, the function key bar, the command line and the palette
//! can run (commands.ts and keymap.ts). Features add their own in `features/*.rs`.
use std::collections::BTreeMap;
use std::sync::{LazyLock, PoisonError, RwLock};

use cmdr_core::OpKind;
use gpui::{Context, Window};

use crate::app::Commander;
use crate::features;
use crate::i18n::pick;
use crate::keymap::chord_label;
use crate::matching::{LOOSE, fuzzy};
use crate::theme::Theme;

type Run = fn(&mut Commander, &mut Window, &mut Context<Commander>);

pub struct Command {
    pub id: &'static str,
    /// Korean and English. Use [`Command::label`] to show it.
    pub title: (&'static str, &'static str),
    /// See [`crate::keymap::chord_of`]. [`Command::chords`] has the ones that are in use.
    pub keys: &'static [&'static str],
    /// Use [`Commander::run`], which checks whether the command is allowed now.
    pub run: Run,
    /// Only from the file list itself; text fields keep these keys.
    pub list: bool,
    /// Allowed while a plan is being previewed.
    pub safe: bool,
    /// Found only once something is typed.
    pub dev: bool,
}

impl Command {
    pub const fn new(
        id: &'static str,
        title: (&'static str, &'static str),
        keys: &'static [&'static str],
        run: Run,
    ) -> Self {
        Self { id, title, keys, run, list: false, safe: false, dev: false }
    }

    pub const fn list(self) -> Self {
        Self { list: true, ..self }
    }

    pub const fn safe(self) -> Self {
        Self { safe: true, ..self }
    }

    pub const fn dev(self) -> Self {
        Self { dev: true, ..self }
    }

    pub fn label(&self) -> &'static str {
        pick(self.title.0, self.title.1)
    }

    /// The keys that run it now. The built-in ones come first.
    pub fn chords(&self) -> Vec<String> {
        chords_of(self, &custom_keys())
    }

    /// All keys as shown to the person, "" without any.
    pub fn shortcut(&self) -> String {
        self.chords().iter().map(|k| chord_label(k)).collect::<Vec<_>>().join(" / ")
    }
}

/// Keys the person has chosen, with the id of the command. They take a key away from the command it is built in for.
pub type CustomKeys = BTreeMap<String, String>;

static CUSTOM: RwLock<CustomKeys> = RwLock::new(BTreeMap::new());

pub fn custom_keys() -> CustomKeys {
    CUSTOM.read().unwrap_or_else(PoisonError::into_inner).clone()
}

pub fn set_custom_keys(keys: CustomKeys) {
    *CUSTOM.write().unwrap_or_else(PoisonError::into_inner) = keys;
}

fn chords_of(command: &Command, custom: &CustomKeys) -> Vec<String> {
    let chosen = custom.iter().filter(|(_, id)| *id == command.id).map(|(chord, _)| chord.clone());
    let free = |chord: &&&str| custom.get(**chord).is_none_or(|id| by_id(id).is_none());
    command.keys.iter().filter(free).map(|chord| chord.to_string()).chain(chosen).collect()
}

/// Puts the key of a command in the place of "{its id}", or its name when it has none.
pub fn with_keys(text: &str) -> String {
    let mut parts = text.split('{');
    let mut out = parts.next().unwrap_or_default().to_string();
    for part in parts {
        match part.split_once('}').and_then(|(id, rest)| Some((by_id(id)?, rest))) {
            Some((command, rest)) => {
                let first = command.chords().first().map(|chord| chord_label(chord));
                out += &first.unwrap_or_else(|| format!("\"{}\"", command.label()));
                out += rest;
            }
            None => out = out + "{" + part,
        }
    }
    out
}

const TRANSFER: &[Command] = &[
    Command::new("file.copy", ("복사", "Copy"), &["F5"], |app, w, cx| app.transfer(OpKind::Copy, w, cx)),
    Command::new("file.move", ("이동", "Move"), &["F6"], |app, w, cx| app.transfer(OpKind::Move, w, cx)),
    Command::new("file.rename", ("이름 바꾸기", "Rename"), &["F2", "Shift+F6"], |app, w, cx| {
        app.start_rename(w, cx);
    }),
];

const EDIT: &[Command] = &[
    Command::new("file.mkdir", ("새 폴더", "New folder"), &["F7"], |app, w, cx| app.mkdir(w, cx)),
    Command::new("file.trash", ("삭제", "Delete"), &["F8", "Delete"], |app, w, cx| app.trash(w, cx)),
    Command::new("edit.undo", ("마지막 작업 되돌리기", "Undo last operation"), &["Ctrl+Z"], |app, w, cx| {
        app.undo_last(w, cx);
    })
    .list(),
];

const REST: &[Command] = &[
    Command::new("nav.open", ("열기", "Open"), &["Enter"], |app, w, cx| app.open(w, cx)).list(),
    Command::new("nav.parent", ("상위 폴더로", "Parent folder"), &["Backspace"], |app, _, cx| app.up(cx)).list(),
    Command::new("nav.refresh", ("새로 고침", "Refresh"), &["Ctrl+R"], |app, _, cx| {
        app.refresh(app.active, None, cx).detach();
    }),
    Command::new("nav.path", ("경로 입력", "Edit path"), &["Ctrl+L"], |app, w, cx| {
        app.edit_path(app.active, w, cx);
    }),
    Command::new("nav.rootsLeft", ("왼쪽 드라이브 선택", "Left drive list"), &["Alt+F1"], |app, w, cx| {
        app.show_list(0, w, cx);
        app.pick_root(0, w, cx);
    }),
    Command::new("nav.rootsRight", ("오른쪽 드라이브 선택", "Right drive list"), &["Alt+F2"], |app, w, cx| {
        app.show_list(1, w, cx);
        app.pick_root(1, w, cx);
    }),
    Command::new("pane.switch", ("반대쪽 패널로", "Switch pane"), &["Tab"], |app, w, cx| {
        app.switch_pane(w, cx);
    })
    .list(),
    Command::new("tab.new", ("새 탭", "New tab"), &["Ctrl+T"], |app, _, cx| app.new_tab(app.active, cx)),
    Command::new("tab.close", ("탭 닫기", "Close tab"), &["Ctrl+W"], |app, _, cx| {
        app.close_tab(app.active, app.pane().index, cx);
    }),
    Command::new("tab.next", ("다음 탭", "Next tab"), &["Ctrl+Tab"], |app, _, cx| {
        let next = (app.pane().index + 1) % app.pane().tabs.len();
        app.show_tab(app.active, next, cx);
    }),
    Command::new("select.all", ("모두 선택", "Select all"), &["Ctrl+A"], |app, _, _| {
        app.tab_mut().select(true, |_| true);
    })
    .list(),
    Command::new(
        "select.add",
        ("패턴으로 선택", "Select by pattern"),
        &["NumAdd", "Ctrl+Shift+A"],
        |app, w, cx| app.select_pattern(true, w, cx),
    )
    .list(),
    Command::new(
        "select.remove",
        ("패턴으로 선택 해제", "Unselect by pattern"),
        &["NumSubtract"],
        |app, w, cx| app.select_pattern(false, w, cx),
    )
    .list(),
    Command::new("select.invert", ("선택 반전", "Invert selection"), &["NumMultiply"], |app, _, _| {
        app.tab_mut().invert();
    })
    .list(),
    Command::new("select.toggle", ("선택 전환", "Toggle selection"), &["Space"], |app, _, _| toggle(app, 0)).list(),
    Command::new(
        "select.toggleDown",
        ("선택 전환 후 아래로", "Toggle selection, move down"),
        &["Insert", "Shift+Down"],
        |app, _, _| toggle(app, 1),
    )
    .list(),
    Command::new(
        "select.toggleUp",
        ("선택 전환 후 위로", "Toggle selection, move up"),
        &["Shift+Up"],
        |app, _, _| toggle(app, -1),
    )
    .list(),
    Command::new("cursor.up", ("커서 위로", "Cursor up"), &["Up"], |app, _, _| rows(app, -1)).list().safe(),
    Command::new("cursor.down", ("커서 아래로", "Cursor down"), &["Down"], |app, _, _| rows(app, 1))
        .list()
        .safe(),
    Command::new("cursor.pageUp", ("한 화면 위로", "Page up"), &["PageUp"], |app, _, _| page(app, -1)).list().safe(),
    Command::new("cursor.pageDown", ("한 화면 아래로", "Page down"), &["PageDown"], |app, _, _| page(app, 1))
        .list()
        .safe(),
    Command::new("cursor.home", ("맨 처음으로", "First item"), &["Home"], |app, _, _| app.tab_mut().move_to(0))
        .list()
        .safe(),
    Command::new("cursor.end", ("맨 끝으로", "Last item"), &["End"], |app, _, _| app.tab_mut().move_to(isize::MAX))
        .list()
        .safe(),
    Command::new("app.escape", ("필터 지우기", "Clear filter"), &["Escape"], |app, w, cx| app.escape(w, cx))
        .list()
        .safe(),
    Command::new("app.cmdline", ("명령줄로 이동", "Go to command line"), &["Ctrl+E"], |app, w, cx| {
        app.cmdline.read(cx).focus.clone().focus(w, cx);
    })
    .safe(),
];

const VIEW: &[Command] = &[
    Command::new(
        "view.language",
        ("언어 전환 (한국어 / English)", "Switch language (한국어 / English)"),
        &[],
        |app, _, cx| app.switch_language(cx),
    )
    .safe(),
    Command::new("view.themeSystem", ("테마: 시스템 설정", "Theme: follow system"), &[], |app, _, cx| {
        app.set_theme(Theme::System, cx);
    })
    .safe(),
    Command::new("view.themeLight", ("테마: 밝게", "Theme: light"), &[], |app, _, cx| {
        app.set_theme(Theme::Light, cx);
    })
    .safe(),
    Command::new("view.themeDark", ("테마: 어둡게", "Theme: dark"), &[], |app, _, cx| {
        app.set_theme(Theme::Dark, cx);
    })
    .safe(),
    Command::new("dev.aiDemo", ("Demo: AI 정리 계획", "Demo: AI tidy-up plan"), &[], |app, w, cx| {
        app.demo_ai(w, cx);
    })
    .dev(),
];

fn toggle(app: &mut Commander, step: isize) {
    let tab = app.tab_mut();
    tab.toggle(tab.cursor);
    tab.move_by(step);
}

/// One row, which has several entries in the icon view.
fn rows(app: &mut Commander, n: isize) {
    let tab = app.tab_mut();
    tab.move_by(n * tab.cells as isize);
}

fn page(app: &mut Commander, direction: isize) {
    let tab = app.tab_mut();
    let rows = match tab.cells {
        1 => tab.list.page_rows(),
        cells => tab.list.page_rows_of(crate::views::CELL_H) * cells,
    };
    tab.move_by(direction * rows as isize);
}

/// In the order the palette shows them.
static ALL: LazyLock<Vec<&Command>> = LazyLock::new(|| {
    use features::{agents, ai, archive, compare, conditions, meaning, history, layout, multi_rename, palette, queue, rules, search, settings, themes, viewer, wincmd};
    let groups = [
        viewer::COMMANDS,
        TRANSFER,
        multi_rename::COMMANDS,
        EDIT,
        archive::COMMANDS,
        search::COMMANDS,
        compare::COMMANDS,
        queue::COMMANDS,
        history::COMMANDS,
        ai::COMMANDS,
        conditions::COMMANDS,
        rules::COMMANDS,
        meaning::COMMANDS,
        agents::COMMANDS,
        REST,
        palette::COMMANDS,
        settings::COMMANDS,
        wincmd::COMMANDS,
        layout::COMMANDS,
        themes::COMMANDS,
        VIEW,
    ];
    groups.into_iter().flatten().collect()
});

#[allow(dead_code, reason = "extension point for features")]
pub fn all() -> &'static [&'static Command] {
    &ALL
}

pub fn by_id(id: &str) -> Option<&'static Command> {
    ALL.iter().copied().find(|c| c.id == id)
}

pub fn by_chord(chord: &str) -> Option<&'static Command> {
    chosen_for(chord, &custom_keys())
}

fn chosen_for(chord: &str, custom: &CustomKeys) -> Option<&'static Command> {
    custom.get(chord).and_then(|id| by_id(id)).or_else(|| built_in(chord))
}

/// Without what the person has chosen.
pub fn built_in(chord: &str) -> Option<&'static Command> {
    ALL.iter().copied().find(|c| c.keys.contains(&chord))
}

/// Best matches first, searching both languages, the id and the shortcut. `literal` drops loose
/// subsequence matches. Without a query: everything but cursor movement and development commands.
pub fn search(query: &str, literal: bool) -> Vec<&'static Command> {
    if query.trim().is_empty() {
        return ALL.iter().copied().filter(|c| !c.dev && !c.id.starts_with("cursor.")).collect();
    }
    let score = |c: &Command| {
        let shortcut = c.shortcut();
        [c.title.0, c.title.1, c.id, &shortcut]
            .into_iter()
            .filter_map(|text| fuzzy(query, text))
            .filter(|&score| !literal || score < LOOSE)
            .min()
    };
    let mut hits: Vec<_> = ALL.iter().filter_map(|&c| Some((score(c)?, c))).collect();
    hits.sort_by_key(|(score, _)| *score);
    hits.into_iter().map(|(_, c)| c).collect()
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn ids_and_keys_are_unique() {
        let ids: HashSet<_> = all().iter().map(|c| c.id).collect();
        assert_eq!(ids.len(), all().len());
        let keys: Vec<_> = all().iter().flat_map(|c| c.keys).collect();
        assert_eq!(keys.iter().collect::<HashSet<_>>().len(), keys.len());
        assert_eq!(by_chord("Shift+F6").unwrap().id, "file.rename");
    }

    #[test]
    fn chosen_keys_go_first() {
        let custom: CustomKeys =
            [("F5", "file.move"), ("Ctrl+Q", "layout.preview"), ("F7", "gone")].map(|(a, b)| (a.into(), b.into())).into();
        assert_eq!(chosen_for("F5", &custom).unwrap().id, "file.move");
        assert_eq!(chosen_for("F6", &custom).unwrap().id, "file.move");
        assert_eq!(chosen_for("F7", &custom).unwrap().id, "file.mkdir", "of a command that is no more");
        let chords = |id| chords_of(by_id(id).unwrap(), &custom);
        assert!(chords("file.copy").is_empty());
        assert_eq!(chords("file.move"), ["F6", "F5"]);
        assert_eq!(chords("layout.preview"), ["F9", "Ctrl+Q"]);
        assert_eq!(chords("file.mkdir"), ["F7"]);
    }

    #[test]
    fn texts_name_the_keys() {
        assert_eq!(with_keys("{file.copy}로 {x} 복사"), "F5로 {x} 복사");
        assert!(with_keys("{rules.show}").starts_with('"'));
    }

    #[test]
    fn searches() {
        assert_eq!(search("여러", false)[0].id, "file.multiRename");
        assert_eq!(search("f7", true)[0].id, "file.mkdir");
        assert_eq!(search("light", true)[0].id, "view.themeLight");
        assert_eq!(search("demo", true)[0].id, "dev.aiDemo");
        assert!(search("zzz", false).is_empty());
        assert!(search("mrn", true).is_empty());
        assert!(search("", false).iter().all(|c| !c.dev && !c.id.starts_with("cursor.")));
    }
}
