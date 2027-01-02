//! What the preview pane shows of a file or folder (UI_UX_설계계획.md, 5.4). Not the plan preview.
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use cmdr_core::{CoreError, Entry, Listing, archived_size, list_dir, read_archived, read_online_preview, read_text_preview};

use crate::i18n::core_error;
use crate::ui::list::ListState;

pub const PREVIEW_BYTES: usize = 256 * 1024;
/// Larger pictures are not decoded just because the cursor passes.
const IMAGE_MAX: u64 = 20 * 1024 * 1024;

/// What the cursor or the selection points at.
#[derive(Clone, PartialEq, Debug, Default)]
pub enum Subject {
    /// Nothing: "..", an empty folder, or the start. Shows the quick start.
    #[default]
    Nothing,
    /// Path, size and time, so that a change shows.
    One(String, u64, Option<i64>),
    Many(usize, u64),
}

#[derive(Clone)]
pub enum Content {
    Loading,
    Text { text: Arc<str>, cut: bool },
    Binary,
    Image(PathBuf),
    /// From an archive.
    Picture(Arc<gpui::Image>),
    /// Folders, files, and the names of the first ones.
    Folder(usize, usize, Arc<[String]>),
    CloudOnly,
    Failed(String),
}

/// What only reading the disk can tell about an entry.
pub struct Loaded {
    pub content: Content,
    pub read_only: bool,
    /// Where a link goes.
    pub target: Option<String>,
    /// What an archive, or a folder in one, holds when it is extracted.
    pub size: Option<u64>,
}

/// Blocks; for a background thread. `download`: also a file that is only in the cloud.
pub fn load(e: &Entry, download: bool) -> Loaded {
    let read_only = std::fs::symlink_metadata(&e.path).is_ok_and(|m| m.permissions().readonly());
    let content = match is_zip(e).then(|| list_dir(&e.path)) {
        Some(Ok(listing)) => contents(listing),
        _ if e.is_dir => folder(&e.path),
        _ => file(e, download),
    };
    let size = if matches!(content, Content::Folder(..)) { archived_size(&e.path) } else { None };
    let target = std::fs::read_link(&e.path).ok().filter(|_| e.is_symlink);
    Loaded { content, read_only, target: target.map(|t| t.to_string_lossy().into_owned()), size }
}

/// Opens like a folder. Other files can be archives too (.docx, .jar), but have an app of their own.
pub fn is_zip(e: &Entry) -> bool {
    !e.is_dir && crate::paths::split_ext(&e.name, false).1.eq_ignore_ascii_case("zip")
}

fn folder(path: &str) -> Content {
    match list_dir(path) {
        Ok(listing) => contents(listing),
        Err(e) => Content::Failed(core_error(&e)),
    }
}

fn contents(listing: Listing) -> Content {
    let dirs = listing.entries.iter().filter(|e| e.is_dir).count();
    let mut entries = listing.entries;
    crate::sort::sort_entries(&mut entries, crate::sort::SortKey::Name, true);
    let files = entries.len() - dirs;
    Content::Folder(dirs, files, entries.into_iter().take(200).map(|e| e.name).collect())
}

pub enum Picture {
    File(PathBuf),
    /// From an archive: the system can only show a picture that is a file of its own.
    Held(Arc<gpui::Image>),
}

/// None for other files and for very large pictures. Reads the picture if it is in an archive.
pub fn picture(e: &Entry) -> Option<Picture> {
    use gpui::ImageFormat::*;
    let format = match crate::paths::split_ext(&e.name, false).1.to_ascii_lowercase().as_str() {
        "png" => Png,
        "jpg" | "jpeg" => Jpeg,
        "gif" => Gif,
        "webp" => Webp,
        "bmp" => Bmp,
        _ => return None,
    };
    if e.size > IMAGE_MAX {
        return None;
    }
    Some(match read_archived(&e.path, IMAGE_MAX as usize) {
        Some(bytes) => Picture::Held(Arc::new(gpui::Image::from_bytes(format, bytes))),
        None => Picture::File(e.path.clone().into()),
    })
}

fn file(e: &Entry, download: bool) -> Content {
    // The first one refuses files that are only in the cloud, before anything reads them.
    let read = if download { read_online_preview } else { read_text_preview };
    match read(&e.path, PREVIEW_BYTES) {
        Ok(p) => match picture(e) {
            Some(Picture::File(path)) => Content::Image(path),
            Some(Picture::Held(image)) => Content::Picture(image),
            None if p.binary => Content::Binary,
            None => Content::Text { text: p.text.into(), cut: p.truncated },
        },
        Err(CoreError::CloudOnly(_)) => Content::CloudOnly,
        Err(e) => Content::Failed(core_error(&e)),
    }
}

/// Stops the work when it is dropped.
pub struct StopOnDrop(pub Arc<AtomicBool>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// Size of everything in a folder, not following links. None when stopped.
pub fn measure(path: &Path, stop: &AtomicBool) -> Option<u64> {
    let (mut total, mut rest) = (0, vec![path.to_path_buf()]);
    while let Some(dir) = rest.pop() {
        for item in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            if stop.load(Ordering::Relaxed) {
                return None;
            }
            let Ok(meta) = item.metadata() else { continue };
            if meta.is_dir() {
                rest.push(item.path());
            } else if !meta.is_symlink() {
                total += meta.len();
            }
        }
    }
    Some(total)
}

/// Rows of text, with the line number on the first row of each line.
pub type Rows = Rc<Vec<(Option<usize>, String)>>;

/// Breaks text into rows of `columns` character cells. East Asian characters take two.
pub fn wrap(text: &str, columns: usize) -> Vec<(Option<usize>, String)> {
    let mut rows = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let (mut row, mut used, mut number) = (String::new(), 0, Some(n + 1));
        for c in line.chars() {
            let cells = match c {
                '\t' => 4 - used % 4,
                c if ('\u{1100}'..='\u{11ff}').contains(&c) || ('\u{2e80}'..='\u{ffe6}').contains(&c) || c > '\u{1f000}' => 2,
                _ => 1,
            };
            if used + cells > columns && used > 0 {
                rows.push((number.take(), std::mem::take(&mut row)));
                used = 0;
            }
            if c == '\t' { row.extend(std::iter::repeat_n(' ', cells)) } else { row.push(c) }
            used += cells;
        }
        rows.push((number, row));
    }
    rows
}

pub struct PreviewTab {
    /// None: many entries, or nothing.
    pub entry: Option<Entry>,
    pub content: Content,
    /// Of a folder, once it is known.
    pub size: Option<u64>,
    pub list: ListState,
    /// The rows of a text and the columns they were made for.
    pub rows: Option<(usize, Rows)>,
}

impl PreviewTab {
    pub fn new(entry: Option<Entry>, content: Content) -> Self {
        Self { entry, content, size: None, list: ListState::new(), rows: None }
    }

    pub fn fit(&mut self, columns: usize) {
        if let Content::Text { text, .. } = &self.content
            && self.rows.as_ref().is_none_or(|(old, _)| *old != columns)
        {
            self.rows = Some((columns, Rc::new(wrap(text, columns))));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wraps_by_cells_and_numbers_lines() {
        let rows = wrap("abcdef\n\n한글이다\n\tx", 4);
        let rows: Vec<_> = rows.iter().map(|(n, s)| (n.unwrap_or(0), s.as_str())).collect();
        assert_eq!(rows, [(1, "abcd"), (0, "ef"), (2, ""), (3, "한글"), (0, "이다"), (4, "    "), (0, "x")]);
    }

    #[test]
    fn measures_until_stopped() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("a")).unwrap();
        std::fs::write(dir.path().join("a/x"), [0; 300]).unwrap();
        std::fs::write(dir.path().join("y"), [0; 40]).unwrap();
        assert_eq!(measure(dir.path(), &AtomicBool::new(false)), Some(340));
        assert_eq!(measure(dir.path(), &AtomicBool::new(true)), None);
    }
}
