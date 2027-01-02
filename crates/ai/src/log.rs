//! A record of every request, without its contents: when, where to, how much. `ai-log.jsonl` in the
//! data folder.
use std::io::Write;
use std::path::Path;

use serde::{Deserialize, Serialize};

const FILE: &str = "ai-log.jsonl";
/// Older ones are dropped once the file holds twice as many.
const KEEP: usize = 500;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub time_ms: i64,
    pub host: String,
    pub model: String,
    /// Files and folders whose names were sent. For vectors: documents whose text was sent.
    pub items: usize,
    pub bytes: usize,
    /// Tokens; 0 when the provider did not say.
    pub input: u64,
    pub output: u64,
    /// None if it worked, otherwise the kind of the error.
    pub error: Option<String>,
}

pub fn append(dir: &Path, entry: &Entry) -> std::io::Result<()> {
    let path = dir.join(FILE);
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)?;
    writeln!(file, "{}", serde_json::to_string(entry)?)?;
    drop(file);
    let text = std::fs::read_to_string(&path)?;
    let lines: Vec<_> = text.lines().collect();
    if lines.len() > 2 * KEEP {
        let draft = dir.join("ai-log.jsonl.new");
        std::fs::write(&draft, lines[lines.len() - KEEP..].join("\n") + "\n")?;
        std::fs::rename(draft, path)?;
    }
    Ok(())
}

/// Newest first.
pub fn read(dir: &Path) -> Vec<Entry> {
    let text = std::fs::read_to_string(dir.join(FILE)).unwrap_or_default();
    text.lines()
        .rev()
        .filter_map(|line| serde_json::from_str(line).ok())
        .take(KEEP)
        .collect()
}
