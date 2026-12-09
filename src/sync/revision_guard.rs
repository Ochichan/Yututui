use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU64, Ordering},
};

use super::{VaultError, manual::LocalRevisionGuard};

#[derive(Debug)]
pub struct OwnerRevisionGuard {
    shared: Arc<OwnerRevisionState>,
    expected_generation: u64,
}

#[derive(Debug, Default)]
struct OwnerRevisionState {
    revision: AtomicU64,
    generation: AtomicU64,
    poisoned: AtomicBool,
}

impl Clone for OwnerRevisionGuard {
    fn clone(&self) -> Self {
        Self {
            shared: Arc::clone(&self.shared),
            expected_generation: self.shared.generation.load(Ordering::Acquire),
        }
    }
}

impl Default for OwnerRevisionGuard {
    fn default() -> Self {
        Self::new(0)
    }
}

impl OwnerRevisionGuard {
    pub fn new(revision: u64) -> Self {
        Self {
            shared: Arc::new(OwnerRevisionState {
                revision: AtomicU64::new(revision),
                generation: AtomicU64::new(0),
                poisoned: AtomicBool::new(false),
            }),
            expected_generation: 0,
        }
    }

    /// Bumps generation even when the same revision is passed so detached workers abort.
    pub fn publish(&self, revision: u64) {
        if self
            .shared
            .generation
            .try_update(Ordering::AcqRel, Ordering::Acquire, |generation| {
                generation.checked_add(1)
            })
            .is_err()
        {
            self.shared.poisoned.store(true, Ordering::Release);
        }
        self.shared.revision.store(revision, Ordering::Release);
    }

    pub fn current(&self) -> u64 {
        self.shared.revision.load(Ordering::Acquire)
    }
}

impl LocalRevisionGuard for OwnerRevisionGuard {
    fn ensure_current(&self, expected_revision: u64) -> Result<(), VaultError> {
        if !self.shared.poisoned.load(Ordering::Acquire)
            && self.shared.generation.load(Ordering::Acquire) == self.expected_generation
            && self.current() == expected_revision
        {
            Ok(())
        } else {
            Err(VaultError::RevisionConflict)
        }
    }
}
