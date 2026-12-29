//! Icon outlines copied from apps/desktop/src/lib/components/Icon.svelte.
use std::borrow::Cow;

use gpui::{AssetSource, Result, SharedString};

const ICONS: [(&str, &str); 9] = [
    ("folder", "M1.5 4a1 1 0 0 1 1-1h3.6l1.5 1.7h5.9a1 1 0 0 1 1 1V12a1 1 0 0 1-1 1h-11a1 1 0 0 1-1-1z"),
    ("file", "M4 1.5h5L12.5 5v9.5H4zM9 1.5V5h3.5"),
    ("link", "M6.5 9.5l3-3M7 4.5l1-1a3 3 0 0 1 4.5 4.5l-1 1M9 11.5l-1 1A3 3 0 0 1 3.5 8l1-1"),
    ("up", "M8 13V3.5M4 7l4-4 4 4"),
    ("check", "M3 8.5l3.2 3.2L13 4.8"),
    ("close", "M4 4l8 8M12 4l-8 8"),
    ("plus", "M8 3v10M3 8h10"),
    ("drive", "M2 9.5h12v3.5H2zM2 9.5L4 3h8l2 6.5M11 11.3h1"),
    ("conflict", "M8 2l6.5 11.5h-13zM8 6.5v3.2M8 11.4v.6"),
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
