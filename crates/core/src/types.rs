//! Wire contract shared with the UI (apps/desktop/src/lib/api/types.ts).
//! Field names serialize as camelCase, enum values as lowercase. Keep both files in sync.
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub name: String,
    /// Absolute path in the OS-native form.
    pub path: String,
    pub is_dir: bool,
    /// Symlink or Windows junction/reparse point. Never followed by operations.
    pub is_symlink: bool,
    pub hidden: bool,
    /// 0 for directories.
    pub size: u64,
    pub modified_ms: Option<i64>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Listing {
    pub path: String,
    /// None at a filesystem root.
    pub parent: Option<String>,
    pub entries: Vec<Entry>,
    /// The archive file, if this is a folder inside one (or the archive itself).
    #[serde(default)]
    pub archive: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Root {
    pub path: String,
    pub label: String,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum OpKind {
    /// target = directory to create.
    Mkdir,
    /// source = existing path, target = full destination path (not the containing folder).
    Copy,
    /// source = existing path, target = full destination path. May cross volumes.
    Move,
    /// source = existing path, target = full new path in the same parent.
    Rename,
    /// source = path to send to the OS trash.
    Trash,
    /// source = archive file, items = one path inside it ("" for everything), target = full
    /// destination path of that item.
    Extract,
    /// source = folder, items = names in it, target = archive to create.
    Pack,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Operation {
    pub id: String,
    pub kind: OpKind,
    pub source: Option<String>,
    pub target: Option<String>,
    pub reason: Option<String>,
    /// The source file as it was when the plan was made; see `Engine::prepare`. If it has changed
    /// since, the operation is a conflict. None for folders and links.
    #[serde(default)]
    pub source_stat: Option<SourceStat>,
    /// For Extract and Pack. Paths inside an archive have `/` between the names.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SourceStat {
    pub size: u64,
    pub mtime_ns: Option<i64>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Origin {
    /// Typed/keyed by the person (F5, F6...). Not scope-restricted, still journaled.
    User,
    /// Produced by a model. Must stay inside scope_roots and obey every policy rule.
    Ai,
    /// Submitted by an external agent over MCP. Same rules as Ai.
    Mcp,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Plan {
    pub id: String,
    pub origin: Origin,
    pub command: Option<String>,
    /// Folders the plan may touch. Required (non-empty) for Ai/Mcp origins.
    pub scope_roots: Vec<String>,
    pub operations: Vec<Operation>,
    /// The interrupted batch this plan continues; see `Engine::resume_plan`.
    #[serde(default)]
    pub resumes: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum Risk {
    Low,
    Medium,
    High,
}

/// Why the risk of a plan is high.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum RiskReason {
    ManyItems,
    Trash,
    OtherVolume,
    /// Folders within new folders, or whole folders that move. Only for plans not made by a person.
    Structure,
    /// In a folder that a cloud service keeps the same on other devices. Only for plans not made by
    /// a person.
    Synced,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Issue {
    pub op_id: Option<String>,
    /// Stable machine code, e.g. "outside_scope", "blocked_path", "root_target",
    /// "target_exists", "source_missing", "duplicate_target", "invalid_name",
    /// "changed".
    pub code: String,
    pub message: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct Counts {
    pub mkdir: usize,
    pub copy: usize,
    #[serde(rename = "move")]
    pub move_: usize,
    pub rename: usize,
    pub trash: usize,
    #[serde(default)]
    pub extract: usize,
    #[serde(default)]
    pub pack: usize,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct PlanReport {
    pub risk: Risk,
    /// Not empty exactly if `risk` is high.
    #[serde(default)]
    pub reasons: Vec<RiskReason>,
    /// Policy violations. Any violation means the plan must not run.
    pub violations: Vec<Issue>,
    /// Per-operation problems (name clash, missing source). Those operations are skipped.
    pub conflicts: Vec<Issue>,
    pub counts: Counts,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum OpStatus {
    Done,
    Skipped,
    Failed,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct OpResult {
    pub op_id: String,
    pub status: OpStatus,
    pub message: Option<String>,
}

impl OpResult {
    /// It did not run because the person stopped the batch.
    pub fn cancelled(&self) -> bool {
        let message = self.message.as_deref().unwrap_or_default();
        self.status == OpStatus::Skipped && message.starts_with("cancelled: ")
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct BatchResult {
    pub batch_id: String,
    pub results: Vec<OpResult>,
    pub undoable: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct BatchSummary {
    pub batch_id: String,
    pub timestamp_ms: i64,
    pub origin: Origin,
    pub command: Option<String>,
    pub op_count: usize,
    pub done_count: usize,
    pub failed_count: usize,
    pub undoable: bool,
    /// Operations that undo would try to take back.
    pub undoable_count: usize,
    pub undone: bool,
}

/// A batch that was cut off because the app ended while it ran.
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Interrupted {
    pub batch: BatchSummary,
    /// It was being undone, so there is nothing to continue but the undo.
    pub undoing: bool,
    /// Operations that did not run, including the incomplete one.
    pub remaining: usize,
    /// Where an incomplete copy was left.
    pub incomplete: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    pub batch_id: String,
    pub done: usize,
    pub total: usize,
    pub current: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TextPreview {
    /// Empty when `binary` is true.
    pub text: String,
    pub truncated: bool,
    pub binary: bool,
    /// Full file size in bytes.
    pub size: u64,
}
