//! SQLite journal. Rows are written before the filesystem is touched, so a crash leaves a readable
//! record: the operation that was in flight has the status "running", the ones after it "pending".
//! `Engine::recover` turns that into an answer about what happened.
use crate::error::CoreError;
use crate::fsops::{Measure, Stat};
use crate::types::*;
use rusqlite::{Connection, OptionalExtension, Row, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS batches (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    id TEXT NOT NULL UNIQUE,
    plan_id TEXT NOT NULL,
    created_ms INTEGER NOT NULL,
    origin TEXT NOT NULL,
    command TEXT,
    risk TEXT NOT NULL,
    finished INTEGER NOT NULL DEFAULT 0,
    undone INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS ops (
    batch_id TEXT NOT NULL REFERENCES batches(id),
    seq INTEGER NOT NULL,
    op_id TEXT NOT NULL,
    kind TEXT NOT NULL,
    source TEXT,
    target TEXT,
    status TEXT NOT NULL DEFAULT 'pending',
    message TEXT,
    inverse TEXT,
    size INTEGER,
    mtime_ns INTEGER,
    undo_status TEXT,
    undo_message TEXT,
    PRIMARY KEY (batch_id, seq)
) WITHOUT ROWID;
";

/// Columns of `batches` that came later. Looked up by name: an older version of the app that opens
/// the file resets its version number.
const ADDED: [(&str, &str); 2] = [
    // JSON array.
    ("scope_roots", "TEXT"),
    // One of the constants below, until the person has decided what to do.
    ("interrupted", "INTEGER NOT NULL DEFAULT 0"),
];
/// The same for `ops`.
const ADDED_TO_OPS: [(&str, &str); 1] = [
    // JSON array; only for operations on archives.
    ("items", "TEXT"),
];
const INTERRUPTED_RUN: i64 = 1;
const INTERRUPTED_UNDO: i64 = 2;

/// Operations that undo has to deal with. A failed one has an inverse if it left an incomplete copy.
const TO_UNDO: &str = "(status = 'done' OR (status = 'failed' AND inverse IS NOT NULL))
    AND undo_status IS NOT 'done'";
const UNDOABLE_COUNT: &str = "(SELECT COUNT(*) FROM ops WHERE batch_id = batches.id
    AND status IN ('done', 'failed') AND inverse IS NOT NULL AND undo_status IS NOT 'done')";

/// How to take a finished operation back.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Action {
    MoveBack,
    TrashCopy,
    RemoveDir,
    RestoreFromTrash,
    /// The app ended while it was copying.
    TrashIncomplete,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Inverse {
    pub action: Action,
    /// Parent folders created for this operation, outermost first.
    pub created_dirs: Vec<PathBuf>,
    /// Unix seconds, for finding the item in the trash.
    pub trashed_at: Option<i64>,
    /// The incomplete copy as it was found, or what an operation on an archive has made.
    #[serde(default)]
    pub found: Option<Measure>,
}

pub struct NewOp<'a> {
    pub op: &'a Operation,
    pub source: Option<&'a Path>,
    pub target: Option<&'a Path>,
    pub stat: Option<Stat>,
}

pub struct DoneOp {
    pub seq: i64,
    pub op_id: String,
    pub source: Option<PathBuf>,
    pub target: Option<PathBuf>,
    pub inverse: Option<Inverse>,
    /// Size and mtime of the source file when the operation was recorded; `None` for folders and links.
    pub source_stat: Option<(u64, i64)>,
}

/// An operation of an interrupted batch.
pub struct OpenOp {
    pub seq: usize,
    pub running: bool,
    pub op: Operation,
    pub inverse: Option<Inverse>,
}

pub struct Journal {
    db: Mutex<Connection>,
}

fn status_name(status: OpStatus) -> &'static str {
    match status {
        OpStatus::Done => "done",
        OpStatus::Skipped => "skipped",
        OpStatus::Failed => "failed",
    }
}

fn kind_name(kind: OpKind) -> &'static str {
    match kind {
        OpKind::Mkdir => "mkdir",
        OpKind::Copy => "copy",
        OpKind::Move => "move",
        OpKind::Rename => "rename",
        OpKind::Trash => "trash",
        OpKind::Extract => "extract",
        OpKind::Pack => "pack",
    }
}

fn risk_name(risk: Risk) -> &'static str {
    match risk {
        Risk::Low => "low",
        Risk::Medium => "medium",
        Risk::High => "high",
    }
}

fn origin_name(origin: Origin) -> &'static str {
    match origin {
        Origin::User => "user",
        Origin::Ai => "ai",
        Origin::Mcp => "mcp",
    }
}

fn read_origin(name: &str) -> Origin {
    match name {
        "user" => Origin::User,
        "mcp" => Origin::Mcp,
        _ => Origin::Ai,
    }
}

fn json(value: &impl Serialize) -> Result<String, CoreError> {
    serde_json::to_string(value)
        .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)).into())
}

/// What [`read_summary`] reads, in its order.
fn summary_columns() -> String {
    format!(
        "id, created_ms, origin, command, undone,
        (SELECT COUNT(*) FROM ops WHERE batch_id = batches.id),
        (SELECT COUNT(*) FROM ops WHERE batch_id = batches.id AND status = 'done'),
        (SELECT COUNT(*) FROM ops WHERE batch_id = batches.id AND status = 'failed'),
        {UNDOABLE_COUNT}"
    )
}

fn read_summary(row: &Row) -> rusqlite::Result<BatchSummary> {
    let count = |i| {
        row.get::<_, i64>(i)
            .map(|n| usize::try_from(n).unwrap_or(0))
    };
    let (undone, undoable_count) = (row.get(4)?, count(8)?);
    Ok(BatchSummary {
        batch_id: row.get(0)?,
        timestamp_ms: row.get(1)?,
        origin: read_origin(&row.get::<_, String>(2)?),
        command: row.get(3)?,
        undone,
        op_count: count(5)?,
        done_count: count(6)?,
        failed_count: count(7)?,
        undoable: !undone && undoable_count > 0,
        undoable_count,
    })
}

fn text(path: Option<&Path>) -> Option<String> {
    path.map(|p| p.to_string_lossy().into_owned())
}

impl Journal {
    pub fn open(file: &Path) -> Result<Self, CoreError> {
        let db = Connection::open(file)?;
        db.busy_timeout(std::time::Duration::from_secs(5))?;
        // WAL + NORMAL: every commit survives an application crash without an fsync per operation.
        db.pragma_update_and_check(None, "journal_mode", "WAL", |_| Ok(()))?;
        db.pragma_update(None, "synchronous", "NORMAL")?;
        let mut db = db;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute_batch(SCHEMA)?;
        let batches = ADDED.map(|column| ("batches", column));
        let ops = ADDED_TO_OPS.map(|column| ("ops", column));
        for (table, (name, kind)) in batches.into_iter().chain(ops) {
            let known: bool = tx.query_row(
                "SELECT COUNT(*) FROM pragma_table_info(?1) WHERE name = ?2",
                [table, name],
                |row| row.get(0),
            )?;
            if !known {
                tx.execute_batch(&format!("ALTER TABLE {table} ADD COLUMN {name} {kind}"))?;
            }
        }
        tx.pragma_update(None, "user_version", 2)?;
        tx.commit()?;
        Ok(Self { db: Mutex::new(db) })
    }

    fn db(&self) -> MutexGuard<'_, Connection> {
        self.db.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn begin(
        &self,
        id: &str,
        now_ms: i64,
        plan: &Plan,
        risk: Risk,
        ops: &[NewOp],
    ) -> Result<(), CoreError> {
        let mut db = self.db();
        let tx = db.transaction()?;
        tx.execute(
            "INSERT INTO batches (id, plan_id, created_ms, origin, command, risk, scope_roots)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                id,
                plan.id,
                now_ms,
                origin_name(plan.origin),
                plan.command,
                risk_name(risk),
                json(&plan.scope_roots)?
            ],
        )?;
        if let Some(interrupted) = &plan.resumes {
            tx.execute(
                "UPDATE batches SET interrupted = 0 WHERE id = ?1",
                [interrupted],
            )?;
        }
        {
            let mut insert = tx.prepare(
                "INSERT INTO ops (batch_id, seq, op_id, kind, source, target, size, mtime_ns, items)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            )?;
            for (seq, new) in ops.iter().enumerate() {
                insert.execute(params![
                    id,
                    seq as i64,
                    new.op.id,
                    kind_name(new.op.kind),
                    text(new.source),
                    text(new.target),
                    new.stat.map(|s| i64::try_from(s.size).unwrap_or(i64::MAX)),
                    new.stat.and_then(|s| s.mtime_ns),
                    (!new.op.items.is_empty())
                        .then(|| json(&new.op.items))
                        .transpose()?,
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Records that the operation is about to change files. `inverse` takes it back if it finishes.
    pub fn start_op(&self, batch: &str, seq: usize, inverse: &Inverse) -> Result<(), CoreError> {
        self.db()
            .prepare_cached(
                "UPDATE ops SET status = 'running', inverse = ?3 WHERE batch_id = ?1 AND seq = ?2",
            )?
            .execute(params![batch, seq as i64, json(inverse)?])?;
        Ok(())
    }

    pub fn finish_op(
        &self,
        batch: &str,
        seq: usize,
        status: OpStatus,
        message: Option<&str>,
        inverse: Option<&Inverse>,
    ) -> Result<(), CoreError> {
        let inverse = inverse.map(json).transpose()?;
        self.db()
            .prepare_cached("UPDATE ops SET status = ?3, message = ?4, inverse = ?5 WHERE batch_id = ?1 AND seq = ?2")?
            .execute(params![batch, seq as i64, status_name(status), message, inverse])?;
        Ok(())
    }

    pub fn finish_batch(&self, batch: &str) -> Result<(), CoreError> {
        self.db()
            .execute("UPDATE batches SET finished = 1 WHERE id = ?1", [batch])?;
        Ok(())
    }

    pub fn history(&self, limit: usize) -> Result<Vec<BatchSummary>, CoreError> {
        let db = self.db();
        let mut query = db.prepare(&format!(
            "SELECT {} FROM batches ORDER BY seq DESC LIMIT ?1",
            summary_columns()
        ))?;
        let rows = query.query_map([i64::try_from(limit).unwrap_or(i64::MAX)], read_summary)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    // ---- after the app ended in the middle of a batch

    /// Batches that never finished. The caller makes sure that none of them is running.
    pub fn unfinished(&self) -> Result<Vec<String>, CoreError> {
        let db = self.db();
        let mut query = db.prepare(
            "SELECT id FROM batches WHERE finished = 0
                OR EXISTS (SELECT 1 FROM ops WHERE batch_id = batches.id AND status = 'running')",
        )?;
        let rows = query.query_map([], |row| row.get(0))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Operations that did not run to the end, in order. One that left an incomplete copy has an
    /// inverse.
    pub fn open_ops(&self, batch: &str) -> Result<Vec<OpenOp>, CoreError> {
        let db = self.db();
        let mut query = db.prepare(
            "SELECT seq, status, op_id, kind, source, target, size, mtime_ns, inverse, items FROM ops
             WHERE batch_id = ?1 AND (status IN ('pending', 'running')
                OR (status = 'failed' AND inverse IS NOT NULL AND undo_status IS NOT 'done'))
             ORDER BY seq",
        )?;
        let rows = query.query_map([batch], |row| {
            let size: Option<i64> = row.get(6)?;
            let mtime_ns: Option<i64> = row.get(7)?;
            Ok(OpenOp {
                seq: usize::try_from(row.get::<_, i64>(0)?).unwrap_or(0),
                running: row.get::<_, String>(1)? == "running",
                op: Operation {
                    id: row.get(2)?,
                    kind: match row.get::<_, String>(3)?.as_str() {
                        "mkdir" => OpKind::Mkdir,
                        "copy" => OpKind::Copy,
                        "move" => OpKind::Move,
                        "rename" => OpKind::Rename,
                        "extract" => OpKind::Extract,
                        "pack" => OpKind::Pack,
                        _ => OpKind::Trash,
                    },
                    source: row.get(4)?,
                    target: row.get(5)?,
                    reason: None,
                    // Folders and links have no time.
                    source_stat: size.zip(mtime_ns).map(|(size, mtime)| SourceStat {
                        size: u64::try_from(size).unwrap_or(0),
                        mtime_ns: Some(mtime),
                    }),
                    items: row
                        .get::<_, Option<String>>(9)?
                        .and_then(|json| serde_json::from_str(&json).ok())
                        .unwrap_or_default(),
                },
                inverse: row
                    .get::<_, Option<String>>(8)?
                    .and_then(|json| serde_json::from_str(&json).ok()),
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// It turned out that the running operation had not changed anything.
    pub fn reset_op(&self, batch: &str, seq: usize) -> Result<(), CoreError> {
        self.db().execute(
            "UPDATE ops SET status = 'pending', inverse = NULL WHERE batch_id = ?1 AND seq = ?2",
            params![batch, seq as i64],
        )?;
        Ok(())
    }

    pub fn finish_interrupted(&self, batch: &str, open: bool) -> Result<(), CoreError> {
        let state = if open { INTERRUPTED_RUN } else { 0 };
        self.db().execute(
            "UPDATE batches SET finished = 1, interrupted = ?2 WHERE id = ?1",
            params![batch, state],
        )?;
        Ok(())
    }

    /// Undo records every operation it has dealt with. Where some are missing it was cut off: make
    /// the rest undoable again.
    pub fn reopen_undo(&self) -> Result<(), CoreError> {
        self.db().execute(
            &format!(
                "UPDATE batches SET undone = 0, interrupted = {INTERRUPTED_UNDO} WHERE undone = 1
                 AND EXISTS (SELECT 1 FROM ops WHERE batch_id = batches.id AND {TO_UNDO} AND undo_status IS NULL)"
            ),
            [],
        )?;
        Ok(())
    }

    /// Batches about which the person has not decided, newest first, and whether undo was cut off.
    pub fn interrupted(&self) -> Result<Vec<(BatchSummary, bool)>, CoreError> {
        let db = self.db();
        let mut query = db.prepare(&format!(
            "SELECT {}, interrupted FROM batches WHERE interrupted <> 0 ORDER BY seq DESC",
            summary_columns()
        ))?;
        let rows = query.query_map([], |row| {
            let state: i64 = row.get("interrupted")?;
            Ok((read_summary(row)?, state == INTERRUPTED_UNDO))
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn dismiss(&self, batch: &str) -> Result<(), CoreError> {
        self.db()
            .execute("UPDATE batches SET interrupted = 0 WHERE id = ?1", [batch])?;
        Ok(())
    }

    /// A plan without operations, with the origin and limits of the batch.
    pub fn plan_frame(&self, batch: &str) -> Result<Plan, CoreError> {
        let db = self.db();
        db.query_row(
            "SELECT plan_id, origin, command, scope_roots FROM batches WHERE id = ?1",
            [batch],
            |row| {
                Ok(Plan {
                    id: format!("{}-rest", row.get::<_, String>(0)?),
                    origin: read_origin(&row.get::<_, String>(1)?),
                    command: row.get(2)?,
                    // Without them the policy rejects the plan of a model, as it should.
                    scope_roots: row
                        .get::<_, Option<String>>(3)?
                        .and_then(|json| serde_json::from_str(&json).ok())
                        .unwrap_or_default(),
                    operations: Vec::new(),
                    resumes: Some(batch.into()),
                })
            },
        )
        .optional()?
        .ok_or_else(|| CoreError::BatchNotFound(batch.into()))
    }

    // ---- undo

    /// Marks the batch as undone in one step, so that two concurrent undo calls cannot both run it.
    pub fn claim_undo(&self, batch: &str) -> Result<(), CoreError> {
        let mut db = self.db();
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let changed = tx.execute(
            &format!(
                "UPDATE batches SET undone = 1, interrupted = 0
                 WHERE id = ?1 AND finished = 1 AND undone = 0 AND {UNDOABLE_COUNT} > 0"
            ),
            [batch],
        )?;
        if changed == 1 {
            // From an earlier attempt. `reopen_undo` needs to see how far this one gets.
            tx.execute(
                "UPDATE ops SET undo_status = NULL, undo_message = NULL
                 WHERE batch_id = ?1 AND undo_status <> 'done'",
                [batch],
            )?;
            tx.commit()?;
            return Ok(());
        }
        let state: Option<(bool, bool)> = tx
            .query_row(
                "SELECT finished, undone FROM batches WHERE id = ?1",
                [batch],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        Err(match state {
            None => CoreError::BatchNotFound(batch.into()),
            // By another window of the app.
            Some((false, _)) => CoreError::BatchRunning(batch.into()),
            Some((_, true)) => CoreError::AlreadyUndone(batch.into()),
            Some((_, false)) => CoreError::NotUndoable(batch.into()),
        })
    }

    pub fn release_undo(&self, batch: &str) -> Result<(), CoreError> {
        self.db()
            .execute("UPDATE batches SET undone = 0 WHERE id = ?1", [batch])?;
        Ok(())
    }

    /// Operations to take back, last one first.
    pub fn done_ops(&self, batch: &str) -> Result<Vec<DoneOp>, CoreError> {
        let db = self.db();
        let mut query = db.prepare(&format!(
            "SELECT seq, op_id, source, target, inverse, size, mtime_ns FROM ops
             WHERE batch_id = ?1 AND {TO_UNDO} ORDER BY seq DESC"
        ))?;
        let rows = query.query_map([batch], |row| {
            let path = |i| {
                row.get::<_, Option<String>>(i)
                    .map(|p| p.map(PathBuf::from))
            };
            Ok(DoneOp {
                seq: row.get(0)?,
                op_id: row.get(1)?,
                source: path(2)?,
                target: path(3)?,
                inverse: row
                    .get::<_, Option<String>>(4)?
                    .and_then(|json| serde_json::from_str(&json).ok()),
                source_stat: row
                    .get::<_, Option<i64>>(5)?
                    .zip(row.get::<_, Option<i64>>(6)?)
                    .map(|(size, mtime)| (u64::try_from(size).unwrap_or(0), mtime)),
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn finish_undo_op(
        &self,
        batch: &str,
        seq: i64,
        status: OpStatus,
        message: Option<&str>,
    ) -> Result<(), CoreError> {
        self.db()
            .prepare_cached("UPDATE ops SET undo_status = ?3, undo_message = ?4 WHERE batch_id = ?1 AND seq = ?2")?
            .execute(params![batch, seq, status_name(status), message])?;
        Ok(())
    }
}
