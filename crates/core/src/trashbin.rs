//! OS trash behind a trait so tests never touch the real one.
use std::path::Path;
use trash::TrashItem;

/// Trash contents, listed once per undo because listing is slow.
pub type TrashCache = Option<Vec<TrashItem>>;

pub trait TrashBin: Send + Sync {
    /// Sends the item (a link itself, never its target) to the trash.
    fn trash(&self, path: &Path) -> Result<(), String>;
    fn can_restore(&self) -> bool;
    /// Lists the trash as it is now. What is trashed later is then not taken for an older item of the
    /// same name.
    fn note(&self, _: &mut TrashCache) {}
    /// Restores the item that was at `path` and was trashed around `trashed_at` (Unix seconds).
    fn restore(&self, path: &Path, trashed_at: i64, cache: &mut TrashCache) -> Result<(), String>;
}

pub struct OsTrash;

/// The Windows shell needs a single-threaded COM apartment; the caller's thread may already be in
/// another one, so every shell call gets its own thread.
fn on_own_thread<T: Send>(f: impl FnOnce() -> Result<T, trash::Error> + Send) -> Result<T, String> {
    std::thread::scope(|s| {
        std::thread::Builder::new()
            .spawn_scoped(s, f)
            .map_err(|e| e.to_string())?
            .join()
            .map_err(|_| "trash operation panicked".to_string())?
            .map_err(|e| match e {
                trash::Error::Os { description, .. } | trash::Error::Unknown { description } => {
                    description
                }
                other => other.to_string(),
            })
    })
}

impl TrashBin for OsTrash {
    fn trash(&self, path: &Path) -> Result<(), String> {
        on_own_thread(|| trash::delete(path))
    }

    #[cfg(any(windows, target_os = "linux"))]
    fn can_restore(&self) -> bool {
        true
    }

    #[cfg(any(windows, target_os = "linux"))]
    fn note(&self, cache: &mut TrashCache) {
        // If it fails, restoring tries again and reports it.
        *cache = on_own_thread(trash::os_limited::list).ok();
    }

    #[cfg(any(windows, target_os = "linux"))]
    fn restore(&self, path: &Path, trashed_at: i64, cache: &mut TrashCache) -> Result<(), String> {
        use crate::paths::{canonicalize, same};
        let items = match cache {
            Some(items) => items,
            None => cache.insert(on_own_thread(trash::os_limited::list)?),
        };
        let found = items
            .iter()
            .enumerate()
            .filter(|(_, item)| {
                path.file_name()
                    .is_some_and(|name| same(Path::new(name), Path::new(&item.name)))
                    && item.time_deleted >= trashed_at - 2
                    && path.parent().is_some_and(|parent| {
                        same(parent, &item.original_parent)
                            || canonicalize(&item.original_parent).is_ok_and(|p| same(parent, &p))
                    })
            })
            .min_by_key(|(_, item)| item.time_deleted.abs_diff(trashed_at))
            .map(|(index, _)| index)
            .ok_or("item is no longer in the trash")?;
        let item = items.swap_remove(found);
        on_own_thread(move || trash::os_limited::restore_all([item]))
    }

    #[cfg(not(any(windows, target_os = "linux")))]
    fn can_restore(&self) -> bool {
        false
    }

    #[cfg(not(any(windows, target_os = "linux")))]
    fn restore(&self, _: &Path, _: i64, _: &mut TrashCache) -> Result<(), String> {
        Err("not restorable on this platform".into())
    }
}
