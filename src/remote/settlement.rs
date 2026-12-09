use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::sync::Notify;

#[derive(Default)]
struct SettlementState {
    active: usize,
}

#[derive(Clone, Default)]
pub(crate) struct WireSettlements {
    inner: Arc<WireSettlementsInner>,
}

#[derive(Default)]
struct WireSettlementsInner {
    state: Mutex<SettlementState>,
    idle: Notify,
}

#[must_use = "an accepted remote request must retain its wire-settlement token until flush"]
pub struct WireSettlement {
    inner: Option<Arc<WireSettlementsInner>>,
}

impl WireSettlements {
    /// Caller must hold the hub owner-admission lock so token creation and quiesce form one total order.
    pub(crate) fn begin(&self) -> WireSettlement {
        let mut state = self
            .inner
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.active = state
            .active
            .checked_add(1)
            .expect("bounded remote settlement count cannot overflow");
        WireSettlement {
            inner: Some(Arc::clone(&self.inner)),
        }
    }

    pub(crate) fn active(&self) -> usize {
        self.inner
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .active
    }

    pub(crate) async fn wait_for_idle(&self, budget: Duration) -> bool {
        tokio::time::timeout(budget, async {
            loop {
                let notified = self.inner.idle.notified();
                tokio::pin!(notified);
                notified.as_mut().enable();
                if self.active() == 0 {
                    return;
                }
                notified.await;
            }
        })
        .await
        .is_ok()
    }
}

impl Drop for WireSettlement {
    fn drop(&mut self) {
        let Some(inner) = self.inner.take() else {
            return;
        };
        let became_idle = {
            let mut state = inner
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            state.active = state
                .active
                .checked_sub(1)
                .expect("remote settlement token retired exactly once");
            state.active == 0
        };
        if became_idle {
            inner.idle.notify_waiters();
        }
    }
}
