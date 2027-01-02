//! Which paths an agent may see.
use std::path::{Component, Path, PathBuf};

use cmdr_core::{canonicalize, is_protected};

/// The connected folder, without links in its path.
pub struct Folder {
    root: PathBuf,
}

impl Folder {
    pub fn open(folder: &str) -> Result<Self, String> {
        let root =
            canonicalize(Path::new(folder)).map_err(|e| format!("The connected folder: {e}"))?;
        if !root.is_dir() || root.parent().is_none() {
            return Err("The connected folder cannot be used.".into());
        }
        Ok(Self { root })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// An existing item. Whatever the reason, the answer for one that is not offered is the same, so
    /// that it does not tell what is there.
    pub fn find(&self, asked: &str) -> Result<PathBuf, String> {
        let none = || {
            format!(
                "Not found in the connected folder (hidden and protected items are left out): {asked}"
            )
        };
        let path = canonicalize(&self.root.join(asked)).map_err(|_| none())?;
        self.offers(&path).then_some(path).ok_or_else(none)
    }

    /// `path` has no links in it.
    pub fn offers(&self, path: &Path) -> bool {
        let Ok(inside) = path.strip_prefix(&self.root) else {
            return false;
        };
        let mut at = self.root.clone();
        inside.components().all(|part| {
            at.push(part);
            matches!(part, Component::Normal(name) if !name.to_string_lossy().starts_with('.'))
                && !has_hidden_attribute(&at)
        }) && !is_protected(path)
    }

    /// Relative to the folder, with "/" on every system.
    pub fn show(&self, path: &Path) -> String {
        let inside = path.strip_prefix(&self.root).unwrap_or(path);
        let parts: Vec<_> = inside
            .components()
            .map(|part| part.as_os_str().to_string_lossy())
            .collect();
        if parts.is_empty() {
            ".".into()
        } else {
            parts.join("/")
        }
    }

    /// A path in a plan, which need not exist. The engine decides whether it is allowed.
    pub fn place(&self, asked: &str) -> PathBuf {
        // Component by component, for the separators of the system.
        self.root
            .join(asked)
            .components()
            .filter(|part| *part != Component::CurDir)
            .collect()
    }
}

#[cfg(windows)]
fn has_hidden_attribute(path: &Path) -> bool {
    use std::os::windows::fs::MetadataExt;
    const HIDDEN: u32 = 2;
    std::fs::symlink_metadata(path).is_ok_and(|m| m.file_attributes() & HIDDEN != 0)
}

#[cfg(not(windows))]
fn has_hidden_attribute(_: &Path) -> bool {
    false
}
