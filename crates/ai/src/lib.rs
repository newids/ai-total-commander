//! Calls to language models. The layers, from the outside in:
//!
//! - [`tidy`]: one task. Builds what is sent and turns the answer into a [`cmdr_core::Plan`].
//! - [`client`]: one request to any provider: rules, retries, streaming, cancelling, errors.
//! - `wire`: the formats of the providers.
//! - [`address`]: where a request may go. [`keys`]: API keys. [`log`]: what was sent when.
//!
//! A model never gets a path, a tool or access to the disk. Its answer is data that becomes a plan
//! with origin `Ai`, which the engine checks and the person approves.
pub mod address;
pub mod client;
mod error;
pub mod keys;
pub mod log;
pub mod tidy;
mod wire;

#[cfg(test)]
mod tests;

pub use address::{Address, Reach};
pub use client::{Client, Reply, Request, Usage};
pub use error::Error;
pub use keys::{Keys, Secret, Stored};
pub use wire::{Provider, Service};
