use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, Ordering::Relaxed};
use std::time::Duration;

/// Steers a running batch: stops it, holds it, and tells how much it has copied. Clones share all of
/// that. A request to stop cannot be withdrawn.
#[derive(Clone, Debug, Default)]
pub struct Cancel(Arc<Shared>);

#[derive(Debug, Default)]
struct Shared {
    /// An integer because `CopyFileExW` polls a BOOL.
    stop: AtomicI32,
    paused: AtomicBool,
    bytes: AtomicU64,
}

impl Cancel {
    /// Also ends a pause.
    pub fn request(&self) {
        self.0.stop.store(1, Relaxed);
    }

    pub fn requested(&self) -> bool {
        self.0.stop.load(Relaxed) != 0
    }

    /// Holds the batch at the next opportunity, also in the middle of a file, or lets it go on.
    pub fn pause(&self, on: bool) {
        self.0.paused.store(on, Relaxed);
    }

    pub fn paused(&self) -> bool {
        self.0.paused.load(Relaxed)
    }

    /// How much content has been copied, packed or extracted so far.
    pub fn bytes(&self) -> u64 {
        self.0.bytes.load(Relaxed)
    }

    pub(crate) fn add(&self, bytes: u64) {
        self.0.bytes.fetch_add(bytes, Relaxed);
    }

    /// Blocks during a pause. True if the batch has to stop.
    pub(crate) fn stops(&self) -> bool {
        while self.paused() && !self.requested() {
            std::thread::sleep(Duration::from_millis(30));
        }
        self.requested()
    }

    /// For `CopyFileExW`, which polls it while it copies.
    #[cfg(windows)]
    pub(crate) fn as_ptr(&self) -> *mut i32 {
        self.0.stop.as_ptr()
    }
}
