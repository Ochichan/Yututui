//! Fast anonymous YouTube search backed by `crate::innertube`, with transparent fallback to
//! `yt-dlp ytsearch` and a single-result fast path for remote `play`/`enqueue`.

use anyhow::{Result, bail};

use super::{
    Song, YtMusicApi, auth_search_degraded, lookup_playlist_row, lookup_video_song,
    ytdlp_flat_search,
};
use crate::search_source::{SearchConfig, SearchSource};
use crate::util::sanitize;

pub(super) async fn search_youtube_public(query: &str, limit: usize) -> Result<Vec<Song>> {
    let limit = limit.clamp(1, 50);
    if !super::has_test_ytdlp_override() {
        match crate::innertube::search_videos(query, limit).await {
            Ok(videos) if !videos.is_empty() => {
                return Ok(videos
                    .into_iter()
                    .map(|v| Song::from_search(v.video_id, v.title, v.artist, v.duration, None))
                    .collect());
            }
            Ok(_) => {
                tracing::debug!("InnerTube search returned empty; falling back to yt-dlp");
            }
            Err(error) => {
                tracing::debug!(
                    error = %sanitize::sanitize_error_text(format!("{error:#}")),
                    "InnerTube search failed; falling back to yt-dlp"
                );
            }
        }
    }
    Box::pin(ytdlp_flat_search(
        SearchSource::Youtube,
        "ytsearch",
        query,
        limit,
    ))
    .await
}

pub(super) async fn search_first_song(
    api: &YtMusicApi,
    query: &str,
    source: SearchSource,
    config: &SearchConfig,
) -> Result<Option<Song>> {
    if let Some(id) = crate::media::parse_youtube_playlist_id(query) {
        return Ok(Some(lookup_playlist_row(&id).await));
    }
    if let Some(id) = crate::media::parse_youtube_video_id(query) {
        return Ok(Some(lookup_video_song(&id).await));
    }
    if source == SearchSource::Youtube {
        if !config.is_enabled(SearchSource::Youtube) {
            bail!(
                "{} is disabled in Settings → General",
                SearchSource::Youtube.label()
            );
        }
        if matches!(api, YtMusicApi::Anonymous) || auth_search_degraded() {
            return Ok(search_youtube_public(query, 1).await?.into_iter().next());
        }
    }
    Ok(api
        .search_songs(query, source, config)
        .await?
        .into_iter()
        .next())
}
