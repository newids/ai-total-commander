//! Calls to language models. The layers, from the outside in:
//!
//! - [`tidy`], [`select`], [`rename`]: one task each. They build what is sent and turn the answer into
//!   a [`cmdr_core::Plan`], conditions or a rename rule.
//! - [`documents`]: questions about the text of documents. The only task that sends contents.
//! - [`embed`]: texts as vectors, for finding documents by meaning.
//! - [`client`]: one request to any provider: rules, retries, streaming, cancelling, errors.
//! - `wire`: the formats of the providers.
//! - [`address`]: where a request may go. [`keys`]: API keys. [`log`]: what was sent when.
//!
//! A model never gets a full path, a tool or access to the disk. Its answer is data. A plan gets origin
//! `Ai`, is checked by the engine and approved by the person; conditions and rules fill in a dialog;
//! an answer about documents is only shown.
pub mod address;
pub mod client;
pub mod documents;
pub mod embed;
mod error;
pub mod keys;
pub mod log;
pub mod rename;
pub mod select;
pub mod tidy;
mod wire;

#[cfg(test)]
mod tests;

pub use address::{Address, Reach};
pub use client::{Client, Reply, Request, Usage};
pub use error::Error;
pub use keys::{Keys, Secret, Stored};
pub use wire::{Provider, Service};

/// Servers that ignore the schema wrap the JSON in a code block or put their reasoning before it.
fn json_part(text: &str) -> &str {
    let text = text.rsplit_once("</think>").map_or(text, |(_, rest)| rest);
    match (text.find('{'), text.rfind('}')) {
        (Some(from), Some(to)) if from < to => &text[from..=to],
        _ => text,
    }
}

/// A sentence of the model for the person, which should not be long.
fn short(text: &str) -> String {
    text.trim().chars().take(500).collect()
}

/// None if the model left it empty.
fn note(text: Option<String>) -> Option<String> {
    text.map(|text| short(&text))
        .filter(|text| !text.is_empty())
}
