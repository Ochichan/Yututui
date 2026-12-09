use super::service::{PreparedManualSync, SyncServiceError};

pub(crate) fn spawn_detached_prepare<F, C>(prepare: F, complete: C) -> bool
where
    F: FnOnce() -> Result<PreparedManualSync, SyncServiceError> + Send + 'static,
    C: FnOnce(Result<PreparedManualSync, SyncServiceError>) + Send + 'static,
{
    std::thread::Builder::new()
        .name("ytt-personal-sync".to_owned())
        .spawn(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(prepare))
                .unwrap_or(Err(SyncServiceError::Storage));
            complete(result);
        })
        .is_ok()
}
