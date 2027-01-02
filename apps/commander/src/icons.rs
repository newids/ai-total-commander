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
    ("move-left", "M14 8H3M7 4L3 8l4 4"),
    ("rename", "M3 13l.7-3L11 2.7 13.3 5 6 12.3zM9.5 4.2l2.3 2.3"),
    ("trash", "M3 4.5h10M6 4.5v-2h4v2M4.2 4.5l.6 9h6.4l.6-9M6.8 7v4M9.2 7v4"),
    ("archive", "M2 3h12v3.2H2zM3 6.2h10V13H3zM6.5 8.8h3"),
    ("extract", "M3 7.5V13h10V7.5M8 10V2.5M5 5.5l3-3 3 3"),
    ("pack", "M3 7.5V13h10V7.5M8 2.5V10M5 7l3 3 3-3"),
    ("conflict", "M8 2l6.5 11.5h-13zM8 6.5v3.2M8 11.4v.6"),
    ("blocked", "M8 2a6 6 0 1 0 0 12A6 6 0 0 0 8 2zM3.8 3.8l8.4 8.4"),
    ("excluded", "M3 8h10"),
    ("existing", "M8 7.2a.8.8 0 1 0 0 1.6.8.8 0 0 0 0-1.6z"),
    ("search", "M7 2.5a4.5 4.5 0 1 0 0 9 4.5 4.5 0 0 0 0-9zM10.3 10.3L14 14"),
    ("home", "M2 8l6-5.5L14 8M3.8 6.6v6.9h8.4V6.6"),
    ("star", "M8 2l1.8 3.9 4.2.5-3.1 2.9.8 4.2L8 11.4l-3.7 2.1.8-4.2L2 6.4l4.2-.5z"),
    ("clock", "M8 2a6 6 0 1 0 0 12A6 6 0 0 0 8 2zM8 4.8V8l2.3 1.6"),
    ("tree", "M2.5 2.5h5v3h-5zM8.5 7h5v2.6h-5zM8.5 11.4h5V14h-5zM4.5 5.5v7.2h4M4.5 8.3h4"),
    ("eye", "M1.5 8S4 3.8 8 3.8 14.5 8 14.5 8 12 12.2 8 12.2 1.5 8 1.5 8zM8 6.2a1.8 1.8 0 1 0 0 3.6 1.8 1.8 0 0 0 0-3.6z"),
    ("preset1", "M2 3h12v10H2zM4.5 6h7M4.5 8h7M4.5 10h7"),
    ("preset2", "M2 3h12v10H2zM8 3v10M4 6h2M4 8h2M4 10h2M10 6h2M10 8h2M10 10h2"),
    ("preset3", "M2 3h12v10H2zM7 3v10M3.8 6h1.4M3.8 8h1.4M3.8 10h1.4M8.8 10.6l1.3-2.8 1 1.4.7-.8.8 2.2z"),
    ("preset4", "M2 3h12v10H2zM4.5 10.8l2.3-4 1.8 2.5 1.2-1.4 1.8 2.9z"),
    ("settings", "M2.5 5h5M11.5 5h2M2.5 11h2M8.5 11h5M9.5 3.2a1.8 1.8 0 1 0 0 3.6 1.8 1.8 0 0 0 0-3.6zM6.5 9.2a1.8 1.8 0 1 0 0 3.6 1.8 1.8 0 0 0 0-3.6z"),
    ("props", "M8 2a6 6 0 1 0 0 12A6 6 0 0 0 8 2zM8 7.3v3.7M8 4.9v.3"),
    ("view", "M2.5 4h1M6 4h7.5M2.5 8h1M6 8h7.5M2.5 12h1M6 12h7.5"),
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