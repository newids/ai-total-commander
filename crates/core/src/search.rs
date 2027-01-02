//! Finds files by name and by what is in them. It walks the folders each time; there is no index.
//! Links are not followed, and files that are only in the cloud are not read, because that would
//! download them.
use crate::cancel::Cancel;
use crate::decode::{self, nfc};
use crate::error::CoreError;
use crate::listing;
use crate::types::Entry;
use encoding_rs::{Encoding, UTF_8, UTF_16BE, UTF_16LE};
use regex::{Regex, RegexBuilder};
use std::collections::VecDeque;
use std::fs::File;
use std::io::{self, Read};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex, PoisonError};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Query {
    pub folder: String,
    /// `*` and `?` stand for any letters; several patterns are separated by `;`. Without them it is a
    /// part of the name. Empty for any name.
    pub name: String,
    /// Empty for a search by name only.
    pub text: String,
    /// `text` is a regular expression.
    pub regex: bool,
    pub case: bool,
    pub hidden: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub entry: Entry,
    /// The first line with the text.
    pub line: Option<Line>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub number: u64,
    /// Shortened around the text that was found.
    pub text: String,
    /// Where that is in `text`.
    pub at: Range<usize>,
}

/// How far a search is. It can be read while it runs.
#[derive(Debug, Default)]
pub struct Tally {
    pub folders: AtomicU64,
    pub files: AtomicU64,
    /// Folders and files that could not be read.
    pub unreadable: AtomicU64,
    /// Files whose text was not searched because they are only in the cloud.
    pub cloud: AtomicU64,
    /// There were more than [`LIMIT`] results.
    pub limited: AtomicBool,
}

pub const LIMIT: usize = 10_000;
const CHUNK: usize = 512 * 1024;
/// A line longer than this is searched in pieces.
const LONGEST_LINE: usize = 1024 * 1024;

impl Query {
    fn names(&self) -> Result<Vec<Regex>, regex::Error> {
        let name = nfc(&self.name);
        let patterns = name.split(';').map(str::trim).filter(|p| !p.is_empty());
        patterns
            .map(|pattern| {
                let text = if pattern.contains(['*', '?']) {
                    let escaped = regex::escape(pattern);
                    format!("^{}$", escaped.replace(r"\*", ".*").replace(r"\?", "."))
                } else {
                    regex::escape(pattern)
                };
                RegexBuilder::new(&text)
                    .case_insensitive(!self.case)
                    .dot_matches_new_line(true)
                    .build()
            })
            .collect()
    }

    fn text(&self) -> Result<Option<Regex>, regex::Error> {
        if self.text.is_empty() {
            return Ok(None);
        }
        let text = nfc(&self.text);
        let pattern = if self.regex {
            text.into_owned()
        } else {
            regex::escape(&text)
        };
        RegexBuilder::new(&pattern)
            .case_insensitive(!self.case)
            .multi_line(true)
            .crlf(true)
            .build()
            .map(Some)
    }
}

struct Queue {
    folders: VecDeque<PathBuf>,
    /// Folders that somebody is reading, which may add more.
    busy: usize,
}

struct Walk<'a> {
    names: Vec<Regex>,
    text: Option<Regex>,
    hidden: bool,
    /// Not files but windows into the system, with no end.
    skip: Vec<&'static Path>,
    queue: Mutex<Queue>,
    more: Condvar,
    left: AtomicUsize,
    cancel: &'a Cancel,
    tally: &'a Tally,
    found: &'a (dyn Fn(Found) + Sync),
}

/// Reports every match through `found`, from several threads and in no particular order. Returns when
/// everything has been searched, `cancel` asks to stop or there are too many results.
pub fn search(
    query: &Query,
    cancel: &Cancel,
    tally: &Tally,
    found: &(dyn Fn(Found) + Sync),
) -> Result<(), CoreError> {
    let bad = |e: regex::Error| CoreError::BadPattern(e.to_string());
    let root = listing::absolute(&query.folder)?;
    std::fs::read_dir(&root).map_err(|e| CoreError::io(&root, e))?;
    let skip = ["/proc", "/sys", "/dev", "/System/Volumes"].map(Path::new);
    let walk = Walk {
        names: query.names().map_err(bad)?,
        text: query.text().map_err(bad)?,
        hidden: query.hidden,
        skip: skip
            .into_iter()
            .filter(|p| cfg!(unix) && !root.starts_with(p))
            .collect(),
        queue: Mutex::new(Queue {
            folders: VecDeque::from([root]),
            busy: 0,
        }),
        more: Condvar::new(),
        left: AtomicUsize::new(LIMIT),
        cancel,
        tally,
        found,
    };
    let threads = std::thread::available_parallelism().map_or(2, |n| n.get().clamp(2, 8));
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| walk.work());
        }
    });
    Ok(())
}

impl Walk<'_> {
    fn stopped(&self) -> bool {
        self.cancel.requested() || self.tally.limited.load(Ordering::Relaxed)
    }

    fn work(&self) {
        let lock = || self.queue.lock().unwrap_or_else(PoisonError::into_inner);
        let mut queue = lock();
        loop {
            if self.stopped() {
                break;
            }
            let Some(folder) = queue.folders.pop_front() else {
                if queue.busy == 0 {
                    break;
                }
                queue = self
                    .more
                    .wait(queue)
                    .unwrap_or_else(PoisonError::into_inner);
                continue;
            };
            queue.busy += 1;
            drop(queue);
            // Counted down even if it panics, or the others would wait for ever.
            let busy = Busy(self);
            self.folder(&folder);
            drop(busy);
            queue = lock();
        }
        self.more.notify_all();
    }

    fn folder(&self, folder: &Path) {
        let Ok(items) = std::fs::read_dir(folder) else {
            self.tally.unreadable.fetch_add(1, Ordering::Relaxed);
            return;
        };
        self.tally.folders.fetch_add(1, Ordering::Relaxed);
        let mut inside = Vec::new();
        let mut files = Vec::new();
        for item in items.filter_map(Result::ok) {
            if self.stopped() {
                return;
            }
            let Ok(kind) = item.file_type() else { continue };
            let raw = item.file_name();
            let name = raw.to_string_lossy();
            let wanted = self.names.is_empty() || {
                let name = nfc(&name);
                self.names.iter().any(|pattern| pattern.is_match(&name))
            };
            // The attribute for hidden files costs nothing on Windows and does not exist elsewhere.
            if !self.hidden
                && (name.starts_with('.') || (cfg!(windows) && listing::entry(&item).hidden))
            {
                continue;
            }
            if kind.is_dir() {
                let path = item.path();
                if !self.skip.contains(&path.as_path()) {
                    inside.push(path);
                }
            } else {
                self.tally.files.fetch_add(1, Ordering::Relaxed);
            }
            if !wanted {
                continue;
            }
            if self.text.is_none() {
                self.report(listing::entry(&item), None);
            } else if kind.is_file() {
                files.push(item);
            }
        }
        if !inside.is_empty() {
            let mut queue = self.queue.lock().unwrap_or_else(PoisonError::into_inner);
            queue.folders.extend(inside);
            drop(queue);
            self.more.notify_all();
        }
        let Some(pattern) = &self.text else { return };
        for item in files {
            if self.stopped() {
                return;
            }
            let Ok(meta) = item.metadata() else { continue };
            if listing::is_cloud_only(&meta) {
                self.tally.cloud.fetch_add(1, Ordering::Relaxed);
                continue;
            }
            // Also what has no size but would never end, like a pipe.
            if !meta.is_file() || meta.len() == 0 {
                continue;
            }
            let line = File::open(item.path()).and_then(|f| find_in(f, pattern, self.cancel));
            match line {
                Ok(Some(line)) => self.report(listing::entry(&item), Some(line)),
                Ok(None) => {}
                Err(_) => {
                    self.tally.unreadable.fetch_add(1, Ordering::Relaxed);
                }
            }
        }
    }

    fn report(&self, entry: Entry, line: Option<Line>) {
        let took =
            (self.left).try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(1));
        match took {
            Ok(_) => (self.found)(Found { entry, line }),
            Err(_) => self.tally.limited.store(true, Ordering::Relaxed),
        }
    }
}

struct Busy<'a, 'b>(&'a Walk<'b>);

impl Drop for Busy<'_, '_> {
    fn drop(&mut self) {
        let mut queue = self.0.queue.lock().unwrap_or_else(PoisonError::into_inner);
        queue.busy -= 1;
        drop(queue);
        self.0.more.notify_all();
    }
}

/// The first line that matches. None also for files that are not text.
fn find_in(mut file: impl Read, pattern: &Regex, cancel: &Cancel) -> io::Result<Option<Line>> {
    let mut raw: Vec<u8> = Vec::new();
    let mut encoding: Option<&'static Encoding> = None;
    // Lines in what has been searched already.
    let mut before = 0u64;
    loop {
        if cancel.requested() {
            return Ok(None);
        }
        let end = (&mut file).take(CHUNK as u64).read_to_end(&mut raw)? == 0;
        if raw.is_empty() {
            return Ok(None);
        }
        let known = match encoding {
            Some(known) => known,
            None => match decode::sniff(&raw, !end) {
                None => return Ok(None),
                Some(found) => found,
            },
        };
        let wide = known == UTF_16LE || known == UTF_16BE;
        // Plain ASCII so far says nothing about the letters that may follow.
        if wide || !raw.is_ascii() {
            encoding = Some(known);
        }
        if known == UTF_8 && raw.contains(&0) {
            return Ok(None);
        }
        let cut = match last_line_end(&raw, known) {
            _ if end => raw.len(),
            Some(at) => at,
            None if raw.len() < LONGEST_LINE => continue,
            None => raw.len() & !1,
        };
        let text = known.decode_with_bom_removal(&raw[..cut]).0;
        let text = nfc(&text);
        if let Some(hit) = pattern.find(&text) {
            return Ok(Some(line_at(&text, hit.range(), before)));
        }
        before += text.bytes().filter(|b| *b == b'\n').count() as u64;
        raw.drain(..cut);
        if end {
            return Ok(None);
        }
    }
}

/// Behind the last line feed.
fn last_line_end(raw: &[u8], encoding: &'static Encoding) -> Option<usize> {
    let feed: [u8; 2] = if encoding == UTF_16LE {
        [b'\n', 0]
    } else if encoding == UTF_16BE {
        [0, b'\n']
    } else {
        // No other encoding here uses this byte inside a letter.
        return raw.iter().rposition(|b| *b == b'\n').map(|at| at + 1);
    };
    let units = raw.as_chunks::<2>().0;
    units
        .iter()
        .rposition(|u| *u == feed)
        .map(|at| (at + 1) * 2)
}

fn line_at(text: &str, hit: Range<usize>, before: u64) -> Line {
    const LEAD: usize = 40;
    const LENGTH: usize = 240;
    let start = text[..hit.start].rfind('\n').map_or(0, |at| at + 1);
    let end = text[hit.start..]
        .find(['\n', '\r'])
        .map_or(text.len(), |at| hit.start + at);
    let number = before + 1 + text[..start].bytes().filter(|b| *b == b'\n').count() as u64;
    let line = &text[start..end];
    let blank = line.len() - line.trim_start().len();
    let at = hit.start - start;
    // A match of blanks is shown with them.
    let mut from = blank.min(at);
    let mut out = String::new();
    if line[from..at].chars().count() > LEAD {
        from = line[..at]
            .char_indices()
            .rev()
            .nth(LEAD - 1)
            .map_or(from, |(i, _)| i);
        out.push('…');
    }
    let lead = out.len();
    let rest = &line[from..];
    let shown = rest
        .char_indices()
        .nth(LENGTH)
        .map_or(rest.len(), |(i, _)| i);
    out.push_str(&rest[..shown]);
    let first = lead + at - from;
    let last = (first + hit.len()).min(out.len());
    if shown < rest.len() {
        out.push('…');
    }
    // A tab would be drawn as nothing or as a box.
    let text = out.replace('\t', " ");
    Line {
        number,
        text,
        at: first..last.max(first),
    }
}
