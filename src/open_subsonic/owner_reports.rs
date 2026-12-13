// Owner-side delivery of playback reports. The daemon resolves the current service
// on demand, while the TUI can only use its own runtime. A missing handle must
// still allow already-issued durability receipts to be processed.
use std::collections::VecDeque;

use super::OpenSubsonicHandle;

pub(crate) struct PendingOpenSubsonicScrobble {
    event_id: String,
    kind: crate::open_subsonic::OpenSubsonicScrobbleKind,
    track: crate::scrobble::ScrobbleTrack,
    confirmation: Option<crate::scrobble::OpenSubsonicSubmissionAck>,
    receipt: Option<crate::open_subsonic::OpenSubsonicScrobbleReceipt>,
    source_receipt: Option<crate::open_subsonic::OpenSubsonicScrobbleReceipt>,
    bridge_durable: bool,
    source_ack_durable: bool,
}

pub(crate) fn enqueue(
    queue: &mut VecDeque<PendingOpenSubsonicScrobble>,
    event_id: String,
    kind: crate::open_subsonic::OpenSubsonicScrobbleKind,
    track: crate::scrobble::ScrobbleTrack,
    confirmation: Option<crate::scrobble::OpenSubsonicSubmissionAck>,
) {
    let bridge_durable = confirmation
        .as_ref()
        .is_some_and(crate::scrobble::OpenSubsonicSubmissionAck::bridge_marker_is_durable);
    let _admitted = admit_pending_scrobble(
        queue,
        PendingOpenSubsonicScrobble {
            event_id,
            kind,
            track,
            confirmation,
            receipt: None,
            source_receipt: None,
            bridge_durable,
            source_ack_durable: false,
        },
    );
}

fn same_server_track(
    left: &crate::scrobble::ScrobbleTrack,
    right: &crate::scrobble::ScrobbleTrack,
) -> bool {
    match (&left.open_subsonic_item, &right.open_subsonic_item) {
        (Some(left), Some(right)) => left == right,
        _ => left.key == right.key,
    }
}

fn wrong_account_scope(error: &crate::open_subsonic::ServiceError) -> bool {
    matches!(
        error,
        crate::open_subsonic::ServiceError::Server(
            crate::open_subsonic::ServerError::WrongAccountScope
        )
    )
}

fn request_scope_retirement(pending: &PendingOpenSubsonicScrobble) {
    if let Some(confirmation) = pending.confirmation.as_ref()
        && let Err(error) = confirmation.retire_account_scope()
    {
        tracing::debug!(
            %error,
            "retired music-server account marker waits for source-journal durability"
        );
    }
}

fn admit_pending_scrobble(
    queue: &mut VecDeque<PendingOpenSubsonicScrobble>,
    pending: PendingOpenSubsonicScrobble,
) -> bool {
    use crate::open_subsonic::{OWNER_PLAYBACK_REPORT_QUEUE_MAX, OpenSubsonicScrobbleKind as Kind};

    if queue
        .iter()
        .any(|queued| queued.event_id == pending.event_id)
    {
        return false;
    }

    if pending.kind == Kind::NowPlaying {
        let mut index = 0;
        while index < queue.len() {
            let duplicate = queue.get(index).is_some_and(|queued| {
                queued.kind == Kind::NowPlaying && same_server_track(&queued.track, &pending.track)
            });
            if duplicate {
                queue.remove(index);
            } else {
                index += 1;
            }
        }
    }

    while queue.len() >= OWNER_PLAYBACK_REPORT_QUEUE_MAX {
        if let Some(index) = queue
            .iter()
            .position(|queued| queued.kind == Kind::NowPlaying)
        {
            queue.remove(index);
            continue;
        }
        if pending.kind == Kind::NowPlaying {
            tracing::debug!(
                capacity = OWNER_PLAYBACK_REPORT_QUEUE_MAX,
                "ephemeral music server now-playing report coalesced at owner queue capacity"
            );
            return false;
        }
        // Retained submissions may span ack boundaries; defer this marker to restart replay.
        tracing::warn!(
            capacity = OWNER_PLAYBACK_REPORT_QUEUE_MAX,
            "music server submission owner queue full; newest journaled report deferred"
        );
        if let Some(confirmation) = pending.confirmation.as_ref() {
            confirmation.defer_submission();
        }
        return false;
    }
    queue.push_back(pending);
    true
}

pub(crate) fn pump_for_shutdown(
    queue: &mut VecDeque<PendingOpenSubsonicScrobble>,
    resolve_handle: impl Fn() -> Option<OpenSubsonicHandle>,
) -> Result<(), crate::open_subsonic::ServiceError> {
    loop {
        let Some(pending) = queue.front_mut() else {
            return Ok(());
        };
        if pending
            .confirmation
            .as_ref()
            .is_some_and(crate::scrobble::OpenSubsonicSubmissionAck::account_scope_is_retired)
        {
            queue.pop_front();
            continue;
        }
        if pending.confirmation.as_ref().is_some_and(
            crate::scrobble::OpenSubsonicSubmissionAck::account_scope_retirement_is_pending,
        ) {
            return Ok(());
        }
        if pending.bridge_durable {
            if pending.kind == crate::open_subsonic::OpenSubsonicScrobbleKind::Submission
                && let Some(confirmation) = pending.confirmation.as_ref()
            {
                if !confirmation.bridge_marker_is_durable() {
                    let _ = confirmation.confirm_bridge_durable();
                } else if pending.source_ack_durable {
                    let _ = confirmation.confirm_source_acknowledged();
                } else if let Some(receipt) = pending.source_receipt.as_mut() {
                    match receipt.try_recv() {
                        Ok(Ok(())) => {
                            let _ = confirmation.confirm_source_acknowledged();
                        }
                        Ok(Err(error)) if wrong_account_scope(&error) => {
                            pending.source_receipt = None;
                            request_scope_retirement(pending);
                            return Ok(());
                        }
                        Ok(Err(error)) => return Err(error),
                        Err(tokio::sync::oneshot::error::TryRecvError::Empty)
                        | Err(tokio::sync::oneshot::error::TryRecvError::Closed) => {}
                    }
                } else if let Some(handle) = resolve_handle() {
                    let _ = handle.acknowledge_scrobble_source(
                        pending.event_id.clone(),
                        pending.track.clone(),
                    );
                }
            }
            queue.pop_front();
            continue;
        }
        if let Some(receipt) = pending.receipt.as_mut() {
            match receipt.try_recv() {
                Ok(Ok(())) => {
                    pending.receipt = None;
                    pending.bridge_durable = true;
                    continue;
                }
                Ok(Err(error)) if wrong_account_scope(&error) => {
                    pending.receipt = None;
                    if pending.kind == crate::open_subsonic::OpenSubsonicScrobbleKind::NowPlaying {
                        queue.pop_front();
                        continue;
                    }
                    request_scope_retirement(pending);
                    return Ok(());
                }
                Ok(Err(error))
                    if pending.kind
                        == crate::open_subsonic::OpenSubsonicScrobbleKind::NowPlaying =>
                {
                    tracing::debug!(
                        reason = %error,
                        "ephemeral music server now-playing report retired during shutdown"
                    );
                    queue.pop_front();
                    continue;
                }
                Ok(Err(error)) => return Err(error),
                Err(tokio::sync::oneshot::error::TryRecvError::Empty) => return Ok(()),
                Err(tokio::sync::oneshot::error::TryRecvError::Closed) => return Ok(()),
            }
        }
        let Some(handle) = resolve_handle() else {
            return Ok(());
        };
        match handle.queue_scrobble(
            pending.event_id.clone(),
            pending.kind,
            pending.track.clone(),
        ) {
            Ok(receipt) => {
                pending.receipt = Some(receipt);
            }
            Err(error) => {
                tracing::debug!(
                    reason = %error,
                    "music server playback report remains journaled for restart replay"
                );
                return Ok(());
            }
        }
    }
}

pub(crate) fn drive(
    queue: &mut VecDeque<PendingOpenSubsonicScrobble>,
    resolve_handle: impl Fn() -> Option<OpenSubsonicHandle>,
) {
    loop {
        let Some(pending) = queue.front_mut() else {
            return;
        };
        if pending
            .confirmation
            .as_ref()
            .is_some_and(crate::scrobble::OpenSubsonicSubmissionAck::account_scope_is_retired)
        {
            queue.pop_front();
            continue;
        }
        if pending.confirmation.as_ref().is_some_and(
            crate::scrobble::OpenSubsonicSubmissionAck::account_scope_retirement_is_pending,
        ) {
            return;
        }
        if pending.kind == crate::open_subsonic::OpenSubsonicScrobbleKind::NowPlaying
            && pending.bridge_durable
        {
            queue.pop_front();
            continue;
        }
        if !pending.bridge_durable {
            if let Some(receipt) = pending.receipt.as_mut() {
                match receipt.try_recv() {
                    Ok(Ok(())) => {
                        pending.receipt = None;
                        pending.bridge_durable = true;
                        continue;
                    }
                    Ok(Err(error)) if wrong_account_scope(&error) => {
                        pending.receipt = None;
                        if pending.kind
                            == crate::open_subsonic::OpenSubsonicScrobbleKind::NowPlaying
                        {
                            queue.pop_front();
                            continue;
                        }
                        request_scope_retirement(pending);
                        return;
                    }
                    Ok(Err(error)) => {
                        tracing::warn!(
                            reason = %error,
                            "music server playback report is waiting for local durability"
                        );
                        pending.receipt = None;
                        return;
                    }
                    Err(tokio::sync::oneshot::error::TryRecvError::Empty) => return,
                    Err(tokio::sync::oneshot::error::TryRecvError::Closed) => {
                        pending.receipt = None;
                        return;
                    }
                }
            }
            let Some(handle) = resolve_handle() else {
                return;
            };
            match handle.queue_scrobble(
                pending.event_id.clone(),
                pending.kind,
                pending.track.clone(),
            ) {
                Ok(receipt) => {
                    pending.receipt = Some(receipt);
                    return;
                }
                Err(_) => return,
            }
        }

        let Some(confirmation) = pending.confirmation.as_ref() else {
            queue.pop_front();
            continue;
        };
        if !confirmation.bridge_marker_is_durable() {
            match confirmation.confirm_bridge_durable() {
                Ok(()) | Err(crate::util::delivery::DeliveryError::Busy) => return,
                Err(crate::util::delivery::DeliveryError::Closed) => {
                    // Pending marker replays against the durable bridge row on restart.
                    queue.pop_front();
                    continue;
                }
                Err(_) => return,
            }
        }
        if !pending.source_ack_durable {
            if let Some(receipt) = pending.source_receipt.as_mut() {
                match receipt.try_recv() {
                    Ok(Ok(())) => {
                        pending.source_receipt = None;
                        pending.source_ack_durable = true;
                        continue;
                    }
                    Ok(Err(error)) if wrong_account_scope(&error) => {
                        pending.source_receipt = None;
                        request_scope_retirement(pending);
                        return;
                    }
                    Ok(Err(error)) => {
                        tracing::warn!(
                            reason = %error,
                            "music server source acknowledgement is waiting for durability"
                        );
                        pending.source_receipt = None;
                        return;
                    }
                    Err(tokio::sync::oneshot::error::TryRecvError::Empty) => return,
                    Err(tokio::sync::oneshot::error::TryRecvError::Closed) => {
                        pending.source_receipt = None;
                        return;
                    }
                }
            }
            let Some(handle) = resolve_handle() else {
                return;
            };
            match handle
                .acknowledge_scrobble_source(pending.event_id.clone(), pending.track.clone())
            {
                Ok(receipt) => {
                    pending.source_receipt = Some(receipt);
                    return;
                }
                Err(_) => return,
            }
        }
        if confirmation.source_marker_is_removed() {
            queue.pop_front();
            continue;
        }
        match confirmation.confirm_source_acknowledged() {
            Ok(()) | Err(crate::util::delivery::DeliveryError::Busy) => return,
            Err(crate::util::delivery::DeliveryError::Closed) => {
                // Source already acked; journal marker replays idempotent finalization on restart.
                queue.pop_front();
                continue;
            }
            Err(_) => return,
        }
    }
}

#[cfg(test)]
fn scrobble_track() -> crate::scrobble::ScrobbleTrack {
    crate::scrobble::ScrobbleTrack {
        key: "server-song".to_owned(),
        open_subsonic_item: None,
        artist: "Artist".to_owned(),
        title: "Song".to_owned(),
        album: None,
        duration_secs: Some(180),
        origin_url: None,
        started_unix: 100,
    }
}

#[cfg(test)]
pub(crate) fn pending(
    event_id: impl Into<String>,
    kind: crate::open_subsonic::OpenSubsonicScrobbleKind,
    confirmation: Option<crate::scrobble::OpenSubsonicSubmissionAck>,
) -> PendingOpenSubsonicScrobble {
    PendingOpenSubsonicScrobble {
        event_id: event_id.into(),
        kind,
        track: scrobble_track(),
        confirmation,
        receipt: None,
        source_receipt: None,
        bridge_durable: false,
        source_ack_durable: false,
    }
}

#[cfg(test)]
impl PendingOpenSubsonicScrobble {
    pub(crate) fn set_receipt(
        &mut self,
        receipt: crate::open_subsonic::OpenSubsonicScrobbleReceipt,
    ) {
        self.receipt = Some(receipt);
    }

    pub(crate) fn set_source_receipt(
        &mut self,
        receipt: crate::open_subsonic::OpenSubsonicScrobbleReceipt,
    ) {
        self.bridge_durable = true;
        self.source_receipt = Some(receipt);
    }

    pub(crate) fn event_id(&self) -> &str {
        &self.event_id
    }
    pub(crate) fn bridge_durable(&self) -> bool {
        self.bridge_durable
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn owner_scrobble_queue_is_bounded_and_ephemeral_reports_yield_first() {
        use crate::open_subsonic::{
            OWNER_PLAYBACK_REPORT_QUEUE_MAX, OpenSubsonicScrobbleKind as Kind,
        };

        let mut queue = std::collections::VecDeque::new();
        for index in 0..OWNER_PLAYBACK_REPORT_QUEUE_MAX {
            queue.push_back(pending(format!("now-{index}"), Kind::NowPlaying, None));
        }
        assert!(super::admit_pending_scrobble(
            &mut queue,
            pending("submission", Kind::Submission, None)
        ));
        assert_eq!(queue.len(), OWNER_PLAYBACK_REPORT_QUEUE_MAX);
        assert!(queue.iter().any(|queued| queued.kind == Kind::Submission));
    }

    #[test]
    fn ready_source_receipt_finalizes_the_journal_marker_offline() {
        use crate::open_subsonic::OpenSubsonicScrobbleKind::Submission;
        use crate::scrobble::OpenSubsonicSubmissionAck;

        for shutdown in [false, true] {
            let (tx, mut rx) = tokio::sync::mpsc::channel(2);
            let ack = OpenSubsonicSubmissionAck::new_with_bridge_marker("played".to_owned(), tx);
            let (reply, receipt) = tokio::sync::oneshot::channel();
            reply.send(Ok(())).unwrap();
            let mut report = pending("played", Submission, Some(ack.clone()));
            report.set_source_receipt(receipt);
            let mut queue = VecDeque::from([report]);
            let offline = || panic!("ready source acknowledgement needs no service handle");
            if shutdown {
                pump_for_shutdown(&mut queue, offline).unwrap();
                assert!(queue.is_empty());
            } else {
                drive(&mut queue, offline);
                drive(&mut queue, offline);
                assert_eq!(queue.len(), 1, "wait for journal durability");
            }
            assert!(!ack.source_marker_is_removed());
            rx.try_recv().unwrap().commit_source_ack_for_test("played");
            assert!(ack.source_marker_is_removed());
            drive(&mut queue, offline);
            assert!(queue.is_empty());
            assert!(rx.is_empty(), "journal finalization must be requested once");
        }
    }

    #[test]
    fn owner_queue_coalesces_ephemeral_reports_and_bounds_submission_backlog() {
        use crate::open_subsonic::{
            OWNER_PLAYBACK_REPORT_QUEUE_MAX, OpenSubsonicScrobbleKind as Kind,
        };

        let mut queue = std::collections::VecDeque::new();
        assert!(admit_pending_scrobble(
            &mut queue,
            pending("now-1", Kind::NowPlaying, None)
        ));
        assert!(admit_pending_scrobble(
            &mut queue,
            pending("now-2", Kind::NowPlaying, None)
        ));
        assert_eq!(queue.len(), 1);
        assert_eq!(queue.front().unwrap().event_id, "now-2");

        queue.clear();
        for index in 0..OWNER_PLAYBACK_REPORT_QUEUE_MAX {
            queue.push_back(pending(
                format!("submission-{index}"),
                Kind::Submission,
                None,
            ));
        }
        assert!(!admit_pending_scrobble(
            &mut queue,
            pending("now-at-cap", Kind::NowPlaying, None)
        ));
        assert_eq!(queue.len(), OWNER_PLAYBACK_REPORT_QUEUE_MAX);
        assert!(queue.iter().all(|queued| queued.kind == Kind::Submission));
    }

    #[test]
    fn owner_queue_retries_a_deferred_submission_after_same_run_capacity_release() {
        use crate::open_subsonic::{
            OWNER_PLAYBACK_REPORT_QUEUE_MAX, OpenSubsonicScrobbleKind as Kind,
        };

        let (confirmation_tx, mut confirmation_rx) = tokio::sync::mpsc::channel(2);
        let _keepalive = confirmation_tx.clone();
        let oldest_confirmation =
            crate::scrobble::OpenSubsonicSubmissionAck::new("oldest".to_owned(), confirmation_tx);
        let mut queue = std::collections::VecDeque::new();
        queue.push_back(pending(
            "oldest",
            Kind::Submission,
            Some(oldest_confirmation),
        ));
        for index in 1..OWNER_PLAYBACK_REPORT_QUEUE_MAX {
            queue.push_back(pending(
                format!("submission-{index}"),
                Kind::Submission,
                None,
            ));
        }

        let newest_confirmation = crate::scrobble::OpenSubsonicSubmissionAck::new(
            "newest".to_owned(),
            _keepalive.clone(),
        );
        assert!(!admit_pending_scrobble(
            &mut queue,
            pending(
                "newest",
                Kind::Submission,
                Some(newest_confirmation.clone())
            )
        ));
        assert_eq!(queue.len(), OWNER_PLAYBACK_REPORT_QUEUE_MAX);
        assert!(queue.iter().any(|queued| queued.event_id == "oldest"));
        assert!(!queue.iter().any(|queued| queued.event_id == "newest"));
        assert!(newest_confirmation.submission_is_deferred());
        assert!(matches!(
            confirmation_rx.try_recv(),
            Err(tokio::sync::mpsc::error::TryRecvError::Empty)
        ));

        queue.pop_front();
        assert!(newest_confirmation.take_deferred_submission());
        assert!(admit_pending_scrobble(
            &mut queue,
            pending(
                "newest",
                Kind::Submission,
                Some(newest_confirmation.clone())
            )
        ));
        assert_eq!(queue.len(), OWNER_PLAYBACK_REPORT_QUEUE_MAX);
        assert_eq!(
            queue
                .iter()
                .filter(|queued| queued.event_id == "newest")
                .count(),
            1
        );

        let duplicate_confirmation =
            crate::scrobble::OpenSubsonicSubmissionAck::new("newest".to_owned(), _keepalive);
        assert!(!admit_pending_scrobble(
            &mut queue,
            pending(
                "newest",
                Kind::Submission,
                Some(duplicate_confirmation.clone())
            )
        ));
        assert!(!duplicate_confirmation.submission_is_deferred());
        assert_eq!(queue.len(), OWNER_PLAYBACK_REPORT_QUEUE_MAX);
    }

    #[test]
    fn scope_retirement_is_distinct_and_only_matches_wrong_account_scope() {
        use crate::open_subsonic::{OpenSubsonicScrobbleKind as Kind, ServerError, ServiceError};

        let (ack_tx, mut ack_rx) = tokio::sync::mpsc::channel(2);
        let confirmation =
            crate::scrobble::OpenSubsonicSubmissionAck::new("old-a".to_owned(), ack_tx);
        let stale = pending("old-a", Kind::Submission, Some(confirmation.clone()));
        let mismatch = ServiceError::Server(ServerError::WrongAccountScope);

        assert!(super::wrong_account_scope(&mismatch));
        assert!(!super::wrong_account_scope(&ServiceError::InvalidSetup));
        super::request_scope_retirement(&stale);
        assert!(confirmation.account_scope_retirement_is_pending());
        assert!(!confirmation.bridge_marker_is_durable());
        assert!(ack_rx.try_recv().is_ok());

        confirmation.mark_account_scope_retired();
        assert!(confirmation.account_scope_is_retired());

        let ephemeral = pending("now-a", Kind::NowPlaying, None);
        super::request_scope_retirement(&ephemeral);
        assert!(matches!(
            ack_rx.try_recv(),
            Err(tokio::sync::mpsc::error::TryRecvError::Empty)
        ));
    }

    #[test]
    fn ready_receipts_advance_offline_before_resolving_the_next_handle() {
        use crate::open_subsonic::OpenSubsonicScrobbleKind as Kind;
        for shutdown in [false, true] {
            let (reply, receipt) = tokio::sync::oneshot::channel();
            reply.send(Ok(())).unwrap();
            let mut complete = pending("complete", Kind::NowPlaying, None);
            complete.set_receipt(receipt);
            let mut queue = VecDeque::from([complete, pending("waiting", Kind::Submission, None)]);
            let calls = std::cell::Cell::new(0);
            let offline = || {
                calls.set(calls.get() + 1);
                None
            };
            if shutdown {
                pump_for_shutdown(&mut queue, offline).unwrap();
            } else {
                drive(&mut queue, offline);
            }
            assert_eq!(calls.get(), 1);
            assert_eq!(queue.len(), 1);
            assert_eq!(queue[0].event_id, "waiting");
        }
    }
}
