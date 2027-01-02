//! Filesystem primitives that never overwrite and never follow links.
use crate::cancel::Cancel;
use crate::paths;
use crate::trashbin::TrashBin;
use crate::types::SourceStat;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::fs::Metadata;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    File,
    Dir,
    Link,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stat {
    pub kind: Kind,
    /// Size and mtime are only filled for files; a folder's mtime changes with its contents.
    pub size: u64,
    pub mtime_ns: Option<i64>,
}

fn kind_of(meta: &Metadata) -> Kind {
    let t = meta.file_type();
    if t.is_symlink() {
        Kind::Link
    } else if t.is_dir() {
        Kind::Dir
    } else if t.is_file() {
        Kind::File
    } else {
        Kind::Other
    }
}

pub fn stat(path: &Path) -> io::Result<Stat> {
    Ok(stat_of(&std::fs::symlink_metadata(path)?))
}

/// `meta` must not be that of the target of a link.
pub fn stat_of(meta: &Metadata) -> Stat {
    let kind = kind_of(meta);
    if kind != Kind::File {
        return Stat {
            kind,
            size: 0,
            mtime_ns: None,
        };
    }
    let mtime_ns = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .and_then(|d| i64::try_from(d.as_nanos()).ok());
    Stat {
        kind,
        size: meta.len(),
        mtime_ns,
    }
}

impl From<SourceStat> for Stat {
    fn from(seen: SourceStat) -> Self {
        Stat {
            kind: Kind::File,
            size: seen.size,
            mtime_ns: seen.mtime_ns,
        }
    }
}

impl SourceStat {
    /// None unless there is a file at `path`.
    pub(crate) fn of(path: &Path) -> Option<Self> {
        let now = stat(path).ok().filter(|s| s.kind == Kind::File)?;
        Some(Self {
            size: now.size,
            mtime_ns: now.mtime_ns,
        })
    }

    pub(crate) fn matches(self, path: &Path) -> bool {
        Self::of(path) == Some(self)
    }
}

/// Why a copy or move did not happen. Nothing is left behind unless the message says so.
#[derive(Debug)]
pub enum Fail {
    Cancelled,
    Error(String),
}

impl fmt::Display for Fail {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::Cancelled => f.write_str("cancelled"),
            Self::Error(message) => f.write_str(message),
        }
    }
}

/// Anything at `path`, including a broken link. Unreadable counts as occupied.
pub fn occupied(path: &Path) -> bool {
    !matches!(std::fs::symlink_metadata(path),
        Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory))
}

#[cfg(windows)]
mod sys {
    use crate::cancel::Cancel;
    use std::ffi::c_void;
    use std::io;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;
    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::Storage::FileSystem::{
        COPY_FILE_COPY_SYMLINK, COPY_FILE_FAIL_IF_EXISTS, CopyFileExW, MoveFileExW,
        PROGRESS_CANCEL, PROGRESS_CONTINUE,
    };

    /// NUL-terminated `\\?\` form. Inputs are resolved paths, so there is nothing left to normalize.
    fn wide(path: &Path) -> Vec<u16> {
        let mut out: Vec<u16> = Vec::new();
        let text = path.as_os_str();
        let bytes = text.as_encoded_bytes();
        let mut skip = 0;
        if bytes.starts_with(br"\\?\") {
        } else if bytes.starts_with(br"\\") {
            out.extend(r"\\?\UNC\".encode_utf16());
            skip = 2;
        } else {
            out.extend(r"\\?\".encode_utf16());
        }
        out.extend(text.encode_wide().skip(skip));
        out.push(0);
        out
    }

    pub fn rename_noreplace(from: &Path, to: &Path) -> io::Result<()> {
        let (from, to) = (wide(from), wide(to));
        // SAFETY: both buffers are NUL-terminated and outlive the call.
        // Flags 0: fail if the target exists, never copy across volumes.
        match unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 0) } {
            0 => Err(io::Error::last_os_error()),
            _ => Ok(()),
        }
    }

    /// What `progress` gets to see.
    struct Watch<'a> {
        cancel: &'a Cancel,
        seen: i64,
    }

    /// Called by CopyFileEx after every chunk. The copy waits until it returns.
    unsafe extern "system" fn progress(
        _total: i64,
        copied: i64,
        _stream_size: i64,
        _stream_copied: i64,
        _stream: u32,
        _reason: u32,
        _from: HANDLE,
        _to: HANDLE,
        watch: *const c_void,
    ) -> u32 {
        // SAFETY: `copy_file` passes a `Watch` that outlives the copy, and nothing else uses it
        // meanwhile. CopyFileEx calls this on the thread that called it, one call at a time.
        let watch = unsafe { &mut *watch.cast_mut().cast::<Watch>() };
        let more = u64::try_from(copied - watch.seen).unwrap_or(0);
        watch.seen = copied;
        watch.cancel.add(more);
        if watch.cancel.stops() {
            PROGRESS_CANCEL
        } else {
            PROGRESS_CONTINUE
        }
    }

    /// CopyFileEx keeps mtime, attributes and alternate streams (e.g. the mark of the web). When it is
    /// cancelled it removes the incomplete copy itself.
    pub fn copy_file(from: &Path, to: &Path, cancel: &Cancel) -> io::Result<()> {
        let (from, to) = (wide(from), wide(to));
        let mut watch = Watch { cancel, seen: 0 };
        // SAFETY: both buffers are NUL-terminated and, like `watch` and the cancel flag, outlive the
        // call.
        let ok = unsafe {
            CopyFileExW(
                from.as_ptr(),
                to.as_ptr(),
                Some(progress),
                (&raw mut watch).cast::<c_void>().cast_const(),
                cancel.as_ptr(),
                COPY_FILE_FAIL_IF_EXISTS | COPY_FILE_COPY_SYMLINK,
            )
        };
        if ok == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    /// Junctions stay junctions, symlinks stay symlinks (those need Developer Mode or admin rights).
    pub fn copy_link(from: &Path, to: &Path) -> io::Result<()> {
        use std::os::windows::fs::{FileTypeExt, symlink_dir, symlink_file};
        if junction::exists(from).unwrap_or(false) {
            return junction::create(junction::get_target(from)?, to);
        }
        let target = std::fs::read_link(from)?;
        if std::fs::symlink_metadata(from)?
            .file_type()
            .is_symlink_dir()
        {
            symlink_dir(target, to)
        } else {
            symlink_file(target, to)
        }
    }

    pub fn copy_dir_permissions(_from: &Path, _to: &Path) -> io::Result<()> {
        Ok(())
    }

    pub fn remove_link(path: &Path) -> io::Result<()> {
        std::fs::remove_file(path).or_else(|_| std::fs::remove_dir(path))
    }
}

#[cfg(unix)]
mod sys {
    use crate::cancel::Cancel;
    use std::fs::OpenOptions;
    use std::io::{self, Read};
    use std::os::unix::fs::OpenOptionsExt;
    use std::path::Path;

    pub fn rename_noreplace(from: &Path, to: &Path) -> io::Result<()> {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            use rustix::fs::{CWD, RenameFlags, renameat_with};
            use rustix::io::Errno;
            match renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE) {
                // The filesystem does not support the flag: fall through to check-then-rename.
                Err(Errno::INVAL | Errno::NOSYS | Errno::NOTSUP) => {}
                other => return other.map_err(io::Error::from),
            }
        }
        if super::occupied(to) {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        std::fs::rename(from, to)
    }

    /// How much is copied between two looks at the cancel flag.
    const CHUNK: u64 = 16 * 1024 * 1024;

    pub fn copy_file(from: &Path, to: &Path, cancel: &Cancel) -> io::Result<()> {
        let nofollow = rustix::fs::OFlags::NOFOLLOW.bits() as i32;
        let mut source = OpenOptions::new()
            .read(true)
            .custom_flags(nofollow)
            .open(from)?;
        let meta = source.metadata()?;
        let mut target = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(to)?;
        let finish = (|| {
            loop {
                let copied = io::copy(&mut (&mut source).take(CHUNK), &mut target)?;
                if copied == 0 {
                    break;
                }
                cancel.add(copied);
                if cancel.stops() {
                    return Err(io::Error::other("cancelled"));
                }
            }
            target.set_permissions(meta.permissions())?;
            target.set_modified(meta.modified()?)
        })();
        if finish.is_err() {
            // We created this file a moment ago; do not leave half of it behind.
            let _ = std::fs::remove_file(to);
        }
        finish
    }

    pub fn copy_link(from: &Path, to: &Path) -> io::Result<()> {
        std::os::unix::fs::symlink(std::fs::read_link(from)?, to)
    }

    pub fn copy_dir_permissions(from: &Path, to: &Path) -> io::Result<()> {
        std::fs::set_permissions(to, std::fs::symlink_metadata(from)?.permissions())
    }

    pub fn remove_link(path: &Path) -> io::Result<()> {
        std::fs::remove_file(path)
    }
}

pub use sys::rename_noreplace;

/// The ancestors of `path` that do not exist, outermost first.
pub fn missing_parents(path: &Path) -> Vec<PathBuf> {
    let mut missing: Vec<PathBuf> = path
        .ancestors()
        .skip(1)
        .take_while(|p| !occupied(p))
        .map(Path::to_path_buf)
        .collect();
    missing.reverse();
    missing
}

pub fn create_dirs(missing: &[PathBuf]) -> io::Result<()> {
    for (i, dir) in missing.iter().enumerate() {
        if let Err(e) = std::fs::create_dir(dir) {
            remove_empty_dirs(&missing[..i]);
            return Err(e);
        }
    }
    Ok(())
}

/// Removes folders we created, innermost first, as long as they are empty.
pub fn remove_empty_dirs(dirs: &[PathBuf]) {
    for dir in dirs.iter().rev() {
        if paths::is_link(dir) || std::fs::remove_dir(dir).is_err() {
            break;
        }
    }
}

/// What a copy created, so that a failed one can be taken back without touching anything else.
#[derive(Default)]
pub struct Copied {
    created: Vec<(PathBuf, Kind)>,
    /// What was left out (links that could not be recreated, for example), with the reason.
    pub skipped: Vec<(PathBuf, String)>,
}

impl Copied {
    pub fn add(&mut self, path: PathBuf, kind: Kind) {
        self.created.push((path, kind));
    }

    /// Takes everything back if the work has failed.
    pub fn settle(self, result: Result<(), String>, cancel: &Cancel) -> Result<Self, Fail> {
        let Err(message) = result else {
            return Ok(self);
        };
        match self.remove() {
            Ok(()) if cancel.requested() => Err(Fail::Cancelled),
            Ok(()) => Err(Fail::Error(message)),
            Err(leftover) => Err(Fail::Error(message + &leftover)),
        }
    }

    fn remove(self) -> Result<(), String> {
        let mut leftover = None;
        for (path, kind) in self.created.into_iter().rev() {
            let result = match kind {
                Kind::Dir => std::fs::remove_dir(&path),
                Kind::Link => sys::remove_link(&path),
                _ => std::fs::remove_file(&path),
            };
            if result.is_err() {
                leftover = Some(path);
            }
        }
        match leftover {
            Some(path) => Err(format!(
                "; an incomplete copy was left at {}",
                path.display()
            )),
            None => Ok(()),
        }
    }
}

/// Recursive copy that recreates links instead of descending into them. On error everything it
/// created is removed again.
pub fn copy_tree(from: &Path, to: &Path, cancel: &Cancel) -> Result<Copied, Fail> {
    let mut done = Copied::default();
    let result = copy_into(from, to, &mut done, cancel);
    done.settle(
        result.map_err(|(path, e)| format!("{}: {e}", path.display())),
        cancel,
    )
}

fn copy_into(
    from: &Path,
    to: &Path,
    done: &mut Copied,
    cancel: &Cancel,
) -> Result<(), (PathBuf, io::Error)> {
    let mut stack = vec![(from.to_path_buf(), to.to_path_buf())];
    while let Some((src, dst)) = stack.pop() {
        let at = |e: io::Error| (src.clone(), e);
        if cancel.stops() {
            return Err(at(io::Error::other("cancelled")));
        }
        let kind = stat(&src).map_err(at)?.kind;
        match kind {
            Kind::File => sys::copy_file(&src, &dst, cancel).map_err(at)?,
            Kind::Link => {
                if let Err(e) = sys::copy_link(&src, &dst) {
                    if e.kind() == ErrorKind::AlreadyExists {
                        return Err(at(e));
                    }
                    done.skipped.push((src, e.to_string()));
                    continue;
                }
            }
            Kind::Dir => {
                std::fs::create_dir(&dst).map_err(at)?;
                for item in std::fs::read_dir(&src).map_err(at)? {
                    let item = item.map_err(at)?;
                    stack.push((item.path(), dst.join(item.file_name())));
                }
            }
            Kind::Other => return Err(at(io::Error::other("special files cannot be copied"))),
        }
        done.created.push((dst, kind));
    }
    // Last, and innermost first: a read-only folder could not have been filled.
    for (dst, _) in done.created.iter().rev().filter(|(_, k)| *k == Kind::Dir) {
        if let Ok(rest) = dst.strip_prefix(to) {
            let src = if rest.as_os_str().is_empty() {
                from.to_path_buf()
            } else {
                from.join(rest)
            };
            sys::copy_dir_permissions(&src, dst).map_err(|e| (src.clone(), e))?;
        }
    }
    Ok(())
}

/// What is at a path, without following links.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Measure {
    files: u64,
    dirs: u64,
    links: u64,
    bytes: u64,
    /// Of the files.
    newest_ns: i64,
}

pub fn measure(path: &Path) -> io::Result<Measure> {
    let mut total = Measure::default();
    let mut stack = vec![path.to_path_buf()];
    while let Some(p) = stack.pop() {
        let s = stat(&p)?;
        match s.kind {
            Kind::Dir => {
                total.dirs += 1;
                for item in std::fs::read_dir(&p)? {
                    stack.push(item?.path());
                }
            }
            Kind::Link => total.links += 1,
            Kind::File | Kind::Other => {
                total.files += 1;
                total.bytes += s.size;
                total.newest_ns = total.newest_ns.max(s.mtime_ns.unwrap_or(0));
            }
        }
    }
    Ok(total)
}

/// Moves without overwriting. Across volumes: copy, verify, then trash the source.
pub fn move_item(
    trash: &dyn TrashBin,
    from: &Path,
    to: &Path,
    cancel: &Cancel,
) -> Result<(), Fail> {
    if !paths::same_volume(from, to) {
        return move_across(trash, from, to, cancel);
    }
    match rename_noreplace(from, to) {
        Err(e) if e.kind() == ErrorKind::CrossesDevices => move_across(trash, from, to, cancel),
        other => other.map_err(|e| Fail::Error(e.to_string())),
    }
}

pub fn move_across(
    trash: &dyn TrashBin,
    from: &Path,
    to: &Path,
    cancel: &Cancel,
) -> Result<(), Fail> {
    let copied = copy_tree(from, to, cancel)?;
    let problem = if let Some((link, why)) = copied.skipped.first() {
        Some(format!(
            "link could not be copied: {}: {why}",
            link.display()
        ))
    } else {
        match (measure(from), measure(to)) {
            // Not every filesystem stores the time as exactly as the source's.
            (Ok(a), Ok(b)) if Measure { newest_ns: 0, ..a } == (Measure { newest_ns: 0, ..b }) => {
                None
            }
            (Ok(_), Ok(_)) => Some("the copy does not match the source".to_string()),
            (Err(e), _) | (_, Err(e)) => Some(format!("the copy could not be verified: {e}")),
        }
    };
    // The last chance to stop: from here on the source goes.
    if problem.is_none() && cancel.stops() {
        return Err(match copied.remove() {
            Ok(()) => Fail::Cancelled,
            Err(leftover) => Fail::Error(format!("cancelled{leftover}")),
        });
    }
    let problem = problem.or_else(|| {
        let error = trash.trash(from).err()?;
        // Only a source that is still there makes the copy redundant.
        occupied(from).then(|| format!("source could not be sent to the trash: {error}"))
    });
    match problem {
        None => Ok(()),
        Some(message) => Err(Fail::Error(
            message + &copied.remove().err().unwrap_or_default(),
        )),
    }
}
