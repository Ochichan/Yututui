use super::*;

use crate::config::PlayerBarPosition;
use ratatui_image::picker::ProtocolType;

const LYRIC_MARKER: &str = "SIDE LYRICS";

fn bottom_player_with_art_and_lyrics() -> App {
    let mut app = app_playing(2, 0);
    app.config.player_bar_position = Some(PlayerBarPosition::Bottom);
    make_test_art_active(&mut app, ProtocolType::Halfblocks);
    app.playback.seed_time_pos(Some(0.0));
    app.playback.seed_time_pos_at(None);
    app.lyrics.visible = true;
    app.lyrics.track = Some(TrackLyrics {
        video_id: app
            .queue
            .current()
            .expect("current track")
            .video_id
            .clone()
            .into(),
        lines: vec![crate::lyrics::LyricLine {
            time: 0.0,
            text: LYRIC_MARKER.to_owned(),
        }]
        .into(),
    });
    app
}

#[test]
fn visible_canvas_bridge_caps_heavy_redraws_even_with_lyrics() {
    let mut app = bottom_player_with_art_and_lyrics();
    app.playback.paused = false;
    app.config.animations.master = true;
    app.config.animations.fps = 30;
    app.config.animations.plasma = true;

    let _ = render_app_buffer(&app, 80, 24);
    assert!(app.bridges.canvas_active.get());
    assert!(app.bridges.canvas_heavy_active.get());
    assert_eq!(
        app.animation_draw_fps(),
        20,
        "visible heavy canvas keeps its redraw cap while lyrics are visible"
    );
    assert!(
        app.synchronized_draw_active(),
        "a rendered heavy canvas requests synchronized drawing"
    );
}
