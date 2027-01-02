//! API keys, kept in the credential store of the system: Windows Credential Manager, the macOS
//! keychain or the Linux Secret Service. Without a store they last until the app closes; they are
//! never written to a file.
use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex};

const SERVICE: &str = "dev.commanderai.ai";

/// A key. Shows nothing of itself in logs and debug output.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    /// None for an empty text or one that cannot be a header value.
    pub fn new(text: &str) -> Option<Self> {
        let text = text.trim();
        let fits = !text.is_empty() && text.bytes().all(|b| b.is_ascii_graphic());
        fits.then(|| Self(text.to_string()))
    }

    pub(crate) fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(..)")
    }
}

/// Where a key was put.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stored {
    System,
    /// Only until the app closes.
    Session,
}

/// Clones share the keys of this session. The calls may block: the system can ask the person.
#[derive(Clone, Default)]
pub struct Keys {
    session: Arc<Mutex<HashMap<String, Secret>>>,
}

impl Keys {
    pub fn get(&self, origin: &str) -> Option<(Secret, Stored)> {
        if let Some(secret) = self.session.lock().unwrap().get(origin) {
            return Some((secret.clone(), Stored::Session));
        }
        let text = entry(origin).ok()?.get_password().ok()?;
        Some((Secret::new(&text)?, Stored::System))
    }

    pub fn set(&self, origin: &str, secret: &Secret) -> Stored {
        let kept = entry(origin).and_then(|e| e.set_password(secret.expose()));
        let mut session = self.session.lock().unwrap();
        if kept.is_ok() {
            session.remove(origin);
            return Stored::System;
        }
        session.insert(origin.to_string(), secret.clone());
        Stored::Session
    }

    /// Returns false when a key is still in the store of the system.
    pub fn remove(&self, origin: &str) -> bool {
        self.session.lock().unwrap().remove(origin);
        match entry(origin).and_then(|e| e.delete_credential()) {
            Ok(()) | Err(keyring::Error::NoEntry) => true,
            // Without a store there is nothing left in it either.
            Err(keyring::Error::NoStorageAccess(_) | keyring::Error::PlatformFailure(_)) => {
                entry(origin).and_then(|e| e.get_password()).is_err()
            }
            Err(_) => false,
        }
    }
}

fn entry(origin: &str) -> keyring::Result<keyring::Entry> {
    keyring::Entry::new(SERVICE, origin)
}
