//! Abort-on-drop ownership for optional Tokio background work.

use std::future::Future;

use tokio::task::JoinHandle;

/// An optional background task that cannot become detached when its owner is dropped.
///
/// Disabled producers return [`Self::disabled`]. Enabled producers return
/// [`Self::spawn`], and the caller retains the value for exactly as long as the work is
/// allowed to emit events or mutate disk state. Normal shutdown aborts and joins through
/// [`Self::shutdown`]; early-return and panic paths get the abort fallback in [`Drop`].
#[must_use = "background work must remain owned for its complete lifetime"]
pub struct BackgroundTask {
    label: &'static str,
    task: Option<JoinHandle<()>>,
}

impl BackgroundTask {
    pub fn disabled(label: &'static str) -> Self {
        Self { label, task: None }
    }

    pub fn spawn<F>(label: &'static str, future: F) -> Self
    where
        F: Future<Output = ()> + Send + 'static,
    {
        Self {
            label,
            task: Some(tokio::spawn(future)),
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.task.is_some()
    }

    /// Stop admission immediately and wait until Tokio confirms cancellation.
    pub async fn shutdown(&mut self) {
        let Some(task) = self.task.as_mut() else {
            return;
        };
        task.abort();
        let result = task.await;
        // Keep the handle in `self` across the await. If this shutdown future is itself
        // cancelled, `Drop` still owns the task and can enforce the abort fallback.
        self.task.take();
        match result {
            Ok(()) => {}
            Err(error) if error.is_cancelled() => {}
            Err(error) => tracing::warn!(
                task = self.label,
                error = %error,
                "background task failed during shutdown"
            ),
        }
    }
}

impl Drop for BackgroundTask {
    fn drop(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}
