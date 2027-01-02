use crate::types::Issue;
use std::path::Path;

#[derive(thiserror::Error, Debug)]
pub enum CoreError {
    #[error("{path}: {source}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },
    #[error("journal error: {0}")]
    Journal(#[from] rusqlite::Error),
    #[error("plan rejected: {}", summarize(.0))]
    PolicyViolation(Vec<Issue>),
    #[error("invalid path: {0}")]
    InvalidPath(String),
    #[error("not a regular file: {0}")]
    NotAFile(String),
    #[error("file is stored in the cloud only and was not downloaded: {0}")]
    CloudOnly(String),
    #[error("not a ZIP archive: {0}")]
    NotAnArchive(String),
    #[error("{0}: {1}")]
    BadArchive(String, String),
    #[error("encrypted with a password: {0}")]
    Encrypted(String),
    #[error("the search pattern is not valid: {0}")]
    BadPattern(String),
    #[error("the two folders are the same, or one is inside the other: {0}")]
    SameFolder(String),
    #[error("batch not found: {0}")]
    BatchNotFound(String),
    #[error("batch was already undone: {0}")]
    AlreadyUndone(String),
    #[error("batch has nothing that can be undone: {0}")]
    NotUndoable(String),
    #[error("batch is still running: {0}")]
    BatchRunning(String),
}

impl CoreError {
    pub(crate) fn io(path: &Path, source: std::io::Error) -> Self {
        Self::Io {
            path: path.to_string_lossy().into_owned(),
            source,
        }
    }
}

fn summarize(issues: &[Issue]) -> String {
    let mut text = issues
        .iter()
        .take(3)
        .map(|i| format!("{}: {}", i.code, i.message))
        .collect::<Vec<_>>()
        .join("; ");
    if issues.len() > 3 {
        text.push_str(&format!(" (and {} more)", issues.len() - 3));
    }
    text
}

impl serde::Serialize for CoreError {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}
