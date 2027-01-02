use crate::archive::{self, Archive};
use crate::cancel::Cancel;
use crate::error::CoreError;
use crate::fsops::{self, Fail, Kind, Stat};
use crate::journal::{Action, DoneOp, Inverse, Journal, NewOp, OpenOp};
use crate::paths;
use crate::policy::{self, Planned};
use crate::trashbin::{OsTrash, TrashBin, TrashCache};
use crate::types::*;
use std::collections::{HashMap, HashSet};
use std::fs::File;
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
    lock_file: PathBuf,
}

/// Two seconds: FAT-family volumes round the time they store.
const SLACK_NS: i64 = 2_000_000_000;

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

    fn stopped(fail: Fail, path: &Path) -> Self {
        match fail {
            Fail::Cancelled => Self::skipped("cancelled", path.display()),
            Fail::Error(message) => Self::failed(message),
        }
    }
}

/// What an operation that was cut off has left behind.
enum Trace {
    Nothing,
    Done,
    Incomplete,
    /// Neither the source nor the target is there.
    Lost,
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
            lock_file: data_dir.join("running.lock"),
        })
    }

    fn running(&self) -> std::sync::MutexGuard<'_, HashSet<String>> {
        self.running.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn validate(&self, plan: &Plan) -> PlanReport {
        policy::analyze(plan).report
    }

    /// Validates a new plan and notes in it what its source files look like now. Later checks compare
    /// against that, so a file that changes while the person looks at the plan is left alone.
    pub fn prepare(&self, plan: &mut Plan) -> PlanReport {
        let analysis = policy::analyze(plan);
        for (op, planned) in plan.operations.iter_mut().zip(&analysis.ops) {
            // A plan with violations has not been replayed, so it only knows the source.
            let file = planned.backing.as_deref().or(planned.source.as_deref());
            op.source_stat = op.source_stat.or_else(|| SourceStat::of(file?));
        }
        analysis.report
    }

    /// Held while files are changed, so that no other window of the app takes the batch for an
    /// interrupted one. None if the filesystem has no locks; then `recover` does nothing either.
    fn mark_running(&self) -> Option<File> {
        let file = self.open_lock()?;
        file.lock_shared().ok()?;
        Some(file)
    }

    fn open_lock(&self) -> Option<File> {
        let mut options = File::options();
        options.create(true).truncate(false).read(true).write(true);
        options.open(&self.lock_file).ok()
    }

    /// Finds the batches that were cut off because the app ended, and works out how far they got.
    /// Call it at startup. It changes the journal only; what happens to the files is up to the person:
    /// [`Engine::resume_plan`], [`Engine::undo`] or [`Engine::dismiss`].
    pub fn recover(&self) -> Result<Vec<Interrupted>, CoreError> {
        let Some(lock) = self.open_lock().filter(|file| file.try_lock().is_ok()) else {
            return Ok(Vec::new());
        };
        for batch in self.journal.unfinished()? {
            if let Some(op) = self
                .journal
                .open_ops(&batch)?
                .into_iter()
                .find(|o| o.running)
            {
                self.settle(&batch, op)?;
            }
            let open = !self.journal.open_ops(&batch)?.is_empty();
            self.journal.finish_interrupted(&batch, open)?;
        }
        self.journal.reopen_undo()?;
        drop(lock);

        let mut found = Vec::new();
        for (batch, undoing) in self.journal.interrupted()? {
            let open = self.journal.open_ops(&batch.batch_id)?;
            let incomplete = open.iter().find(|o| o.inverse.is_some());
            found.push(Interrupted {
                undoing,
                remaining: if undoing {
                    batch.undoable_count
                } else {
                    open.len()
                },
                incomplete: incomplete.and_then(|o| o.op.target.clone()),
                batch,
            });
        }
        Ok(found)
    }

    fn settle(&self, batch: &str, open: OpenOp) -> Result<(), CoreError> {
        let source = open.op.source.as_deref().map(Path::new);
        let target = open.op.target.as_deref().map(Path::new);
        let seq = open.seq;
        match trace(&open.op, source, target) {
            Trace::Nothing => self.journal.reset_op(batch, seq),
            Trace::Done => {
                let inverse = open.inverse.filter(|inverse| {
                    inverse.action != Action::RestoreFromTrash || self.trash.can_restore()
                });
                self.journal
                    .finish_op(batch, seq, OpStatus::Done, None, inverse.as_ref())
            }
            Trace::Incomplete => {
                let target = target.unwrap_or(Path::new(""));
                let inverse = Inverse {
                    action: Action::TrashIncomplete,
                    created_dirs: open.inverse.map(|i| i.created_dirs).unwrap_or_default(),
                    trashed_at: None,
                    found: fsops::measure(target).ok(),
                };
                let message = format!("incomplete: {}", target.display());
                self.journal
                    .finish_op(batch, seq, OpStatus::Failed, Some(&message), Some(&inverse))
            }
            Trace::Lost => {
                let message = format!(
                    "source_missing: {}",
                    source.unwrap_or(Path::new("")).display()
                );
                self.journal
                    .finish_op(batch, seq, OpStatus::Failed, Some(&message), None)
            }
        }
    }

    /// What an interrupted batch has left to do, as a new plan that needs approval like any other. An
    /// incomplete copy goes to the trash before it is made again.
    pub fn resume_plan(&self, batch_id: &str) -> Result<Plan, CoreError> {
        let mut plan = self.journal.plan_frame(batch_id)?;
        for OpenOp { op, inverse, .. } in self.journal.open_ops(batch_id)? {
            if inverse.is_some()
                && op
                    .target
                    .as_deref()
                    .is_some_and(|t| fsops::occupied(Path::new(t)))
            {
                plan.operations.push(Operation {
                    id: format!("{}-incomplete", op.id),
                    kind: OpKind::Trash,
                    source: op.target.clone(),
                    target: None,
                    reason: None,
                    source_stat: None,
                    items: Vec::new(),
                });
            }
            plan.operations.push(op);
        }
        Ok(plan)
    }

    /// Leaves an interrupted batch as it is. It stays in the history.
    pub fn dismiss(&self, batch_id: &str) -> Result<(), CoreError> {
        self.journal.dismiss(batch_id)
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
        self.execute_until(plan, &Cancel::default(), on_progress)
    }

    /// Stops as soon as `cancel` asks for it, also in the middle of a file. The operations that are
    /// left are skipped as "cancelled"; the finished ones stay and can be undone.
    pub fn execute_until(
        &self,
        plan: &Plan,
        cancel: &Cancel,
        on_progress: &mut dyn FnMut(Progress),
    ) -> Result<BatchResult, CoreError> {
        let analysis = policy::analyze(plan);
        if !analysis.report.violations.is_empty() {
            return Err(CoreError::PolicyViolation(analysis.report.violations));
        }
        let snapshot: Vec<Option<Stat>> = analysis
            .ops
            .iter()
            .zip(&plan.operations)
            .map(|(p, op)| {
                let now = || p.backing.as_deref().and_then(|path| fsops::stat(path).ok());
                op.source_stat.map(Stat::from).or_else(now)
            })
            .collect();

        let now_ms = unix_time().as_millis() as i64;
        let batch_id = new_batch_id(now_ms);
        let _mark = self.mark_running();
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
        // Many items may come from one archive; its table of contents is read once.
        let mut opened: Option<Archive> = None;
        // What was trashed by this batch, and when.
        let mut trashed: HashMap<PathBuf, (usize, Option<i64>)> = HashMap::new();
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
                None if cancel.stops() => {
                    let path = current.map(|p| p.display().to_string());
                    Outcome::skipped("cancelled", path.unwrap_or_default())
                }
                None => {
                    let start = |inverse: &Inverse| self.journal.start_op(&batch_id, i, inverse);
                    self.run(op, planned, snapshot[i], cancel, &mut opened, &start)
                }
            };
            if let (OpKind::Trash, OpStatus::Done, Some(path)) =
                (op.kind, outcome.status, &planned.source)
            {
                let at = outcome.inverse.as_ref().and_then(|i| i.trashed_at);
                trashed.insert(paths::key(path), (i, at));
            }
            let replaced = (planned.target.as_ref())
                .and_then(|path| Some((path, trashed.remove(&paths::key(path))?)));
            if let Some((path, (earlier, at))) = replaced {
                match (outcome.status, at) {
                    // Taking back only the new item would leave nothing in its place.
                    (OpStatus::Done, None) => outcome.inverse = None,
                    (OpStatus::Done, _) => {}
                    (_, Some(at)) if !fsops::occupied(path) => {
                        // Nothing took its place, so it goes back.
                        if self.trash.restore(path, at, &mut None).is_ok() {
                            let message = format!("not_replaced: {}", path.display());
                            let result: &mut OpResult = &mut results[earlier];
                            result.status = OpStatus::Skipped;
                            result.message = Some(message.clone());
                            // If this fails, undo finds the item in its place and leaves it alone.
                            let _ = self.journal.finish_op(
                                &batch_id,
                                earlier,
                                OpStatus::Skipped,
                                Some(&message),
                                None,
                            );
                        }
                    }
                    _ => {}
                }
            }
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

    /// `start` is called right before files change.
    fn run(
        &self,
        op: &Operation,
        planned: &Planned,
        before: Option<Stat>,
        cancel: &Cancel,
        opened: &mut Option<Archive>,
        start: &dyn Fn(&Inverse) -> Result<(), CoreError>,
    ) -> Outcome {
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

        let parents = planned.target.as_deref().map(fsops::missing_parents);
        let inverse = Inverse {
            action: match op.kind {
                OpKind::Mkdir => Action::RemoveDir,
                OpKind::Copy | OpKind::Extract | OpKind::Pack => Action::TrashCopy,
                OpKind::Move | OpKind::Rename => Action::MoveBack,
                OpKind::Trash => Action::RestoreFromTrash,
            },
            created_dirs: parents.unwrap_or_default(),
            trashed_at: (op.kind == OpKind::Trash).then(|| unix_time().as_secs() as i64),
            found: None,
        };
        if let Err(e) = start(&inverse) {
            return Outcome::skipped("journal_unavailable", e);
        }
        if let Err(e) = fsops::create_dirs(&inverse.created_dirs) {
            return Outcome::failed(format!("parent folder could not be created: {e}"));
        }
        let outcome = self.apply(op, planned, &inverse, cancel, opened);
        if outcome.inverse.is_none() {
            fsops::remove_empty_dirs(&inverse.created_dirs);
        }
        outcome
    }

    fn apply(
        &self,
        op: &Operation,
        planned: &Planned,
        inverse: &Inverse,
        cancel: &Cancel,
        opened: &mut Option<Archive>,
    ) -> Outcome {
        let done = || Outcome::done(Some(inverse.clone()));
        match (
            op.kind,
            planned.source.as_deref(),
            planned.target.as_deref(),
        ) {
            (OpKind::Mkdir, _, Some(target)) => match std::fs::create_dir(target) {
                Ok(()) => done(),
                Err(e) => Outcome::failed(e),
            },
            (OpKind::Rename, Some(source), Some(target)) => {
                match fsops::rename_noreplace(source, target) {
                    Ok(()) => done(),
                    Err(e) => Outcome::failed(e),
                }
            }
            (OpKind::Move, Some(source), Some(target)) => {
                match fsops::move_item(&*self.trash, source, target, cancel) {
                    Ok(()) => done(),
                    Err(e) => Outcome::stopped(e, source),
                }
            }
            (OpKind::Copy, Some(source), Some(target)) => {
                match fsops::copy_tree(source, target, cancel) {
                    Ok(copied) => match copied.skipped.as_slice() {
                        [] => done(),
                        [(link, why), ..] if link == source => Outcome::skipped(
                            "link_not_copied",
                            format!("{}: {why}", link.display()),
                        ),
                        links @ [(link, why), ..] => Outcome {
                            message: Some(format!(
                                "links_not_copied: {} link(s), first {}: {why}",
                                links.len(),
                                link.display()
                            )),
                            ..done()
                        },
                    },
                    Err(e) => Outcome::stopped(e, source),
                }
            }
            (OpKind::Extract, Some(source), Some(target)) => {
                let inner = op.items.first().map(String::as_str).unwrap_or_default();
                if !opened.as_ref().is_some_and(|a| a.is(source)) {
                    match Archive::open(source) {
                        Ok(archive) => *opened = Some(archive),
                        Err(e) => return Outcome::failed(e),
                    }
                }
                let Some(archive) = opened else {
                    return Outcome::failed("no archive");
                };
                if !archive.has(inner) {
                    let inside = format!("{} / {inner}", source.display());
                    return Outcome::skipped("source_missing", inside);
                }
                made(
                    archive.extract(inner, target, cancel),
                    source,
                    target,
                    inverse,
                )
            }
            (OpKind::Pack, Some(source), Some(target)) => {
                let missing = op.items.iter().map(|name| source.join(name));
                if let Some(path) = missing.into_iter().find(|p| !fsops::occupied(p)) {
                    return Outcome::skipped("source_missing", path.display());
                }
                let packed = archive::pack(source, &op.items, target, cancel);
                made(packed, source, target, inverse)
            }
            (OpKind::Trash, Some(source), _) => match self.trash.trash(source) {
                Ok(()) if self.trash.can_restore() => done(),
                Ok(()) => Outcome::done(None),
                Err(e) => Outcome::failed(e),
            },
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
        self.undo_until(batch_id, &Cancel::default(), on_progress)
    }

    /// Like [`Engine::undo`]. What is left when `cancel` stops it can be undone later.
    pub fn undo_until(
        &self,
        batch_id: &str,
        cancel: &Cancel,
        on_progress: &mut dyn FnMut(Progress),
    ) -> Result<BatchResult, CoreError> {
        if self.running().contains(batch_id) {
            return Err(CoreError::BatchRunning(batch_id.into()));
        }
        let _mark = self.mark_running();
        self.journal.claim_undo(batch_id)?;
        let ops = self.journal.done_ops(batch_id)?;

        let total = ops.len();
        let mut results = Vec::with_capacity(total);
        let mut cache: TrashCache = None;
        let action = |op: &DoneOp| op.inverse.as_ref().map(|i| i.action);
        let has = |wanted| ops.iter().any(|op| action(op) == Some(wanted));
        if has(Action::TrashCopy) && has(Action::RestoreFromTrash) {
            self.trash.note(&mut cache);
        }
        for (i, op) in ops.iter().enumerate() {
            let current = op.target.as_ref().or(op.source.as_ref());
            on_progress(Progress {
                batch_id: batch_id.into(),
                done: i,
                total,
                current: current.map(|p| p.to_string_lossy().into_owned()),
            });
            if cancel.stops() {
                let path = current.map(|p| p.display().to_string());
                let outcome = Outcome::skipped("cancelled", path.unwrap_or_default());
                results.push(OpResult {
                    op_id: op.op_id.clone(),
                    status: outcome.status,
                    message: outcome.message,
                });
                continue;
            }
            let outcome = self.take_back(op, &mut cache, cancel);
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
        let retry = results.iter().any(OpResult::cancelled)
            || !results.iter().any(|r| r.status == OpStatus::Done);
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

    fn take_back(&self, op: &DoneOp, cache: &mut TrashCache, cancel: &Cancel) -> Outcome {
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
                match fsops::move_item(&*self.trash, current, original, cancel) {
                    Err(fail) => return Outcome::stopped(fail, current),
                    Ok(()) => Ok(()),
                }
            }
            (Action::TrashCopy, _, Some(copy)) => {
                if !fsops::occupied(copy) {
                    return Outcome::skipped("source_missing", copy.display());
                }
                if let Some(found) = inverse.found {
                    if fsops::measure(copy).ok() != Some(found) {
                        return Outcome::skipped("changed", copy.display());
                    }
                    return match self.trash.trash(copy) {
                        Ok(()) => {
                            fsops::remove_empty_dirs(&inverse.created_dirs);
                            Outcome::done(None)
                        }
                        Err(e) => Outcome::failed(e),
                    };
                }
                // A file copy keeps the source's size and mtime. If either differs, somebody has
                // worked on the copy since, and taking it back would throw that work away.
                if let (Some((size, mtime)), Ok(now)) = (op.source_stat, fsops::stat(copy)) {
                    let edited = now.kind == Kind::File
                        && (now.size != size
                            || now.mtime_ns.is_none_or(|m| (m - mtime).abs() > SLACK_NS));
                    if edited {
                        return Outcome::skipped("changed", copy.display());
                    }
                }
                self.trash.trash(copy)
            }
            (Action::TrashIncomplete, _, Some(copy)) => {
                if !fsops::occupied(copy) {
                    return Outcome::skipped("source_missing", copy.display());
                }
                // Somebody may have finished the copy by hand.
                if inverse.found.is_none() || fsops::measure(copy).ok() != inverse.found {
                    return Outcome::skipped("changed", copy.display());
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

/// What came out of an archive or went into one. It has no single source to compare with later, so what
/// is there now is noted.
fn made(
    result: Result<fsops::Copied, Fail>,
    source: &Path,
    target: &Path,
    inverse: &Inverse,
) -> Outcome {
    let made = match result {
        Ok(made) => made,
        Err(fail) => return Outcome::stopped(fail, source),
    };
    let message = made.skipped.first().map(|(path, why)| {
        let n = made.skipped.len();
        format!("left_out: {n}, {}: {why}", path.display())
    });
    if !fsops::occupied(target) {
        // The only item was left out.
        return Outcome {
            status: OpStatus::Skipped,
            message,
            inverse: None,
        };
    }
    Outcome {
        message,
        ..Outcome::done(Some(Inverse {
            found: fsops::measure(target).ok(),
            ..inverse.clone()
        }))
    }
}

/// Looks at the files to find out how far an operation got. When it started, nothing was at the
/// target.
fn trace(op: &Operation, source: Option<&Path>, target: Option<&Path>) -> Trace {
    let there = |path: Option<&Path>| path.is_some_and(fsops::occupied);
    match op.kind {
        OpKind::Mkdir if there(target) => Trace::Done,
        OpKind::Mkdir => Trace::Nothing,
        OpKind::Trash if there(source) => Trace::Nothing,
        OpKind::Trash => Trace::Done,
        // Nothing tells a finished one from an unfinished one.
        OpKind::Extract | OpKind::Pack if there(target) => Trace::Incomplete,
        OpKind::Extract | OpKind::Pack => Trace::Nothing,
        OpKind::Copy => match target.and_then(|t| fsops::stat(t).ok()) {
            None => Trace::Nothing,
            Some(copy) if copy.kind == Kind::Link => Trace::Done,
            // The time is set last, so a file that has the right one is complete.
            Some(copy)
                if copy.kind == Kind::File
                    && op.source_stat.is_some_and(|source| {
                        source.size == copy.size
                            && source
                                .mtime_ns
                                .zip(copy.mtime_ns)
                                .is_some_and(|(a, b)| (a - b).abs() <= SLACK_NS)
                    }) =>
            {
                Trace::Done
            }
            Some(_) => Trace::Incomplete,
        },
        OpKind::Move | OpKind::Rename => {
            let (Some(from), Some(to)) = (source, target) else {
                return Trace::Nothing;
            };
            // Both names find the item, so look at how it is spelled.
            if policy::is_case_only_rename(from, to) {
                let spelled = to.parent().and_then(|dir| std::fs::read_dir(dir).ok());
                let done = spelled
                    .into_iter()
                    .flatten()
                    .flatten()
                    .any(|item| Some(item.file_name().as_os_str()) == to.file_name());
                return if done { Trace::Done } else { Trace::Nothing };
            }
            match (fsops::occupied(from), fsops::occupied(to)) {
                (false, true) => Trace::Done,
                (false, false) => Trace::Lost,
                (true, true) if op.kind == OpKind::Move && !paths::same_volume(from, to) => {
                    Trace::Incomplete
                }
                // On one volume a move is a single step, so what is at the target is not ours.
                (true, _) => Trace::Nothing,
            }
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
