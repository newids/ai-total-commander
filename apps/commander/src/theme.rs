//! Colour themes. Everything is drawn with the [`Palette`] in use; write `theme().panel` and so on.
//! A theme is a file in the format of VS Code colour themes, either built in (`themes/*.json`) or in
//! the folder `themes` of the data folder. `load.rs` turns such a file into a palette.
mod load;

use std::path::{Path, PathBuf};
use std::sync::{LazyLock, RwLock};

use gpui::{Rgba, WindowAppearance};
use serde::{Deserialize, Serialize};

use crate::i18n::pick;

macro_rules! palette {
    ($($(#[$doc:meta])* $field:ident = $key:literal,)*) => {
        #[derive(Clone, Copy, PartialEq, Debug)]
        pub struct Palette { $($(#[$doc])* pub $field: Rgba,)* }

        impl Palette {
            /// Every colour with the key that sets exactly this colour in a theme file.
            fn slots(&mut self) -> Vec<(&'static str, &mut Rgba)> {
                vec![$((concat!("commander.", $key), &mut self.$field),)*]
            }
        }
    };
}

palette! {
    /// Around and between the panes.
    bg = "bg",
    /// Behind lists, text and dialogs.
    panel = "panel",
    /// Bars, buttons and headings.
    raised = "raised",
    line = "line",
    field_line = "fieldLine",
    text = "text",
    dim = "dim",
    accent = "accent",
    accent_text = "accentText",
    cursor = "cursor",
    selected = "selected",
    selected_text = "selectedText",
    ok = "ok",
    warn = "warn",
    bad = "bad",
    /// Behind a dialog.
    shade = "shade",
    /// Behind selected text in a field.
    text_selection = "textSelection",
    shadow = "shadow",
    scroll_track = "scrollTrack",
    scroll_thumb = "scrollThumb",
}

/// Which of the two chosen themes is shown.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Clone, PartialEq, Debug)]
pub struct ColorTheme {
    /// Name of a built-in theme, or `user:` and a file name.
    pub id: String,
    pub name: String,
    pub dark: bool,
    pub palette: Palette,
}

/// A theme for light and one for dark surroundings. Saved with the settings.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Chosen {
    pub light: String,
    pub dark: String,
}

impl Default for Chosen {
    fn default() -> Self {
        Self { light: "light".into(), dark: "dark".into() }
    }
}

const USER: &str = "user:";

static BUILT_IN: LazyLock<Vec<ColorTheme>> = LazyLock::new(|| {
    let files = [
        ("light", include_str!("../themes/light.json")),
        ("dark", include_str!("../themes/dark.json")),
        ("hc-light", include_str!("../themes/hc-light.json")),
        ("hc-dark", include_str!("../themes/hc-dark.json")),
        ("solarized-light", include_str!("../themes/solarized-light.json")),
        ("solarized-dark", include_str!("../themes/solarized-dark.json")),
        ("monokai", include_str!("../themes/monokai.json")),
        ("nord", include_str!("../themes/nord.json")),
    ];
    let read = |(id, text): (&str, &str)| load::parse(id, id, text, &|_| Err(String::new())).expect("built-in theme");
    files.into_iter().map(read).collect()
});

static CURRENT: LazyLock<RwLock<Palette>> = LazyLock::new(|| RwLock::new(BUILT_IN[0].palette));

/// The palette in use.
pub fn theme() -> Palette {
    *CURRENT.read().unwrap()
}

pub fn is_dark(mode: Theme, system: WindowAppearance) -> bool {
    match mode {
        Theme::System => matches!(system, WindowAppearance::Dark | WindowAppearance::VibrantDark),
        Theme::Light => false,
        Theme::Dark => true,
    }
}

/// Uses a theme from now on. Refresh the window after calling this. A theme that cannot be read
/// gives the built-in one and the reason.
pub fn apply(id: &str, dark: bool, data_dir: &Path) -> Result<(), String> {
    let found = find(id, data_dir);
    let palette = found.as_ref().map_or(BUILT_IN[usize::from(dark)].palette, |theme| theme.palette);
    *CURRENT.write().unwrap() = palette;
    found.map(|_| ())
}

pub fn folder(data_dir: &Path) -> PathBuf {
    data_dir.join("themes")
}

fn find(id: &str, data_dir: &Path) -> Result<ColorTheme, String> {
    if let Some(file) = id.strip_prefix(USER) {
        return load::read(id, &folder(data_dir), file);
    }
    let built_in = BUILT_IN.iter().find(|theme| theme.id == id);
    built_in.cloned().ok_or_else(|| format!("{id}: {}", pick("없는 테마입니다", "no such theme")))
}

/// All themes, the built-in ones first, and what is wrong with the files that cannot be read.
pub fn all(data_dir: &Path) -> (Vec<ColorTheme>, Vec<String>) {
    let mut themes = BUILT_IN.clone();
    let mut problems = Vec::new();
    let mut files: Vec<_> = std::fs::read_dir(folder(data_dir))
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|name| name.to_lowercase().ends_with(".json"))
        .collect();
    files.sort_by_key(|name| name.to_lowercase());
    for file in files {
        match find(&format!("{USER}{file}"), data_dir) {
            Ok(theme) => themes.push(theme),
            Err(e) => problems.push(e),
        }
    }
    (themes, problems)
}

pub fn is_user(id: &str) -> bool {
    id.starts_with(USER)
}

/// Writes the palette in use to a new file to be edited. Returns its name.
pub fn export(name: &str, dark: bool, data_dir: &Path) -> std::io::Result<String> {
    let dir = folder(data_dir);
    std::fs::create_dir_all(&dir)?;
    let text = load::write(name, dark, theme());
    for n in 1.. {
        let file = if n == 1 { "my-theme.json".to_string() } else { format!("my-theme-{n}.json") };
        match std::fs::OpenOptions::new().write(true).create_new(true).open(dir.join(&file)) {
            Ok(mut out) => {
                std::io::Write::write_all(&mut out, text.as_bytes())?;
                return Ok(file);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    unreachable!()
}
