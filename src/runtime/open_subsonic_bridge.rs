use super::{RuntimeHandles, persist_delivery};
use crate::app::{App, PersistCmd};
use crate::open_subsonic::owner_reports;
pub(super) use crate::open_subsonic::owner_reports::PendingOpenSubsonicScrobble;

mod playlists;
pub(super) use playlists::PendingOpenSubsonicPlaylistProjection;

/// Matches the bridge's 20,000 rating + 20,000 engagement cap; excess imports stay durable and replay later.
const OWNER_BRIDGE_IMPORT_TRACKING_MAX: usize = 40_000;

pub(super) struct PendingOpenSubsonicRatingProjection {
    identity: String,
    receipt: crate::open_subsonic::OpenSubsonicRatingReceipt,
}

enum RatingProjectionReceipt {
    Idle,
    Waiting,
    Durable(String),
    Retry(Option<crate::open_subsonic::ServiceError>),
}

fn poll_rating_projection_receipt(
    pending: &mut Option<PendingOpenSubsonicRatingProjection>,
) -> RatingProjectionReceipt {
    let Some(receipt) = pending.as_mut().map(|pending| &mut pending.receipt) else {
        return RatingProjectionReceipt::Idle;
    };
    match receipt.try_recv() {
        Ok(Ok(())) => RatingProjectionReceipt::Durable(
            pending.take().expect("rating receipt was present").identity,
        ),
        Ok(Err(error)) => {
            *pending = None;
            RatingProjectionReceipt::Retry(Some(error))
        }
        Err(tokio::sync::oneshot::error::TryRecvError::Empty) => RatingProjectionReceipt::Waiting,
        Err(tokio::sync::oneshot::error::TryRecvError::Closed) => {
            *pending = None;
            RatingProjectionReceipt::Retry(None)
        }
    }
}

fn bridge_import_tracking_has_capacity(
    pending: &std::collections::BTreeMap<String, Vec<String>>,
    committed: &std::collections::BTreeSet<String>,
) -> bool {
    pending.len().saturating_add(committed.len()) < OWNER_BRIDGE_IMPORT_TRACKING_MAX
}

fn bridge_import_is_covered(app: &App, envelope_ids: &[String]) -> bool {
    // Empty envelope list means a durable playlist deletion superseded an older remote observation.
    envelope_ids.is_empty()
        || envelope_ids.iter().all(|envelope_id| {
            app.personal_state
                .ledger
                .operations
                .iter()
                .any(|operation| operation.operation_id == envelope_id.as_str())
        })
}

impl RuntimeHandles {
    pub(crate) fn apply_open_subsonic_bridge_import(
        &mut self,
        app: &mut App,
        import: crate::open_subsonic::OpenSubsonicBridgeImport,
    ) {
        let operation_id = import.operation_id().to_owned();
        if self.open_subsonic_committed_imports.contains(&operation_id)
            || self
                .open_subsonic_pending_imports
                .contains_key(&operation_id)
        {
            self.maintain_open_subsonic_bridge(app);
            return;
        }
        if !bridge_import_tracking_has_capacity(
            &self.open_subsonic_pending_imports,
            &self.open_subsonic_committed_imports,
        ) {
            self.maintain_open_subsonic_bridge(app);
            if !bridge_import_tracking_has_capacity(
                &self.open_subsonic_pending_imports,
                &self.open_subsonic_committed_imports,
            ) {
                tracing::warn!(
                    capacity = OWNER_BRIDGE_IMPORT_TRACKING_MAX,
                    "music server observation hand-off is full; durable source will retry"
                );
                return;
            }
        }
        let envelope_ids = match app.apply_open_subsonic_bridge_import(&import) {
            Ok(envelope_ids) => envelope_ids,
            Err(error) => {
                tracing::warn!(%error, "music server observation could not be merged");
                return;
            }
        };
        match persist_delivery::admit(&self.persist, app, PersistCmd::Library) {
            Ok(_) => {
                self.open_subsonic_pending_imports
                    .insert(operation_id, envelope_ids);
                debug_assert!(
                    self.open_subsonic_pending_imports
                        .len()
                        .saturating_add(self.open_subsonic_committed_imports.len())
                        <= OWNER_BRIDGE_IMPORT_TRACKING_MAX
                );
            }
            Err(error) => {
                tracing::warn!(
                    %error,
                    "music server observation is waiting for personal-state persistence"
                );
            }
        }
    }

    pub(crate) fn note_open_subsonic_personal_state_commit(
        &mut self,
        app: &App,
        state_identity: &str,
    ) {
        if !app
            .personal_state
            .ledger
            .identity()
            .is_ok_and(|identity| identity == state_identity)
        {
            return;
        }
        let committed = self
            .open_subsonic_pending_imports
            .iter()
            .filter(|(_, envelope_ids)| bridge_import_is_covered(app, envelope_ids))
            .map(|(acknowledgement_id, _)| acknowledgement_id.clone())
            .collect::<Vec<_>>();
        for acknowledgement_id in committed {
            self.open_subsonic_pending_imports
                .remove(&acknowledgement_id);
            self.open_subsonic_committed_imports
                .insert(acknowledgement_id);
        }
    }

    pub(crate) fn queue_open_subsonic_scrobble(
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

    pub(crate) fn maintain_open_subsonic_bridge(&mut self, app: &App) {
        self.drive_open_subsonic_scrobbles();
        let Some(runtime) = self.open_subsonic_runtime.as_ref() else {
            return;
        };
        let handle = runtime.handle();

        let acknowledged = self
            .open_subsonic_committed_imports
            .iter()
            .filter(|operation_id| {
                handle
                    .acknowledge_bridge_import((*operation_id).clone())
                    .is_ok()
            })
            .cloned()
            .collect::<Vec<_>>();
        for operation_id in acknowledged {
            self.open_subsonic_committed_imports.remove(&operation_id);
        }

        let rating_waiting =
            match poll_rating_projection_receipt(&mut self.open_subsonic_pending_rating) {
                RatingProjectionReceipt::Idle => false,
                RatingProjectionReceipt::Waiting => true,
                RatingProjectionReceipt::Durable(identity) => {
                    self.open_subsonic_rating_identity = Some(identity);
                    false
                }
                RatingProjectionReceipt::Retry(Some(error)) => {
                    tracing::warn!(
                        reason = %error,
                        "music server ratings are waiting for local durability"
                    );
                    false
                }
                RatingProjectionReceipt::Retry(None) => false,
            };
        let playlist_waiting = self.poll_open_subsonic_playlist_projection();

        let Ok(identity) = app.personal_state.ledger.identity() else {
            return;
        };
        if !rating_waiting
            && self.open_subsonic_rating_identity.as_deref() != Some(identity.as_str())
        {
            match crate::personal_state::open_subsonic_rating_winners(&app.personal_state.ledger) {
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
        self.reconcile_open_subsonic_playlists(app, &handle, &identity, playlist_waiting);
    }

    pub(crate) fn reset_open_subsonic_rating_projection(&mut self) {
        self.open_subsonic_rating_identity = None;
        self.open_subsonic_pending_rating = None;
        self.reset_open_subsonic_playlist_projection();
    }

    /// Poll only ready receipts; unresolved submissions replay from the scrobble journal.
    pub(crate) fn pump_open_subsonic_for_shutdown(
        &mut self,
        _app: &App,
    ) -> Result<(), crate::open_subsonic::ServiceError> {
        let mut projection_error = None;
        match poll_rating_projection_receipt(&mut self.open_subsonic_pending_rating) {
            RatingProjectionReceipt::Durable(identity) => {
                self.open_subsonic_rating_identity = Some(identity);
            }
            RatingProjectionReceipt::Retry(Some(error)) => projection_error = Some(error),
            RatingProjectionReceipt::Idle
            | RatingProjectionReceipt::Waiting
            | RatingProjectionReceipt::Retry(None) => {}
        }
        if let Some(error) = self.poll_open_subsonic_playlist_for_shutdown() {
            projection_error.get_or_insert(error);
        }
        if let Some(error) = projection_error {
            return Err(error);
        }

        owner_reports::pump_for_shutdown(&mut self.open_subsonic_pending_scrobbles, || {
            self.open_subsonic_runtime
                .as_ref()
                .map(|runtime| runtime.handle())
        })
    }

    fn drive_open_subsonic_scrobbles(&mut self) {
        owner_reports::drive(&mut self.open_subsonic_pending_scrobbles, || {
            self.open_subsonic_runtime
                .as_ref()
                .map(|runtime| runtime.handle())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{
        OWNER_BRIDGE_IMPORT_TRACKING_MAX, PendingOpenSubsonicRatingProjection,
        RatingProjectionReceipt, bridge_import_is_covered, bridge_import_tracking_has_capacity,
        poll_rating_projection_receipt,
    };

    #[test]
    fn tui_rating_projection_waits_for_durability_receipt() {
        let (reply, receipt) = tokio::sync::oneshot::channel();
        let mut pending = Some(PendingOpenSubsonicRatingProjection {
            identity: "durable-ledger".to_owned(),
            receipt,
        });

        assert!(matches!(
            poll_rating_projection_receipt(&mut pending),
            RatingProjectionReceipt::Waiting
        ));
        assert!(pending.is_some());

        reply.send(Ok(())).unwrap();
        assert!(matches!(
            poll_rating_projection_receipt(&mut pending),
            RatingProjectionReceipt::Durable(identity) if identity == "durable-ledger"
        ));
        assert!(pending.is_none());
    }

    #[test]
    fn owner_import_handoff_refuses_overflow_without_inventing_an_acknowledgement() {
        let pending = std::collections::BTreeMap::new();
        let mut committed = std::collections::BTreeSet::new();
        for index in 0..OWNER_BRIDGE_IMPORT_TRACKING_MAX {
            committed.insert(format!("committed-{index}"));
        }

        assert!(!bridge_import_tracking_has_capacity(&pending, &committed));
        assert_eq!(committed.len(), OWNER_BRIDGE_IMPORT_TRACKING_MAX);
        assert!(pending.is_empty());
        assert!(!committed.contains("overflow-import"));
    }

    #[test]
    fn owner_commit_covers_stale_playlist_retirement_without_an_envelope() {
        let app = crate::app::App::new(50);

        assert!(bridge_import_is_covered(&app, &[]));
        assert!(!bridge_import_is_covered(
            &app,
            &["not-in-the-ledger".to_owned()]
        ));
    }
}
