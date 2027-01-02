use crate::archive::{self, Archive};
use crate::decode;
use crate::error::CoreError;
use crate::types::{Entry, Listing, Root, TextPreview};
use std::fs::{DirEntry, Metadata};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub fn home_dir() -> String {
    match std::env::home_dir().filter(|h| h.is_absolute()) {
        Some(home) => home.to_string_lossy().into_owned(),
        None => roots()
            .into_iter()
            .next()
            .map(|r| r.path)
            .unwrap_or_default(),
    }
}

#[cfg(windows)]
pub fn roots() -> Vec<Root> {
    // SAFETY: takes no arguments and has no preconditions.
    let mask = unsafe { windows_sys::Win32::Storage::FileSystem::GetLogicalDrives() };
    (0..26u8)
        .filter(|i| mask & (1 << i) != 0)
        .map(|i| char::from(b'A' + i))
        .map(|letter| Root {
            path: format!("{letter}:\\"),
            label: format!("{letter}:"),
        })
        .collect()
}

#[cfg(unix)]
pub fn roots() -> Vec<Root> {
    let mut roots = vec![Root {
        path: "/".into(),
        label: "/".into(),
    }];
    if let Some(home) = std::env::home_dir().filter(|h| h.is_absolute()) {
        roots.push(Root {
            path: home.to_string_lossy().into_owned(),
            label: "Home".into(),
        });
    }
    roots
}

/// What is in a folder, or in an archive or a folder inside one.
pub fn list_dir(path: &str) -> Result<Listing, CoreError> {
    let dir = absolute(path)?;
    let items = match std::fs::read_dir(&dir) {
        Ok(items) => items,
        Err(e) => {
            return match archive::split(&dir) {
                Some((file, inner)) => open_archive(&file)?.list(&inner),
                None => Err(CoreError::io(&dir, e)),
            };
        }
    };
    // An entry that vanished or cannot be read must not hide the rest of the folder.
    let entries = items.filter_map(Result::ok).map(|i| entry(&i)).collect();
    Ok(Listing {
        path: dir.to_string_lossy().into_owned(),
        parent: dir.parent().map(|p| p.to_string_lossy().into_owned()),
        entries,
        archive: None,
    })
}

pub(crate) fn entry(item: &DirEntry) -> Entry {
    let name = item.file_name().to_string_lossy().into_owned();
    let path = item.path();
    // On Windows this comes from the directory scan itself (no extra syscall). Never follows links.
    let meta = item.metadata().ok();
    let is_symlink = meta.as_ref().is_some_and(|m| m.file_type().is_symlink());
    let is_dir = meta.as_ref().is_some_and(|m| looks_like_dir(m, &path));
    Entry {
        hidden: name.starts_with('.') || meta.as_ref().is_some_and(has_hidden_attribute),
        path: path.to_string_lossy().into_owned(),
        size: meta.as_ref().filter(|_| !is_dir).map_or(0, Metadata::len),
        modified_ms: meta.as_ref().and_then(|m| m.modified().ok()).map(epoch_ms),
        name,
        is_dir,
        is_symlink,
    }
}

/// Opening a file that is only in the cloud would download it.
pub(crate) fn open_archive(file: &Path) -> Result<Archive, CoreError> {
    let meta = std::fs::metadata(file).map_err(|e| CoreError::io(file, e))?;
    if is_cloud_only(&meta) {
        return Err(CoreError::CloudOnly(file.to_string_lossy().into_owned()));
    }
    Archive::open(file)
}

/// If an archive has a single item at the top: its name, and whether it is a folder.
pub fn single_item(archive: &str) -> Result<Option<(String, bool)>, CoreError> {
    Ok(open_archive(&absolute(archive)?)?.single())
}

/// A whole file inside an archive. None if `path` does not lead into one or the file is larger.
pub fn read_archived(path: &str, max_bytes: usize) -> Option<Vec<u8>> {
    let (file, inner) = archive::split(&absolute(path).ok()?)?;
    let (bytes, size) = open_archive(&file).ok()?.read(&inner, max_bytes).ok()?;
    (size == bytes.len() as u64).then_some(bytes)
}

/// How much an archive, or a folder inside one, holds when it is extracted. None if `path` is
/// neither.
pub fn archived_size(path: &str) -> Option<u64> {
    let (file, inner) = archive::split(&absolute(path).ok()?)?;
    Some(open_archive(&file).ok()?.size(&inner))
}

pub(crate) fn absolute(path: &str) -> Result<PathBuf, CoreError> {
    let mut path = PathBuf::from(path);
    if cfg!(windows)
        && path
            .to_str()
            .is_some_and(|p| p.len() == 2 && p.ends_with(':'))
    {
        path.push("\\"); // "C:" alone means "current directory of C:"
    }
    if !path.is_absolute() {
        return Err(CoreError::InvalidPath(path.to_string_lossy().into_owned()));
    }
    std::path::absolute(&path).map_err(|e| CoreError::io(&path, e))
}

/// Links to directories count as directories so the UI can enter them.
#[cfg(windows)]
fn looks_like_dir(meta: &Metadata, _path: &Path) -> bool {
    use std::os::windows::fs::MetadataExt;
    meta.file_attributes() & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_DIRECTORY != 0
}

#[cfg(unix)]
fn looks_like_dir(meta: &Metadata, path: &Path) -> bool {
    meta.is_dir() || (meta.file_type().is_symlink() && path.is_dir())
}

#[cfg(windows)]
fn has_hidden_attribute(meta: &Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    meta.file_attributes() & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_HIDDEN != 0
}

#[cfg(unix)]
fn has_hidden_attribute(_meta: &Metadata) -> bool {
    false
}

/// Reading a cloud placeholder would silently download it.
#[cfg(windows)]
pub(crate) fn is_cloud_only(meta: &Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
    };
    meta.file_attributes() & (FILE_ATTRIBUTE_OFFLINE | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS) != 0
}

#[cfg(unix)]
pub(crate) fn is_cloud_only(_meta: &Metadata) -> bool {
    false
}

fn epoch_ms(time: SystemTime) -> i64 {
    match time.duration_since(UNIX_EPOCH) {
        Ok(d) => i64::try_from(d.as_millis()).unwrap_or(i64::MAX),
        Err(e) => i64::try_from(e.duration().as_millis()).map_or(i64::MIN, |ms| -ms),
    }
}

/// The beginning of a file as text. Refuses files that are only in the cloud, because reading them
/// downloads them.
pub fn read_text_preview(path: &str, max_bytes: usize) -> Result<TextPreview, CoreError> {
    read_preview(path, max_bytes, false)
}

/// The same for a file the person agreed to download.
pub fn read_online_preview(path: &str, max_bytes: usize) -> Result<TextPreview, CoreError> {
    read_preview(path, max_bytes, true)
}

fn read_preview(path: &str, max_bytes: usize, download: bool) -> Result<TextPreview, CoreError> {
    let file_path = absolute(path)?;
    let io = |e| CoreError::io(&file_path, e);
    let (bytes, size) = match std::fs::metadata(&file_path) {
        Ok(meta) => {
            // Checked before opening: opening a FIFO would block.
            if !meta.is_file() {
                return Err(CoreError::NotAFile(path.into()));
            }
            if !download && is_cloud_only(&meta) {
                return Err(CoreError::CloudOnly(path.into()));
            }
            let mut bytes = Vec::new();
            let file = std::fs::File::open(&file_path).map_err(io)?;
            file.take(max_bytes as u64)
                .read_to_end(&mut bytes)
                .map_err(io)?;
            (bytes, meta.len())
        }
        Err(e) => match archive::split(&file_path) {
            Some((file, inner)) => open_archive(&file)?.read(&inner, max_bytes)?,
            None => return Err(io(e)),
        },
    };
    let truncated = size > bytes.len() as u64;
    let text = decode::text(&bytes, truncated);
    Ok(TextPreview {
        binary: text.is_none(),
        text: text.unwrap_or_default(),
        truncated,
        size,
    })
}
