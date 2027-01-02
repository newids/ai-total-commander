use crate::error::CoreError;
use crate::types::{Entry, Listing, Root, TextPreview};
use std::fs::Metadata;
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

pub fn list_dir(path: &str) -> Result<Listing, CoreError> {
    let dir = absolute(path)?;
    let entries = std::fs::read_dir(&dir)
        .map_err(|e| CoreError::io(&dir, e))?
        // An entry that vanished or cannot be read must not hide the rest of the folder.
        .filter_map(Result::ok)
        .map(|item| {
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
        })
        .collect();
    Ok(Listing {
        path: dir.to_string_lossy().into_owned(),
        parent: dir.parent().map(|p| p.to_string_lossy().into_owned()),
        entries,
    })
}

fn absolute(path: &str) -> Result<PathBuf, CoreError> {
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
fn is_cloud_only(meta: &Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
    };
    meta.file_attributes() & (FILE_ATTRIBUTE_OFFLINE | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS) != 0
}

#[cfg(unix)]
fn is_cloud_only(_meta: &Metadata) -> bool {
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
    let meta = std::fs::metadata(&file_path).map_err(io)?;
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
    let size = meta.len();
    let truncated = size > bytes.len() as u64;

    let utf16 = |rest: &[u8], unit: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = rest.as_chunks::<2>().0.iter().map(|c| unit(*c)).collect();
        String::from_utf16_lossy(&units)
    };
    let mut text = match bytes.as_slice() {
        [0xFF, 0xFE, rest @ ..] => utf16(rest, u16::from_le_bytes),
        [0xFE, 0xFF, rest @ ..] => utf16(rest, u16::from_be_bytes),
        raw if raw.contains(&0) => {
            return Ok(TextPreview {
                text: String::new(),
                truncated,
                binary: true,
                size,
            });
        }
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        raw => String::from_utf8_lossy(raw).into_owned(),
    };
    // The cut may have split the last character.
    if truncated && text.ends_with('\u{FFFD}') {
        text.pop();
    }
    Ok(TextPreview {
        text,
        truncated,
        binary: false,
        size,
    })
}
