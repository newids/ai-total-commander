//! Colours of app.css. Everything is drawn with these; use `theme().panel` and so on.
use std::sync::atomic::{AtomicBool, Ordering};

use gpui::{Rgba, WindowAppearance};
use serde::{Deserialize, Serialize};

pub struct Palette {
    pub bg: Rgba,
    pub panel: Rgba,
    pub raised: Rgba,
    pub line: Rgba,
    pub field_line: Rgba,
    pub text: Rgba,
    pub dim: Rgba,
    pub accent: Rgba,
    pub accent_text: Rgba,
    pub cursor: Rgba,
    pub selected: Rgba,
    pub selected_text: Rgba,
    pub ok: Rgba,
    pub warn: Rgba,
    pub bad: Rgba,
    /// Behind a dialog.
    pub shade: Rgba,
    /// Behind selected text in a field.
    pub text_selection: Rgba,
    pub shadow: Rgba,
    pub scroll_track: Rgba,
    pub scroll_thumb: Rgba,
}

const fn hex(rgb: u32, alpha: f32) -> Rgba {
    Rgba {
        r: ((rgb >> 16) & 0xff) as f32 / 255.,
        g: ((rgb >> 8) & 0xff) as f32 / 255.,
        b: (rgb & 0xff) as f32 / 255.,
        a: alpha,
    }
}

static LIGHT: Palette = Palette {
    bg: hex(0xe9ecef, 1.),
    panel: hex(0xffffff, 1.),
    raised: hex(0xf5f6f8, 1.),
    line: hex(0xcdd3da, 1.),
    field_line: hex(0x7d8894, 1.),
    text: hex(0x1a1f25, 1.),
    dim: hex(0x56616d, 1.),
    accent: hex(0x1c5d99, 1.),
    accent_text: hex(0xffffff, 1.),
    cursor: hex(0xdbe8f4, 1.),
    selected: hex(0xfbeee4, 1.),
    selected_text: hex(0x98380a, 1.),
    ok: hex(0x1f6b3a, 1.),
    warn: hex(0x875400, 1.),
    bad: hex(0xb3261e, 1.),
    shade: hex(0x141a21, 0.26),
    text_selection: hex(0x1c5d99, 0.28),
    shadow: hex(0x000000, 0.28),
    scroll_track: hex(0xf0f0f0, 1.),
    scroll_thumb: hex(0x8b8b8b, 1.),
};

static DARK: Palette = Palette {
    bg: hex(0x121518, 1.),
    panel: hex(0x1a1e22, 1.),
    raised: hex(0x22272c, 1.),
    line: hex(0x333a41, 1.),
    field_line: hex(0x76818d, 1.),
    text: hex(0xd8dde3, 1.),
    dim: hex(0x98a3ae, 1.),
    accent: hex(0x7ab0e0, 1.),
    accent_text: hex(0x10202f, 1.),
    cursor: hex(0x26384a, 1.),
    selected: hex(0x33291f, 1.),
    selected_text: hex(0xefa970, 1.),
    ok: hex(0x7cc795, 1.),
    warn: hex(0xe0b060, 1.),
    bad: hex(0xf19088, 1.),
    shade: hex(0x000000, 0.4),
    text_selection: hex(0x7ab0e0, 0.35),
    shadow: hex(0x000000, 0.28),
    scroll_track: hex(0x2c2c2c, 1.),
    scroll_thumb: hex(0x9f9f9f, 1.),
};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

static IS_DARK: AtomicBool = AtomicBool::new(false);

/// The palette in use.
pub fn theme() -> &'static Palette {
    if IS_DARK.load(Ordering::Relaxed) { &DARK } else { &LIGHT }
}

/// Refresh the window after calling this.
pub fn apply(theme: Theme, system: WindowAppearance) {
    let dark = match theme {
        Theme::System => matches!(system, WindowAppearance::Dark | WindowAppearance::VibrantDark),
        Theme::Light => false,
        Theme::Dark => true,
    };
    IS_DARK.store(dark, Ordering::Relaxed);
}
