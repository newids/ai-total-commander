//! SQLite journal. Rows are written before the filesystem is touched, so a crash leaves a readable
//! record: operations that were in flight or not reached keep the status "pending".
use crate::error::CoreError;
use crate::fsops::Stat;
use crate::types::*;
use rusqlite::{Connection, OptionalExtension, params};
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
PRAGMA user_version = 1;
";

const UNDOABLE: &str = "undone = 0 AND EXISTS (SELECT 1 FROM ops
    WHERE batch_id = batches.id AND status = 'done' AND inverse IS NOT NULL)";

/// How to take a finished operation back.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Action {
    MoveBack,
    TrashCopy,
    RemoveDir,
    RestoreFromTrash,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Inverse {
    pub action: Action,
    /// Parent folders created for this operation, outermost first.
    pub created_dirs: Vec<PathBuf>,
    /// Unix seconds, for finding the item in the trash.
    pub trashed_at: Option<i64>,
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
        db.execute_batch(SCHEMA)?;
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
            "INSERT INTO batches (id, plan_id, created_ms, origin, command, risk) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![id, plan.id, now_ms, origin_name(plan.origin), plan.command, risk_name(risk)],
        )?;
        {
            let mut insert = tx.prepare(
                "INSERT INTO ops (batch_id, seq, op_id, kind, source, target, size, mtime_ns)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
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
                ])?;
            }
        }
        tx.commit()?;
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
        let inverse = inverse
            .map(serde_json::to_string)
            .transpose()
            .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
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
            "SELECT id, created_ms, origin, command, undone,
                (SELECT COUNT(*) FROM ops WHERE batch_id = batches.id),
                (SELECT COUNT(*) FROM ops WHERE batch_id = batches.id AND status = 'done'),
                (SELECT COUNT(*) FROM ops WHERE batch_id = batches.id AND status = 'failed'),
                {UNDOABLE}
             FROM batches ORDER BY seq DESC LIMIT ?1"
        ))?;
        let rows = query.query_map([i64::try_from(limit).unwrap_or(i64::MAX)], |row| {
            let count = |i| {
                row.get::<_, i64>(i)
                    .map(|n| usize::try_from(n).unwrap_or(0))
            };
            Ok(BatchSummary {
                batch_id: row.get(0)?,
                timestamp_ms: row.get(1)?,
                origin: match row.get::<_, String>(2)?.as_str() {
                    "user" => Origin::User,
                    "mcp" => Origin::Mcp,
                    _ => Origin::Ai,
                },
                command: row.get(3)?,
                undone: row.get(4)?,
                op_count: count(5)?,
                done_count: count(6)?,
                failed_count: count(7)?,
                undoable: row.get(8)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Marks the batch as undone in one step, so that two concurrent undo calls cannot both run it.
    pub fn claim_undo(&self, batch: &str) -> Result<(), CoreError> {
        let db = self.db();
        let changed = db.execute(
            &format!("UPDATE batches SET undone = 1 WHERE id = ?1 AND {UNDOABLE}"),
            [batch],
        )?;
        if changed == 1 {
            return Ok(());
        }
        let undone: Option<bool> = db
            .query_row("SELECT undone FROM batches WHERE id = ?1", [batch], |row| {
                row.get(0)
            })
            .optional()?;
        Err(match undone {
            None => CoreError::BatchNotFound(batch.into()),
            Some(true) => CoreError::AlreadyUndone(batch.into()),
            Some(false) => CoreError::NotUndoable(batch.into()),
        })
    }

    pub fn release_undo(&self, batch: &str) -> Result<(), CoreError> {
        self.db()
            .execute("UPDATE batches SET undone = 0 WHERE id = ?1", [batch])?;
        Ok(())
    }

    /// Finished operations, last one first.
    pub fn done_ops(&self, batch: &str) -> Result<Vec<DoneOp>, CoreError> {
        let db = self.db();
        let mut query = db.prepare(
            "SELECT seq, op_id, source, target, inverse, size, mtime_ns FROM ops
             WHERE batch_id = ?1 AND status = 'done' ORDER BY seq DESC",
        )?;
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
