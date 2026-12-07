use super::*;

#[test]
fn media_fingerprint_ignores_progress_but_tracks_projected_facets() {
    let mut engine = engine_with_queue(&["seed", "next"]);
    engine.loaded_video_id = Some("seed".to_owned());
    engine.playback.paused = false;
    engine.playback.seed_time_pos(Some(1.0));
    engine.playback.seed_time_pos_at(Some(Instant::now()));
    let baseline = engine.media_fingerprint();

    engine.playback.seed_time_pos(Some(42.0));
    engine
        .playback
        .seed_time_pos_at(Some(Instant::now() - Duration::from_secs(1)));
    assert_eq!(engine.media_fingerprint(), baseline);

    engine.playback.paused = true;
    assert_ne!(engine.media_fingerprint(), baseline);
    engine.playback.paused = false;
    assert_eq!(engine.media_fingerprint(), baseline);

    engine.library.toggle_favorite(&song("seed"));
    assert_ne!(engine.media_fingerprint(), baseline);
}
