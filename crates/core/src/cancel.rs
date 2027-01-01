use std::sync::Arc;
use std::sync::atomic::{AtomicI32, Ordering};

/// Asks a running batch to stop. Clones share the request; it cannot be withdrawn.
#[derive(Clone, Debug, Default)]
pub struct Cancel(Arc<AtomicI32>);

impl Cancel {
    pub fn request(&self) {
        self.0.store(1, Ordering::Relaxed);
    }

    pub fn requested(&self) -> bool {
        self.0.load(Ordering::Relaxed) != 0
    }

    /// For `CopyFileExW`, which polls a BOOL while it copies.
    #[cfg(windows)]
    pub(crate) fn as_ptr(&self) -> *mut i32 {
        self.0.as_ptr()
    }
}
