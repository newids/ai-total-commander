//! UI-independent core of Commander AI. A caller hands over a [`Plan`]; the [`Engine`] validates it
//! against the policy, executes it, journals every step and can undo it.
mod archive;
mod bytes;
mod cancel;
mod compare;
mod decode;
mod engine;
mod error;
mod fsops;
mod journal;
mod listing;
mod paths;
mod policy;
mod search;
mod trashbin;
pub mod types;
mod workload;

#[cfg(test)]
mod tests;

pub use bytes::{FileBytes, TextPart};
pub use cancel::Cancel;
pub use compare::{Compared, Comparison, ItemKind, Likeness, Pair, Side, compare};
pub use decode::text as decode_text;
pub use engine::Engine;
pub use error::CoreError;
pub use listing::{
    archived_size, home_dir, is_cloud_only as is_online_only, list_dir, read_archived,
    read_online_preview, read_text_preview, roots, single_item,
};
pub use paths::canonicalize;
pub use policy::is_protected;
pub use search::{Found, Line, Query, Tally, search};
pub use types::*;
pub use workload::{is_heavy, workload};
