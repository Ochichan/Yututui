use super::super::sessions::{SessionLine, SessionTuning, SubscribeIngress, test_register};
use super::*;

fn view(queue: &Queue) -> CoreView<'_> {
    test_view(queue)
}

#[test]
fn daemon_settings_snapshot_maps_live_player_long_form_seek_status() {
    use crate::config::LongFormSeekOptimization;
    use crate::player::long_form_seek::{CacheEffectiveState, CacheReason, CacheStatus};

    let queue = Queue::default();
    let mut config = crate::config::Config::default();
    config.audio.mpv.long_form_seek_optimization = LongFormSeekOptimization::On;
    let mut daemon = view(&queue);
    daemon.owner_mode = InstanceMode::Daemon;
    daemon.config = Box::leak(Box::new(config));
    daemon.long_form_seek_status = Some(CacheStatus {
        requested: LongFormSeekOptimization::Auto,
        effective: CacheEffectiveState::DiskActive,
        reason: CacheReason::AutoUncachedSeek,
        file_generation: Some(7),
        policy_revision: 11,
        file_cache_bytes: 42,
        peak_file_cache_bytes: 84,
    });

    let settings = settings_model(&daemon, 2);
    assert_eq!(
        settings.audio.long_form_seek_optimization,
        Some(LongFormSeekOptimization::On)
    );
    assert_eq!(
        settings.audio.long_form_seek_effective,
        Some(super::super::proto::LongFormSeekEffective::DiskActive)
    );
    assert_eq!(
        settings.audio.long_form_seek_reason,
        Some(super::super::proto::LongFormSeekReason::AutoUncachedSeek)
    );
}

#[test]
fn standalone_tui_settings_snapshot_maps_live_player_long_form_seek_status() {
    use crate::config::LongFormSeekOptimization;
    use crate::player::long_form_seek::{CacheEffectiveState, CacheReason, CacheStatus};

    let queue = Queue::default();
    let mut config = crate::config::Config::default();
    config.audio.mpv.long_form_seek_optimization = LongFormSeekOptimization::Auto;
    let mut tui = view(&queue);
    tui.owner_mode = InstanceMode::StandaloneTui;
    tui.config = Box::leak(Box::new(config));
    tui.long_form_seek_status = Some(CacheStatus {
        requested: LongFormSeekOptimization::Auto,
        effective: CacheEffectiveState::DiskActive,
        reason: CacheReason::AutoUncachedSeek,
        file_generation: Some(3),
        policy_revision: 5,
        file_cache_bytes: 128,
        peak_file_cache_bytes: 256,
    });

    let settings = settings_model(&tui, 4);
    assert_eq!(
        settings.audio.long_form_seek_optimization,
        Some(LongFormSeekOptimization::Auto)
    );
    assert_eq!(
        settings.audio.long_form_seek_effective,
        Some(super::super::proto::LongFormSeekEffective::DiskActive)
    );
    assert_eq!(
        settings.audio.long_form_seek_reason,
        Some(super::super::proto::LongFormSeekReason::AutoUncachedSeek)
    );
}

fn song(id: &str) -> Song {
    Song::remote(id, format!("t-{id}"), "a", "3:45")
}

fn drain(rx: &mut tokio::sync::mpsc::Receiver<SessionLine>) -> Vec<SessionLine> {
    let mut out = Vec::new();
    while let Ok(line) = rx.try_recv() {
        out.push(line);
    }
    out
}

fn kinds(lines: &[SessionLine]) -> Vec<String> {
    lines
        .iter()
        .map(|line| match line {
            SessionLine::Raw(bytes) | SessionLine::TrackedRaw { bytes, .. } => format!(
                "raw:{}",
                String::from_utf8_lossy(bytes)
                    .split_once('"')
                    .map(|_| "frame")
                    .unwrap_or("?")
            ),
            SessionLine::Event { topic, .. } => format!("event:{}", topic.wire_str()),
        })
        .collect()
}

fn admit(session: &RemoteSessionRef, page_id: Option<&str>) {
    assert_eq!(
        session.admit_subscribe(page_id, || Some(true)),
        SubscribeIngress::Accepted
    );
}

fn settings_revs(lines: &[SessionLine]) -> Vec<u64> {
    lines
        .iter()
        .filter_map(|line| match line {
            SessionLine::Event {
                topic: Topic::Settings,
                payload,
                ..
            } => serde_json::from_slice::<serde_json::Value>(payload)
                .ok()
                .and_then(|event| event["model"]["rev"].as_u64()),
            _ => None,
        })
        .collect()
}

#[test]
fn seek_landing_pushes_one_correction_while_ordinary_progress_stays_quiet() {
    let (hub, session, mut rx) = test_register(SessionTuning::default());
    let mut publisher = Publisher::new(hub);
    let mut queue = Queue::default();
    queue.set(vec![song("playing")], 0);
    let mut current = view(&queue);
    current.elapsed_ms = Some(60_000);
    publisher.observe(&current);
    admit(&session, None);
    assert!(publisher.handle_subscribe(&current, &session, None, 1, &[Topic::Player]));
    let initial = drain(&mut rx);
    let SessionLine::Event { payload, .. } = &initial[0] else {
        panic!("missing snapshot")
    };
    assert!(!String::from_utf8_lossy(payload).contains("seek_landed"));
    current.elapsed_ms = Some(60_375);
    publisher.observe(&current);
    assert!(drain(&mut rx).is_empty());
    current.seek_landed = true;
    publisher.observe(&current);
    current.elapsed_ms = Some(61_000);
    publisher.observe(&current);
    let events = drain(&mut rx);
    let [SessionLine::Event { payload, .. }] = events.as_slice() else {
        panic!("expected exactly one landing");
    };
    let PushEvent::PlayerSnapshot { model } = serde_json::from_slice(payload).unwrap() else {
        panic!("expected a player snapshot");
    };
    assert!(model.seek_landed);
    assert_eq!(model.position_epoch, current.position_epoch);
    assert_eq!(model.elapsed_ms, Some(60_375));
}

#[test]
fn delayed_subscribe_is_page_gated_and_new_page_gets_a_fresh_snapshot() {
    let (hub, session, mut rx) = test_register(SessionTuning::default());
    let mut publisher = Publisher::new(hub);
    let mut queue = Queue::default();

    admit(&session, Some("page-a"));
    admit(&session, Some("page-b"));
    queue.set(vec![song("fresh-b")], 0);

    assert!(!publisher.handle_subscribe(
        &view(&queue),
        &session,
        Some("page-a"),
        1,
        &[Topic::Queue],
    ));
    assert!(
        drain(&mut rx).is_empty(),
        "stale A must be completely inert"
    );

    assert!(publisher.handle_subscribe(
        &view(&queue),
        &session,
        Some("page-b"),
        2,
        &[Topic::Queue],
    ));
    let lines = drain(&mut rx);
    assert_eq!(kinds(&lines), vec!["event:queue", "raw:frame"]);
    let SessionLine::Event { payload, .. } = &lines[0] else {
        panic!("B must receive a fresh queue snapshot");
    };
    let PushEvent::QueueSnapshot { model } = serde_json::from_slice::<PushEvent>(payload).unwrap()
    else {
        panic!("B must receive a queue snapshot");
    };
    assert_eq!(model.items[0].video_id, "fresh-b");
}

#[test]
fn owner_can_park_projection_work_without_model_subscribers() {
    let (hub, session, mut rx) = test_register(SessionTuning::default());
    let mut publisher = Publisher::new(hub);
    let queue = Queue::default();

    assert!(
        publisher.should_observe(false),
        "first turn primes baselines"
    );
    publisher.observe(&view(&queue));
    assert!(
        !publisher.should_observe(false),
        "an empty queue at revision zero must not force perpetual observation"
    );

    publisher.handle_subscribe(&view(&queue), &session, None, 1, &[Topic::Player]);
    drain(&mut rx);
    assert!(
        publisher.should_observe(false),
        "active model subscriber stays observed"
    );
}

#[test]
fn late_settings_subscriber_still_sees_changes() {
    let (hub, session, mut rx) = test_register(SessionTuning::default());
    let mut publisher = Publisher::new(hub);
    let mut queue = Queue::default();
    queue.set(vec![song("a")], 0);

    publisher.observe(&view(&queue));

    let mut v = view(&queue);
    v.eq_preset = "Rock";
    publisher.observe(&v);
    assert!(
        drain(&mut rx).is_empty(),
        "no subscriber yet → nothing pushed"
    );

    publisher.handle_subscribe(&v, &session, None, 1, &[Topic::Settings]);
    let initial = drain(&mut rx);
    assert!(
        kinds(&initial).contains(&"event:settings".to_string()),
        "a new Settings subscriber receives the current snapshot despite the serialize gate"
    );
    assert_eq!(
        settings_revs(&initial),
        vec![1],
        "subscribe reports the existing owner revision without mutating observer baselines"
    );

    publisher.observe(&v);
    let follow_up = drain(&mut rx);
    assert_eq!(settings_revs(&follow_up), vec![2]);

    v.eq_preset = "Jazz";
    publisher.observe(&v);
    let changed = drain(&mut rx);
    assert!(
        kinds(&changed).contains(&"event:settings".to_string()),
        "a subscribed settings change still pushes"
    );
    assert_eq!(settings_revs(&changed), vec![3]);
}

#[test]
fn lyrics_publish_retains_for_subscribe_and_broadcasts_only_when_subscribed() {
    use super::super::proto::LyricLineModel;
    let (hub, session, mut rx) = test_register(SessionTuning::default());
    let mut publisher = Publisher::new(hub);
    let queue = Queue::default();

    assert!(!publisher.lyrics_subscribed());
    publisher.publish_lyrics(
        Some("v1".to_owned()),
        vec![LyricLineModel {
            ms: Some(5_000),
            text: "line".to_owned(),
        }],
    );
    assert!(drain(&mut rx).is_empty(), "no subscriber → no broadcast");

    publisher.handle_subscribe(&view(&queue), &session, None, 1, &[Topic::Lyrics]);
    let lines = drain(&mut rx);
    assert_eq!(kinds(&lines), vec!["event:lyrics", "raw:frame"]);
    let SessionLine::Event { payload, .. } = &lines[0] else {
        panic!("expected the retained lyrics snapshot");
    };
    match serde_json::from_slice::<PushEvent>(payload).unwrap() {
        PushEvent::LyricsSnapshot { video_id, lines } => {
            assert_eq!(video_id.as_deref(), Some("v1"));
            assert_eq!(lines.len(), 1);
            assert_eq!(lines[0].ms, Some(5_000));
        }
        other => panic!("unexpected event {other:?}"),
    }
    assert!(publisher.lyrics_subscribed());

    publisher.publish_lyrics(Some("v2".to_owned()), Vec::new());
    let lines = drain(&mut rx);
    assert_eq!(kinds(&lines), vec!["event:lyrics"]);
}
