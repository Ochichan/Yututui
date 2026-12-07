use super::*;

#[test]
fn non_youtube_flat_search_rejects_invalid_playable_urls() {
    let invalid = serde_json::json!({
        "id": "track1",
        "title": "Local File Trap",
        "uploader": "Bad",
        "webpage_url": "file:///etc/passwd",
    });
    assert!(parse_ytdlp_entry(SearchSource::SoundCloud, &invalid).is_none());

    let valid = serde_json::json!({
        "id": "track2",
        "title": "Public Stream",
        "uploader": "OK",
        "webpage_url": "https://soundcloud.com/artist/track",
    });
    assert_eq!(
        parse_ytdlp_entry(SearchSource::SoundCloud, &valid)
            .expect("valid URL")
            .watch_url(),
        "https://soundcloud.com/artist/track"
    );
}
