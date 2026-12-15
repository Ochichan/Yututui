use std::time::{Duration, Instant};

use crossterm::event::{
    Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::mpsc;

use crate::queue::Repeat;
use crate::remote::proto::{
    ClientFrame, ClientOp, EqModel, HelloAck, HelloRequest, InstanceMode, LyricLineModel,
    PROTOCOL_VERSION, PlayerModel, PushEvent, QueueModel, RemoteCommand, RemoteResponse,
    ServerFrame, Topic, TrackModel,
};
use crate::search_source::SearchSource;
use crate::theme::ThemeConfig;

use super::artwork::DeckArtwork;
use super::client::{DeckClientEvent, run_duplex_session};
use super::input::{DeckAction, handle_event};
use super::state::{ConnStatus, DeckState, LowerDrawer};
use super::ui::{DeckHitMap, DeckHitTarget, render};
use super::{DeckOptions, ParseError, parse_args};

fn sample_track(id: &str, title: &str, artist: &str) -> TrackModel {
    TrackModel {
        video_id: id.to_owned(),
        title: title.to_owned(),
        artist: artist.to_owned(),
        album: None,
        duration_ms: Some(240_000),
        source: SearchSource::Youtube,
        is_local: false,
        downloaded: false,
        favorite: false,
        disliked: false,
        display_title: None,
        display_artist: None,
        artwork: None,
        watch_url: None,
        is_live: false,
    }
}

fn sample_player(track: Option<TrackModel>, paused: bool) -> PlayerModel {
    PlayerModel {
        track,
        paused,
        volume: 75,
        speed_tenths: 10,
        elapsed_ms: Some(62_000),
        duration_ms: Some(240_000),
        position_epoch: 1,
        seek_landed: false,
        shuffle: false,
        repeat: Repeat::Off,
        streaming: true,
        radio_mode: false,
        stream_now_playing: None,
        chapter: None,
        ab_loop: None,
        owner_mode: InstanceMode::Daemon,
        eq: EqModel {
            preset: "Flat".to_owned(),
            bands: [0.0; 10],
            normalize: false,
        },
        queue_pos: 0,
        queue_len: 3,
    }
}

fn render_to_lines(
    state: &DeckState,
    width: u16,
    height: u16,
    now: Instant,
) -> (Vec<String>, DeckHitMap) {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).expect("test backend");
    let mut artwork = DeckArtwork::new(None);
    let mut hits = DeckHitMap::default();
    terminal
        .draw(|frame| render(frame, state, &mut artwork, &mut hits, now))
        .expect("render");
    let buf = terminal.backend().buffer();
    let mut lines = Vec::with_capacity(usize::from(height));
    for y in 0..height {
        let mut row = String::with_capacity(usize::from(width));
        let mut skip = 0usize;
        for x in 0..width {
            if skip > 0 {
                skip -= 1;
                continue;
            }
            let sym = buf[(x, y)].symbol();
            row.push_str(sym);
            skip = unicode_width::UnicodeWidthStr::width(sym).saturating_sub(1);
        }
        lines.push(row);
    }
    (lines, hits)
}

#[test]
fn cli_args_default_to_auto_start_and_parse_flags() {
    let def = parse_args(&[]).expect("empty args");
    assert_eq!(def, DeckOptions::default());
    assert!(def.auto_start);
    assert!(def.show_art);
    assert!(def.show_visualizer);
    assert!(!def.resume);

    let custom = parse_args(&[
        "--no-art".to_owned(),
        "--no-visualizer".to_owned(),
        "--no-auto-start".to_owned(),
        "--resume".to_owned(),
        "--theme".to_owned(),
        "rose-pine".to_owned(),
    ])
    .expect("valid custom flags");
    assert!(!custom.show_art);
    assert!(!custom.show_visualizer);
    assert!(!custom.auto_start);
    assert!(custom.resume);
    assert_eq!(custom.theme_override.as_deref(), Some("rose_pine"));

    let underscore = parse_args(&["--theme".to_owned(), "rose_pine".to_owned()]).unwrap();
    assert_eq!(underscore.theme_override.as_deref(), Some("rose_pine"));

    assert_eq!(parse_args(&["--help".to_owned()]), Err(ParseError::Usage));
    assert!(matches!(
        parse_args(&["--theme".to_owned(), "nonexistent".to_owned()]),
        Err(ParseError::Invalid(_))
    ));
}

#[test]
fn queue_delta_preserves_rows_and_invalidates_an_outdated_deck() {
    let mut state = DeckState::new(ThemeConfig::default(), false, false);
    let now = Instant::now();
    let a = sample_track("a", "A", "Artist");
    let b = sample_track("b", "B", "Artist");
    let origin = QueueModel {
        rev: 4,
        items: vec![a.clone(), b, a.clone()],
    };
    let target = QueueModel {
        rev: 6,
        items: vec![a.clone(), a],
    };
    let delta = crate::remote::proto::QueueDelta::between(&origin, &target).unwrap();
    state.apply_push_event(PushEvent::QueueSnapshot { model: origin }, now);
    state.move_up_next(2);
    state.apply_push_event(
        PushEvent::QueueDelta {
            delta: delta.clone(),
        },
        now,
    );
    assert_eq!(state.queue, Some(target));
    assert!(state.up_next_cursor < 2);
    state.apply_push_event(PushEvent::QueueDelta { delta }, now);
    assert!(state.queue.is_none());
}

#[test]
fn playhead_interpolates_while_playing_and_freezes_when_paused() {
    let t0 = Instant::now();
    let mut state = DeckState::new(ThemeConfig::default(), true, true);
    state.set_online(InstanceMode::Daemon);
    let mut model = sample_player(Some(sample_track("v1", "Mitsu no Yoake", "Holo")), false);
    model.speed_tenths = 15; // 1.5x
    state.apply_push_event(
        PushEvent::PlayerSnapshot {
            model: Box::new(model),
        },
        t0,
    );
    assert_eq!(state.elapsed_ms(t0 + Duration::from_secs(10)), Some(77_000));
    assert_eq!(
        state.elapsed_ms(t0 + Duration::from_secs(500)),
        Some(240_000),
        "interpolated playhead clamps to track duration"
    );

    let paused = sample_player(Some(sample_track("v1", "Mitsu no Yoake", "Holo")), true);
    state.apply_push_event(
        PushEvent::PlayerSnapshot {
            model: Box::new(paused),
        },
        t0,
    );
    assert_eq!(state.elapsed_ms(t0 + Duration::from_secs(30)), Some(62_000));
}

#[test]
fn tall_sidebar_renders_card_visualizer_and_up_next_by_default() {
    let now = Instant::now();
    let mut state = DeckState::new(ThemeConfig::default(), true, true);
    assert_eq!(state.drawer, LowerDrawer::UpNext);
    state.set_online(InstanceMode::Daemon);
    state.viz_energy = 1.0;
    state.apply_push_event(
        PushEvent::PlayerSnapshot {
            model: Box::new(sample_player(
                Some(sample_track("v1", "Mitsu no Yoake", "Fireside Deck")),
                false,
            )),
        },
        now,
    );
    state.apply_push_event(
        PushEvent::QueueSnapshot {
            model: QueueModel {
                rev: 7,
                items: vec![
                    sample_track("v1", "Mitsu no Yoake", "Fireside Deck"),
                    sample_track("v2", "모닥불과 사과주", "오치"),
                    sample_track("v3", "Night Coding", "LoFi"),
                ],
            },
        },
        now,
    );

    let (lines, hits) = render_to_lines(&state, 34, 20, now);
    let joined = lines.join("\n");
    assert!(joined.contains("YUTUTUI DECK"), "missing header:\n{joined}");
    assert!(joined.contains("PLAY"), "missing play pill:\n{joined}");
    assert!(
        joined.contains("Mitsu no Yoake"),
        "missing track title:\n{joined}"
    );
    assert!(
        joined.contains("Up Next (2)") || joined.contains("다음 곡 (2)"),
        "missing up next drawer:\n{joined}"
    );
    assert!(
        joined.contains("모닥불과 사과주"),
        "missing upcoming Korean track:\n{joined}"
    );
    assert!(hits.seekbar_rect.is_some(), "seekbar hit rect missing");

    // Clicking the Up Next item should emit QueuePlayIfRevision with exact rev.
    let queue_hit = (0..20)
        .flat_map(|row| (0..34).map(move |col| (col, row)))
        .find_map(|(col, row)| {
            hits.hit_test(col, row).filter(|region| {
                matches!(
                    region.target,
                    DeckHitTarget::QueueItem {
                        queue_index: 1,
                        rev: 7
                    }
                )
            })
        })
        .expect("queue item hit region missing");
    let action = handle_event(
        Event::Mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: queue_hit.rect.x,
            row: queue_hit.rect.y,
            modifiers: KeyModifiers::NONE,
        }),
        &mut state,
        &hits,
    );
    assert_eq!(
        action,
        DeckAction::Command(RemoteCommand::QueuePlayIfRevision {
            position: 1,
            expected_rev: 7,
        })
    );

    // Volume `-` and `+` buttons must stay directly clickable (never shadowed by a container hit).
    for (target, expected) in [
        (DeckHitTarget::VolumeDown, RemoteCommand::VolumeDown),
        (DeckHitTarget::VolumeUp, RemoteCommand::VolumeUp),
    ] {
        let hit = (0..20)
            .flat_map(|row| (0..34).map(move |col| (col, row)))
            .find_map(|(col, row)| hits.hit_test(col, row).filter(|r| r.target == target))
            .expect("volume hit region missing");
        let click = handle_event(
            Event::Mouse(MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                column: hit.rect.x,
                row: hit.rect.y,
                modifiers: KeyModifiers::NONE,
            }),
            &mut state,
            &hits,
        );
        assert_eq!(click, DeckAction::Command(expected));
    }
}

#[test]
fn card_strip_and_offline_sizes_render_without_panicking() {
    let now = Instant::now();
    let mut state = DeckState::new(ThemeConfig::default(), true, true);
    assert_eq!(state.conn, ConnStatus::Connecting);
    state.set_offline("no running player".to_owned());
    let (offline_lines, offline_hits) = render_to_lines(&state, 32, 12, now);
    let offline_text = offline_lines.join("\n");
    assert!(
        offline_text.contains("OFF"),
        "offline badge:\n{offline_text}"
    );
    assert!(
        offline_text.contains("[s]"),
        "offline start action:\n{offline_text}"
    );

    let start_action = handle_event(
        Event::Key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::NONE)),
        &mut state,
        &offline_hits,
    );
    assert_eq!(start_action, DeckAction::StartDaemon { resume: false });

    // Tiny strip tier (22x4)
    state.set_online(InstanceMode::Daemon);
    state.apply_push_event(
        PushEvent::PlayerSnapshot {
            model: Box::new(sample_player(
                Some(sample_track(
                    "v1",
                    "긴 한글 노래 제목 테스트입니다",
                    "아티스트",
                )),
                false,
            )),
        },
        now,
    );
    let (strip_lines, _) = render_to_lines(&state, 22, 4, now);
    assert_eq!(strip_lines.len(), 4);

    // Tab cycles UpNext -> Lyrics -> Hidden -> UpNext
    state.apply_push_event(
        PushEvent::LyricsSnapshot {
            video_id: Some("v1".to_owned()),
            lines: vec![
                LyricLineModel {
                    ms: Some(0),
                    text: "First line".to_owned(),
                },
                LyricLineModel {
                    ms: Some(60_000),
                    text: "Active lyric line".to_owned(),
                },
            ],
        },
        now,
    );
    assert_eq!(state.drawer, LowerDrawer::UpNext);
    let empty_hits = DeckHitMap::default();
    let _ = handle_event(
        Event::Key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE)),
        &mut state,
        &empty_hits,
    );
    assert_eq!(state.drawer, LowerDrawer::Lyrics);
    let (lyric_lines, _) = render_to_lines(&state, 34, 20, now);
    assert!(
        lyric_lines.join("\n").contains("Active lyric line"),
        "lyrics drawer should render active synced line"
    );
}

#[tokio::test(start_paused = true)]
async fn stale_queue_delta_reconnects_even_with_no_command_capacity() {
    let (client, mut server) = tokio::io::duplex(16 * 1024);
    let (event_tx, mut events) = mpsc::channel(8);
    let (commands, mut control_rx) = mpsc::channel(1);
    let _reserved = commands.try_reserve().unwrap();
    assert_eq!(commands.capacity(), 0);
    let origin = QueueModel {
        rev: 3,
        items: vec![sample_track("a", "A", "Artist")],
    };
    let mut next = origin.clone();
    next.rev = 4;
    next.items.push(sample_track("b", "B", "Artist"));
    let delta = crate::remote::proto::QueueDelta::between(&origin, &next).unwrap();
    let ack = HelloAck {
        ok: true,
        version: PROTOCOL_VERSION,
        session_id: 1,
        capabilities: vec!["events-v8".to_owned()],
        owner_mode: InstanceMode::Daemon,
        reason: None,
    };
    let mut wire = serde_json::to_vec(&ack).unwrap();
    for frame in [
        ServerFrame::Event {
            seq: 1,
            topic: Topic::Queue,
            event: PushEvent::QueueSnapshot { model: next },
        },
        ServerFrame::Reply {
            id: 1,
            resp: RemoteResponse::ok("subscribed".to_owned()),
        },
        ServerFrame::Event {
            seq: 2,
            topic: Topic::Queue,
            event: PushEvent::QueueDelta { delta },
        },
    ] {
        wire.push(b'\n');
        serde_json::to_writer(&mut wire, &frame).unwrap();
    }
    wire.push(b'\n');
    server.write_all(&wire).await.unwrap();
    let reconnect = tokio::time::timeout(
        Duration::from_secs(1),
        run_duplex_session(client, "test".into(), &mut control_rx, &event_tx),
    )
    .await
    .expect("a gap cannot wait for a user command or another event");
    assert!(reconnect);
    assert!(matches!(
        events.try_recv(),
        Ok(DeckClientEvent::Online { .. })
    ));
    assert!(matches!(
        events.try_recv(),
        Ok(DeckClientEvent::Push(PushEvent::QueueSnapshot { .. }))
    ));
    assert!(events.try_recv().is_err());
}

#[tokio::test]
async fn duplex_session_subscribes_receives_snapshots_and_forwards_commands() {
    let (client_stream, server_stream) = tokio::io::duplex(16 * 1024);
    let (event_tx, mut event_rx) = mpsc::channel(16);
    let (control_tx, mut control_rx) = mpsc::channel(16);
    let (release_eof_tx, release_eof_rx) = tokio::sync::oneshot::channel::<()>();

    let server_task = tokio::spawn(async move {
        let (read_half, mut write_half) = tokio::io::split(server_stream);
        let mut reader = BufReader::new(read_half);
        let mut line = String::new();

        // 1) Read Hello
        reader.read_line(&mut line).await.unwrap();
        let hello: HelloRequest = serde_json::from_str(&line).unwrap();
        assert_eq!(hello.token, "secret-token");
        assert_eq!(hello.hello.client, "ytt-deck");
        assert!(hello.hello.queue_deltas);

        let ack = HelloAck {
            ok: true,
            version: PROTOCOL_VERSION,
            session_id: 1,
            capabilities: vec!["events-v8".to_owned()],
            owner_mode: InstanceMode::Daemon,
            reason: None,
        };
        let mut ack_bytes = serde_json::to_vec(&ack).unwrap();
        ack_bytes.push(b'\n');
        write_half.write_all(&ack_bytes).await.unwrap();
        write_half.flush().await.unwrap();

        // 2) Read Subscribe
        line.clear();
        reader.read_line(&mut line).await.unwrap();
        let sub: ClientFrame = serde_json::from_str(&line).unwrap();
        assert_eq!(
            sub.op,
            ClientOp::Subscribe {
                topics: vec![Topic::Player, Topic::Queue, Topic::Lyrics, Topic::System]
            }
        );

        // 3) Push PlayerSnapshot followed by Subscribe Reply (protocol invariant)
        let push = ServerFrame::Event {
            seq: 1,
            topic: Topic::Player,
            event: PushEvent::PlayerSnapshot {
                model: Box::new(sample_player(
                    Some(sample_track("v1", "Mitsu no Yoake", "Holo")),
                    false,
                )),
            },
        };
        let mut push_bytes = serde_json::to_vec(&push).unwrap();
        push_bytes.push(b'\n');
        write_half.write_all(&push_bytes).await.unwrap();

        let sub_reply = ServerFrame::Reply {
            id: sub.id,
            resp: RemoteResponse::ok("subscribed".to_owned()),
        };
        let mut sub_reply_bytes = serde_json::to_vec(&sub_reply).unwrap();
        sub_reply_bytes.push(b'\n');
        write_half.write_all(&sub_reply_bytes).await.unwrap();
        write_half.flush().await.unwrap();

        // 4) Receive forwarded RemoteCommand, write a split-chunk Reply to verify partial-frame survival
        line.clear();
        reader.read_line(&mut line).await.unwrap();
        let cmd: ClientFrame = serde_json::from_str(&line).unwrap();
        assert_eq!(cmd.op, ClientOp::Command(RemoteCommand::Next));

        let reply = ServerFrame::Reply {
            id: cmd.id,
            resp: RemoteResponse::err("at end of queue"),
        };
        let mut reply_bytes = serde_json::to_vec(&reply).unwrap();
        reply_bytes.push(b'\n');
        let mid = reply_bytes.len() / 2;
        write_half.write_all(&reply_bytes[..mid]).await.unwrap();
        write_half.flush().await.unwrap();
        tokio::time::sleep(Duration::from_millis(10)).await;
        write_half.write_all(&reply_bytes[mid..]).await.unwrap();
        write_half.flush().await.unwrap();

        // 5) Send Goodbye while keeping the stream open until the test releases it (proves Goodbye != EOF)
        let bye = ServerFrame::Goodbye {
            reason: "restarting".to_owned(),
        };
        let mut bye_bytes = serde_json::to_vec(&bye).unwrap();
        bye_bytes.push(b'\n');
        write_half.write_all(&bye_bytes).await.unwrap();
        write_half.flush().await.unwrap();
        let _ = release_eof_rx.await;
    });

    let session_task = tokio::spawn(async move {
        run_duplex_session(
            client_stream,
            "secret-token".to_owned(),
            &mut control_rx,
            &event_tx,
        )
        .await
    });

    let first = event_rx.recv().await.expect("online event");
    assert!(matches!(
        first,
        DeckClientEvent::Online {
            owner_mode: InstanceMode::Daemon
        }
    ));

    let second = event_rx.recv().await.expect("player snapshot");
    assert!(matches!(
        second,
        DeckClientEvent::Push(PushEvent::PlayerSnapshot { .. })
    ));

    // Send a command via control channel
    super::client::test_send_command(&control_tx, RemoteCommand::Next).await;

    let third = event_rx.recv().await.expect("command error");
    assert!(matches!(third, DeckClientEvent::CommandError(ref msg) if msg == "at end of queue"));

    let reconnect = tokio::time::timeout(Duration::from_secs(2), session_task)
        .await
        .expect("Goodbye must end the session before server EOF")
        .unwrap();
    assert!(reconnect, "Goodbye should allow outer reconnect loop");
    let _ = release_eof_tx.send(());
    server_task.await.unwrap();
}

#[tokio::test]
async fn rejected_initial_subscribe_reconnects_without_reporting_online() {
    let (client_stream, server_stream) = tokio::io::duplex(4 * 1024);
    let (event_tx, mut event_rx) = mpsc::channel(16);
    let (_control_tx, mut control_rx) = mpsc::channel(16);

    let server_task = tokio::spawn(async move {
        let (read_half, mut write_half) = tokio::io::split(server_stream);
        let mut reader = BufReader::new(read_half);
        let mut line = String::new();
        reader.read_line(&mut line).await.unwrap();
        let ack = HelloAck {
            ok: true,
            version: PROTOCOL_VERSION,
            session_id: 2,
            capabilities: vec!["events-v8".to_owned()],
            owner_mode: InstanceMode::Daemon,
            reason: None,
        };
        let mut ack_bytes = serde_json::to_vec(&ack).unwrap();
        ack_bytes.push(b'\n');
        write_half.write_all(&ack_bytes).await.unwrap();
        write_half.flush().await.unwrap();

        line.clear();
        reader.read_line(&mut line).await.unwrap();
        let sub: ClientFrame = serde_json::from_str(&line).unwrap();
        let reject = ServerFrame::Reply {
            id: sub.id,
            resp: RemoteResponse::err("server_busy"),
        };
        let mut bytes = serde_json::to_vec(&reject).unwrap();
        bytes.push(b'\n');
        write_half.write_all(&bytes).await.unwrap();
        write_half.flush().await.unwrap();
        tokio::time::sleep(Duration::from_millis(50)).await;
    });

    let reconnect = tokio::time::timeout(
        Duration::from_secs(2),
        run_duplex_session(
            client_stream,
            "secret-token".to_owned(),
            &mut control_rx,
            &event_tx,
        ),
    )
    .await
    .expect("rejected Subscribe must terminate session for reconnect");
    assert!(reconnect);
    assert!(
        event_rx.try_recv().is_err(),
        "rejected Subscribe must never emit Online"
    );
    server_task.await.unwrap();
}

#[test]
fn key_release_invisible_drawer_short_toast_and_cursor_preservation() {
    let now = Instant::now();
    let mut state = DeckState::new(ThemeConfig::default(), false, true);
    state.set_online(InstanceMode::StandaloneTui);

    // Release event on Space must not toggle pause (Windows Crossterm emits Press + Release).
    let release = KeyEvent::new_with_kind(
        KeyCode::Char(' '),
        KeyModifiers::NONE,
        KeyEventKind::Release,
    );
    let empty_hits = DeckHitMap::default();
    assert_eq!(
        handle_event(Event::Key(release), &mut state, &empty_hits),
        DeckAction::None
    );

    // `--no-art` keeps `c` disabled instead of showing a permanent placeholder.
    assert_eq!(
        handle_event(
            Event::Key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE)),
            &mut state,
            &empty_hits,
        ),
        DeckAction::ArtDisabled
    );
    assert!(!state.show_art);

    // Same track without a playhead sample preserves Up Next cursor across volume updates.
    let mut no_pos = sample_player(Some(sample_track("v1", "Track 1", "A")), false);
    no_pos.elapsed_ms = None;
    state.apply_push_event(
        PushEvent::PlayerSnapshot {
            model: Box::new(no_pos.clone()),
        },
        now,
    );
    state.apply_push_event(
        PushEvent::QueueSnapshot {
            model: QueueModel {
                rev: 4,
                items: vec![
                    sample_track("v1", "Track 1", "A"),
                    sample_track("v2", "Track 2", "B"),
                    sample_track("v3", "Track 3", "C"),
                ],
            },
        },
        now,
    );
    state.move_up_next(1);
    assert_eq!(state.up_next_cursor, 1);
    no_pos.volume = 60;
    state.apply_push_event(
        PushEvent::PlayerSnapshot {
            model: Box::new(no_pos),
        },
        now,
    );
    assert_eq!(state.up_next_cursor, 1);

    // Hidden drawer in 22x4 strip must not let Enter trigger QueuePlayIfRevision.
    let (_strip, strip_hits) = render_to_lines(&state, 22, 4, now);
    assert!(strip_hits.drawer_rect.is_none());
    assert_eq!(
        handle_event(
            Event::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
            &mut state,
            &strip_hits,
        ),
        DeckAction::None
    );

    // Short 24x8 card must still surface error toasts.
    state.set_toast("at end of queue", super::state::ToastKind::Error, now);
    let (short_lines, _) = render_to_lines(&state, 24, 8, now);
    assert!(
        short_lines.join("\n").contains("at end of queue"),
        "short card must render error toast:\n{}",
        short_lines.join("\n")
    );

    // Standalone owner Lyrics drawer explains daemon-only lyrics.
    state.drawer = LowerDrawer::Lyrics;
    let (standalone_lyrics, _) = render_to_lines(&state, 34, 20, now);
    let joined = standalone_lyrics.join("\n");
    assert!(
        joined.contains("daemon") || joined.contains("데몬") || joined.contains("デーモン"),
        "standalone lyrics view should explain daemon requirement:\n{joined}"
    );

    // Position refresh updates anchor for standalone seeks.
    state.apply_position_refresh(Some("v1"), Some(95_000), Some(240_000), false, 2, now);
    assert_eq!(state.elapsed_ms(now), Some(95_000));
}

#[tokio::test]
async fn artwork_latest_wins_slot_delivers_final_image_under_rapid_skips() {
    let dir = std::env::temp_dir().join(format!("ytt-deck-art-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let img = image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
        2,
        2,
        image::Rgba([255, 160, 80, 255]),
    ));
    let mut paths = Vec::new();
    for i in 0..8 {
        let path = dir.join(format!("cover-{i}.png"));
        img.save(&path).unwrap();
        paths.push(path);
    }

    let mut artwork = DeckArtwork::new(Some(ratatui_image::picker::Picker::halfblocks()));
    for (i, path) in paths.iter().enumerate() {
        let art_ref = crate::remote::proto::ArtworkRef {
            key: format!("track-{i}"),
            path: Some(path.to_string_lossy().into_owned()),
            mime: Some("image/png".to_owned()),
        };
        artwork.sync_target(true, Some(&art_ref));
    }

    let decoded = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Some(item) = artwork.recv().await
                && artwork.apply_decoded(item)
            {
                break;
            }
        }
    })
    .await;
    assert!(
        decoded.is_ok(),
        "final artwork target must decode and apply without dropping"
    );
    assert!(artwork.protocol_mut().is_some());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn stale_artwork_worker_cannot_overwrite_newer_generation_under_mutex() {
    use std::path::PathBuf;
    use std::sync::atomic::AtomicU64;
    use std::sync::{Mutex, atomic::Ordering};

    let latest = Mutex::new(None);
    let current_gen = AtomicU64::new(2);
    let notify = tokio::sync::Notify::new();
    let img = image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
        1,
        1,
        image::Rgba([10, 20, 30, 255]),
    ));

    // Newer worker (gen 2) stores its decoded cover first.
    assert!(super::artwork::store_if_current(
        &latest,
        &current_gen,
        &notify,
        super::artwork::DecodedDeckArt {
            generation: 2,
            key: "new".to_owned(),
            path: PathBuf::from("/tmp/new.png"),
            image: img.clone(),
        },
    ));

    // Delayed stale worker (gen 1) arrives later and must be rejected without clobbering gen 2.
    assert!(!super::artwork::store_if_current(
        &latest,
        &current_gen,
        &notify,
        super::artwork::DecodedDeckArt {
            generation: 1,
            key: "stale".to_owned(),
            path: PathBuf::from("/tmp/stale.png"),
            image: img,
        },
    ));
    assert_eq!(current_gen.load(Ordering::Acquire), 2);
    let stored = latest.lock().unwrap();
    assert_eq!(stored.as_ref().map(|d| d.key.as_str()), Some("new"));
}

#[tokio::test(start_paused = true)]
async fn delayed_standalone_seek_landing_retries_status_until_landed() {
    exercise_seek_refresh(ProbeCase::Retry).await;
}

#[tokio::test(start_paused = true)]
async fn superseded_probe_cannot_cancel_a_newer_seek_refresh() {
    exercise_seek_refresh(ProbeCase::EpochChange).await;
}

#[tokio::test(start_paused = true)]
async fn newer_deck_seek_discards_late_status_and_error_before_the_next_snapshot() {
    exercise_seek_refresh(ProbeCase::NewSeekError).await;
    exercise_seek_refresh(ProbeCase::NewSeek).await;
}

#[tokio::test(start_paused = true)]
async fn confirmed_subsecond_landing_stops_status_probes() {
    exercise_seek_refresh(ProbeCase::Landed).await;
}

#[tokio::test(start_paused = true)]
async fn delayed_daemon_landing_cannot_cancel_a_newer_seeks_probe() {
    for reply_first in [false, true] {
        exercise_seek_refresh(ProbeCase::Overlapping { reply_first }).await;
    }
}

#[tokio::test(start_paused = true)]
async fn message_only_seek_reply_accepts_the_next_epochs_landing() {
    exercise_seek_refresh(ProbeCase::MessageOnly).await;
}

#[derive(Clone, Copy, PartialEq)]
enum ProbeCase {
    Overlapping { reply_first: bool },
    MessageOnly,
    Landed,
    Retry,
    EpochChange,
    NewSeek,
    NewSeekError,
}

async fn exercise_seek_refresh(case: ProbeCase) {
    let (client_stream, server_stream) = tokio::io::duplex(16 * 1024);
    let (event_tx, mut event_rx) = mpsc::channel(16);
    let (control_tx, mut control_rx) = mpsc::channel(16);

    let owner_mode = if matches!(case, ProbeCase::Overlapping { .. }) {
        InstanceMode::Daemon
    } else {
        InstanceMode::StandaloneTui
    };
    let commands = control_tx.clone();
    let server_task = tokio::spawn(async move {
        let (read_half, mut write_half) = tokio::io::split(server_stream);
        let mut reader = BufReader::new(read_half);
        let mut line = String::new();

        // Handshake + Subscribe
        reader.read_line(&mut line).await.unwrap();
        let ack = HelloAck {
            ok: true,
            version: PROTOCOL_VERSION,
            session_id: 3,
            capabilities: vec!["events-v8".to_owned()],
            owner_mode,
            reason: None,
        };
        let mut bytes = serde_json::to_vec(&ack).unwrap();
        bytes.push(b'\n');
        write_half.write_all(&bytes).await.unwrap();
        write_half.flush().await.unwrap();

        line.clear();
        reader.read_line(&mut line).await.unwrap();
        let sub: ClientFrame = serde_json::from_str(&line).unwrap();

        let mut initial = sample_player(Some(sample_track("v1", "Song", "Art")), false);
        initial.owner_mode = owner_mode;
        initial.elapsed_ms = Some(60_000);
        initial.position_epoch = 1;
        let push1 = ServerFrame::Event {
            seq: 1,
            topic: Topic::Player,
            event: PushEvent::PlayerSnapshot {
                model: Box::new(initial.clone()),
            },
        };
        let mut b1 = serde_json::to_vec(&push1).unwrap();
        b1.push(b'\n');
        write_half.write_all(&b1).await.unwrap();

        let sub_ok = ServerFrame::Reply {
            id: sub.id,
            resp: RemoteResponse::ok("subscribed".to_owned()),
        };
        let mut bs = serde_json::to_vec(&sub_ok).unwrap();
        bs.push(b'\n');
        write_half.write_all(&bs).await.unwrap();
        write_half.flush().await.unwrap();

        let mut snap1 = crate::remote::proto::StatusSnapshot {
            title: Some("Song".to_owned()),
            artist: Some("Art".to_owned()),
            paused: false,
            volume: 75,
            position: 1,
            total: 1,
            streaming: false,
            owner_mode,
            settings: Default::default(),
            queue: Vec::new(),
            shuffle: false,
            repeat: Repeat::Off,
            elapsed_ms: Some(60_400),
            duration_ms: Some(240_000),
            is_live: false,
            queue_rev: Some(1),
            track_id: Some("v1".to_owned()),
            position_epoch: 2,
            artwork: None,
            personal_sync: None,
            sleep_remaining_secs: None,
            banned_tracks: 0,
            banned_artists: 0,
            seed_terms: 0,
            ab_loop: None,
        };

        if let ProbeCase::Overlapping { reply_first } = case {
            let mut seeks = Vec::new();
            for _ in 0..2 {
                line.clear();
                reader.read_line(&mut line).await.unwrap();
                let seek: ClientFrame = serde_json::from_str(&line).unwrap();
                assert_eq!(seek.op, ClientOp::Command(RemoteCommand::SeekForward));
                seeks.push(seek.id);
            }
            let mut frames = Vec::new();
            for (index, id) in seeks.into_iter().enumerate() {
                let epoch = 2 + index as u64;
                snap1.position_epoch = epoch;
                initial.position_epoch = epoch;
                initial.seek_landed = index == 0;
                let reply = ServerFrame::Reply {
                    id,
                    resp: RemoteResponse::status(snap1.clone()),
                };
                let push = ServerFrame::Event {
                    seq: epoch,
                    topic: Topic::Player,
                    event: PushEvent::PlayerSnapshot {
                        model: Box::new(initial.clone()),
                    },
                };
                frames.extend([reply, push]);
            }
            if reply_first {
                frames.swap(1, 2);
            }
            for frame in frames {
                let mut bytes = serde_json::to_vec(&frame).unwrap();
                bytes.push(b'\n');
                write_half.write_all(&bytes).await.unwrap();
            }
            line.clear();
            tokio::time::timeout(Duration::from_millis(600), reader.read_line(&mut line))
                .await
                .expect("the second seek still needs a probe")
                .unwrap();
            let probe: ClientFrame = serde_json::from_str(&line).unwrap();
            assert_eq!(probe.op, ClientOp::Command(RemoteCommand::Status));
            return;
        }

        if case == ProbeCase::MessageOnly {
            line.clear();
            reader.read_line(&mut line).await.unwrap();
            let command: ClientFrame = serde_json::from_str(&line).unwrap();
            assert_eq!(command.op, ClientOp::Command(RemoteCommand::SeekForward));
            let reply = ServerFrame::Reply {
                id: command.id,
                resp: RemoteResponse::ok("playing".to_owned()),
            };
            let mut bytes = serde_json::to_vec(&reply).unwrap();
            bytes.push(b'\n');
            write_half.write_all(&bytes).await.unwrap();
        }

        // Standalone bumps position_epoch on seek while elapsed_ms is still old (60_000).
        initial.position_epoch = 2;
        let push2 = ServerFrame::Event {
            seq: 2,
            topic: Topic::Player,
            event: PushEvent::PlayerSnapshot {
                model: Box::new(initial.clone()),
            },
        };
        let mut b2 = serde_json::to_vec(&push2).unwrap();
        b2.push(b'\n');
        write_half.write_all(&b2).await.unwrap();
        write_half.flush().await.unwrap();

        if matches!(case, ProbeCase::Landed | ProbeCase::MessageOnly) {
            initial.seek_landed = true;
            initial.elapsed_ms = Some(60_375);
            initial.paused = true;
            let push = ServerFrame::Event {
                seq: 3,
                topic: Topic::Player,
                event: PushEvent::PlayerSnapshot {
                    model: Box::new(initial),
                },
            };
            let mut bytes = serde_json::to_vec(&push).unwrap();
            bytes.push(b'\n');
            write_half.write_all(&bytes).await.unwrap();
            line.clear();
            assert!(
                tokio::time::timeout(Duration::from_millis(600), reader.read_line(&mut line))
                    .await
                    .is_err(),
                "confirmed seek unexpectedly sent {line}"
            );
            return;
        }

        // First Status probe at 350ms still returns pre-landing position (60_400).
        line.clear();
        reader.read_line(&mut line).await.unwrap();
        let st1: ClientFrame = serde_json::from_str(&line).unwrap();
        assert_eq!(st1.op, ClientOp::Command(RemoteCommand::Status));
        if case == ProbeCase::EpochChange {
            initial.position_epoch = 3;
            let push = ServerFrame::Event {
                seq: 3,
                topic: Topic::Player,
                event: PushEvent::PlayerSnapshot {
                    model: Box::new(initial),
                },
            };
            let mut bytes = serde_json::to_vec(&push).unwrap();
            bytes.push(b'\n');
            write_half.write_all(&bytes).await.unwrap();
            snap1.elapsed_ms = Some(120_000);
        }
        if matches!(case, ProbeCase::NewSeek | ProbeCase::NewSeekError) {
            super::client::test_send_command(&commands, RemoteCommand::SeekForward).await;
            line.clear();
            reader.read_line(&mut line).await.unwrap();
            let command: ClientFrame = serde_json::from_str(&line).unwrap();
            assert_eq!(command.op, ClientOp::Command(RemoteCommand::SeekForward));
            snap1.elapsed_ms = Some(120_000);
        }
        let r1 = ServerFrame::Reply {
            id: st1.id,
            resp: if case == ProbeCase::NewSeekError {
                RemoteResponse::err("stale probe failed")
            } else {
                RemoteResponse::status(snap1.clone())
            },
        };
        let mut br1 = serde_json::to_vec(&r1).unwrap();
        br1.push(b'\n');
        write_half.write_all(&br1).await.unwrap();
        write_half.flush().await.unwrap();

        line.clear();
        reader.read_line(&mut line).await.unwrap();
        let st2: ClientFrame = serde_json::from_str(&line).unwrap();
        assert_eq!(st2.op, ClientOp::Command(RemoteCommand::Status));
        if case == ProbeCase::EpochChange {
            snap1.position_epoch = 3;
        }
        snap1.elapsed_ms = Some(70_000);
        let r2 = ServerFrame::Reply {
            id: st2.id,
            resp: RemoteResponse::status(snap1),
        };
        let mut br2 = serde_json::to_vec(&r2).unwrap();
        br2.push(b'\n');
        write_half.write_all(&br2).await.unwrap();
        write_half.flush().await.unwrap();
    });

    let session_task = tokio::spawn(async move {
        run_duplex_session(
            client_stream,
            "secret-token".to_owned(),
            &mut control_rx,
            &event_tx,
        )
        .await
    });

    let _ = event_rx.recv().await; // Online
    let _ = event_rx.recv().await; // Push 1
    if matches!(case, ProbeCase::Overlapping { .. }) {
        for _ in 0..2 {
            super::client::test_send_command(&control_tx, RemoteCommand::SeekForward).await;
        }
        for epoch in [2, 3] {
            assert!(matches!(event_rx.recv().await,
                Some(DeckClientEvent::Push(PushEvent::PlayerSnapshot { model }))
                    if model.position_epoch == epoch && model.seek_landed == (epoch == 2)
            ));
        }
        tokio::time::advance(Duration::from_millis(360)).await;
        server_task.await.unwrap();
        drop(control_tx);
        let _ = session_task.await.unwrap();
        return;
    }
    if case == ProbeCase::MessageOnly {
        super::client::test_send_command(&control_tx, RemoteCommand::SeekForward).await;
    }
    let _ = event_rx.recv().await; // Push 2 (epoch bump)

    if matches!(case, ProbeCase::Landed | ProbeCase::MessageOnly) {
        assert!(matches!(event_rx.recv().await,
            Some(DeckClientEvent::Push(PushEvent::PlayerSnapshot { model }))
                if model.position_epoch == 2 && model.elapsed_ms == Some(60_375) && model.seek_landed
        ));
        tokio::time::advance(Duration::from_millis(610)).await;
        server_task.await.unwrap();
        drop(control_tx);
        let _ = session_task.await.unwrap();
        return;
    }
    tokio::time::advance(Duration::from_millis(360)).await;
    match case {
        ProbeCase::Landed | ProbeCase::MessageOnly | ProbeCase::Overlapping { .. } => {
            unreachable!()
        }
        ProbeCase::EpochChange => assert!(matches!(
            event_rx.recv().await,
            Some(DeckClientEvent::Push(PushEvent::PlayerSnapshot { model })) if model.position_epoch == 3
        )),
        ProbeCase::Retry => assert!(matches!(
            event_rx.recv().await,
            Some(DeckClientEvent::PositionRefresh {
                elapsed_ms: Some(60_400),
                ..
            })
        )),
        ProbeCase::NewSeek | ProbeCase::NewSeekError => {}
    }
    tokio::time::advance(Duration::from_millis(1_050)).await;
    let ev2 = event_rx.recv().await.expect("latest seek refresh");
    assert!(matches!(
        ev2,
        DeckClientEvent::PositionRefresh {
            elapsed_ms: Some(70_000),
            ..
        }
    ));

    drop(control_tx);
    let _ = session_task.await.unwrap();
    server_task.await.unwrap();
}

#[test]
fn position_refresh_cannot_restore_an_old_track_or_seek_epoch() {
    let now = Instant::now();
    let mut state = DeckState::new(ThemeConfig::default(), false, false);
    let mut player = sample_player(Some(sample_track("v1", "Song", "Artist")), true);
    player.position_epoch = u64::MAX;
    state.apply_push_event(
        PushEvent::PlayerSnapshot {
            model: Box::new(player.clone()),
        },
        now,
    );
    for (track, epoch) in [(Some("v1"), u64::MAX - 1), (Some("v2"), 0), (None, 0)] {
        state.apply_position_refresh(track, Some(1), Some(7), false, epoch, now);
        assert_eq!(state.player.as_ref(), Some(&player));
        assert_eq!(state.elapsed_ms(now + Duration::from_secs(5)), Some(62_000));
    }
    state.apply_position_refresh(Some("v1"), None, None, true, 0, now);
    assert_eq!(state.elapsed_ms(now), None);
    assert_eq!(state.player.as_ref().unwrap().elapsed_ms, None);
    state.apply_position_refresh(Some("v1"), Some(62_200), None, true, 0, now);
    state.apply_position_refresh(Some("v1"), Some(1), None, true, u64::MAX, now);
    assert_eq!(state.elapsed_ms(now), Some(62_200));
}
