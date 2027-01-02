//! ZIP files as folders. What is inside has the path of the archive followed by its path in there:
//! `/home/me/a.zip/docs/plan.txt`. Nothing in an archive can be changed; it is read, extracted or
//! newly made.
use crate::cancel::Cancel;
use crate::decode;
use crate::error::CoreError;
use crate::fsops::{self, Copied, Fail, Kind};
use crate::paths;
use crate::types::{Entry, Listing};
use encoding_rs::EUC_KR;
use std::collections::{BTreeMap, HashSet};
use std::fs::{File, Metadata};
use std::io::{self, BufReader, BufWriter, ErrorKind, Read, Write};
use std::path::{Component, MAIN_SEPARATOR, Path, PathBuf};
use std::time::{Duration, SystemTime};
use zip::result::ZipError;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, DateTime, ZipArchive, ZipWriter};

/// How much is read between two looks at the cancel flag.
const CHUNK: usize = 256 * 1024;

#[derive(Clone, Debug, Default)]
struct Node {
    /// None for a folder that the archive implies but does not list.
    index: Option<usize>,
    is_dir: bool,
    is_link: bool,
    size: u64,
    modified_ms: Option<i64>,
    mode: Option<u32>,
}

pub struct Archive {
    path: PathBuf,
    zip: ZipArchive<BufReader<File>>,
    /// By path, with `/` between the names.
    nodes: BTreeMap<String, Node>,
}

/// The archive that `path` leads into, and the rest of the path. Only looks for a file on the way;
/// whether it is an archive shows when it is opened.
pub fn split(path: &Path) -> Option<(PathBuf, String)> {
    for (up, file) in path.ancestors().enumerate() {
        let Ok(meta) = std::fs::metadata(file) else {
            continue;
        };
        if !meta.is_file() {
            return None;
        }
        let parts: Vec<Component> = path.components().collect();
        let inner: Option<Vec<&str>> = parts[parts.len() - up..]
            .iter()
            .map(|part| match part {
                Component::Normal(name) => name.to_str(),
                _ => None,
            })
            .collect();
        return Some((file.to_path_buf(), inner?.join("/")));
    }
    None
}

/// The parts of a name in the archive. None for one that would lead out of it.
fn parts(name: &str) -> Option<Vec<&str>> {
    let parts: Vec<&str> = name
        .split(['/', '\\'])
        .filter(|part| !part.is_empty() && *part != ".")
        .collect();
    let bad = parts.is_empty() || parts.iter().any(|p| *p == ".." || p.contains('\0'));
    (!bad).then_some(parts)
}

/// Names from before the UTF-8 flag have the code page of the system they were packed on. The
/// archive does not say which; all names in it share one.
fn names(raw: &[(Vec<u8>, bool)]) -> Vec<String> {
    let old = || {
        raw.iter()
            .filter(|(name, utf8)| !utf8 && !name.is_ascii())
            .map(|(name, _)| name)
    };
    let utf8 = old().all(|name| std::str::from_utf8(name).is_ok());
    let korean = !utf8 && old().all(|name| !EUC_KR.decode_without_bom_handling(name).1);
    raw.iter()
        .map(|(name, flagged)| {
            if utf8 || *flagged {
                String::from_utf8_lossy(name).into_owned()
            } else if korean {
                EUC_KR.decode_without_bom_handling(name).0.into_owned()
            } else {
                name.iter().map(|b| cp437(*b)).collect()
            }
        })
        .collect()
}

/// The code page of the first PCs, which the format falls back to.
fn cp437(byte: u8) -> char {
    const HIGH: &str = "ÇüéâäàåçêëèïîìÄÅÉæÆôöòûùÿÖÜ¢£¥₧ƒáíóúñÑªº¿⌐¬½¼¡«»░▒▓│┤╡╢╖╕╣║╗╝╜╛┐└┴┬├─┼╞╟╚╔╩╦╠═╬╧╨╤╥╙╘╒╓╫╪┘┌█▄▌▐▀αßΓπΣσµτΦΘΩδ∞φε∩≡±≥≤⌠⌡÷≈°∙·√ⁿ²■\u{a0}";
    match byte {
        0..=0x7F => char::from(byte),
        _ => HIGH.chars().nth(usize::from(byte) - 0x80).unwrap_or('?'),
    }
}

/// The format has the local time of whoever packed it; ours is the best guess.
fn modified(time: DateTime) -> Option<i64> {
    let small = |n: u8| i8::try_from(n).ok();
    let time = jiff::civil::DateTime::new(
        i16::try_from(time.year()).ok()?,
        small(time.month())?,
        small(time.day())?,
        small(time.hour())?,
        small(time.minute())?,
        small(time.second())?,
        0,
    );
    let zoned = time.ok()?.to_zoned(jiff::tz::TimeZone::system()).ok()?;
    Some(zoned.timestamp().as_millisecond())
}

/// Folder separators of the archive become those of the system.
fn native(path: &str) -> String {
    path.replace('/', std::path::MAIN_SEPARATOR_STR)
}

impl Archive {
    pub fn open(path: &Path) -> Result<Self, CoreError> {
        let file = File::open(path).map_err(|e| CoreError::io(path, e))?;
        let zip = ZipArchive::new(BufReader::new(file)).map_err(|e| problem(path, e))?;
        let meta = zip.metadata();
        let mut raw = Vec::with_capacity(meta.len());
        for index in 0..meta.len() {
            let entry = meta.entry(index).map_err(|e| problem(path, e))?;
            let utf8 = entry.flags().as_u16() & 0x800 != 0;
            raw.push((entry.name_raw().to_vec(), utf8));
        }
        let mut nodes: BTreeMap<String, Node> = BTreeMap::new();
        for (index, name) in names(&raw).iter().enumerate() {
            let Some(parts) = parts(name) else { continue };
            let entry = meta.entry(index).map_err(|e| problem(path, e))?;
            for n in 1..parts.len() {
                let parent = nodes.entry(parts[..n].join("/")).or_default();
                if !parent.is_dir {
                    *parent = Node {
                        is_dir: true,
                        ..Node::default()
                    };
                }
            }
            let is_dir = entry.is_dir() || name.ends_with(['/', '\\']);
            let node = nodes.entry(parts.join("/")).or_default();
            // Something else in the archive lies in a folder of this name.
            if node.is_dir && !is_dir {
                continue;
            }
            *node = Node {
                index: Some(index),
                is_dir,
                is_link: entry.is_symlink(),
                size: if is_dir { 0 } else { entry.size() },
                modified_ms: entry.last_modified().and_then(modified),
                mode: entry.unix_mode(),
            };
        }
        Ok(Self {
            path: path.to_path_buf(),
            zip,
            nodes,
        })
    }

    /// Everything below a folder, parents first. "" is the archive itself.
    fn below<'a>(&'a self, dir: &str) -> impl Iterator<Item = (&'a str, &'a Node)> {
        let prefix = if dir.is_empty() {
            String::new()
        } else {
            format!("{dir}/")
        };
        let skip = prefix.len();
        self.nodes
            .range(prefix.clone()..)
            .take_while(move |(path, _)| path.starts_with(&prefix))
            .map(move |(path, node)| (&path[skip..], node))
    }

    fn missing(&self, inner: &str) -> CoreError {
        CoreError::io(&self.path.join(native(inner)), ErrorKind::NotFound.into())
    }

    pub fn list(&self, dir: &str) -> Result<Listing, CoreError> {
        if !dir.is_empty() && !self.nodes.get(dir).is_some_and(|node| node.is_dir) {
            return Err(self.missing(dir));
        }
        let archive = self.path.to_string_lossy().into_owned();
        let (path, parent) = match dir.rsplit_once('/') {
            _ if dir.is_empty() => {
                let parent = self.path.parent();
                (
                    archive.clone(),
                    parent.map(|p| p.to_string_lossy().into_owned()),
                )
            }
            Some((parent, _)) => (
                format!("{archive}{MAIN_SEPARATOR}{}", native(dir)),
                Some(format!("{archive}{MAIN_SEPARATOR}{}", native(parent))),
            ),
            None => (
                format!("{archive}{MAIN_SEPARATOR}{dir}"),
                Some(archive.clone()),
            ),
        };
        let entries = self
            .below(dir)
            .filter(|(name, _)| !name.contains('/'))
            .map(|(name, node)| Entry {
                name: name.into(),
                path: format!("{path}{MAIN_SEPARATOR}{name}"),
                is_dir: node.is_dir,
                is_symlink: node.is_link,
                hidden: name.starts_with('.'),
                size: node.size,
                modified_ms: node.modified_ms,
            })
            .collect();
        Ok(Listing {
            path,
            parent,
            entries,
            archive: Some(archive),
        })
    }

    /// The beginning of a file, and its full size.
    pub fn read(&mut self, inner: &str, max: usize) -> Result<(Vec<u8>, u64), CoreError> {
        let node = self.nodes.get(inner).ok_or_else(|| self.missing(inner))?;
        let index = node
            .index
            .filter(|_| !node.is_dir && !node.is_link)
            .ok_or_else(|| {
                CoreError::NotAFile(self.path.join(native(inner)).display().to_string())
            })?;
        let size = node.size;
        let path = self.path.clone();
        let file = self.zip.by_index(index).map_err(|e| problem(&path, e))?;
        let mut bytes = Vec::new();
        file.take(max as u64)
            .read_to_end(&mut bytes)
            .map_err(|e| CoreError::io(&path, e))?;
        Ok((bytes, size))
    }

    pub fn size(&self, dir: &str) -> u64 {
        self.below(dir).map(|(_, node)| node.size).sum()
    }

    /// What extracting `inner` writes.
    pub fn weight(&self, inner: &str) -> u64 {
        match self.nodes.get(inner) {
            Some(node) if !node.is_dir => node.size,
            _ => self.size(inner),
        }
    }

    pub fn is(&self, path: &Path) -> bool {
        self.path == path
    }

    pub fn has(&self, inner: &str) -> bool {
        inner.is_empty() || self.nodes.contains_key(inner)
    }

    /// Writes `inner` ("" for everything) to `target`, where nothing is yet. Links and names that the
    /// system does not allow are left out and reported. On error everything it created is removed.
    pub fn extract(&mut self, inner: &str, target: &Path, cancel: &Cancel) -> Result<Copied, Fail> {
        let mut done = Copied::default();
        let result = self.extract_into(inner, target, &mut done, cancel);
        done.settle(result, cancel)
    }

    fn extract_into(
        &mut self,
        inner: &str,
        target: &Path,
        done: &mut Copied,
        cancel: &Cancel,
    ) -> Result<(), String> {
        let top = match self.nodes.get(inner) {
            Some(node) => node.clone(),
            None if inner.is_empty() => Node {
                is_dir: true,
                ..Node::default()
            },
            None => return Err(self.missing(inner).to_string()),
        };
        let mark = Mark::of(&self.path);
        let mut items = vec![(String::new(), top)];
        if items[0].1.is_dir {
            items.extend(self.below(inner).map(|(p, n)| (p.to_string(), n.clone())));
        }
        let mut dirs = Vec::new();
        // Left out, with everything below them.
        let mut left_out: HashSet<&str> = HashSet::new();
        for (rel, node) in &items {
            if cancel.stops() {
                return Err("cancelled".into());
            }
            let shown = || match (inner.is_empty(), rel.is_empty()) {
                (_, true) => self.path.join(native(inner)),
                (true, _) => self.path.join(native(rel)),
                _ => self.path.join(native(inner)).join(native(rel)),
            };
            if let Some((parent, _)) = rel.rsplit_once('/')
                && left_out.contains(parent)
            {
                left_out.insert(rel);
                continue;
            }
            let name = rel.rsplit('/').next().unwrap_or_default();
            let why = if node.is_link {
                Some("link")
            } else if rel.is_empty() {
                None
            } else {
                paths::name_problem(name)
            };
            if let Some(why) = why {
                done.skipped.push((shown(), why.into()));
                left_out.insert(rel);
                continue;
            }
            let to = if rel.is_empty() {
                target.to_path_buf()
            } else {
                rel.split('/').fold(target.to_path_buf(), |p, n| p.join(n))
            };
            let at = |e: &dyn std::fmt::Display| format!("{}: {e}", shown().display());
            let made = if node.is_dir {
                std::fs::create_dir(&to)
            } else {
                let options = File::options().write(true).create_new(true).open(&to);
                options.and_then(|file| {
                    done.add(to.clone(), Kind::File);
                    let index = node.index.ok_or(ErrorKind::InvalidData)?;
                    write_entry(&mut self.zip, index, node.size, file, cancel)?;
                    mark.put(&to);
                    finish_file(&to, node)
                })
            };
            match made {
                Ok(()) if node.is_dir => {
                    done.add(to.clone(), Kind::Dir);
                    dirs.push((to, node.clone()));
                }
                Ok(()) => {}
                // Two names in the archive that are one name here ("A.txt" and "a.txt").
                Err(e) if e.kind() == ErrorKind::AlreadyExists && !rel.is_empty() => {
                    let merged = node.is_dir && fsops::stat(&to).is_ok_and(|s| s.kind == Kind::Dir);
                    if !merged {
                        done.skipped.push((shown(), "name is taken".into()));
                        left_out.insert(rel);
                    }
                }
                Err(e) => return Err(at(&e)),
            }
        }
        // Last, because filling a folder changes its time, and a read-only one cannot be filled.
        for (dir, node) in dirs.iter().rev() {
            finish_dir(dir, node);
        }
        Ok(())
    }

    /// Name of the only item at the top, and whether it is a folder. None if there are more.
    pub fn single(&self) -> Option<(String, bool)> {
        let mut top = self.nodes.iter().filter(|(path, _)| !path.contains('/'));
        let (name, node) = top.next()?;
        top.next().is_none().then(|| (name.clone(), node.is_dir))
    }
}

fn write_entry(
    zip: &mut ZipArchive<BufReader<File>>,
    index: usize,
    size: u64,
    mut file: File,
    cancel: &Cancel,
) -> io::Result<()> {
    let entry = zip.by_index(index).map_err(|e| io::Error::other(why(e)))?;
    // Never more than announced, whatever the compressed data says.
    let mut entry = entry.take(size.saturating_add(1));
    let mut buffer = vec![0; CHUNK.min(usize::try_from(size).unwrap_or(CHUNK) + 1)];
    let mut written = 0u64;
    loop {
        if cancel.stops() {
            return Err(io::Error::other("cancelled"));
        }
        match entry.read(&mut buffer)? {
            0 => break,
            n => {
                written += n as u64;
                if written > size {
                    break;
                }
                file.write_all(&buffer[..n])?;
                cancel.add(n as u64);
            }
        }
    }
    if written != size {
        return Err(io::Error::other("the size does not match the archive"));
    }
    Ok(())
}

fn time(ms: i64) -> Option<SystemTime> {
    let age = Duration::from_millis(ms.unsigned_abs());
    if ms < 0 {
        SystemTime::UNIX_EPOCH.checked_sub(age)
    } else {
        SystemTime::UNIX_EPOCH.checked_add(age)
    }
}

fn finish_file(path: &Path, node: &Node) -> io::Result<()> {
    if let Some(time) = node.modified_ms.and_then(time) {
        File::options().write(true).open(path)?.set_modified(time)?;
    }
    #[cfg(unix)]
    if let Some(mode) = node.mode {
        use std::os::unix::fs::PermissionsExt;
        // Only who may read, write and run it; no set-user-id.
        let mode = std::fs::Permissions::from_mode(mode & 0o777 | 0o400);
        std::fs::set_permissions(path, mode)?;
    }
    Ok(())
}

/// The time and rights of a folder are a detail; the files are there.
fn finish_dir(path: &Path, node: &Node) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let time = node.modified_ms.and_then(time);
        if let (Some(time), Ok(dir)) = (time, File::open(path)) {
            let _ = dir.set_modified(time);
        }
        if let Some(mode) = node.mode {
            let mode = std::fs::Permissions::from_mode(mode & 0o777 | 0o700);
            let _ = std::fs::set_permissions(path, mode);
        }
    }
    #[cfg(not(unix))]
    let _ = (path, node, node.mode);
}

/// Windows notes on a downloaded file where it came from and warns when it is run. What comes out of
/// a downloaded archive gets the same note.
struct Mark(#[cfg(windows)] Option<Vec<u8>>);

impl Mark {
    #[cfg(windows)]
    fn stream(path: &Path) -> PathBuf {
        let mut name = path.as_os_str().to_owned();
        name.push(":Zone.Identifier");
        name.into()
    }

    #[cfg(windows)]
    fn of(path: &Path) -> Self {
        Self(std::fs::read(Self::stream(path)).ok())
    }

    #[cfg(windows)]
    fn put(&self, path: &Path) {
        if let Some(mark) = &self.0 {
            let _ = std::fs::write(Self::stream(path), mark);
        }
    }

    #[cfg(not(windows))]
    fn of(_: &Path) -> Self {
        Self()
    }

    #[cfg(not(windows))]
    fn put(&self, _: &Path) {}
}

/// Packs items of a folder into a new archive. Links are left out and reported. On error the
/// incomplete archive is removed.
pub fn pack(dir: &Path, names: &[String], to: &Path, cancel: &Cancel) -> Result<Copied, Fail> {
    let mut done = Copied::default();
    let result = pack_into(dir, names, to, &mut done, cancel);
    done.settle(result, cancel)
}

fn pack_into(
    dir: &Path,
    names: &[String],
    to: &Path,
    done: &mut Copied,
    cancel: &Cancel,
) -> Result<(), String> {
    let at = |path: &Path, e: &dyn std::fmt::Display| format!("{}: {e}", path.display());
    let file = File::options().write(true).create_new(true).open(to);
    let file = file.map_err(|e| at(to, &e))?;
    done.add(to.to_path_buf(), Kind::File);
    let mut zip = ZipWriter::new(BufWriter::new(file)).set_auto_large_file();
    let mut used = HashSet::new();
    let mut buffer = vec![0; CHUNK];
    let mut stack: Vec<(PathBuf, String)> = names
        .iter()
        .rev()
        .map(|name| (dir.join(name), composed(name, "", &mut used)))
        .collect();
    while let Some((path, name)) = stack.pop() {
        if cancel.stops() {
            return Err("cancelled".into());
        }
        let meta = std::fs::symlink_metadata(&path).map_err(|e| at(&path, &e))?;
        let options = options(&meta);
        if meta.is_dir() && !meta.file_type().is_symlink() {
            zip.add_directory(&*name, options)
                .map_err(|e| at(&path, &why(e)))?;
            let mut items = Vec::new();
            for item in std::fs::read_dir(&path).map_err(|e| at(&path, &e))? {
                items.push(item.map_err(|e| at(&path, &e))?.file_name());
            }
            items.sort();
            for item in items.iter().rev() {
                let Some(text) = item.to_str() else {
                    done.skipped
                        .push((path.join(item), "name is not Unicode".into()));
                    continue;
                };
                stack.push((path.join(item), composed(text, &name, &mut used)));
            }
        } else if meta.is_file() {
            zip.start_file(&*name, options)
                .map_err(|e| at(&path, &why(e)))?;
            let mut file = File::open(&path).map_err(|e| at(&path, &e))?;
            loop {
                if cancel.stops() {
                    return Err("cancelled".into());
                }
                match file.read(&mut buffer).map_err(|e| at(&path, &e))? {
                    0 => break,
                    n => {
                        zip.write_all(&buffer[..n]).map_err(|e| at(to, &e))?;
                        cancel.add(n as u64);
                    }
                }
            }
        } else {
            let why = if meta.file_type().is_symlink() {
                "link"
            } else {
                "special file"
            };
            done.skipped.push((path, why.into()));
        }
    }
    let file = zip.finish().map_err(|e| at(to, &why(e)))?;
    file.into_inner().map_err(|e| at(to, e.error()))?;
    Ok(())
}

/// The name in the archive. Other systems show the decomposed names of macOS letter by letter, so it
/// is composed, unless two names would become one.
fn composed(name: &str, parent: &str, used: &mut HashSet<String>) -> String {
    let full = |name: &str| match parent {
        "" => name.to_string(),
        _ => format!("{parent}/{name}"),
    };
    let nice = full(&decode::nfc(name));
    if used.insert(nice.clone()) {
        return nice;
    }
    let plain = full(name);
    used.insert(plain.clone());
    plain
}

fn options(meta: &Metadata) -> SimpleFileOptions {
    let mut options = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .large_file(meta.len() >= 0xF000_0000);
    let local = meta.modified().ok().and_then(|time| {
        let t = jiff::Zoned::try_from(time).ok()?;
        let small = |n: i8| u8::try_from(n).ok();
        DateTime::from_date_and_time(
            u16::try_from(t.year()).ok()?,
            small(t.month())?,
            small(t.day())?,
            small(t.hour())?,
            small(t.minute())?,
            small(t.second())?,
        )
        .ok()
    });
    if let Some(time) = local {
        options = options.last_modified_time(time);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        options = options.unix_permissions(meta.permissions().mode() & 0o777);
    }
    options
}

fn why(e: ZipError) -> String {
    match e {
        ZipError::UnsupportedArchive(ZipError::PASSWORD_REQUIRED) => "encrypted".into(),
        other => other.to_string(),
    }
}

fn problem(path: &Path, e: ZipError) -> CoreError {
    let path_text = || path.to_string_lossy().into_owned();
    match e {
        ZipError::Io(e) => CoreError::io(path, e),
        ZipError::UnsupportedArchive(ZipError::PASSWORD_REQUIRED) => {
            CoreError::Encrypted(path_text())
        }
        ZipError::InvalidArchive(_) => CoreError::NotAnArchive(path_text()),
        other => CoreError::BadArchive(path_text(), other.to_string()),
    }
}
