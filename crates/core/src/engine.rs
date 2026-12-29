use crate::error::CoreError;
use crate::fsops::{self, Kind, Stat};
use crate::journal::{Action, DoneOp, Inverse, Journal, NewOp};
use crate::paths;
use crate::policy::{self, Planned};
use crate::trashbin::{OsTrash, TrashBin, TrashCache};
use crate::types::*;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

/// Validates, executes, journals and undoes plans. Share it in an `Arc`; the journal is only locked
/// for single statements, so `history` stays responsive while a batch runs.
pub struct Engine {
    journal: Journal,
    trash: Box<dyn TrashBin>,
    running: Mutex<HashSet<String>>,
}

struct Outcome {
    status: OpStatus,
    message: Option<String>,
    inverse: Option<Inverse>,
}

impl Outcome {
    fn done(inverse: Option<Inverse>) -> Self {
        Self {
            status: OpStatus::Done,
            message: None,
            inverse,
        }
    }

    fn skipped(code: &str, detail: impl std::fmt::Display) -> Self {
        Self {
            status: OpStatus::Skipped,
            message: Some(format!("{code}: {detail}")),
            inverse: None,
        }
    }

    fn failed(message: impl std::fmt::Display) -> Self {
        Self {
            status: OpStatus::Failed,
            message: Some(message.to_string()),
            inverse: None,
        }
    }
}

/// Removes the batch from the running set even if a progress callback panics.
struct Running<'a>(&'a Engine, &'a str);

impl Drop for Running<'_> {
    fn drop(&mut self) {
        self.0.running().remove(self.1);
    }
}

impl Engine {
    pub fn open(data_dir: &Path) -> Result<Engine, CoreError> {
        Self::open_with(data_dir, Box::new(OsTrash))
    }

    pub(crate) fn open_with(
        data_dir: &Path,
        trash: Box<dyn TrashBin>,
    ) -> Result<Engine, CoreError> {
        std::fs::create_dir_all(data_dir).map_err(|e| CoreError::io(data_dir, e))?;
        let journal = Journal::open(&data_dir.join("journal.db"))?;
        Ok(Engine {
            journal,
            trash,
            running: Mutex::default(),
        })
    }

    fn running(&self) -> std::sync::MutexGuard<'_, HashSet<String>> {
        self.running.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn validate(&self, plan: &Plan) -> PlanReport {
        policy::analyze(plan).report
    }

    pub fn history(&self, limit: usize) -> Result<Vec<BatchSummary>, CoreError> {
        self.journal.history(limit)
    }

    /// Progress is reported before each operation (`done` = operations finished so far) and once at
    /// the end with `current: None`.
    pub fn execute(
        &self,
        plan: &Plan,
        on_progress: &mut dyn FnMut(Progress),
    ) -> Result<BatchResult, CoreError> {
        let analysis = policy::analyze(plan);
        if !analysis.report.violations.is_empty() {
            return Err(CoreError::PolicyViolation(analysis.report.violations));
        }
        let snapshot: Vec<Option<Stat>> = analysis
            .ops
            .iter()
            .map(|p| p.backing.as_deref().and_then(|path| fsops::stat(path).ok()))
            .collect();

        let now_ms = unix_time().as_millis() as i64;
        let batch_id = new_batch_id(now_ms);
        self.running().insert(batch_id.clone());
        let _running = Running(self, &batch_id);
        let rows: Vec<NewOp> = plan
            .operations
            .iter()
            .zip(&analysis.ops)
            .zip(&snapshot)
            .map(|((op, p), stat)| NewOp {
                op,
                source: p.source.as_deref(),
                target: p.target.as_deref(),
                stat: *stat,
            })
            .collect();
        self.journal
            .begin(&batch_id, now_ms, plan, analysis.report.risk, &rows)?;

        let total = plan.operations.len();
        let mut results = Vec::with_capacity(total);
        let mut undoable = false;
        let mut journal_error: Option<String> = None;
        for (i, (op, planned)) in plan.operations.iter().zip(&analysis.ops).enumerate() {
            let current = planned.source.as_ref().or(planned.target.as_ref());
            on_progress(Progress {
                batch_id: batch_id.clone(),
                done: i,
                total,
                current: current.map(|p| p.to_string_lossy().into_owned()),
            });
            // Without a journal nothing could be undone, so stop changing files.
            let mut outcome = match &journal_error {
                Some(error) => Outcome::skipped("journal_unavailable", error),
                None => self.run(op, planned, snapshot[i]),
            };
            if journal_error.is_none() {
                let (status, message) = (outcome.status, outcome.message.as_deref());
                match self.journal.finish_op(
                    &batch_id,
                    i,
                    status,
                    message,
                    outcome.inverse.as_ref(),
                ) {
                    Ok(()) => undoable |= outcome.inverse.is_some(),
                    Err(e) => {
                        outcome.message = Some(format!("journal_unavailable: {e}"));
                        journal_error = Some(e.to_string());
                    }
                }
            }
            results.push(OpResult {
                op_id: op.id.clone(),
                status: outcome.status,
                message: outcome.message,
            });
        }
        // The files are already changed: a failure to set this flag must not hide the results.
        let _ = self.journal.finish_batch(&batch_id);
        on_progress(Progress {
            batch_id: batch_id.clone(),
            done: total,
            total,
            current: None,
        });
        Ok(BatchResult {
            batch_id: batch_id.clone(),
            results,
            undoable,
        })
    }

    fn run(&self, op: &Operation, planned: &Planned, before: Option<Stat>) -> Outcome {
        if let Some(conflict) = &planned.conflict {
            return Outcome::skipped(&conflict.code, &conflict.message);
        }
        // An earlier operation or another program may have put a link in the way since validation.
        // Requiring the exact validated location also keeps the scope check valid.
        for (path, resolve) in [
            (
                &planned.source,
                policy::resolve_source as fn(&Path) -> Result<PathBuf, String>,
            ),
            (&planned.target, policy::resolve_target),
        ] {
            let Some(path) = path else { continue };
            match resolve(path) {
                Ok(now) if paths::same(&now, path) => {}
                Ok(now) => {
                    return Outcome::skipped(
                        "changed",
                        format!("{} now leads to {}", path.display(), now.display()),
                    );
                }
                Err(e) => return Outcome::skipped("unreachable", e),
            }
        }
        if let Some(source) = &planned.source {
            let now = match fsops::stat(source) {
                Ok(stat) => stat,
                Err(_) => return Outcome::skipped("source_missing", source.display()),
            };
            if before.is_some_and(|before| before != now) {
                return Outcome::skipped("changed", source.display());
            }
        }
        let case_only = planned
            .source
            .as_ref()
            .zip(planned.target.as_ref())
            .is_some_and(|(source, target)| policy::is_case_only_rename(source, target));
        if let Some(target) = planned
            .target
            .as_ref()
            .filter(|t| !case_only && fsops::occupied(t))
        {
            return Outcome::skipped("target_exists", target.display());
        }

        let created_dirs = match planned
            .target
            .as_deref()
            .map(fsops::create_parents)
            .transpose()
        {
            Ok(dirs) => dirs.unwrap_or_default(),
            Err(e) => return Outcome::failed(format!("parent folder could not be created: {e}")),
        };
        let mut outcome = self.apply(op.kind, planned);
        match &mut outcome.inverse {
            Some(inverse) => inverse.created_dirs = created_dirs,
            None => fsops::remove_empty_dirs(&created_dirs),
        }
        outcome
    }

    fn apply(&self, kind: OpKind, planned: &Planned) -> Outcome {
        let inverse = |action, trashed_at| {
            Some(Inverse {
                action,
                created_dirs: Vec::new(),
                trashed_at,
            })
        };
        match (kind, planned.source.as_deref(), planned.target.as_deref()) {
            (OpKind::Mkdir, _, Some(target)) => match std::fs::create_dir(target) {
                Ok(()) => Outcome::done(inverse(Action::RemoveDir, None)),
                Err(e) => Outcome::failed(e),
            },
            (OpKind::Rename, Some(source), Some(target)) => {
                match fsops::rename_noreplace(source, target) {
                    Ok(()) => Outcome::done(inverse(Action::MoveBack, None)),
                    Err(e) => Outcome::failed(e),
                }
            }
            (OpKind::Move, Some(source), Some(target)) => {
                match fsops::move_item(&*self.trash, source, target) {
                    Ok(()) => Outcome::done(inverse(Action::MoveBack, None)),
                    Err(e) => Outcome::failed(e),
                }
            }
            (OpKind::Copy, Some(source), Some(target)) => match fsops::copy_tree(source, target) {
                Ok(copied) => match copied.skipped_links.as_slice() {
                    [] => Outcome::done(inverse(Action::TrashCopy, None)),
                    [(link, why), ..] if link == source => {
                        Outcome::skipped("link_not_copied", format!("{}: {why}", link.display()))
                    }
                    links @ [(link, why), ..] => Outcome {
                        message: Some(format!(
                            "links_not_copied: {} link(s), first {}: {why}",
                            links.len(),
                            link.display()
                        )),
                        ..Outcome::done(inverse(Action::TrashCopy, None))
                    },
                },
                Err(e) => Outcome::failed(e),
            },
            (OpKind::Trash, Some(source), _) => {
                let now = unix_time().as_secs() as i64;
                match self.trash.trash(source) {
                    Ok(()) if self.trash.can_restore() => {
                        Outcome::done(inverse(Action::RestoreFromTrash, Some(now)))
                    }
                    Ok(()) => Outcome::done(None),
                    Err(e) => Outcome::failed(e),
                }
            }
            _ => Outcome::failed("operation is missing a path"),
        }
    }

    /// Takes the finished operations back, last one first. If not a single one could be taken back the
    /// batch stays undoable, so that the person can fix the cause and retry.
    pub fn undo(
        &self,
        batch_id: &str,
        on_progress: &mut dyn FnMut(Progress),
    ) -> Result<BatchResult, CoreError> {
        if self.running().contains(batch_id) {
            return Err(CoreError::BatchRunning(batch_id.into()));
        }
        let ops = self.journal.done_ops(batch_id)?;
        self.journal.claim_undo(batch_id)?;

        let total = ops.len();
        let mut results = Vec::with_capacity(total);
        let mut cache: TrashCache = None;
        for (i, op) in ops.iter().enumerate() {
            let current = op.target.as_ref().or(op.source.as_ref());
            on_progress(Progress {
                batch_id: batch_id.into(),
                done: i,
                total,
                current: current.map(|p| p.to_string_lossy().into_owned()),
            });
            let outcome = self.take_back(op, &mut cache);
            // Best effort: the claim above already guarantees that nothing is undone twice.
            let _ = self.journal.finish_undo_op(
                batch_id,
                op.seq,
                outcome.status,
                outcome.message.as_deref(),
            );
            results.push(OpResult {
                op_id: op.op_id.clone(),
                status: outcome.status,
                message: outcome.message,
            });
        }
        let retry = !results.iter().any(|r| r.status == OpStatus::Done);
        if retry {
            self.journal.release_undo(batch_id)?;
        }
        on_progress(Progress {
            batch_id: batch_id.into(),
            done: total,
            total,
            current: None,
        });
        Ok(BatchResult {
            batch_id: batch_id.into(),
            results,
            undoable: retry,
        })
    }

    fn take_back(&self, op: &DoneOp, cache: &mut TrashCache) -> Outcome {
        let Some(inverse) = &op.inverse else {
            return Outcome::skipped("not_restorable", "not restorable on this platform");
        };
        for path in [&op.source, &op.target].into_iter().flatten() {
            if policy::resolve_target(path).is_ok_and(|now| !paths::same(&now, path)) {
                return Outcome::skipped(
                    "changed",
                    format!("{} now leads elsewhere", path.display()),
                );
            }
        }
        let result = match (inverse.action, op.source.as_deref(), op.target.as_deref()) {
            (Action::MoveBack, Some(original), Some(current)) => {
                if !fsops::occupied(current) {
                    return Outcome::skipped("source_missing", current.display());
                }
                if fsops::occupied(original) && !policy::is_case_only_rename(current, original) {
                    return Outcome::skipped("target_exists", original.display());
                }
                if original.parent().is_some_and(|parent| !parent.is_dir()) {
                    return Outcome::skipped("parent_missing", original.display());
                }
                fsops::move_item(&*self.trash, current, original)
            }
            (Action::TrashCopy, _, Some(copy)) => {
                if !fsops::occupied(copy) {
                    return Outcome::skipped("source_missing", copy.display());
                }
                // A file copy keeps the source's size and mtime. If either differs, somebody has
                // worked on the copy since, and taking it back would throw that work away.
                if let (Some((size, mtime)), Ok(now)) = (op.source_stat, fsops::stat(copy)) {
                    // Two seconds: FAT-family volumes round the time they store.
                    const SLACK_NS: i64 = 2_000_000_000;
                    let edited = now.kind == Kind::File
                        && (now.size != size
                            || now.mtime_ns.is_none_or(|m| (m - mtime).abs() > SLACK_NS));
                    if edited {
                        return Outcome::skipped("changed", copy.display());
                    }
                }
                self.trash.trash(copy)
            }
            (Action::RemoveDir, _, Some(dir)) => match fsops::stat(dir) {
                Err(_) => return Outcome::skipped("source_missing", dir.display()),
                Ok(stat) if stat.kind != Kind::Dir => {
                    return Outcome::skipped("changed", dir.display());
                }
                Ok(_) => match std::fs::remove_dir(dir) {
                    Err(e) if e.kind() == std::io::ErrorKind::DirectoryNotEmpty => {
                        return Outcome::skipped("not_empty", dir.display());
                    }
                    other => other.map_err(|e| e.to_string()),
                },
            },
            (Action::RestoreFromTrash, Some(original), _) => {
                if fsops::occupied(original) {
                    return Outcome::skipped("target_exists", original.display());
                }
                if original.parent().is_some_and(|parent| !parent.is_dir()) {
                    return Outcome::skipped("parent_missing", original.display());
                }
                self.trash
                    .restore(original, inverse.trashed_at.unwrap_or(0), cache)
            }
            _ => Err("the journal entry is incomplete".into()),
        };
        match result {
            Ok(()) => {
                fsops::remove_empty_dirs(&inverse.created_dirs);
                Outcome::done(None)
            }
            Err(e) => Outcome::failed(e),
        }
    }
}

fn unix_time() -> std::time::Duration {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
}

fn new_batch_id(now_ms: i64) -> String {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    format!(
        "{now_ms:x}-{:x}-{:x}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}
