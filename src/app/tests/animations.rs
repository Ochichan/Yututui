use super::*;

/// Every animation flag on, every one-shot mid-flight, every screen and overlay, several
/// terminal sizes (down to tiny), several frames into the windows, plus a retro pass — all
/// of it must render without panicking. This is the smoke net for the direct-cell overlay
/// effects (bursts, flashes, fades, sparkles), whose coordinate math is easiest to get wrong
/// at edge sizes.

#[test]
fn all_animations_on_render_every_view_without_panic() {
    let _guard = crate::i18n::lock_for_test();
    let mut app = app_playing(3, 0);
    app.playback.paused = false;
    app.playback.seed_time_pos(Some(30.0));
    app.playback.seed_time_pos_at(Some(Instant::now()));
    app.playback.duration = Some(120.0);

    let a = &mut app.config.animations;
    a.master = true;
    a.title = true;
    a.heart = true;
    a.seekbar = true;
    a.spinner = true;
    a.eq_bars = true;
    a.controls = true;
    a.border = true;
    a.track_intro = true;
    a.lyrics = true;
    a.toast = true;
    a.volume_flash = true;
    a.like_burst = true;
    a.seek_flash = true;
    a.selection = true;
    a.stagger = true;
    a.caret = true;
    a.tabs = true;
    a.popup_fade = true;
    a.activity = true;
    a.about_fx = true;
    a.time_glow = true;
    a.progress_sparkle = true;
    a.border_chase = true;
    a.pause_flash = true;
    a.error_shake = true;
    a.rain = true;
    a.donut = true;
    a.visualizer = true;
    a.starfield = true;
    a.bounce = true;
    a.comets = true;
    a.snow = true;
    a.fireflies = true;
    a.cube = true;
    a.aquarium = true;
    a.waves = true;
    a.fireworks = true;
    a.life = true;
    a.pipes = true;
    a.plasma = true;
    assert!(app.config.animations.active());

    // Content for every effect to chew on.
    let cur = app.queue.current().unwrap().clone();
    app.library_mut().toggle_favorite(&cur); // liked → heart + burst path
    app.lyrics.visible = true;
    app.lyrics.track = Some(TrackLyrics {
        video_id: cur.video_id.clone().into(),
        lines: (0..12)
            .map(|i| crate::lyrics::LyricLine {
                time: f64::from(i) * 5.0,
                text: format!("line {i}"),
            })
            .collect::<Vec<_>>()
            .into(),
    });
    app.downloads
        .active
        .insert(cur.video_id.clone(), DownloadState::Running(42));
    app.search.input = "abc".to_owned();
    app.search.results = songs(6);
    app.ai.input = "hey".to_owned();
    app.ai.thinking = true;
    app.ai.suggestions = songs(3);
    app.library_ui.filter_editing = true;
    app.library_ui.filter_query = "a".to_owned();
    app.status.text = "Saved: something nice".to_owned();

    // Arm every one-shot window by hand (the render side only reads the slots).
    app.fx.toast = Some(0);
    app.fx.track_intro = Some(0);
    app.fx.volume = Some(0);
    app.fx.like = Some(0);
    app.fx.seek = Some(0);
    app.fx.switch = Some((0, Mode::Player));
    app.fx.tabbar = Some(0);
    app.fx.list = Some((0, Mode::Library));
    app.fx.popup = Some(0);
    app.fx.lyric = Some(0);
    app.fx.pause = Some(0);
    app.fx.until = u64::MAX;

    // Overlays stacked on top of whatever screen is active.
    app.overlays.help_visible = true;
    app.overlays.about_visible = true;
    app.queue_popup.open = true;
    app.playlist_picker = Some(PlaylistPicker {
        songs: vec![cur.clone()],
        cursor: 0,
        naming: Some("mix".to_owned()),
        naming_cursor: TextCursor::at_end("mix"),
    });
    app.library_ui.create_input = Some("new list".to_owned());
    app.library_ui.create_cursor = TextCursor::at_end("new list");

    for retro in [false, true] {
        app.config.retro_mode = retro;
        for mode in [
            Mode::Player,
            Mode::Search,
            Mode::Library,
            Mode::Settings,
            Mode::Ai,
        ] {
            app.mode = mode;
            if mode == Mode::Settings && app.settings.is_none() {
                app.open_settings();
            }
            // Also point the cascade at this view so its stagger path runs.
            app.fx.list = Some((0, mode));
            for _ in 0..4 {
                // A few frames into every window (advances anim_frame via the real tick).
                app.update(Msg::AnimTick);
                let _ = render_app_buffer(&app, 80, 24);
                let _ = render_app_buffer(&app, 34, 10);
                let _ = render_app_buffer(&app, 12, 4);
            }
        }
    }
}

#[test]
fn pause_toggle_arms_the_pause_flash_but_track_changes_do_not() {
    let mut app = app_playing(2, 0);
    app.config.animations.master = true;
    app.config.animations.pause_flash = true;
    app.playback.seed_time_pos(Some(42.0)); // mid-track: a user toggle always has a position
    app.update(Msg::Resize); // seed the diff anchors from launch state
    assert!(app.fx.pause.is_none(), "no phantom flash at startup");

    app.playback.paused = true;
    app.update(Msg::Resize);
    assert!(app.fx.pause.is_some(), "pause toggle arms the wave");
    assert!(app.fx_active());

    // A track change flips `paused` as a loading side effect — that must not read as a
    // user pause, so the wave stays quiet.
    app.fx.cancel();
    app.queue.next(false);
    app.playback.seed_time_pos(None); // `reset_progress` clears the position with the flip
    app.playback.paused = false;
    app.update(Msg::Resize);
    assert!(
        app.fx.pause.is_none(),
        "track-change pause flip stays quiet"
    );

    // The loader's *asynchronous* resume flip (a later turn, `track_changed` already
    // consumed, position not yet reported) must stay quiet too — this is the every-track
    // start flow, not a user toggle.
    app.playback.paused = true;
    app.update(Msg::Resize); // paused flip in a turn of its own, time_pos still None
    assert!(
        app.fx.pause.is_none(),
        "async loader flip without a position stays quiet"
    );

    // Once the track is actually progressing, a real toggle arms again.
    app.playback.seed_time_pos(Some(1.5));
    app.update(Msg::Resize);
    app.playback.paused = false;
    app.update(Msg::Resize);
    assert!(app.fx.pause.is_some(), "mid-track resume arms the wave");
}

#[test]
fn visible_player_selections_wake_the_ambient_clock() {
    let mut app = app_playing(1, 0);
    app.config.animations.master = true;
    app.config.animations.selection = true;
    assert!(!app.animation_active(), "no selection surface is visible");

    app.queue_popup.open = true;
    assert!(app.animation_active(), "queue selection should breathe");
    assert_eq!(app.animation_draw_fps(), 12);
    app.queue_popup.open = false;

    app.dropdowns.eq_open = true;
    assert!(app.animation_active(), "EQ selection should breathe");
    app.dropdowns.eq_open = false;
    app.dropdowns.streaming_open = true;
    assert!(
        app.animation_active(),
        "streaming-mode selection should breathe"
    );

    app.playback.paused = true;
    assert!(
        !app.animation_active(),
        "player selections retain the pause gate"
    );
}

#[test]
fn track_change_arms_the_intro_and_suppresses_the_like_burst() {
    let mut app = app_playing(2, 0);
    app.config.animations.master = true;
    app.config.animations.track_intro = true;
    app.config.animations.like_burst = true;
    // Pre-favorite the *next* track: when it becomes current, the liked flag flips — but as a
    // side effect of the track change, not a fresh like, so no burst.
    let next = app.queue.ordered_iter().nth(1).unwrap().clone();
    app.library_mut().toggle_favorite(&next);
    app.update(Msg::Resize); // seed anchors (arms the intro for the launch track)
    app.fx.track_intro = None;
    app.queue.next(false);
    app.update(Msg::Resize);
    assert!(app.fx.track_intro.is_some(), "track change → intro cascade");
    assert!(
        app.fx.like.is_none(),
        "liked-flag flip via track change is not a like"
    );
    // A real like on the (unchanged) current track *does* burst.
    let cur = app.queue.current().unwrap().clone();
    app.library_mut().toggle_favorite(&cur); // unlike (it was pre-favorited)
    app.update(Msg::Resize);
    assert!(app.fx.like.is_none(), "unliking never bursts");
    app.library_mut().toggle_favorite(&cur); // like again
    app.update(Msg::Resize);
    assert!(app.fx.like.is_some());
}

#[test]
fn caret_and_ambient_effects_wake_the_clock_off_the_player() {
    let mut app = App::new(100);
    app.config.animations.master = true;
    app.config.animations.caret = true;
    assert!(
        !app.animation_active(),
        "player view has no text input — nothing to blink"
    );
    app.mode = Mode::Search;
    assert!(
        app.animation_active(),
        "the search box caret blinks with nothing playing at all"
    );
    app.config.animations.caret = false;
    assert!(!app.animation_active());
    // Activity dots while a search is in flight.
    app.config.animations.activity = true;
    app.search.searching = true;
    assert!(app.animation_active());
    app.search.searching = false;
    assert!(!app.animation_active());
    // The About card's sparkles animate over any screen.
    app.config.animations.about_fx = true;
    app.overlays.about_visible = true;
    assert!(app.animation_active());
    app.overlays.about_visible = false;
    assert!(!app.animation_active());
}

#[test]
fn ambient_effects_draw_at_a_lower_cadence_than_one_shots() {
    let mut app = App::new(100);
    app.config.animations.master = true;
    app.config.animations.caret = true;
    app.mode = Mode::Search;
    // Ambient-only (a blinking caret) redraws at a capped cadence…
    assert_eq!(app.animation_draw_fps(), 12);
    // …but a live one-shot window lifts drawing back to the full tick rate.
    app.config.animations.toast = true;
    app.update(Msg::ApiModeResolved {
        mode: ApiMode::Anonymous,
        had_cookie: true,
    });
    assert!(app.fx_active());
    assert_eq!(app.animation_draw_fps(), app.animation_tick_fps());
}

#[test]
fn ai_mascot_animation_redraws_only_when_pose_can_change() {
    let mut app = app_playing(1, 0);
    app.mode = Mode::Ai;
    app.playback.paused = false;
    app.config.animations.master = true;
    app.config.animations.fps = 30;
    let asset = crate::ui::mascot::generated::momoring::LADDER[0].1;

    assert!(app.animation_active());
    assert_eq!(app.animation_tick_fps(), 30);
    assert_eq!(app.animation_draw_fps(), asset.fps);

    let mut last_redrawn_frame = crate::ui::mascot::render::frame_index_for_tick(
        app.anim.anim_frame,
        app.animation_tick_fps(),
        asset,
    );
    let mut redraws = 0;
    for _ in 0..30 {
        app.dirty = false;
        app.update(Msg::AnimTick);
        let frame = crate::ui::mascot::render::frame_index_for_tick(
            app.anim.anim_frame,
            app.animation_tick_fps(),
            asset,
        );
        redraws += usize::from(app.dirty);
        if app.dirty {
            last_redrawn_frame = frame;
        } else {
            assert_eq!(frame, last_redrawn_frame, "pose changed without redraw");
        }
    }
    assert_eq!(redraws, usize::from(asset.fps));
}

#[test]
fn toggling_animations_while_settings_open_survives_close() {
    let mut app = app_playing(1, 0);
    // Open settings; the draft is seeded from the (off) live config.
    app.update(Msg::Key(key(KeyCode::Char('o'))));
    assert!(app.settings.is_some());
    assert!(!app.config.animations.master);
    // Toggle via the shared path (what both the `A` key and the ✨ click call).
    let cmds = app.toggle_animations();
    assert!(app.config.animations.master);
    assert!(
        cmds.iter()
            .any(|c| matches!(c, Cmd::Persist(PersistCmd::Config(_)))),
        "toggle persists"
    );
    // The draft must mirror the flip; otherwise close commits the stale (off) draft over it.
    assert!(app.settings.as_ref().unwrap().draft.animations.master);
    // Closing settings commits the draft → config; the toggle must stick, not revert.
    let mut cmds = app.close_settings();
    admit_player_transition(&mut app, &mut cmds);
    assert!(
        app.config.animations.master,
        "close_settings must not revert the toggle"
    );
}
