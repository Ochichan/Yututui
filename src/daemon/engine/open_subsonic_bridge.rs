use super::DaemonEngine;
use crate::open_subsonic::owner_reports;
pub(super) use crate::open_subsonic::owner_reports::PendingOpenSubsonicScrobble;

mod playlists;
pub(super) use playlists::PendingOpenSubsonicPlaylistProjection;

pub(super) struct PendingOpenSubsonicRatingProjection {
    identity: String,
    receipt: crate::open_subsonic::OpenSubsonicRatingReceipt,
}

enum ProjectionReceipt {
    Idle,
    Waiting,
    Durable(String),
    Retry(Option<crate::open_subsonic::ServiceError>),
}

fn poll_rating_projection_receipt(
    pending: &mut Option<PendingOpenSubsonicRatingProjection>,
) -> ProjectionReceipt {
    let Some(receipt) = pending.as_mut().map(|pending| &mut pending.receipt) else {
        return ProjectionReceipt::Idle;
    };
    match receipt.try_recv() {
        Ok(Ok(())) => {
            ProjectionReceipt::Durable(pending.take().expect("rating receipt was present").identity)
        }
        Ok(Err(error)) => {
            *pending = None;
            ProjectionReceipt::Retry(Some(error))
        }
        Err(tokio::sync::oneshot::error::TryRecvError::Empty) => ProjectionReceipt::Waiting,
        Err(tokio::sync::oneshot::error::TryRecvError::Closed) => {
            *pending = None;
            ProjectionReceipt::Retry(None)
        }
    }
}

impl DaemonEngine {
    /// Persist the observation before updating projections or acknowledging the bridge.
    pub(in crate::daemon) fn apply_open_subsonic_bridge_import(
        &mut self,
        import: &crate::open_subsonic::OpenSubsonicBridgeImport,
    ) -> Result<Vec<String>, crate::personal_state::PersonalStateError> {
        let current = match &self.personal_state_device_id {
            Some(device_id) => crate::personal_state::reconcile_runtime_as(
                &self.personal_state,
                device_id,
                &self.library,
                &self.playlists,
                &self.signals,
                &self.station,
            )?,
            None => crate::personal_state::reconcile_runtime(
                &self.personal_state,
                &self.library,
                &self.playlists,
                &self.signals,
                &self.station,
            )?,
        };
        let (candidate, envelope_ids) = if import.remote_playlist_is_absent(&current)? {
            // Empty envelope list acts as the durable deletion marker before acking older queued events.
            (current, Vec::new())
        } else {
            let operations = import.external_operations();
            match &self.personal_state_device_id {
                Some(device_id) => crate::personal_state::append_external_operations_as(
                    &current,
                    device_id,
                    import.origin()?,
                    &operations,
                )?,
                None => crate::personal_state::append_external_operations(
                    &current,
                    import.origin()?,
                    &operations,
                )?,
            }
        };
        let commit = crate::personal_state::PersonalStateCommit::prepare_for_runtime(
            candidate,
            self.playlists.revision(),
        )?;
        let paths = self.personal_state_paths()?;
        let installed = commit.commit(&paths)?;
        if installed != *commit.state() {
            return Err(crate::personal_state::PersonalStateError::ProjectionMismatch);
        }

        let (library, mut playlists, signals, station) = commit.runtime_stores();
        let playlists_changed = playlists.inherit_revision_from(&self.playlists);
        self.install_personal_state(installed);
        self.library = library;
        self.playlists = playlists;
        self.signals = signals;
        self.station = station;
        if playlists_changed {
            self.bump_playlists_rev();
        }
        self.library_invalidations = self.library_invalidations.wrapping_add(1);
        Ok(envelope_ids)
    }

    pub(in crate::daemon) fn accept_open_subsonic_bridge_import(
        &mut self,
        import: &crate::open_subsonic::OpenSubsonicBridgeImport,
    ) {
        if let Err(error) = self.apply_open_subsonic_bridge_import(import) {
            tracing::warn!(%error, "music server observation could not be committed");
            return;
        }
        if let Some(handle) = crate::open_subsonic::current_handle()
            && let Err(error) = handle.acknowledge_bridge_import(import.operation_id())
        {
            tracing::debug!(%error, "music server observation acknowledgement will retry");
        }
    }

    pub(in crate::daemon) fn queue_open_subsonic_scrobble(
        &mut self,
        event_id: String,
        kind: crate::open_subsonic::OpenSubsonicScrobbleKind,
        track: crate::scrobble::ScrobbleTrack,
        confirmation: Option<crate::scrobble::OpenSubsonicSubmissionAck>,
    ) {
        owner_reports::enqueue(
            &mut self.open_subsonic_pending_scrobbles,
            event_id,
            kind,
            track,
            confirmation,
        );
        self.drive_open_subsonic_scrobbles();
    }

    pub(in crate::daemon) fn maintain_open_subsonic_bridge(&mut self) {
        self.drive_open_subsonic_scrobbles();
        let rating_waiting =
            match poll_rating_projection_receipt(&mut self.open_subsonic_pending_rating) {
                ProjectionReceipt::Idle => false,
                ProjectionReceipt::Waiting => true,
                ProjectionReceipt::Durable(identity) => {
                    self.open_subsonic_rating_identity = Some(identity);
                    false
                }
                ProjectionReceipt::Retry(Some(error)) => {
                    tracing::warn!(
                        reason = %error,
                        "music server ratings are waiting for local durability"
                    );
                    false
                }
                ProjectionReceipt::Retry(None) => false,
            };
        let playlist_waiting = self.poll_open_subsonic_playlist_projection();
        let Some(handle) = crate::open_subsonic::current_handle() else {
            return;
        };

        let Ok(identity) = self.personal_state.identity() else {
            return;
        };
        if !rating_waiting
            && self.open_subsonic_rating_identity.as_deref() != Some(identity.as_str())
        {
            match crate::personal_state::open_subsonic_rating_winners(&self.personal_state) {
                Ok(winners) => {
                    if let Ok(receipt) = handle.reconcile_ratings(winners) {
                        self.open_subsonic_pending_rating =
                            Some(PendingOpenSubsonicRatingProjection {
                                identity: identity.clone(),
                                receipt,
                            });
                    }
                }
                Err(error) => {
                    tracing::warn!(%error, "music server rating projection could not be prepared");
                }
            }
        }
        self.reconcile_open_subsonic_playlists(&handle, &identity, playlist_waiting);
    }

    /// Poll only ready receipts; unresolved submissions replay from the scrobble journal, NowPlaying is ephemeral.
    pub(in crate::daemon) fn pump_open_subsonic_scrobbles_for_shutdown(
        &mut self,
    ) -> Result<(), crate::open_subsonic::ServiceError> {
        owner_reports::pump_for_shutdown(
            &mut self.open_subsonic_pending_scrobbles,
            crate::open_subsonic::current_handle,
        )
    }

    fn drive_open_subsonic_scrobbles(&mut self) {
        owner_reports::drive(
            &mut self.open_subsonic_pending_scrobbles,
            crate::open_subsonic::current_handle,
        )
    }
}

#[cfg(test)]
mod tests {
    use crate::personal_state::{PortableTrack, PortableTrackKey, Rating};

    use crate::open_subsonic::owner_reports::pending;

    fn track() -> PortableTrack {
        PortableTrack {
            key: PortableTrackKey::OpenSubsonic {
                backend_id: "backend".to_owned(),
                account_scope_id: "account".to_owned(),
                item_id: "song".to_owned(),
            },
            title: "Song".to_owned(),
            artist: "Artist".to_owned(),
            album: None,
            duration_secs: Some(180),
            isrc: None,
        }
    }

    #[test]
    fn daemon_commits_replayed_server_observation_once() {
        let mut engine = super::super::tests::engine_with_queue(&[]);
        let import = crate::open_subsonic::OpenSubsonicBridgeImport::Rating {
            operation_id: "daemon-server-rating".to_owned(),
            track: track(),
            rating: Rating::Liked,
            observed_at_unix: 100,
        };

        let envelope_ids = engine.apply_open_subsonic_bridge_import(&import).unwrap();
        assert_eq!(
            engine.apply_open_subsonic_bridge_import(&import).unwrap(),
            envelope_ids
        );
        let envelope_id = &envelope_ids[0];

        assert_eq!(
            engine
                .personal_state
                .operations
                .iter()
                .filter(|operation| operation.operation_id == *envelope_id)
                .count(),
            1
        );
        assert_ne!(envelope_id, import.operation_id());
        assert_eq!(engine.library.favorites.len(), 1);
    }

    #[test]
    fn daemon_retires_only_wrong_scope_then_advances_the_valid_fifo_tail() {
        use crate::open_subsonic::{OpenSubsonicScrobbleKind as Kind, ServerError, ServiceError};

        let mut engine = super::super::tests::engine_with_queue(&[]);
        let (ack_tx, mut ack_rx) = tokio::sync::mpsc::channel(4);
        let old_confirmation =
            crate::scrobble::OpenSubsonicSubmissionAck::new("old-a".to_owned(), ack_tx.clone());
        let (old_reply, old_receipt) = tokio::sync::oneshot::channel();
        old_reply
            .send(Err(ServiceError::Server(ServerError::WrongAccountScope)))
            .unwrap();
        let mut old = pending("old-a", Kind::Submission, Some(old_confirmation.clone()));
        old.set_receipt(old_receipt);

        let new_confirmation =
            crate::scrobble::OpenSubsonicSubmissionAck::new("valid-b".to_owned(), ack_tx);
        let (new_reply, new_receipt) = tokio::sync::oneshot::channel();
        new_reply.send(Ok(())).unwrap();
        let mut valid = pending("valid-b", Kind::Submission, Some(new_confirmation.clone()));
        valid.set_receipt(new_receipt);
        engine.open_subsonic_pending_scrobbles.push_back(old);
        engine.open_subsonic_pending_scrobbles.push_back(valid);

        engine.drive_open_subsonic_scrobbles();
        assert!(old_confirmation.account_scope_retirement_is_pending());
        assert_eq!(
            engine
                .open_subsonic_pending_scrobbles
                .front()
                .unwrap()
                .event_id(),
            "old-a"
        );
        assert!(ack_rx.try_recv().is_ok());

        old_confirmation.mark_account_scope_retired();
        engine.drive_open_subsonic_scrobbles();
        let current = engine.open_subsonic_pending_scrobbles.front().unwrap();
        assert_eq!(current.event_id(), "valid-b");
        assert!(current.bridge_durable());
        assert!(
            ack_rx.try_recv().is_ok(),
            "the valid profile-B submission reaches its bridge acknowledgement in the same run"
        );
        assert!(!new_confirmation.account_scope_retirement_is_pending());
    }

    #[test]
    fn daemon_retires_awaiting_wrong_scope_and_never_retires_transient_setup_failure() {
        use crate::open_subsonic::{OpenSubsonicScrobbleKind as Kind, ServerError, ServiceError};

        let mut engine = super::super::tests::engine_with_queue(&[]);
        let (ack_tx, mut ack_rx) = tokio::sync::mpsc::channel(4);
        let awaiting_confirmation =
            crate::scrobble::OpenSubsonicSubmissionAck::new_with_bridge_marker(
                "awaiting-a".to_owned(),
                ack_tx.clone(),
            );
        let (source_reply, source_receipt) = tokio::sync::oneshot::channel();
        source_reply
            .send(Err(ServiceError::Server(ServerError::WrongAccountScope)))
            .unwrap();
        let mut awaiting = pending(
            "awaiting-a",
            Kind::Submission,
            Some(awaiting_confirmation.clone()),
        );
        awaiting.set_source_receipt(source_receipt);
        engine.open_subsonic_pending_scrobbles.push_back(awaiting);

        engine.drive_open_subsonic_scrobbles();
        assert!(awaiting_confirmation.account_scope_retirement_is_pending());
        assert!(ack_rx.try_recv().is_ok());

        engine.open_subsonic_pending_scrobbles.clear();
        let transient_confirmation =
            crate::scrobble::OpenSubsonicSubmissionAck::new("offline".to_owned(), ack_tx);
        let (reply, receipt) = tokio::sync::oneshot::channel();
        reply.send(Err(ServiceError::InvalidSetup)).unwrap();
        let mut transient = pending(
            "offline",
            Kind::Submission,
            Some(transient_confirmation.clone()),
        );
        transient.set_receipt(receipt);
        engine.open_subsonic_pending_scrobbles.push_back(transient);

        engine.drive_open_subsonic_scrobbles();
        assert!(!transient_confirmation.account_scope_retirement_is_pending());
        assert_eq!(engine.open_subsonic_pending_scrobbles.len(), 1);
    }

    #[test]
    fn daemon_wrong_scope_now_playing_never_blocks_a_valid_submission() {
        use crate::open_subsonic::{OpenSubsonicScrobbleKind as Kind, ServerError, ServiceError};

        let mut engine = super::super::tests::engine_with_queue(&[]);
        let (old_reply, old_receipt) = tokio::sync::oneshot::channel();
        old_reply
            .send(Err(ServiceError::Server(ServerError::WrongAccountScope)))
            .unwrap();
        let mut old = pending("now-a", Kind::NowPlaying, None);
        old.set_receipt(old_receipt);
        let (valid_reply, valid_receipt) = tokio::sync::oneshot::channel();
        valid_reply.send(Ok(())).unwrap();
        let mut valid = pending("valid-b", Kind::NowPlaying, None);
        valid.set_receipt(valid_receipt);
        engine.open_subsonic_pending_scrobbles.push_back(old);
        engine.open_subsonic_pending_scrobbles.push_back(valid);

        engine.drive_open_subsonic_scrobbles();
        assert!(
            engine.open_subsonic_pending_scrobbles.is_empty(),
            "the stale ephemeral report is removed and the valid tail progresses immediately"
        );
    }

    #[test]
    fn daemon_shutdown_pump_never_waits_for_an_unresolved_bridge_receipt() {
        let mut engine = super::super::tests::engine_with_queue(&[]);
        let (_reply, receipt) = tokio::sync::oneshot::channel();
        let mut report = pending(
            "server-play-in-flight",
            crate::open_subsonic::OpenSubsonicScrobbleKind::Submission,
            None,
        );
        report.set_receipt(receipt);
        engine.open_subsonic_pending_scrobbles.push_back(report);

        assert!(engine.pump_open_subsonic_scrobbles_for_shutdown().is_ok());
        assert_eq!(
            engine.open_subsonic_pending_scrobbles.len(),
            1,
            "the JSONL journal, not shutdown waiting, owns unresolved submission recovery"
        );
    }
}
