//! Path text handling (paths.ts). Paths stay in the OS-native form the core returns: POSIX paths
//! start with "/", anything else is Windows.
use icu_normalizer::ComposingNormalizerBorrowed;

fn sep(path: &str) -> char {
    if path.starts_with('/') { '/' } else { '\\' }
}

/// Length of "/", "C:\" or "\\server\share\".
fn root_len(path: &str) -> usize {
    if path.starts_with('/') {
        return 1;
    }
    if let Some(rest) = path.strip_prefix(r"\\") {
        let mut parts = rest.split('\\');
        if let (Some(server), Some(share)) = (parts.next(), parts.next())
            && !server.is_empty()
            && !share.is_empty()
        {
            return (2 + server.len() + 1 + share.len() + 1).min(path.len());
        }
        return 0;
    }
    match path.as_bytes() {
        [drive, b':', b'\\', ..] if drive.is_ascii_alphabetic() => 3,
        [drive, b':', ..] if drive.is_ascii_alphabetic() => 2,
        _ => 0,
    }
}

pub fn join(dir: &str, name: &str) -> String {
    let s = sep(dir);
    if dir.ends_with(s) { format!("{dir}{name}") } else { format!("{dir}{s}{name}") }
}

/// The whole path at a filesystem root.
pub fn basename(path: &str) -> &str {
    if path.len() <= root_len(path) {
        return path;
    }
    let s = sep(path);
    let trimmed = path.strip_suffix(s).unwrap_or(path);
    trimmed.rsplit(s).next().unwrap_or(trimmed)
}

/// None at a filesystem root.
pub fn dirname(path: &str) -> Option<&str> {
    let root = root_len(path);
    if path.len() <= root {
        return None;
    }
    let s = sep(path);
    let trimmed = path.strip_suffix(s).unwrap_or(path);
    let cut = trimmed.rfind(s).unwrap_or(0);
    Some(&path[..cut.max(root)])
}

/// Composed form, so that macOS names match typed text.
pub fn nfc(text: &str) -> String {
    if text.is_ascii() {
        return text.to_string();
    }
    ComposingNormalizerBorrowed::new_nfc().normalize(text).into_owned()
}

/// Comparison key: composed and lower-cased.
pub fn fold(text: &str) -> String {
    nfc(text).to_lowercase()
}

fn is_inside(child: &str, parent: &str) -> bool {
    let (c, p) = (fold(child), fold(parent));
    let s = sep(parent);
    c == p || c.starts_with(&if p.ends_with(s) { p } else { format!("{p}{s}") })
}

/// Deepest folder containing every path (the paths themselves are treated as items in it).
pub fn common_parent<'a>(paths: impl IntoIterator<Item = &'a str>) -> String {
    let mut paths = paths.into_iter();
    let Some(first) = paths.next() else { return String::new() };
    let mut base = dirname(first).unwrap_or(first);
    for path in paths {
        while !is_inside(dirname(path).unwrap_or(path), base) {
            match dirname(base) {
                Some(up) => base = up,
                None => return base.to_string(),
            }
        }
    }
    base.to_string()
}

/// ".gitignore" and folders have no extension.
pub fn split_ext(name: &str, is_dir: bool) -> (&str, &str) {
    match name.rfind('.') {
        Some(dot) if dot > 0 && !is_dir => (&name[..dot], &name[dot + 1..]),
        _ => (name, ""),
    }
}

/// Resolves what a person types after `cd`: absolute, "~", relative, with "." and "..".
pub fn resolve_path(base: &str, input: &str, home: &str) -> String {
    let input = input.trim();
    let mut path = match input.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
        Some(inner) => inner.to_string(),
        None => input.to_string(),
    };
    if let Some(rest) = path.strip_prefix('~')
        && (rest.is_empty() || rest.starts_with(['/', '\\']))
    {
        path = format!("{home}{rest}");
    }
    let full = if sep(base) == '/' {
        if path.starts_with('/') { path } else { join(base, &path) }
    } else {
        path = path.replace('/', "\\");
        match path.as_bytes() {
            [b'\\', b'\\', ..] => path,
            // "D:x" would mean the current folder of that drive; there is none here.
            [drive, b':', rest @ ..] if drive.is_ascii_alphabetic() && rest.first() != Some(&b'\\') => {
                format!("{}\\{}", &path[..2], &path[2..])
            }
            [drive, b':', ..] if drive.is_ascii_alphabetic() => path,
            [b'\\', ..] => join(&base[..root_len(base)], &path[1..]),
            _ => join(base, &path),
        }
    };
    let root = root_len(&full);
    let mut parts: Vec<&str> = Vec::new();
    for part in full[root..].split(sep(&full)).filter(|p| !p.is_empty()) {
        match part {
            ".." => {
                parts.pop();
            }
            "." => {}
            _ => parts.push(part),
        }
    }
    parts.into_iter().fold(full[..root].to_string(), |dir, part| join(&dir, part))
}

/// Windows rules everywhere: a name valid there is valid on macOS and Linux too.
#[allow(dead_code, reason = "for features")]
pub fn is_valid_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).to_ascii_lowercase();
    let numbered = |prefix| {
        let digit = stem.strip_prefix(prefix).map(str::as_bytes);
        matches!(digit, Some([b'1'..=b'9']))
    };
    let reserved =
        matches!(stem.as_str(), "con" | "prn" | "aux" | "nul") || numbered("com") || numbered("lpt");
    !name.is_empty()
        && !name.ends_with(['.', ' '])
        && !name.contains(|c: char| c < ' ' || r#"\/:*?"<>|"#.contains(c))
        && !reserved
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_platforms() {
        assert_eq!(dirname(r"C:\a"), Some(r"C:\"));
        assert_eq!(dirname(r"C:\"), None);
        assert_eq!(dirname("/a/b"), Some("/a"));
        assert_eq!(dirname("/a"), Some("/"));
        assert_eq!(dirname("/"), None);
        assert_eq!(dirname(r"\\srv\share\x"), Some(r"\\srv\share\"));
        assert_eq!(join(r"C:\", "a"), r"C:\a");
        assert_eq!(basename(r"/a/b\c"), r"b\c");
        assert_eq!(basename(r"C:\Users\나"), "나");
        assert_eq!(basename(r"C:\"), r"C:\");
        assert_eq!(common_parent([r"C:\a\b\1", r"C:\a\bc\2"]), r"C:\a");
        assert_eq!(common_parent([r"C:\a\1", r"D:\b\2"]), r"C:\");
    }

    #[test]
    fn resolves() {
        assert_eq!(resolve_path(r"C:\a\b", r"..\c", r"C:\h"), r"C:\a\c");
        assert_eq!(resolve_path(r"C:\a", "D:", r"C:\h"), r"D:\");
        assert_eq!(resolve_path(r"C:\a", "~/x", r"C:\h"), r"C:\h\x");
        assert_eq!(resolve_path(r"C:\a", r#""D:\x y""#, r"C:\h"), r"D:\x y");
        assert_eq!(resolve_path(r"C:\a", r"\", r"C:\h"), r"C:\");
        assert_eq!(resolve_path(r"C:\a", "한글 폴더", r"C:\h"), r"C:\a\한글 폴더");
        assert_eq!(resolve_path("/a", "../../..", "/h"), "/");
    }

    #[test]
    fn extensions() {
        assert_eq!(split_ext(".gitignore", false), (".gitignore", ""));
        assert_eq!(split_ext("a.tar.gz", false), ("a.tar", "gz"));
        assert_eq!(split_ext("a.b", true), ("a.b", ""));
    }

    #[test]
    fn names() {
        for ok in ["a", "보고서 1.pdf", ".gitignore", "com10", "console.log", "nul_"] {
            assert!(is_valid_name(ok), "{ok}");
        }
        for bad in ["", ".", "..", "a.", "a ", "a/b", "a\\b", "a:b", "a?", "tab\t", "CON", "nul.txt", "Lpt1.x"] {
            assert!(!is_valid_name(bad), "{bad}");
        }
    }

    #[test]
    fn folds_decomposed_names() {
        assert_eq!(fold("\u{1112}\u{1161}\u{11ab}A"), "한a");
    }
}
