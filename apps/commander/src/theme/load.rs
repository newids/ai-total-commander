//! Reads colour themes of VS Code: JSON with comments, `type`, `include` and `colors`. VS Code has
//! hundreds of colours and this app twenty, so each one is taken from the first key that is there,
//! or derived. Syntax colours are ignored.
//!
//! Themes made for an editor do not know our lists, so colours that would be hard to read are moved
//! towards black or white. Keys of our own, `commander.*`, are used as they are.
use std::collections::HashMap;
use std::path::Path;

use gpui::Rgba;
use serde_json::{Map, Value};

use super::{ColorTheme, Palette};
use crate::i18n::pick;

const MAX_BYTES: u64 = 4 * 1024 * 1024;
const MAX_INCLUDES: usize = 5;

/// Contrast of text, and of the lines around fields (WCAG 2.2 AA).
const TEXT: f32 = 4.5;
const SHAPE: f32 = 3.;

/// Reads a file of `dir`.
pub fn read(id: &str, dir: &Path, file: &str) -> Result<ColorTheme, String> {
    let text = |file: &str| {
        // A theme must not be able to read other files.
        let file = file.strip_prefix("./").unwrap_or(file);
        let problem = |why: &str| format!("{file}: {why}");
        if file.contains(['/', '\\', ':']) || file == ".." {
            return Err(problem(pick("같은 폴더의 파일만 읽을 수 있습니다", "only files in the same folder can be read")));
        }
        let path = dir.join(file);
        let size = std::fs::metadata(&path).map_err(|e| problem(&e.to_string()))?.len();
        if size > MAX_BYTES {
            return Err(problem(pick("파일이 너무 큽니다", "the file is too large")));
        }
        std::fs::read_to_string(&path).map_err(|e| problem(&e.to_string()))
    };
    let stem = file.rsplit_once('.').map_or(file, |(stem, _)| stem);
    parse(id, stem, &text(file)?, &text).map_err(|e| if e.contains(": ") { e } else { format!("{file}: {e}") })
}

/// `include` gives the text of another file.
pub fn parse(
    id: &str,
    name: &str,
    text: &str,
    include: &dyn Fn(&str) -> Result<String, String>,
) -> Result<ColorTheme, String> {
    let theme = object(text)?;
    let mut colors = HashMap::new();
    let mut kind = theme.get("type").and_then(Value::as_str).map(str::to_string);
    let mut layer = theme.clone();
    for depth in 0.. {
        for (key, value) in layer.get("colors").and_then(Value::as_object).into_iter().flatten() {
            if let Some(color) = value.as_str().and_then(color) {
                // What the including file says wins.
                colors.entry(key.clone()).or_insert(color);
            }
        }
        let Some(next) = layer.get("include").and_then(Value::as_str) else { break };
        if depth == MAX_INCLUDES {
            return Err(pick("include가 너무 깊습니다", "too many includes").into());
        }
        layer = object(&include(next)?)?;
        kind = kind.or_else(|| layer.get("type").and_then(Value::as_str).map(str::to_string));
    }
    if colors.is_empty() {
        return Err(pick("colors 항목에 색이 없습니다", "no colours in \"colors\"").into());
    }
    let dark = match kind.as_deref() {
        Some("light" | "vs" | "hcLight" | "hc-light") => false,
        Some("dark" | "vs-dark" | "hc" | "hcDark" | "hc-black") => true,
        _ => ["commander.panel", "editor.background"]
            .iter()
            .find_map(|key| colors.get(*key))
            .is_some_and(|c| luminance(*c) < 0.18),
    };
    let name = theme.get("name").and_then(Value::as_str).filter(|name| !name.trim().is_empty()).unwrap_or(name);
    Ok(ColorTheme { id: id.into(), name: name.trim().into(), dark, palette: palette(&colors, dark) })
}

pub fn write(name: &str, dark: bool, mut palette: Palette) -> String {
    let note = pick(
        "색을 바꾸고 저장한 뒤 Commander AI 창으로 돌아오면 적용됩니다.\n// VS Code 색 테마의 키(editor.background 등)도 쓸 수 있습니다.",
        "Change colours, save, and return to the window of Commander AI to see them.\n// Keys of VS Code colour themes (editor.background and so on) work too.",
    );
    let colors: Vec<_> =
        palette.slots().into_iter().map(|(key, color)| format!("    \"{key}\": \"{}\"", to_hex(*color))).collect();
    format!(
        "// {note}\n{{\n  \"name\": {},\n  \"type\": \"{}\",\n  \"colors\": {{\n{}\n  }}\n}}\n",
        Value::from(name),
        if dark { "dark" } else { "light" },
        colors.join(",\n"),
    )
}

// ---- from many colours to ours ----

fn palette(colors: &HashMap<String, Rgba>, dark: bool) -> Palette {
    let first = |keys: &[&str]| keys.iter().find_map(|key| colors.get(*key)).copied().filter(|c| c.a > 0.);
    let gray = |v: f32| Rgba { r: v, g: v, b: v, a: 1. };
    let (black, white) = (gray(0.), gray(1.));

    let panel = first(&["commander.panel", "editor.background", "sideBar.background"]);
    let panel = over(panel.unwrap_or(gray(if dark { 0.11 } else { 1. })), if dark { black } else { white });
    // Everything else may be translucent in a theme and has to be solid here.
    let solid = |keys: &[&str]| first(keys).map(|c| over(c, panel));
    let text = solid(&["editor.foreground", "foreground", "sideBar.foreground"]);
    let text = readable(text.unwrap_or(gray(if dark { 0.87 } else { 0.1 })), &[panel], TEXT);
    // A dark sidebar beside a light editor cannot carry the same text.
    let under = |back: Rgba| steps(back, panel).find(|c| contrast(text, *c) >= TEXT).unwrap_or(panel);

    let raised = solid(&["editorGroupHeader.tabsBackground", "tab.inactiveBackground", "editorWidget.background"]);
    let raised = under(raised.unwrap_or(mix(panel, text, 0.05)));
    let bg = under(solid(&["sideBar.background", "activityBar.background"]).unwrap_or(mix(panel, text, 0.1)));
    let line = solid(&["contrastBorder", "panel.border", "sideBar.border", "editorGroup.border", "widget.border"]);
    let line = line.filter(|c| contrast(*c, panel) > 1.15).unwrap_or(mix(panel, text, 0.2));
    let field = solid(&["contrastBorder", "input.border", "checkbox.border", "dropdown.border"]);
    let field_line = readable(field.unwrap_or(mix(panel, text, 0.45)), &[panel, raised], SHAPE);

    let accent = solid(&["focusBorder", "button.background", "textLink.foreground", "activityBarBadge.background"]);
    let accent = accent.filter(|c| contrast(*c, panel) > 1.5);
    let accent = accent.unwrap_or(if dark { hex(0x7ab0e0) } else { hex(0x1c5d99) });
    let cursor = solid(&["list.inactiveSelectionBackground", "list.hoverBackground", "list.activeSelectionBackground"]);
    let cursor = cursor.filter(|c| contrast(*c, panel) > 1.08).unwrap_or(mix(panel, accent, 0.2));
    let cursor = under(cursor);
    let backs = [panel, raised, bg, cursor];
    let accent = readable(accent, &[panel, raised, cursor], TEXT);
    let best = if contrast(accent, white) >= contrast(accent, black) { white } else { black };
    let accent_text = solid(&["button.foreground"]).filter(|c| contrast(*c, accent) >= TEXT).unwrap_or(best);
    let dim = solid(&["descriptionForeground", "sideBar.foreground"]).unwrap_or(mix(text, panel, 0.3));

    let signal = |keys: &[&str], usual: (u32, u32)| {
        readable(solid(keys).unwrap_or(hex(if dark { usual.1 } else { usual.0 })), &[panel, raised], TEXT)
    };
    let marked = ["list.highlightForeground", "gitDecoration.modifiedResourceForeground"];
    let marked = solid(&marked).unwrap_or(hex(if dark { 0xefa970 } else { 0x98380a }));
    let selected = mix(panel, marked, 0.12);
    let scroll_track = mix(panel, text, 0.08);

    let mut palette = Palette {
        bg,
        panel,
        raised,
        line,
        field_line,
        text,
        dim: readable(dim, &backs, TEXT),
        accent,
        accent_text,
        cursor,
        selected,
        selected_text: readable(marked, &[selected, panel, cursor], TEXT),
        ok: signal(&["gitDecoration.addedResourceForeground", "terminal.ansiGreen"], (0x1f6b3a, 0x7cc795)),
        warn: signal(&["editorWarning.foreground", "terminal.ansiYellow"], (0x875400, 0xe0b060)),
        bad: signal(&["errorForeground", "editorError.foreground", "terminal.ansiRed"], (0xb3261e, 0xf19088)),
        shade: Rgba { a: if dark { 0.4 } else { 0.26 }, ..black },
        text_selection: Rgba { a: 0.32, ..accent },
        shadow: Rgba { a: 0.28, ..black },
        scroll_track,
        scroll_thumb: readable(mix(panel, text, 0.45), &[scroll_track], SHAPE),
    };
    for (key, slot) in palette.slots() {
        if let Some(color) = colors.get(key) {
            *slot = *color;
        }
    }
    palette
}

/// The first colour on the way to black or white that is readable on all of `backs`.
fn readable(color: Rgba, backs: &[Rgba], least: f32) -> Rgba {
    let light = luminance(backs[0]) > 0.18;
    let end = if light { Rgba { r: 0., g: 0., b: 0., a: 1. } } else { Rgba { r: 1., g: 1., b: 1., a: 1. } };
    steps(color, end).find(|c| backs.iter().all(|back| contrast(*c, *back) >= least)).unwrap_or(end)
}

fn steps(from: Rgba, to: Rgba) -> impl Iterator<Item = Rgba> {
    (0..=20).map(move |i| mix(from, to, i as f32 / 20.))
}

// ---- colours ----

fn hex(rgb: u32) -> Rgba {
    let part = |shift: u32| ((rgb >> shift) & 0xff) as f32 / 255.;
    Rgba { r: part(16), g: part(8), b: part(0), a: 1. }
}

/// `#rgb`, `#rgba`, `#rrggbb` or `#rrggbbaa`.
fn color(text: &str) -> Option<Rgba> {
    let digits = text.trim().strip_prefix('#')?;
    if !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let long: String = match digits.len() {
        3 | 4 => digits.chars().flat_map(|c| [c, c]).collect(),
        6 | 8 => digits.into(),
        _ => return None,
    };
    let part = |i: usize| long.get(i..i + 2).map_or(1., |two| f32::from(u8::from_str_radix(two, 16).unwrap()) / 255.);
    Some(Rgba { r: part(0), g: part(2), b: part(4), a: part(6) })
}

fn to_hex(c: Rgba) -> String {
    let byte = |v: f32| (v * 255.).round() as u8;
    let alpha = if c.a < 1. { format!("{:02x}", byte(c.a)) } else { String::new() };
    format!("#{:02x}{:02x}{:02x}{alpha}", byte(c.r), byte(c.g), byte(c.b))
}

fn mix(from: Rgba, to: Rgba, part: f32) -> Rgba {
    let at = |a: f32, b: f32| a + (b - a) * part;
    Rgba { r: at(from.r, to.r), g: at(from.g, to.g), b: at(from.b, to.b), a: 1. }
}

/// A translucent colour on a solid one.
fn over(color: Rgba, back: Rgba) -> Rgba {
    mix(back, color, color.a)
}

fn luminance(c: Rgba) -> f32 {
    let part = |v: f32| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
    0.2126 * part(c.r) + 0.7152 * part(c.g) + 0.0722 * part(c.b)
}

fn contrast(a: Rgba, b: Rgba) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

// ---- JSON with comments ----

fn object(text: &str) -> Result<Map<String, Value>, String> {
    serde_json::from_str(&plain_json(text)).map_err(|e| {
        let at = (e.line(), e.column());
        format!("{} {}:{}", pick("JSON 형식 오류", "not valid JSON at"), at.0, at.1)
    })
}

/// Blanks out comments and trailing commas, keeping every line where it was.
fn plain_json(text: &str) -> String {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut out: Vec<char> = Vec::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    // Where the last comma is, as long as only blanks followed it.
    let mut comma = None;
    while let Some(c) = chars.next() {
        match (c, chars.peek()) {
            ('"', _) => {
                comma = None;
                out.push(c);
                while let Some(c) = chars.next() {
                    out.push(c);
                    match c {
                        '\\' => out.extend(chars.next()),
                        '"' => break,
                        _ => {}
                    }
                }
            }
            ('/', Some('/')) => while chars.next_if(|c| *c != '\n').is_some() {},
            ('/', Some('*')) => {
                chars.next();
                let mut before = ' ';
                for c in chars.by_ref() {
                    if c == '\n' {
                        out.push(c);
                    }
                    if before == '*' && c == '/' {
                        break;
                    }
                    before = c;
                }
            }
            _ => {
                match c {
                    ',' => comma = Some(out.len()),
                    '}' | ']' => {
                        if let Some(at) = comma.take() {
                            out[at] = ' ';
                        }
                    }
                    c if c.is_whitespace() => {}
                    _ => comma = None,
                }
                out.push(c);
            }
        }
    }
    out.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme;

    fn alone(text: &str) -> Result<ColorTheme, String> {
        parse("x", "x", text, &|_| Err("none".into()))
    }

    fn check(theme: &ColorTheme) {
        let p = theme.palette;
        let pairs = [
            ("text", p.text, vec![p.panel, p.raised, p.bg, p.cursor]),
            ("dim", p.dim, vec![p.panel, p.raised, p.cursor]),
            ("accent", p.accent, vec![p.panel, p.raised]),
            ("accent_text", p.accent_text, vec![p.accent]),
            ("selected_text", p.selected_text, vec![p.selected, p.panel, p.cursor]),
            ("ok", p.ok, vec![p.panel]),
            ("warn", p.warn, vec![p.panel]),
            ("bad", p.bad, vec![p.panel]),
        ];
        for (name, color, backs) in pairs {
            for back in backs {
                let found = contrast(color, back);
                assert!(found >= TEXT - 0.02, "{}: {name} {} on {} is {found}", theme.id, to_hex(color), to_hex(back));
            }
        }
        assert!(contrast(p.field_line, p.panel) >= SHAPE, "{}", theme.id);
        assert_ne!(p.cursor, p.panel);
        assert_eq!(theme.dark, luminance(p.panel) < 0.18);
    }

    #[test]
    fn built_in_themes_are_readable() {
        for theme in theme::BUILT_IN.iter() {
            check(theme);
        }
        let light = &theme::BUILT_IN[0];
        assert!(!light.dark && theme::BUILT_IN[1].dark);
        assert_eq!(to_hex(light.palette.accent), "#1c5d99");
        assert_eq!(to_hex(light.palette.shade), "#141a2142");
    }

    #[test]
    fn jsonc() {
        let text = "\u{feff}// a\n{ /* b\n, */ \"colors\": {\n \"editor.background\": \"#123\", // \"c\"\n \"x\": \"//\\\"\", }, }";
        let theme = alone(text).unwrap();
        assert!(theme.dark);
        assert_eq!(to_hex(theme.palette.panel), "#112233");
        assert_eq!(theme.name, "x");
        assert!(alone("{\n\"colors\": {").unwrap_err().contains('2'));
        assert!(alone("{}").is_err());
    }

    #[test]
    fn themes_made_for_an_editor_become_readable() {
        // Light editor with a dark sidebar, a pale accent and translucent lists.
        let text = r##"{ "type": "light", "colors": { "editor.background": "#fffffe", "editor.foreground": "#999",
            "sideBar.background": "#222222", "focusBorder": "#9fd0ff", "list.inactiveSelectionBackground": "#00000011",
            "list.highlightForeground": "#ffd000", "errorForeground": null, "contrastBorder": "#00000000" } }"##;
        check(&alone(text).unwrap());
        check(&alone(r##"{ "colors": { "editor.background": "#808080" } }"##).map(|t| ColorTheme { dark: luminance(t.palette.panel) < 0.18, ..t }).unwrap());
        check(&alone(r##"{ "type": "dark", "colors": { "editor.foreground": "#ffffff" } }"##).unwrap());
    }

    #[test]
    fn includes_and_own_keys() {
        let base = r##"{ "type": "dark", "colors": { "editor.background": "#101010", "commander.text": "#222222" } }"##;
        let text = r##"{ "name": "Mine", "include": "./base.json", "colors": { "editor.background": "#202020" } }"##;
        let theme = parse("x", "x", text, &|file| {
            assert_eq!(file, "./base.json");
            Ok(base.into())
        });
        let theme = theme.unwrap();
        assert_eq!((theme.name.as_str(), theme.dark), ("Mine", true));
        assert_eq!(to_hex(theme.palette.panel), "#202020");
        // Hard to read, but asked for by name.
        assert_eq!(to_hex(theme.palette.text), "#222222");
        assert!(parse("x", "x", text, &|_| Ok(text.into())).is_err());
    }

    #[test]
    fn user_folder() {
        let data = tempfile::tempdir().unwrap();
        let built_in = theme::all(data.path()).0.len();
        let file = theme::export("내 테마", false, data.path()).unwrap();
        assert_eq!(theme::export("내 테마", false, data.path()).unwrap(), "my-theme-2.json");
        let dir = theme::folder(data.path());
        std::fs::write(dir.join("broken.json"), "{").unwrap();
        std::fs::write(dir.join("out.json"), r#"{ "include": "../ui.json" }"#).unwrap();
        std::fs::write(dir.join("notes.txt"), "").unwrap();
        let (themes, problems) = theme::all(data.path());
        assert_eq!((themes.len(), problems.len()), (built_in + 2, 2), "{problems:?}");
        let mine = themes.last().unwrap();
        assert_eq!(mine.name, "내 테마");
        let id = format!("user:{file}");
        assert_eq!(theme::find(&id, data.path()).unwrap().palette, mine.palette);
        assert!(theme::apply("user:gone.json", true, data.path()).is_err());
        assert!(theme::apply("user:../ui.json", true, data.path()).is_err());
        assert!(theme::apply("light", false, data.path()).is_ok());
    }
}
