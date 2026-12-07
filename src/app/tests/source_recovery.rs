use super::*;

const SOURCE_FAILURE: &str = "HTTP error 403 Forbidden while reading signed source";

#[test]
fn newer_admitted_seek_supersedes_a_prepared_source_retry() {
    let mut app = app_playing(2, 0);
    app.update(PlayerMsg::TimePos(900.0));
    let recovery = app.update(PlayerMsg::Error(SOURCE_FAILURE.to_owned()));
    assert!(resume_load(&recovery).is_some());

    let mut seek = app.update(Msg::Media(crate::media::MediaCommand::SeekTo(120.0)));
    admit_player_transition(&mut app, &mut seek);
    assert_eq!(app.playback.time_pos(), Some(120.0));

    assert_rejected_before_send(&mut app, recovery);
    assert_eq!(app.playback.time_pos(), Some(120.0));
}
