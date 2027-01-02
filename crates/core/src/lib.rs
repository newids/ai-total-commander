//! UI-independent core of Commander AI. A caller hands over a [`Plan`]; the [`Engine`] validates it
//! against the policy, executes it, journals every step and can undo it.
mod archive;
mod cancel;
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

#[cfg(test)]
mod tests;

pub use cancel::Cancel;
pub use engine::Engine;
pub use error::CoreError;
pub use listing::{
    archived_size, home_dir, list_dir, read_archived, read_online_preview, read_text_preview,
    roots, single_item,
};
pub use policy::is_protected;
pub use search::{Found, Line, Query, Tally, search};
pub use types::*;
