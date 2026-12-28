//! Path resolution and comparison. Nothing here follows a link in the *last* component: operations
//! act on the link itself.
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};

/// Comparison key: case-folded on Windows, unchanged elsewhere.
pub fn key(path: &Path) -> PathBuf {
    if cfg!(windows) {
        PathBuf::from(path.to_string_lossy().to_lowercase())
    } else {
        path.to_path_buf()
    }
}

pub fn same(a: &Path, b: &Path) -> bool {
    key(a) == key(b)
}

/// `path` is `dir` or lies below it (component-wise).
pub fn within(path: &Path, dir: &Path) -> bool {
    key(path).starts_with(key(dir))
}

pub fn strictly_within(path: &Path, dir: &Path) -> bool {
    within(path, dir) && !same(path, dir)
}

pub fn is_link(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink())
}

/// `canonicalize` without the Windows `\\?\` prefix. Unlike `dunce` this also strips it from long
/// paths, so that paths always compare equal; std re-adds the prefix internally when needed.
pub fn canonicalize(path: &Path) -> std::io::Result<PathBuf> {
    Ok(strip_verbatim(std::fs::canonicalize(path)?))
}

fn strip_verbatim(path: PathBuf) -> PathBuf {
    if !cfg!(windows) {
        return path;
    }
    let Some(text) = path.to_str() else {
        return path;
    };
    if let Some(unc) = text.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{unc}"));
    }
    match text.strip_prefix(r"\\?\") {
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') => PathBuf::from(rest),
        _ => path,
    }
}

/// Resolves links and `..` in the deepest existing ancestor (including `path` itself) and appends the
/// components that do not exist yet. Refuses `..` in that remainder and dangling links.
pub fn resolve_all(path: &Path) -> Result<PathBuf, String> {
    let components: Vec<Component> = path.components().collect();
    // On Windows a lone prefix ("C:") is relative to that drive's current directory.
    let first = if cfg!(windows) { 2 } else { 1 };
    for n in (first..=components.len()).rev() {
        let prefix: PathBuf = components[..n].iter().collect();
        match canonicalize(&prefix) {
            Ok(mut resolved) => {
                for component in &components[n..] {
                    match component {
                        Component::Normal(name) => resolved.push(name),
                        _ => return Err("'..' after a folder that does not exist".into()),
                    }
                }
                return Ok(resolved);
            }
            Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
                if is_link(&prefix) {
                    return Err(format!("broken link in path: {}", prefix.display()));
                }
            }
            Err(e) => return Err(format!("{}: {e}", prefix.display())),
        }
    }
    Err("no existing parent folder".into())
}

/// Checks one path component against the platform's naming rules.
pub fn name_problem(name: &str) -> Option<&'static str> {
    if name.is_empty() {
        return Some("name is empty");
    }
    if name.chars().any(|c| c == '\0' || c == '/') {
        return Some("name contains a reserved character");
    }
    if !cfg!(windows) {
        return None;
    }
    if name
        .chars()
        .any(|c| c.is_control() || r#"<>:"/\|?*"#.contains(c))
    {
        return Some("name contains a reserved character");
    }
    // Win32 silently strips these, so "x." would act on "x".
    if name.ends_with(['.', ' ']) {
        return Some("name ends with a dot or space");
    }
    let stem = name
        .split('.')
        .next()
        .unwrap_or(name)
        .trim_end()
        .to_ascii_uppercase();
    let numbered = |p: &str| {
        stem.strip_prefix(p).is_some_and(|n| {
            matches!(
                n,
                "1" | "2"
                    | "3"
                    | "4"
                    | "5"
                    | "6"
                    | "7"
                    | "8"
                    | "9"
                    | "\u{b9}"
                    | "\u{b2}"
                    | "\u{b3}"
            )
        })
    };
    if matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || numbered("COM")
        || numbered("LPT")
    {
        return Some("name is reserved by Windows");
    }
    None
}

/// Syntactic checks on a raw operation path. Returns (code, message).
pub fn syntax_problem(raw: &str) -> Option<(&'static str, String)> {
    let path = Path::new(raw);
    if !path.is_absolute() {
        return Some(("not_absolute", format!("path is not absolute: {raw}")));
    }
    #[cfg(windows)]
    if let Some(Component::Prefix(p)) = path.components().next() {
        use std::path::Prefix;
        if !matches!(p.kind(), Prefix::Disk(_) | Prefix::UNC(..)) {
            return Some((
                "invalid_name",
                format!("device and verbatim paths are not allowed: {raw}"),
            ));
        }
    }
    let is_root = path.parent().is_none();
    if !is_root && raw.ends_with(std::path::is_separator) {
        return Some(("invalid_name", format!("name is empty: {raw}")));
    }
    if !is_root && path.file_name().is_none() {
        return Some(("invalid_name", format!("path ends in '..': {raw}")));
    }
    path.components().find_map(|c| match c {
        Component::Normal(name) => {
            let problem = name_problem(&name.to_string_lossy())?;
            Some(("invalid_name", format!("{problem}: {raw}")))
        }
        _ => None,
    })
}

/// Best-effort volume comparison that works for paths that do not exist yet.
pub fn same_volume(a: &Path, b: &Path) -> bool {
    #[cfg(windows)]
    {
        key(a).components().next() == key(b).components().next()
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let dev = |p: &Path| {
            p.ancestors()
                .find_map(|x| std::fs::symlink_metadata(x).ok())
                .map(|m| m.dev())
        };
        dev(a) == dev(b)
    }
}
