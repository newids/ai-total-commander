//! UI-independent core of Commander AI. A caller hands over a [`Plan`]; the [`Engine`] validates it
//! against the policy, executes it, journals every step and can undo it.
mod cancel;
mod engine;
mod error;
mod fsops;
mod journal;
mod listing;
mod paths;
mod policy;
mod trashbin;
pub mod types;

#[cfg(test)]
mod tests;

pub use cancel::Cancel;
pub use engine::Engine;
pub use error::CoreError;
pub use listing::{home_dir, list_dir, read_online_preview, read_text_preview, roots};
pub use policy::is_protected;
pub use types::*;
