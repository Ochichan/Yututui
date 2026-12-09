use super::ServerError;
use super::client::OpenSubsonicClient;
use super::profile::OpenSubsonicPaths;
use super::transaction::load_store_set_read_only;

/// All non-Started variants are advisory because the track is already published on disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LibraryScanRequest {
    Started,
    NoServer,
    Unsupported,
    /// Navidrome restricts startScan to admin accounts.
    NotPermitted,
    Unavailable,
}

pub async fn request_library_scan(paths: &OpenSubsonicPaths) -> LibraryScanRequest {
    let Ok(Some(store_set)) = load_store_set_read_only(paths) else {
        return LibraryScanRequest::NoServer;
    };
    let Ok(client) = OpenSubsonicClient::connect(&store_set.profile).await else {
        return LibraryScanRequest::Unavailable;
    };
    match client
        .start_scan(store_set.private_state.credential())
        .await
    {
        Ok(()) => LibraryScanRequest::Started,
        Err(ServerError::UnsupportedFeature) => LibraryScanRequest::Unsupported,
        // Map only authorization refusal to NotPermitted; invalid credentials require a different fix.
        Err(ServerError::PermissionDenied) => LibraryScanRequest::NotPermitted,
        Err(_) => LibraryScanRequest::Unavailable,
    }
}
