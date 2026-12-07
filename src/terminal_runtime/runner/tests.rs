use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

use crate::app::{App, Mode, Msg, PlayerMsg};

use super::*;

#[test]
fn uncertain_recorder_inventory_has_an_actionable_startup_status() {
    let _guard = crate::i18n::lock_for_test();
    let report = crate::recorder::job::RecoveryReport {
        admission_uncertain: true,
        warnings: vec!["registry enumeration failed".to_owned()],
        ..Default::default()
    };

    let status = recorder_capacity_blocked_status(&report);

    assert!(status.contains("inventory is uncertain"));
    assert!(status.contains("registry enumeration failed"));
    assert!(!status.contains("0 pending / 0 bytes"));
}

#[test]
fn normal_quit_requests_owner_exit_without_an_external_signal() {
    let mut app = App::new(50);
    let shutdown = player::lifetime::ShutdownLatch::new();

    assert!(!owner_exit_requested(&app, &shutdown));
    app.should_quit = true;
    assert!(owner_exit_requested(&app, &shutdown));
}

#[test]
fn beginner_tour_requires_both_a_writer_lease_and_a_config_destination() {
    assert!(beginner_profile_persistable(false, true));
    assert!(!beginner_profile_persistable(true, true));
    assert!(!beginner_profile_persistable(false, false));

    let mut app = App::new(50);
    app.config.beginner_mode = true;
    app.prepare_beginner_onboarding(beginner_profile_persistable(false, false));
    assert!(!app.onboarding.active());
}

#[tokio::test]
async fn quit_during_player_startup_aborts_and_reaps_the_producer() {
    struct DropFlag(Arc<AtomicBool>);

    impl Drop for DropFlag {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    let future_dropped = Arc::new(AtomicBool::new(false));
    let future_completed = Arc::new(AtomicBool::new(false));
    let (started_tx, started_rx) = tokio::sync::oneshot::channel();
    let (release_tx, release_rx) = tokio::sync::oneshot::channel();
    let drop_flag = Arc::clone(&future_dropped);
    let completed = Arc::clone(&future_completed);
    let mut startup = spawn_player_startup(async move {
        let _drop_flag = DropFlag(drop_flag);
        let _ = started_tx.send(());
        let _ = release_rx.await;
        completed.store(true, Ordering::SeqCst);
        Err("late player startup".to_owned())
    });

    started_rx.await.expect("startup future entered");
    startup.cancel_and_join().await;

    assert!(future_dropped.load(Ordering::SeqCst));
    assert!(!future_completed.load(Ordering::SeqCst));
    assert!(startup.ready_rx.is_none());
    assert!(startup.task.is_none());
    assert!(release_tx.send(()).is_err());
}

#[test]
fn perf_stats_track_draws_and_reset_after_log_window() {
    let mut stats = PerfStats {
        enabled: false,
        last_log: Instant::now() - Duration::from_secs(10),
        frames: 0,
        ime_fast_scrubs: 0,
        draw_total: Duration::ZERO,
        draw_max: Duration::ZERO,
        art_resizes: 0,
    };
    stats.record_draw(Duration::from_millis(7));
    stats.record_art_resize();
    stats.record_ime_fast_scrub();
    assert_eq!(stats.frames, 0);
    assert_eq!(stats.art_resizes, 0);
    assert_eq!(stats.ime_fast_scrubs, 0);

    stats.enabled = true;
    stats.record_draw(Duration::from_millis(7));
    stats.record_draw(Duration::from_millis(11));
    stats.record_art_resize();
    stats.record_ime_fast_scrub();
    assert_eq!(stats.frames, 2);
    assert_eq!(stats.draw_total, Duration::from_millis(18));
    assert_eq!(stats.draw_max, Duration::from_millis(11));
    assert_eq!(stats.art_resizes, 1);
    assert_eq!(stats.ime_fast_scrubs, 1);

    stats.maybe_log(&App::new(100));
    assert_eq!(stats.frames, 0);
    assert_eq!(stats.draw_total, Duration::ZERO);
    assert_eq!(stats.draw_max, Duration::ZERO);
    assert_eq!(stats.art_resizes, 0);
    assert_eq!(stats.ime_fast_scrubs, 0);
}

#[test]
fn coalesced_local_inputs_drain_navigation_and_defer_non_coalesceable_events() {
    use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};

    let mut app = App::new(100);
    let mut translator = event::Translator::default();
    let mut deferred = None;
    let mut queue = VecDeque::from(vec![
        Event::Key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE)),
        Event::Key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE)),
        Event::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
        Event::Key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE)),
    ]);

    let first = Msg::Key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    let batch = drain_coalesced_local_inputs(
        &first,
        &mut || queue.pop_front(),
        &mut translator,
        (1, 1),
        &mut app,
        &mut deferred,
    );

    assert_eq!(batch.len(), 2, "two adjacent Down keys should coalesce");
    assert!(
        matches!(deferred, Some(Msg::Key(k)) if k.code == KeyCode::Enter),
        "Enter must stop coalescing and be preserved for the next turn"
    );
    assert_eq!(
        queue.len(),
        1,
        "events after Enter must remain untouched in the channel"
    );
}

#[test]
fn coalesced_local_inputs_respect_bound_and_skip_ctrl_scroll_zoom() {
    use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};

    let mut app = App::new(100);
    let mut translator = event::Translator::default();
    let mut deferred = None;
    let mut queue: VecDeque<Event> = (0..(MAX_COALESCED_LOCAL_INPUTS + 5))
        .map(|_| Event::Key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE)))
        .collect();

    let first = Msg::Key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    let batch = drain_coalesced_local_inputs(
        &first,
        &mut || queue.pop_front(),
        &mut translator,
        (1, 1),
        &mut app,
        &mut deferred,
    );

    assert_eq!(batch.len(), MAX_COALESCED_LOCAL_INPUTS);
    assert!(deferred.is_none());
    assert_eq!(queue.len(), 5);
    assert!(!is_coalesceable_local_msg(&Msg::MouseScroll {
        up: true,
        col: 1,
        row: 1,
        ctrl: true,
    }));
    assert!(is_coalesceable_local_msg(&Msg::MouseScroll {
        up: true,
        col: 1,
        row: 1,
        ctrl: false,
    }));
}

fn ambient_animation_app() -> App {
    let mut app = App::new(100);
    app.mode = Mode::Search;
    app.config.animations.master = true;
    app.config.animations.caret = true;
    app.config.animations.fps = 30;
    app
}

#[tokio::test]
async fn reactivation_before_deadline_keeps_the_existing_interval_grid() {
    let mut app = ambient_animation_app();
    // A distant first deadline makes this structural test independent of wall-clock load.
    let first_due = tokio::time::Instant::now() + Duration::from_secs(3_600);
    let mut interval = anim_interval_at(first_due, 30);
    let mut fps = 30;

    app.update(Msg::Focus(false));
    assert!(!sync_animation_interval(&mut app, &mut fps, &mut interval));
    app.update(Msg::Focus(true));
    assert!(!sync_animation_interval(&mut app, &mut fps, &mut interval));
    assert_eq!(interval.period(), Duration::from_millis(33));
    assert_eq!(app.anim_frame(), 0);

    // The same synchronization seam does rebuild on the sole approved trigger.
    app.config.animations.fps = 60;
    assert!(sync_animation_interval(&mut app, &mut fps, &mut interval));
    assert_eq!(fps, 60);
    assert_eq!(interval.period(), Duration::from_millis(16));
}

#[tokio::test]
async fn ime_scrub_clock_parks_after_the_event_armed_burst() {
    // An earlier revision kept this clock permanent because "some terminals repaint preedit
    // without sending any event". The CPU-plan UI/UX ledger explicitly approved the reverse
    // trade-off (event-armed bursts, a rare ghost may persist until the next event), so the
    // burst is back: this test now pins the burst contract instead of clock permanence.
    let interval = ime_scrub_interval();
    assert_eq!(IME_SCRUB_PERIOD, Duration::from_millis(80));
    assert_eq!(interval.period(), Duration::from_millis(80));

    let mut app = App::new(50);
    assert!(
        app.should_scrub_ime_preedit(),
        "launch starts armed so the first 640 ms match the old always-on clock"
    );
    for _ in 0..app::IME_SCRUB_BURST_TICKS {
        assert!(app.should_scrub_ime_preedit());
        app.consume_ime_scrub_tick();
    }
    assert!(
        !app.should_scrub_ime_preedit(),
        "an exhausted burst parks the select arm — a static idle screen has zero scrub wakes"
    );

    // Any terminal event re-arms the full burst.
    app.arm_ime_scrub_burst();
    assert!(app.should_scrub_ime_preedit());
    app.consume_ime_scrub_tick();
    app.arm_ime_scrub_burst();
    for _ in 0..app::IME_SCRUB_BURST_TICKS {
        assert!(app.should_scrub_ime_preedit(), "re-arm resets the counter");
        app.consume_ime_scrub_tick();
    }
    assert!(!app.should_scrub_ime_preedit());
}

#[test]
fn reducer_turn_gate_catches_visible_updates_that_do_not_set_dirty() {
    let mut app = App::new(100);
    app.dirty = false;
    let status = crate::update::UpdateStatus {
        current: "1.0.0".to_owned(),
        latest: "v1.0.1".to_owned(),
        available: true,
        first_seen: false,
        method: crate::update::InstallMethod::Cargo,
    };

    let msg = Msg::UpdateChecked(status);
    let mut reducer_turn_unrendered = false;
    arm_unrendered_reducer_turn(&mut reducer_turn_unrendered, &msg);
    let _ = app.update(msg);

    assert!(
        !app.dirty,
        "this persistent surface update intentionally skips dirty"
    );
    assert!(app.overlays.update_status.is_some());
    assert!(reducer_turn_unrendered);
    assert!(ime_scrub_requires_full_draw(&app, reducer_turn_unrendered));
    assert!(
        !ime_scrub_requires_full_draw(&app, false),
        "after a successful full draw the same stable non-Local state may use the fast path"
    );
}

#[test]
fn only_adjacent_time_and_cache_messages_share_an_owner_turn() {
    let first = Msg::Player(PlayerMsg::TimePos(7.0));
    let mut adjacent = BufferedWorkerEvents::default();
    adjacent.extend([RuntimeEvent::App(Msg::Player(PlayerMsg::CacheTime(Some(
        9.0,
    ))))]);
    assert!(matches!(
        take_adjacent_player_progress_pair(&first, &mut adjacent, |_| true),
        Some(Msg::Player(PlayerMsg::CacheTime(Some(9.0))))
    ));
    assert!(adjacent.pop_front().is_none());

    let mut intervening = BufferedWorkerEvents::default();
    intervening.extend([
        RuntimeEvent::App(Msg::Player(PlayerMsg::Duration(Some(180.0)))),
        RuntimeEvent::App(Msg::Player(PlayerMsg::CacheTime(Some(9.0)))),
    ]);
    assert!(take_adjacent_player_progress_pair(&first, &mut intervening, |_| true).is_none());
    assert!(matches!(
        intervening.pop_front(),
        Some(RuntimeEvent::App(Msg::Player(PlayerMsg::Duration(Some(
            180.0
        )))))
    ));

    let reverse = Msg::Player(PlayerMsg::CacheTime(Some(9.0)));
    let mut adjacent = BufferedWorkerEvents::default();
    adjacent.extend([RuntimeEvent::App(Msg::Player(PlayerMsg::TimePos(7.0)))]);
    assert!(matches!(
        take_adjacent_player_progress_pair(&reverse, &mut adjacent, |_| true),
        Some(Msg::Player(PlayerMsg::TimePos(7.0)))
    ));
}

#[test]
fn progress_turns_skip_media_and_remote_projection_but_keep_scrobble_heartbeat() {
    for first in [
        Msg::Player(PlayerMsg::TimePos(7.0)),
        Msg::Player(PlayerMsg::CacheTime(Some(9.0))),
    ] {
        let plan = ObserverPlan::for_messages(&first, None);
        assert!(!plan.project_state, "progress must skip projection");
        assert!(
            plan.drive_scrobble_heartbeat,
            "progress must retain the 1 Hz scrobble clock"
        );
    }

    let first = Msg::Player(PlayerMsg::TimePos(7.0));
    let paired = Msg::Player(PlayerMsg::CacheTime(Some(9.0)));
    assert_eq!(
        ObserverPlan::for_messages(&first, Some(&paired)),
        ObserverPlan::PROGRESS,
        "coalescing the two clocks must not re-enable projection"
    );

    assert_eq!(
        ObserverPlan::for_messages(&Msg::StatusTick, None),
        ObserverPlan::INERT
    );
    assert_eq!(
        ObserverPlan::for_messages(&Msg::LyricsTick, None),
        ObserverPlan::INERT
    );
    assert_eq!(
        ObserverPlan::for_messages(&Msg::Player(PlayerMsg::Duration(Some(180.0))), None,),
        ObserverPlan::PROJECTED,
        "a real media facet still runs media/remote observers"
    );
}

#[test]
fn draw_cycle_and_transient_error_helpers_are_stable() {
    let mut app = App::new(100);
    finish_draw_cycle(&mut app);
    assert!(!app.dirty);

    let error = std::io::Error::from(std::io::ErrorKind::BrokenPipe);
    assert!(!is_transient_terminal_draw_error(&error));
}
