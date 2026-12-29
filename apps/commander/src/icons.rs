//! Icon outlines copied from apps/desktop/src/lib/components/Icon.svelte.
use std::borrow::Cow;

use gpui::{AssetSource, Result, Rgba, SharedString, Svg, prelude::*, px, svg};

/// `name` is one of [`ICONS`].
pub fn icon(name: &'static str, side: f32, color: Rgba) -> Svg {
    svg().path(name).size(px(side)).flex_none().text_color(color)
}

const ICONS: &[(&str, &str)] = &[
    ("folder", "M1.5 4a1 1 0 0 1 1-1h3.6l1.5 1.7h5.9a1 1 0 0 1 1 1V12a1 1 0 0 1-1 1h-11a1 1 0 0 1-1-1z"),
    ("file", "M4 1.5h5L12.5 5v9.5H4zM9 1.5V5h3.5"),
    ("link", "M6.5 9.5l3-3M7 4.5l1-1a3 3 0 0 1 4.5 4.5l-1 1M9 11.5l-1 1A3 3 0 0 1 3.5 8l1-1"),
    ("up", "M8 13V3.5M4 7l4-4 4 4"),
    ("check", "M3 8.5l3.2 3.2L13 4.8"),
    ("close", "M4 4l8 8M12 4l-8 8"),
    ("plus", "M8 3v10M3 8h10"),
    ("drive", "M2 9.5h12v3.5H2zM2 9.5L4 3h8l2 6.5M11 11.3h1"),
    ("down", "M4 6l4 4 4-4"),
    ("right", "M6 4l4 4-4 4"),
    ("mkdir", "M1.5 4a1 1 0 0 1 1-1h3.6l1.5 1.7h5.9a1 1 0 0 1 1 1V12a1 1 0 0 1-1 1h-11a1 1 0 0 1-1-1zM8 7v4M6 9h4"),
    ("copy", "M5.5 5.5h8v8h-8zM10.5 5.5v-3h-8v8h3"),
    ("move", "M2 8h11M9 4l4 4-4 4"),
    ("rename", "M3 13l.7-3L11 2.7 13.3 5 6 12.3zM9.5 4.2l2.3 2.3"),
    ("trash", "M3 4.5h10M6 4.5v-2h4v2M4.2 4.5l.6 9h6.4l.6-9M6.8 7v4M9.2 7v4"),
    ("conflict", "M8 2l6.5 11.5h-13zM8 6.5v3.2M8 11.4v.6"),
    ("blocked", "M8 2a6 6 0 1 0 0 12A6 6 0 0 0 8 2zM3.8 3.8l8.4 8.4"),
    ("excluded", "M3 8h10"),
    ("existing", "M8 7.2a.8.8 0 1 0 0 1.6.8.8 0 0 0 0-1.6z"),
    ("search", "M7 2.5a4.5 4.5 0 1 0 0 9 4.5 4.5 0 0 0 0-9zM10.3 10.3L14 14"),
    ("sorted-down", "M8 3v9.5M4 9l4 4 4-4"),
];

pub struct Icons;

impl AssetSource for Icons {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        let icon = ICONS.iter().find(|(name, _)| *name == path);
        Ok(icon.map(|(_, d)| {
            let svg = format!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="#000" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round"><path d="{d}"/></svg>"##
            );
            Cow::Owned(svg.into_bytes())
        }))
    }

    fn list(&self, _: &str) -> Result<Vec<SharedString>> {
        Ok(ICONS.iter().map(|(name, _)| SharedString::from(*name)).collect())
    }
}