use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU64, Ordering},
};

use tokio::sync::mpsc::Receiver;
use tokio::sync::watch;

use super::conductor::{Conductor, DeckSettings, ExtraDeck};
use super::gate::EventGate;
use super::proof::ExtraProof;
use crate::crossfade::{FadeLength, OverlapBlocker, TrackHandoff};
use crate::player::long_form_seek::CacheReason;
use crate::player::{EventSink, PlayerCmd, PlayerEvent};
use std::sync::Mutex;

mod black_box;

fn collecting_sink() -> (EventSink, Arc<Mutex<Vec<PlayerEvent>>>) {
    let collected = Arc::new(Mutex::new(Vec::new()));
    let events = Arc::clone(&collected);
    let sink: EventSink = Arc::new(move |event| {
        events
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(event);
    });
    (sink, collected)
}

fn take(collected: &Arc<Mutex<Vec<PlayerEvent>>>) -> Vec<PlayerEvent> {
    collected
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .drain(..)
        .collect()
}

#[test]
fn event_gate_drops_volume_while_fading() {
    let gate = EventGate::new(Arc::new(AtomicU64::new(2)));
    gate.fading.store(true, Ordering::Release);
    let (sink, collected) = collecting_sink();

    gate.emit(false, PlayerEvent::Volume(40.0), &sink);
    assert!(take(&collected).is_empty());

    gate.fading.store(false, Ordering::Release);
    gate.emit(false, PlayerEvent::Volume(40.0), &sink);
    let events = take(&collected);
    assert_eq!(events.len(), 1);
    assert!(matches!(&events[0], PlayerEvent::Volume(v) if *v == 40.0));
}

fn overlap_load(url: &str) -> PlayerCmd {
    PlayerCmd::Load(
        crate::player::PlaybackLoad::new(url, crate::player::MediaSourceContext::OnDemand)
            .with_handoff(TrackHandoff::Overlap {
                fade: FadeLength::from_tenths(10).expect("test fade"),
            }),
    )
}

fn cut_load(url: &str) -> PlayerCmd {
    PlayerCmd::Load(crate::player::PlaybackLoad::new(
        url,
        crate::player::MediaSourceContext::OnDemand,
    ))
}

fn take_cmds(rx: &mut Receiver<PlayerCmd>) -> Vec<PlayerCmd> {
    let mut cmds = Vec::new();
    while let Ok(cmd) = rx.try_recv() {
        cmds.push(cmd);
    }
    cmds
}

fn load_url(cmd: &PlayerCmd) -> Option<&str> {
    match cmd {
        PlayerCmd::Load(load) => Some(load.as_str()),
        _ => None,
    }
}

fn load_is_cut(cmd: &PlayerCmd) -> bool {
    matches!(
        cmd,
        PlayerCmd::Load(load) if matches!(load.handoff(), TrackHandoff::Cut)
    )
}

struct Harness {
    conductor: Conductor,
    primary_rx: Receiver<PlayerCmd>,
    extra_rx: Receiver<PlayerCmd>,
    gate: Arc<EventGate>,
}

fn harness() -> Harness {
    let (primary_tx, primary_rx) =
        crate::util::backpressure::bounded_channel(crate::util::backpressure::PLAYER_CMD_QUEUE);
    let (extra_tx, extra_rx) =
        crate::util::backpressure::bounded_channel(crate::util::backpressure::PLAYER_CMD_QUEUE);
    let (proof_tx, _proof_rx) = tokio::sync::mpsc::channel(8);
    let gate = EventGate::with_proof(Arc::new(AtomicU64::new(4)), Some(proof_tx));
    let (sink, _) = collecting_sink();
    let (_fg_tx, fg_rx) = watch::channel(0);
    let conductor = Conductor {
        primary_tx,
        primary_available: true,
        extra: Some(ExtraDeck {
            tx: extra_tx,
            _mpv: None,
        }),
        extra_is_lead: false,
        extra_has_file: false,
        fade: None,
        volume: 100,
        settings: DeckSettings::with_volume(100),
        next_deck_generation: 1,
        warming: None,
        gate: Arc::clone(&gate),
        emit: sink,
        audio: crate::config::MpvAudioRuntimeConfig::default(),
        overlap_enabled: true,
        cookies_file: None,
        standby_cache_args: Vec::new(),
        intentional_close: Arc::new(AtomicBool::new(false)),
        file_generation_rx: fg_rx,
        pending_overlap: None,
        standby_spawn: None,
    };
    Harness {
        conductor,
        primary_rx,
        extra_rx,
        gate,
    }
}

#[tokio::test]
async fn enabling_overlap_warms_a_standby() {
    let mut h = harness();
    h.conductor.extra = None;
    h.conductor.standby_spawn = Some(|| Err(OverlapBlocker::Mpv));

    assert!(
        h.conductor
            .handle_command(PlayerCmd::SetOverlap(true))
            .await
    );

    assert!(
        h.conductor.warming.is_some(),
        "enabling overlap must prepare the standby before the next overlap window"
    );
}

#[tokio::test]
async fn transport_closed_failed_overlap_drops_dead_standby() {
    let mut h = harness();
    assert!(
        h.conductor
            .handle_command(overlap_load("/music/b.flac"))
            .await
    );
    drop(h.extra_rx);
    let epoch = h
        .conductor
        .pending_overlap
        .as_ref()
        .expect("overlap is pending")
        .epoch;
    h.conductor
        .apply_extra_proof(ExtraProof::TransportClosed {
            epoch,
            from_extra: true,
        })
        .await;
    assert!(
        h.conductor.extra.is_none(),
        "standby TransportClosed must drop the dead extra deck"
    );
    assert!(!h.conductor.extra_is_lead);
    assert!(h.conductor.pending_overlap.is_none());
    h.conductor.standby_spawn = Some(|| Err(OverlapBlocker::Mpv));
    let survived = h
        .conductor
        .handle_command(overlap_load("/music/c.flac"))
        .await;
    assert!(
        survived,
        "next overlap must Cut-fall back instead of ending the conductor"
    );
    let primary = take_cmds(&mut h.primary_rx);
    assert!(
        primary
            .iter()
            .any(|cmd| load_url(cmd) == Some("/music/c.flac") && load_is_cut(cmd)),
        "dead standby must Cut the next destination onto primary"
    );
}

#[test]
fn observe_pending_does_not_fail_replacement_from_stale_error() {
    let (proof_tx, mut proof_rx) = tokio::sync::mpsc::channel(8);
    let gate = EventGate::with_proof(Arc::new(AtomicU64::new(4)), Some(proof_tx));
    let first = gate.arm_pending(true, 4);
    let second = gate.arm_pending(true, 9);
    assert_ne!(first, second);
    let (sink, _) = collecting_sink();
    gate.emit(
        true,
        PlayerEvent::file_scoped(4, PlayerEvent::Error("stale dest".to_owned())),
        &sink,
    );
    assert!(
        proof_rx.try_recv().is_err(),
        "old-generation Error must not stamp Failed with the replacement epoch"
    );
    gate.emit(
        true,
        PlayerEvent::file_scoped(9, PlayerEvent::Error("incoming dest".to_owned())),
        &sink,
    );
    assert!(matches!(
        proof_rx.try_recv(),
        Ok(ExtraProof::Failed { epoch }) if epoch == second
    ));
    gate.emit(
        true,
        PlayerEvent::TransportClosed("dead extra".to_owned()),
        &sink,
    );
    assert!(matches!(
        proof_rx.try_recv(),
        Ok(ExtraProof::TransportClosed { epoch, .. }) if epoch == second
    ));
}

#[test]
fn only_the_pending_incoming_deck_can_report_overlap_failure() {
    let (proof_tx, mut proof_rx) = tokio::sync::mpsc::channel(8);
    let gate = EventGate::with_proof(Arc::new(AtomicU64::new(4)), Some(proof_tx));
    gate.arm_pending(true, 4);
    let (sink, collected) = collecting_sink();

    gate.emit(
        false,
        PlayerEvent::TransportClosed("outgoing closed".to_owned()),
        &sink,
    );
    assert!(matches!(
        proof_rx.try_recv(),
        Ok(ExtraProof::DeckClosed { from_extra: false })
    ));

    gate.emit(
        true,
        PlayerEvent::Error("incoming failed".to_owned()),
        &sink,
    );
    assert!(matches!(
        proof_rx.try_recv(),
        Ok(ExtraProof::Failed { epoch: _ })
    ));
    assert!(
        take(&collected).is_empty(),
        "deck-local terminal events must be converted into fallback proof, not leaked"
    );
}

#[tokio::test]
async fn disabling_overlap_keeps_playing_extra_lead_until_next_cut() {
    let mut h = harness();
    h.conductor.set_extra_is_lead(true);
    h.conductor.extra_has_file = true;
    assert!(
        h.conductor
            .handle_command(PlayerCmd::SetOverlap(false))
            .await
    );
    assert!(
        h.conductor.extra_is_lead,
        "Off after a completed overlap must keep extra as lead"
    );
    assert!(
        h.gate.extra_is_lead.load(Ordering::Acquire),
        "event gate must keep extra as lead so TimePos still flows"
    );
    assert!(
        h.conductor.extra.is_some(),
        "Off must not drop the deck that still owns the current file"
    );
    let extra = take_cmds(&mut h.extra_rx);
    assert!(
        extra.iter().all(|cmd| !matches!(cmd, PlayerCmd::Stop)),
        "Off mid-track must not Stop the extra lead"
    );
    assert!(take_cmds(&mut h.primary_rx).is_empty());

    assert!(h.conductor.handle_command(cut_load("/music/c.flac")).await);
    assert!(!h.conductor.extra_is_lead);
    let extra = take_cmds(&mut h.extra_rx);
    assert!(
        extra.iter().any(|cmd| matches!(cmd, PlayerCmd::Stop)),
        "next Cut stops the retired extra lead"
    );
    let primary = take_cmds(&mut h.primary_rx);
    assert!(
        primary
            .iter()
            .any(|cmd| load_url(cmd) == Some("/music/c.flac") && load_is_cut(cmd)),
        "Off then next Cut must play on primary"
    );
}

#[test]
fn event_gate_forwards_cache_emergencies_from_the_non_lead_deck() {
    let gate = EventGate::new(Arc::new(AtomicU64::new(2)));
    let (sink, collected) = collecting_sink();

    gate.emit(
        true,
        PlayerEvent::CacheEmergency {
            file_generation: 1,
            position_secs: 8.0,
            paused: false,
            reason: CacheReason::DisableFailed,
        },
        &sink,
    );
    gate.emit(
        true,
        PlayerEvent::CacheReplacementEmergency {
            reason: CacheReason::PropertyTimeout,
        },
        &sink,
    );
    let events = take(&collected);
    assert_eq!(events.len(), 2);
    assert!(matches!(
        &events[0],
        PlayerEvent::CacheEmergency {
            file_generation: 1,
            position_secs,
            paused: false,
            reason: CacheReason::DisableFailed
        } if *position_secs == 8.0
    ));
    assert!(matches!(
        &events[1],
        PlayerEvent::CacheReplacementEmergency {
            reason: CacheReason::PropertyTimeout
        }
    ));
}
