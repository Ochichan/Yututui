use std::future::Future;

use tokio::task::JoinHandle;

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

    pub async fn shutdown(&mut self) {
        let Some(task) = self.task.as_mut() else {
            return;
        };
        task.abort();
        let result = task.await;
        // Keep handle in `self` across the await so Drop still aborts if shutdown is cancelled.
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
