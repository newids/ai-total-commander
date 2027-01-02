//! What survives a restart, kept as `ui.json` in the data folder, and where that folder is.
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::i18n::Lang;
use crate::sort::SortKey;
use crate::state::ai::AiSettings;
use crate::state::layout::Layout;
use crate::theme::{Chosen, Theme};

const FILE: &str = "ui.json";

#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Saved {
    pub lang: Lang,
    pub theme: Theme,
    pub themes: Chosen,
    pub widths: Widths,
    pub active: usize,
    pub panes: Vec<SavedPane>,
    /// Width and height of the window.
    pub window: Option<(f32, f32)>,
    pub layout: Layout,
    pub ai: AiSettings,
    /// Keys that differ from the built-in ones.
    pub keys: crate::commands::CustomKeys,
}

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Widths {
    pub ext: f32,
    pub size: f32,
    pub date: f32,
}

impl Default for Widths {
    fn default() -> Self {
        Self { ext: 62., size: 76., date: 122. }
    }
}

#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedPane {
    pub index: usize,
    pub tabs: Vec<SavedTab>,
}

#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SavedTab {
    pub path: String,
    pub sort_key: SortKey,
    pub sort_asc: bool,
}

impl Saved {
    /// Missing or unreadable settings give the defaults.
    pub fn load(dir: &Path) -> Self {
        let text = std::fs::read_to_string(dir.join(FILE)).unwrap_or_default();
        serde_json::from_str(&text).unwrap_or_default()
    }

    /// The app works without saved settings, so a failure is not reported.
    pub fn store(&self, dir: &Path) {
        let Ok(text) = serde_json::to_string_pretty(self) else { return };
        // Through a second file, so that a crash cannot leave half of it.
        let draft = dir.join("ui.json.new");
        if std::fs::write(&draft, text).is_ok() {
            std::fs::rename(&draft, dir.join(FILE)).ok();
        }
    }
}

/// Journal and settings. Not the folder of the Tauri app (dev.commanderai.app). The variable
/// COMMANDER_DATA_DIR overrides it, for tests.
pub fn data_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("COMMANDER_DATA_DIR") {
        return dir.into();
    }
    let home = || PathBuf::from(cmdr_core::home_dir());
    let base = if cfg!(windows) {
        std::env::var_os("APPDATA").map_or_else(|| home().join(r"AppData\Roaming"), PathBuf::from)
    } else if cfg!(target_os = "macos") {
        home().join("Library/Application Support")
    } else {
        let set = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).filter(|p| p.is_absolute());
        set.unwrap_or_else(|| home().join(".local/share"))
    };
    base.join("dev.commanderai.gpui")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_defaults() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(Saved::load(dir.path()), Saved::default());
        let tab = SavedTab { path: r"C:\한글".into(), sort_key: SortKey::Size, sort_asc: false };
        let saved = Saved {
            lang: Lang::En,
            theme: Theme::Light,
            active: 1,
            panes: vec![SavedPane { index: 0, tabs: vec![tab] }],
            window: Some((900., 600.)),
            ..Default::default()
        };
        saved.store(dir.path());
        assert_eq!(Saved::load(dir.path()), saved);
        std::fs::write(dir.path().join(FILE), r#"{"lang":"en","unknown":1}"#).unwrap();
        assert_eq!(Saved::load(dir.path()).lang, Lang::En);
        // Someone who had the two panes keeps them.
        std::fs::write(dir.path().join(FILE), r#"{"layout":{"modular":false,"list2":true}}"#).unwrap();
        assert!(!Saved::load(dir.path()).layout.modular);
        std::fs::write(dir.path().join(FILE), "{").unwrap();
        assert_eq!(Saved::load(dir.path()), Saved::default());
    }
}
