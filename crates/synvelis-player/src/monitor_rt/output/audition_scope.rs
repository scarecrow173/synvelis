//! One-way retirement for explicitly opted-in monitor audition.

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

/// Non-RT owner of a scoped audition basis.
///
/// Drop permanently retires the issued permits. Moving the owner is not
/// retirement; containers must retire before exposing mutable replacement.
pub struct MonitorAuditionBasis(Arc<AtomicBool>);

impl Default for MonitorAuditionBasis {
    fn default() -> Self {
        Self(Arc::new(AtomicBool::new(true)))
    }
}

impl MonitorAuditionBasis {
    /// Issue a read-only lifetime permit. Clone only off RT.
    #[must_use]
    pub fn permit(&self) -> MonitorAuditionPermit {
        MonitorAuditionPermit(Arc::clone(&self.0))
    }
}

impl Drop for MonitorAuditionBasis {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

/// Read-only lifetime witness, not authority to select or play PCM.
///
/// A fresh basis cannot revive a previously retired permit. Keep cloning
/// and destruction off RT. This type does not encode a domain identity.
#[derive(Clone)]
pub struct MonitorAuditionPermit(Arc<AtomicBool>);

impl MonitorAuditionPermit {
    /// Read owner validity without locking or waiting. Does not cancel a
    /// callback already in flight or confirm device teardown.
    #[must_use]
    pub fn is_live(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}
