//! Compares two folders, for making them alike. It reads only; what to do with the differences is put
//! in a plan by the caller. Links are compared as links and never followed.
use crate::cancel::Cancel;
use crate::decode::nfc;
use crate::error::CoreError;
use crate::fsops::{self, Kind};
use crate::listing;
use crate::paths;
use crate::types::SourceStat;
use std::collections::HashMap;
use std::fs::{File, Metadata};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Comparison {
    pub left: String,
    pub right: String,
    pub subfolders: bool,
    /// Reads files of the same size. Without it, size and time decide.
    pub contents: bool,
}

/// How far a comparison is. It can be read while it runs.
#[derive(Debug, Default)]
pub struct Compared {
    pub items: AtomicU64,
    /// Read to compare contents.
    pub bytes: AtomicU64,
}

/// An item that is in at least one of the folders. A folder that is in both is only listed if it could
/// not be read; one that is only in one stands for everything in it.
#[derive(Clone, Debug, PartialEq)]
pub struct Pair {
    /// Below the two folders.
    pub path: String,
    /// Full paths, also of where the item would be.
    pub left: String,
    pub right: String,
    pub on_left: Option<Side>,
    pub on_right: Option<Side>,
    pub state: Likeness,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ItemKind {
    File,
    Folder,
    Link,
    /// A device, a pipe and the like.
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Side {
    pub kind: ItemKind,
    /// For files only. Put it in the operations, so that a file that changes later is left alone.
    pub stat: Option<SourceStat>,
    /// Reading it would download it.
    pub online_only: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Likeness {
    Same,
    /// The files differ, and the left one was changed later.
    LeftNewer,
    RightNewer,
    /// They differ, but the time does not tell which one is newer.
    Different,
    OnlyLeft,
    OnlyRight,
    /// A file on one side and a folder on the other, or the like.
    Clash,
    /// It could not be read.
    Unknown,
}

/// FAT stores times in steps of two seconds.
const SLACK_NS: i64 = 2_000_000_000;
const CHUNK: usize = 1024 * 1024;

struct Item {
    name: String,
    path: PathBuf,
    meta: io::Result<Metadata>,
}

/// None if `cancel` has asked to stop: half of a comparison would look like missing files.
pub fn compare(
    what: &Comparison,
    cancel: &Cancel,
    tally: &Compared,
) -> Result<Option<Vec<Pair>>, CoreError> {
    let roots = [&what.left, &what.right].map(|path| listing::absolute(path));
    let [left, right] = roots;
    let (left, right) = (left?, right?);
    let real = |path: &Path| paths::canonicalize(path).map_err(|e| CoreError::io(path, e));
    let (real_left, real_right) = (real(&left)?, real(&right)?);
    if paths::within(&real_left, &real_right) || paths::within(&real_right, &real_left) {
        return Err(CoreError::SameFolder(what.right.clone()));
    }
    for root in [&left, &right] {
        std::fs::read_dir(root).map_err(|e| CoreError::io(root, e))?;
    }
    let mut found = Vec::new();
    let mut folders = vec![(PathBuf::new(), left, right)];
    while let Some((below, left, right)) = folders.pop() {
        let (Ok(on_left), Ok(on_right)) = (read(&left), read(&right)) else {
            // Not taken for an empty folder.
            let folder = Some(Side {
                kind: ItemKind::Folder,
                stat: None,
                online_only: false,
            });
            found.push(Pair {
                path: text(&below),
                left: text(&left),
                right: text(&right),
                on_left: folder,
                on_right: folder,
                state: Likeness::Unknown,
            });
            continue;
        };
        for (a, b) in match_names(on_left, on_right) {
            if cancel.stops() {
                return Ok(None);
            }
            tally.items.fetch_add(1, Relaxed);
            let Some(name) = a.as_ref().or(b.as_ref()).map(|item| item.name.clone()) else {
                continue;
            };
            let below = below.join(&name);
            let place = |item: &Option<Item>, dir: &Path| match item {
                Some(item) => item.path.clone(),
                None => dir.join(&name),
            };
            let (at_left, at_right) = (place(&a, &left), place(&b, &right));
            let sides = [&a, &b].map(|item| item.as_ref().map(|item| item.meta.as_ref().ok()));
            let (on_left, on_right) = (sides[0].map(side), sides[1].map(side));
            let is_folder =
                |side: &Option<Side>| side.as_ref().is_some_and(|s| s.kind == ItemKind::Folder);
            if is_folder(&on_left) && is_folder(&on_right) {
                if what.subfolders {
                    folders.push((below, at_left, at_right));
                }
                continue;
            }
            if !what.subfolders
                && (is_folder(&on_left) && b.is_none() || is_folder(&on_right) && a.is_none())
            {
                continue;
            }
            let unreadable = sides.iter().any(|side| matches!(side, Some(None)));
            let state = match (&on_left, &on_right) {
                _ if unreadable => Likeness::Unknown,
                (Some(a), Some(b)) => {
                    match likeness(a, b, &at_left, &at_right, what.contents, cancel, tally) {
                        Ok(Some(state)) => state,
                        Ok(None) => return Ok(None),
                        Err(_) => Likeness::Unknown,
                    }
                }
                (Some(_), None) => Likeness::OnlyLeft,
                _ => Likeness::OnlyRight,
            };
            found.push(Pair {
                path: text(&below),
                left: text(&at_left),
                right: text(&at_right),
                on_left,
                on_right,
                state,
            });
        }
    }
    Ok(Some(found))
}

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// Fails if only a part can be read.
fn read(folder: &Path) -> io::Result<Vec<Item>> {
    std::fs::read_dir(folder)?
        .map(|item| {
            let item = item?;
            Ok(Item {
                name: item.file_name().to_string_lossy().into_owned(),
                path: item.path(),
                meta: item.metadata(),
            })
        })
        .collect()
}

/// By name, also when it is only written differently: composed or not, and the letter case where the
/// system does not tell them apart.
fn match_names(left: Vec<Item>, right: Vec<Item>) -> Vec<(Option<Item>, Option<Item>)> {
    let key = |name: &str| {
        let name = nfc(name).into_owned();
        if cfg!(any(windows, target_os = "macos")) {
            name.to_lowercase()
        } else {
            name
        }
    };
    let mut rest: HashMap<String, Item> = right.into_iter().map(|i| (i.name.clone(), i)).collect();
    let mut pairs = Vec::new();
    let mut alone = Vec::new();
    for item in left {
        match rest.remove(&item.name) {
            Some(other) => pairs.push((Some(item), Some(other))),
            None => alone.push(item),
        }
    }
    let mut by_key: HashMap<String, Vec<Item>> = HashMap::new();
    for item in rest.into_values() {
        by_key.entry(key(&item.name)).or_default().push(item);
    }
    let mut wanted: HashMap<String, usize> = HashMap::new();
    for item in &alone {
        *wanted.entry(key(&item.name)).or_default() += 1;
    }
    for item in alone {
        let key = key(&item.name);
        // Several that could be meant are left apart.
        let clear = wanted[&key] == 1 && by_key.get(&key).is_some_and(|items| items.len() == 1);
        let other = clear.then(|| by_key.remove(&key)).flatten();
        pairs.push((Some(item), other.and_then(|mut items| items.pop())));
    }
    pairs.extend(
        by_key
            .into_values()
            .flatten()
            .map(|item| (None, Some(item))),
    );
    pairs
}

fn side(meta: Option<&Metadata>) -> Side {
    let Some(meta) = meta else {
        return Side {
            kind: ItemKind::Other,
            stat: None,
            online_only: false,
        };
    };
    let stat = fsops::stat_of(meta);
    Side {
        kind: match stat.kind {
            Kind::File => ItemKind::File,
            Kind::Dir => ItemKind::Folder,
            Kind::Link => ItemKind::Link,
            Kind::Other => ItemKind::Other,
        },
        stat: (stat.kind == Kind::File).then_some(SourceStat {
            size: stat.size,
            mtime_ns: stat.mtime_ns,
        }),
        online_only: listing::is_cloud_only(meta),
    }
}

/// None when it was stopped.
fn likeness(
    a: &Side,
    b: &Side,
    left: &Path,
    right: &Path,
    contents: bool,
    cancel: &Cancel,
    tally: &Compared,
) -> io::Result<Option<Likeness>> {
    if a.kind != b.kind {
        return Ok(Some(Likeness::Clash));
    }
    let (Some(x), Some(y)) = (a.stat, b.stat) else {
        if a.kind != ItemKind::Link {
            return Ok(Some(Likeness::Unknown));
        }
        let same = std::fs::read_link(left)? == std::fs::read_link(right)?;
        return Ok(Some(if same {
            Likeness::Same
        } else {
            Likeness::Different
        }));
    };
    let later = x.mtime_ns.zip(y.mtime_ns).map(|(x, y)| x - y);
    let same_time = later.is_some_and(|by| by.abs() <= SLACK_NS);
    if x.size == y.size {
        if contents {
            if a.online_only || b.online_only {
                return Ok(Some(Likeness::Unknown));
            }
            match same_contents(left, right, cancel, tally)? {
                None => return Ok(None),
                Some(true) => return Ok(Some(Likeness::Same)),
                Some(false) => {}
            }
        } else if same_time {
            return Ok(Some(Likeness::Same));
        }
    }
    Ok(Some(match later {
        Some(by) if by > SLACK_NS => Likeness::LeftNewer,
        Some(by) if by < -SLACK_NS => Likeness::RightNewer,
        _ => Likeness::Different,
    }))
}

fn same_contents(
    left: &Path,
    right: &Path,
    cancel: &Cancel,
    tally: &Compared,
) -> io::Result<Option<bool>> {
    let (mut left, mut right) = (File::open(left)?, File::open(right)?);
    let (mut a, mut b) = (Vec::new(), Vec::new());
    loop {
        if cancel.stops() {
            return Ok(None);
        }
        a.clear();
        b.clear();
        let n = (&mut left).take(CHUNK as u64).read_to_end(&mut a)?;
        (&mut right).take(CHUNK as u64).read_to_end(&mut b)?;
        tally.bytes.fetch_add(n as u64, Relaxed);
        if a != b {
            return Ok(Some(false));
        }
        if n == 0 {
            return Ok(Some(true));
        }
    }
}
