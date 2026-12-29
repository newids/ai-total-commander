//! Key chords as text, such as "Ctrl+Shift+P" (keymap.ts). Which command a chord runs is in the
//! command registry.
use gpui::KeyDownEvent;

/// Modifiers in the order Ctrl, Alt, Shift. Command counts as Ctrl on macOS.
pub fn chord_of(e: &KeyDownEvent) -> String {
    let m = e.keystroke.modifiers;
    let mut chord = String::new();
    if m.control || (cfg!(target_os = "macos") && m.platform) {
        chord += "Ctrl+";
    }
    if m.alt {
        chord += "Alt+";
    }
    if m.shift {
        chord += "Shift+";
    }
    let key = e.keystroke.key.as_str();
    chord += match key {
        "up" => "Up",
        "down" => "Down",
        "left" => "Left",
        "right" => "Right",
        "pageup" => "PageUp",
        "pagedown" => "PageDown",
        "home" => "Home",
        "end" => "End",
        "enter" => "Enter",
        "backspace" => "Backspace",
        "tab" => "Tab",
        "space" => "Space",
        "insert" => "Insert",
        "delete" => "Delete",
        "escape" => "Escape",
        _ => match numpad(key) {
            Some(name) => name,
            None => return chord + &key.to_uppercase(),
        },
    };
    chord
}

/// GPUI reports the same key for "+" on the number pad and elsewhere, where it is text to type.
#[cfg(windows)]
fn numpad(key: &str) -> Option<&'static str> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
    if !matches!(key, "+" | "-" | "*" | "add" | "subtract" | "multiply") {
        return None;
    }
    // SAFETY: a plain Win32 call. The state is that of the key message being handled.
    let held = |key: u16| unsafe { GetKeyState(key.into()) } < 0;
    let keys = [(VK_ADD, "NumAdd"), (VK_SUBTRACT, "NumSubtract"), (VK_MULTIPLY, "NumMultiply")];
    keys.into_iter().find(|(key, _)| held(*key)).map(|(_, name)| name)
}

#[cfg(not(windows))]
fn numpad(_: &str) -> Option<&'static str> {
    None
}

/// The chord as shown to the person.
pub fn chord_label(chord: &str) -> String {
    let (modifiers, key) = chord.rsplit_once('+').map_or(("", chord), |(m, k)| (m, k));
    let key = match key {
        "Up" => "↑",
        "Down" => "↓",
        "PageUp" => "PgUp",
        "PageDown" => "PgDn",
        "Escape" => "Esc",
        "Delete" => "Del",
        "NumAdd" => "Num +",
        "NumSubtract" => "Num -",
        "NumMultiply" => "Num *",
        other => other,
    };
    if modifiers.is_empty() { key.to_string() } else { format!("{modifiers}+{key}") }
}

#[cfg(test)]
mod tests {
    use gpui::{Keystroke, Modifiers};

    use super::*;

    #[test]
    fn chords() {
        let chord = |key: &str, modifiers| {
            let keystroke = Keystroke { key: key.into(), modifiers, key_char: None };
            chord_of(&KeyDownEvent { keystroke, is_held: false, prefer_character_input: false })
        };
        let all = Modifiers { control: true, shift: true, ..Default::default() };
        assert_eq!(chord("p", all), "Ctrl+Shift+P");
        assert_eq!(chord("f5", Modifiers::default()), "F5");
        assert_eq!(chord("down", Modifiers::shift()), "Shift+Down");
        assert_eq!(chord_label("Shift+Up"), "Shift+↑");
        assert_eq!(chord_label("NumAdd"), "Num +");
    }
}
