//! Finding documents by what they mean. The steps:
//!
//! 1. [`Index::scan`] reads the documents of a folder that the person has added and keeps their text
//!    in passages. Nothing leaves the computer.
//! 2. [`Index::send`] gets a vector for every passage from an embedding model. This sends the text, so
//!    the caller asks the person first, with [`Index::waiting`] and [`Index::sample`].
//! 3. [`Index::search`] compares the vector of a question with all of them.
//!
//! A scan or a transfer that is stopped goes on where it was. Vectors of different models cannot be
//! compared; each passage knows which model its vector is from.
mod passages;
mod read;
mod store;

#[cfg(test)]
mod tests;

pub use read::{document, is_document, is_plain};
pub use store::{Folder, Hit, Index, Left, Reader, Scanned, Sent, Server, Waiting, covers};

#[derive(Debug)]
pub enum Error {
    Store(rusqlite::Error),
    /// The folder cannot be read.
    Folder(std::io::Error),
    Ai(cmdr_ai::Error),
    Cancelled,
}

impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Self {
        Self::Store(e)
    }
}

impl From<cmdr_ai::Error> for Error {
    fn from(e: cmdr_ai::Error) -> Self {
        match e {
            cmdr_ai::Error::Cancelled => Self::Cancelled,
            e => Self::Ai(e),
        }
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Store(e) => e.fmt(f),
            Self::Folder(e) => e.fmt(f),
            Self::Ai(e) => e.fmt(f),
            Self::Cancelled => f.write_str("cancelled"),
        }
    }
}

impl std::error::Error for Error {}
