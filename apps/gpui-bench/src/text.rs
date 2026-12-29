//! Formatting shared with the web UI (apps/desktop/src/lib/format.ts and paths.ts).
use std::path::Path;

use jiff::{Timestamp, tz::TimeZone};

pub fn format_size(bytes: u64) -> String {
    const UNITS: [&str; 6] = ["B", "KB", "MB", "GB", "TB", "PB"];
    let mut n = bytes as f64;
    let mut unit = 0;
    while n >= 1024. && unit < UNITS.len() - 1 {
        n /= 1024.;
        unit += 1;
    }
    let digits = if unit == 0 || n >= 100. { 0 } else { 1 };
    format!("{n:.digits$} {}", UNITS[unit])
}

pub fn format_date(ms: Option<i64>, tz: &TimeZone) -> String {
    let Some(time) = ms.and_then(|ms| Timestamp::from_millisecond(ms).ok()) else {
        return String::new();
    };
    let t = tz.to_datetime(time);
    format!("{}-{:02}-{:02} {:02}:{:02}", t.year(), t.month(), t.day(), t.hour(), t.minute())
}

/// 12345 -> "12,345"
pub fn group(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// The whole path at a filesystem root.
pub fn basename(path: &str) -> &str {
    let name = path.trim_end_matches('\\').rsplit('\\').next().unwrap_or(path);
    if name.is_empty() || name.ends_with(':') { path } else { name }
}

/// ".gitignore" and folders have no extension.
pub fn split_ext(name: &str, is_dir: bool) -> (&str, &str) {
    match name.rfind('.') {
        Some(dot) if dot > 0 && !is_dir => (&name[..dot], &name[dot + 1..]),
        _ => (name, ""),
    }
}

/// The rules of `isValidName` in paths.ts.
pub fn is_valid_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).to_ascii_lowercase();
    let numbered = |prefix| {
        let digit = stem.strip_prefix(prefix).map(str::as_bytes);
        matches!(digit, Some([b'1'..=b'9']))
    };
    let reserved = matches!(stem.as_str(), "con" | "prn" | "aux" | "nul") || numbered("com") || numbered("lpt");
    !name.is_empty()
        && !name.ends_with(['.', ' '])
        && !name.contains(|c: char| c < ' ' || r#"\/:*?"<>|"#.contains(c))
        && !reserved
}

/// Resolves what a person types on the command line against `base`: absolute, "~", relative, "..".
pub fn resolve_path(base: &str, input: &str, home: &str) -> String {
    let input = input.trim().trim_matches('"').replace('/', "\\");
    let path = match input.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with('\\') => format!("{home}{rest}"),
        // "D:" alone would mean the current folder of that drive.
        _ if input.len() == 2 && input.ends_with(':') => format!("{input}\\"),
        _ => input,
    };
    let full = Path::new(base).join(path);
    std::path::absolute(&full).unwrap_or(full).to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats() {
        assert_eq!(format_size(0), "0 B");
        assert_eq!(format_size(1536), "1.5 KB");
        assert_eq!(format_size(150 * 1024), "150 KB");
        assert_eq!(group(100000), "100,000");
        assert_eq!(group(12), "12");
        assert_eq!(format_date(Some(0), &TimeZone::UTC), "1970-01-01 00:00");
    }

    #[test]
    fn names() {
        for ok in ["a", "한글 이름.txt", ".gitignore", "com10", "console.log", "nul_"] {
            assert!(is_valid_name(ok), "{ok}");
        }
        for bad in ["", ".", "..", "a.", "a ", "a/b", "a\\b", "a:b", "a?", "tab\t", "CON", "nul.txt", "Lpt1.x"] {
            assert!(!is_valid_name(bad), "{bad}");
        }
    }

    #[test]
    fn resolves() {
        let resolve = |input| resolve_path("C:\\Users\\me", input, "C:\\Users\\me");
        assert_eq!(resolve("한글 폴더"), "C:\\Users\\me\\한글 폴더");
        assert_eq!(resolve(".."), "C:\\Users");
        assert_eq!(resolve("~/a"), "C:\\Users\\me\\a");
        assert_eq!(resolve("\"D:\\x y\""), "D:\\x y");
        assert_eq!(resolve("D:"), "D:\\");
        assert_eq!(resolve("\\"), "C:\\");
    }

    #[test]
    fn paths() {
        assert_eq!(basename("C:\\Users\\me"), "me");
        assert_eq!(basename("C:\\"), "C:\\");
        assert_eq!(split_ext(".gitignore", false), (".gitignore", ""));
        assert_eq!(split_ext("a.tar.gz", false), ("a.tar", "gz"));
        assert_eq!(split_ext("a.b", true), ("a.b", ""));
    }
}
