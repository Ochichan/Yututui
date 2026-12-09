use std::sync::{PoisonError, RwLock};

use super::{JournalOrder, PanicOwnedOperation, StoreKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct PanicShadowSealed;

struct PanicShadowState {
    phase: PanicShadowPhase,
    slots: [Option<PanicOwnedOperation>; 9],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PanicShadowPhase {
    Publishing,
    Sealed,
}

/// Fixed-size newest-owned frontier for the panic hook. Keep fallible preparation outside this lock;
/// same-order prepared ops supersede their pending form.
pub(super) struct PanicShadow {
    state: RwLock<PanicShadowState>,
}

impl PanicShadow {
    pub(super) fn new() -> Self {
        Self {
            state: RwLock::new(PanicShadowState {
                phase: PanicShadowPhase::Publishing,
                slots: std::array::from_fn(|_| None),
            }),
        }
    }

    #[must_use = "a sealed panic frontier rejects new persistence ownership"]
    pub(super) fn publish(&self, operation: PanicOwnedOperation) -> Result<(), PanicShadowSealed> {
        self.publish_with_lock_hook(operation, || {})
    }

    fn publish_with_lock_hook(
        &self,
        operation: PanicOwnedOperation,
        after_phase_check: impl FnOnce(),
    ) -> Result<(), PanicShadowSealed> {
        let index = panic_slot(operation.kind());
        let mut state = self.state.write().unwrap_or_else(PoisonError::into_inner);
        if state.phase == PanicShadowPhase::Sealed {
            drop(state);
            drop(operation);
            return Err(PanicShadowSealed);
        }
        after_phase_check();
        let retired = replace_slot_if_newer(&mut state.slots[index], operation);
        drop(state);
        drop(retired);
        Ok(())
    }

    #[must_use = "a sealed panic frontier rejects new persistence ownership"]
    pub(super) fn publish_batch(
        &self,
        operations: Vec<PanicOwnedOperation>,
    ) -> Result<(), PanicShadowSealed> {
        let mut state = self.state.write().unwrap_or_else(PoisonError::into_inner);
        if state.phase == PanicShadowPhase::Sealed {
            drop(state);
            drop(operations);
            return Err(PanicShadowSealed);
        }
        let mut retired = Vec::with_capacity(operations.len());
        for operation in operations {
            let index = panic_slot(operation.kind());
            if let Some(operation) = replace_slot_if_newer(&mut state.slots[index], operation) {
                retired.push(operation);
            }
        }
        drop(state);
        drop(retired);
        Ok(())
    }

    pub(super) fn clear_through(&self, kind: StoreKind, order: JournalOrder) {
        let mut state = self.state.write().unwrap_or_else(PoisonError::into_inner);
        let retired = state.slots[panic_slot(kind)]
            .as_ref()
            .is_some_and(|operation| operation.order() <= order)
            .then(|| state.slots[panic_slot(kind)].take())
            .flatten();
        drop(state);
        drop(retired);
    }

    /// Clones the frontier without sealing; entries stay hook-owned until `clear_through` retires them.
    pub(super) fn snapshot(&self) -> [Option<PanicOwnedOperation>; 9] {
        let state = self.state.read().unwrap_or_else(PoisonError::into_inner);
        std::array::from_fn(|index| state.slots[index].clone())
    }

    #[must_use = "only the first panic hook owns the sealed persistence frontier"]
    pub(super) fn seal_and_snapshot(
        &self,
    ) -> Result<[Option<PanicOwnedOperation>; 9], PanicShadowSealed> {
        let mut state = self.state.write().unwrap_or_else(PoisonError::into_inner);
        if state.phase == PanicShadowPhase::Sealed {
            return Err(PanicShadowSealed);
        }
        state.phase = PanicShadowPhase::Sealed;
        Ok(std::array::from_fn(|index| state.slots[index].clone()))
    }

    #[cfg(test)]
    pub(super) fn peek_for_test(&self) -> [Option<PanicOwnedOperation>; 9] {
        self.snapshot()
    }
}

pub(super) const fn panic_slot(kind: StoreKind) -> usize {
    match kind {
        StoreKind::PersonalState => 0,
        StoreKind::Library => 1,
        StoreKind::Signals => 2,
        StoreKind::Downloads => 3,
        StoreKind::Config => 4,
        StoreKind::Playlists => 5,
        StoreKind::Station => 6,
        StoreKind::RomanizedTitles => 7,
        StoreKind::Session => 8,
    }
}

fn replace_slot_if_newer(
    slot: &mut Option<PanicOwnedOperation>,
    incoming: PanicOwnedOperation,
) -> Option<PanicOwnedOperation> {
    let replace =
        slot.as_ref()
            .is_none_or(|current| match incoming.order().cmp(&current.order()) {
                std::cmp::Ordering::Greater => true,
                std::cmp::Ordering::Less => false,
                std::cmp::Ordering::Equal => matches!(
                    (&incoming, current),
                    (
                        PanicOwnedOperation::Prepared(_),
                        PanicOwnedOperation::Pending(_)
                    )
                ),
            });
    if replace {
        slot.replace(incoming)
    } else {
        Some(incoming)
    }
}
