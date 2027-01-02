//! Lets AI agents work with one folder through the Model Context Protocol. There are two processes:
//!
//! - [`serve`] is the server an agent starts. It answers on standard input and output. It can search
//!   and read the folder, and it has no means to change a file.
//! - The app shows the plans that agents submit. [`Relay`] is what both share: files in the data folder
//!   of the app. A plan gets origin `Mcp`, is checked by the engine and approved by the person, like a
//!   plan of a model.
//!
//! Nothing is offered before the person has connected a folder in the app. Hidden and protected items
//! are left out, and links do not lead out of the folder.
mod guard;
mod relay;
mod server;
mod tools;

#[cfg(test)]
mod tests;

pub use relay::{Access, Relay, Settings, State, Submission};
pub use server::{ReadDocument, serve};
