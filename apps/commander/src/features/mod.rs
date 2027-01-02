//! One file per feature. Each exports `COMMANDS`, which the registry includes; adding or changing a
//! feature's commands, dialogs and texts needs no edits outside its file.
pub mod agents;
pub mod ai;
pub mod archive;
pub mod compare;
pub mod conditions;
pub mod history;
pub mod layout;
pub mod meaning;
pub mod multi_rename;
pub mod palette;
pub mod queue;
pub mod rules;
pub mod search;
pub mod settings;
pub mod themes;
pub mod viewer;
pub mod wincmd;
