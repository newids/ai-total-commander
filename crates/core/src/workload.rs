//! How much there is to do, for the queue and its progress.
use crate::archive::Archive;
use crate::cancel::Cancel;
use crate::fsops::{self, Kind};
use crate::paths;
use crate::types::{OpKind, Operation, Plan};
use std::path::{Path, PathBuf};

/// Whether the content of files has to be copied. Everything else only changes folder entries and
/// does not burden a disk.
pub fn is_heavy(plan: &Plan) -> bool {
    plan.operations.iter().any(copies)
}

fn copies(op: &Operation) -> bool {
    match op.kind {
        OpKind::Copy | OpKind::Extract | OpKind::Pack => true,
        OpKind::Move => op
            .source
            .as_deref()
            .zip(op.target.as_deref())
            .is_some_and(|(from, to)| !paths::same_volume(Path::new(from), Path::new(to))),
        OpKind::Mkdir | OpKind::Rename | OpKind::Trash => false,
    }
}

/// The bytes that [`Cancel::bytes`] counts up to when the whole plan runs. What cannot be read
/// counts as nothing. None when `cancel` has asked to stop.
pub fn workload(plan: &Plan, cancel: &Cancel) -> Option<u64> {
    let mut total = 0;
    let mut archive: Option<Archive> = None;
    for op in plan.operations.iter().filter(|op| copies(op)) {
        let Some(source) = op.source.as_deref().map(Path::new) else {
            continue;
        };
        match op.kind {
            OpKind::Extract => {
                if !archive.as_ref().is_some_and(|a| a.is(source)) {
                    archive = Archive::open(source).ok();
                }
                let inner = op.items.first().map(String::as_str).unwrap_or_default();
                total += archive.as_ref().map_or(0, |a| a.weight(inner));
            }
            OpKind::Pack => {
                let items = op.items.iter().map(|name| source.join(name)).collect();
                total += size_of(items, cancel)?;
            }
            _ => total += size_of(vec![source.to_path_buf()], cancel)?,
        }
    }
    (!cancel.requested()).then_some(total)
}

fn size_of(mut rest: Vec<PathBuf>, cancel: &Cancel) -> Option<u64> {
    let mut total = 0;
    while let Some(path) = rest.pop() {
        if cancel.requested() {
            return None;
        }
        match fsops::stat(&path) {
            Ok(stat) if stat.kind == Kind::Dir => {
                let items = std::fs::read_dir(&path).into_iter().flatten().flatten();
                rest.extend(items.map(|item| item.path()));
            }
            Ok(stat) => total += stat.size,
            Err(_) => {}
        }
    }
    Some(total)
}
