use std::collections::HashSet;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use ytmapi_rs::YtMusic;
use ytmapi_rs::auth::BrowserToken;
use ytmapi_rs::common::{VideoID, YoutubeID};

use super::radio_browser::parse_radio_station;
use super::{PlayableRef, Song};
use crate::search_source::{SearchConfig, SearchSource};
use crate::streaming::{self, StreamingConfig, StreamingMode};
use crate::util::{format, http, sanitize};

mod artist;
mod innertube_search;
mod official_video_search;
mod provider_search;
mod search_fallback;
mod transfer_api;
mod video_metadata;
#[cfg(test)]
use artist::artist_row_parts;
pub(crate) use official_video_search::TransferVideoSearchResult;
pub use official_video_search::YtmMusicVideoType;
pub use transfer_api::{TransferAlbum, TransferAlbumCandidate, TransferAlbumTrack};
pub(crate) use video_metadata::YtdlpVideoMeta;
#[cfg(test)]
use video_metadata::{YtdlpAudioSummary, parse_ytdlp_video_meta};
use video_metadata::{enrich_video_meta, reject_enriched};

const SEARCH_RESULT_LIMIT: usize = 50;
const STREAMING_PREFLIGHT_TIMEOUT: Duration = Duration::from_secs(8);

#[derive(Debug, Default)]
struct AuthSearchHealth {
    consecutive_failures: u8,
    degraded_until: Option<Instant>,
}

static AUTH_SEARCH_HEALTH: Mutex<AuthSearchHealth> = Mutex::new(AuthSearchHealth {
    consecutive_failures: 0,
    degraded_until: None,
});
#[cfg(test)]
static AUTH_SEARCH_TEST_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
const AUTH_DEGRADE_COOLDOWN: Duration = Duration::from_secs(600);
const AUTH_FAILURES_BEFORE_DEGRADE: u8 = 2;

fn auth_search_degraded() -> bool {
    let mut guard = AUTH_SEARCH_HEALTH.lock().unwrap_or_else(|e| e.into_inner());
    match guard.degraded_until {
        Some(until) if Instant::now() < until => true,
        Some(_) => {
            *guard = AuthSearchHealth::default();
            false
        }
        None => false,
    }
}

fn mark_auth_search_degraded() {
    let mut guard = AUTH_SEARCH_HEALTH.lock().unwrap_or_else(|e| e.into_inner());
    guard.consecutive_failures = guard.consecutive_failures.saturating_add(1);
    if guard.consecutive_failures >= AUTH_FAILURES_BEFORE_DEGRADE {
        let now = Instant::now();
        guard.degraded_until = Some(now.checked_add(AUTH_DEGRADE_COOLDOWN).unwrap_or(now));
    }
}

fn mark_auth_search_healthy() {
    *AUTH_SEARCH_HEALTH.lock().unwrap_or_else(|e| e.into_inner()) = AuthSearchHealth::default();
}

const PROVIDER_SEARCH_TIMEOUT: Duration = Duration::from_secs(12);
const PROVIDER_JSON_MAX: usize = 2 * 1024 * 1024;
const YTDLP_SEARCH_TIMEOUT: Duration = Duration::from_secs(12);
const YTDLP_JSON_MAX: usize = 2 * 1024 * 1024;
const PLAYLIST_FETCH_TIMEOUT: Duration = Duration::from_secs(30);
const PLAYLIST_JSON_MAX: usize = 8 * 1024 * 1024;
const PLAYLIST_TRACKS_MAX: usize = 999;
#[cfg(test)]
static TEST_YTDLP_PROGRAM: Mutex<Option<std::path::PathBuf>> = Mutex::new(None);

fn has_test_ytdlp_override() -> bool {
    #[cfg(test)]
    {
        TEST_YTDLP_PROGRAM
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_some()
    }
    #[cfg(not(test))]
    {
        false
    }
}

fn ytmusic_ytdlp_command() -> tokio::process::Command {
    #[cfg(test)]
    {
        if let Some(program) = TEST_YTDLP_PROGRAM
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
        {
            let program = program.to_string_lossy().into_owned();
            return crate::tools::ytdlp_command_for(&program);
        }
    }
    crate::tools::ytdlp_command()
}

pub enum YtMusicApi {
    Browser(YtMusic<BrowserToken>),
    Anonymous,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum YoutubeSearchKind {
    YtmCatalogSong,
    /// Untyped video-filter row kept for cache deserialization.
    YtmCatalogVideo,
    YtmCatalogTypedVideo(YtmMusicVideoType),
    YoutubeVideoSearch,
}

impl YoutubeSearchKind {
    pub fn music_video_type(self) -> Option<YtmMusicVideoType> {
        match self {
            Self::YtmCatalogTypedVideo(video_type) => Some(video_type),
            Self::YtmCatalogVideo => Some(YtmMusicVideoType::Unknown),
            Self::YtmCatalogSong | Self::YoutubeVideoSearch => None,
        }
    }
}

impl YtMusicApi {
    pub async fn from_cookie(cookie: &str) -> Result<Self> {
        // Match exact cookie names so visitor-only exports fail clearly and lookalikes like X-SAPISID are rejected.
        let has_session = cookie
            .split(';')
            .filter_map(|pair| pair.trim().split_once('='))
            .any(|(name, _)| matches!(name.trim(), "SAPISID" | "__Secure-3PAPISID"));
        if !has_session {
            bail!(
                "the cookie has no login session (no SAPISID) — sign in to music.youtube.com \
                 in your browser, then export cookies.txt again"
            );
        }
        // ytmapi-rs scans for a trailing `;` after SAPISID's value.
        let cookie = if cookie.trim_end().ends_with(';') {
            cookie.trim_end().to_owned()
        } else {
            format!("{};", cookie.trim_end())
        };
        let client = YtMusic::from_cookie(&cookie)
            .await
            .context("YouTube Music cookie authentication failed")?;
        Ok(Self::Browser(client))
    }

    fn browser(&self) -> Result<&YtMusic<BrowserToken>> {
        match self {
            Self::Browser(c) => Ok(c),
            Self::Anonymous => bail!(
                "this needs a YouTube Music cookie — add cookies.txt (or `cookie`) in Settings › General"
            ),
        }
    }

    pub async fn library_playlists(&self) -> Result<Vec<(String, String, String)>> {
        let playlists = self
            .browser()?
            .get_library_playlists()
            .await
            .context("listing YouTube Music playlists failed")?;
        Ok(playlists
            .into_iter()
            .map(|p| (p.playlist_id.get_raw().to_owned(), p.title, p.tracks))
            .collect())
    }

    pub async fn playlist_tracks_full(&self, playlist_id: &str) -> Result<Vec<Song>> {
        use ytmapi_rs::parse::PlaylistItem;
        let items = self
            .browser()?
            .get_playlist_tracks(ytmapi_rs::common::PlaylistID::from_raw(playlist_id))
            .await
            .context("fetching YouTube Music playlist tracks failed")?;
        Ok(items
            .into_iter()
            .filter_map(|item| match item {
                PlaylistItem::Song(s) => {
                    if !s.is_available {
                        return None;
                    }
                    let artist = s
                        .artists
                        .iter()
                        .map(|a| a.name.as_str())
                        .collect::<Vec<_>>()
                        .join(", ");
                    Some(Song::from_search(
                        s.video_id.get_raw(),
                        s.title,
                        artist,
                        s.duration,
                        Some(s.album.name),
                    ))
                }
                PlaylistItem::Video(v) => {
                    if !v.is_available {
                        return None;
                    }
                    Some(Song::from_search(
                        v.video_id.get_raw(),
                        v.title,
                        v.channel_name,
                        v.duration,
                        None,
                    ))
                }
                PlaylistItem::Episode(_) | PlaylistItem::UploadSong(_) => None,
            })
            .collect())
    }

    pub async fn create_account_playlist(&self, title: &str, description: &str) -> Result<String> {
        use ytmapi_rs::query::playlist::{CreatePlaylistQuery, PrivacyStatus};
        let id = self
            .browser()?
            .create_playlist(CreatePlaylistQuery::new(
                title,
                Some(description),
                PrivacyStatus::Private,
            ))
            .await
            .context("creating the YouTube Music playlist failed")?;
        Ok(id.get_raw().to_owned())
    }

    pub async fn add_items_to_account_playlist(
        &self,
        playlist_id: &str,
        video_ids: &[String],
    ) -> Result<()> {
        if video_ids.is_empty() {
            return Ok(());
        }
        self.browser()?
            .add_video_items_to_playlist(
                ytmapi_rs::common::PlaylistID::from_raw(playlist_id),
                video_ids.iter().map(|id| VideoID::from_raw(id.as_str())),
            )
            .await
            .context("adding tracks to the YouTube Music playlist failed")?;
        Ok(())
    }

    pub async fn rate_song_liked(&self, video_id: &str) -> Result<()> {
        self.browser()?
            .rate_song(
                VideoID::from_raw(video_id),
                ytmapi_rs::common::LikeStatus::Liked,
            )
            .await
            .context("liking the song on YouTube Music failed")?;
        Ok(())
    }

    pub async fn search_songs(
        &self,
        query: &str,
        source: SearchSource,
        config: &SearchConfig,
    ) -> Result<Vec<Song>> {
        Ok(self.search_songs_reported(query, source, config).await?.0)
    }

    pub async fn search_first_song(
        &self,
        query: &str,
        source: SearchSource,
        config: &SearchConfig,
    ) -> Result<Option<Song>> {
        innertube_search::search_first_song(self, query, source, config).await
    }

    pub async fn search_transfer_youtube(
        &self,
        query: &str,
        config: &SearchConfig,
    ) -> Result<Vec<(Song, YoutubeSearchKind)>> {
        if !config.is_enabled(SearchSource::Youtube) {
            bail!(
                "{} is disabled in Settings → General",
                SearchSource::Youtube.label()
            );
        }
        self.search_youtube_classified(query).await
    }

    pub async fn search_songs_reported(
        &self,
        query: &str,
        source: SearchSource,
        config: &SearchConfig,
    ) -> Result<(Vec<Song>, bool)> {
        if let Some(id) = crate::media::parse_youtube_playlist_id(query) {
            return Ok((vec![lookup_playlist_row(&id).await], false));
        }
        if let Some(id) = crate::media::parse_youtube_video_id(query) {
            return Ok((vec![lookup_video_song(&id).await], false));
        }
        match source {
            SearchSource::All => self.search_all_sources(query, config).await,
            source => Ok((self.search_one_source(query, source, config).await?, false)),
        }
    }

    pub async fn search_playlists(&self, query: &str) -> Result<Vec<Song>> {
        if let Some(id) = crate::media::parse_youtube_playlist_id(query) {
            return Ok(vec![lookup_playlist_row(&id).await]);
        }
        if let YtMusicApi::Browser(client) = self
            && !auth_search_degraded()
        {
            match client.search_community_playlists(query).await {
                Ok(results) if !results.is_empty() => {
                    return Ok(results.into_iter().filter_map(playlist_row).collect());
                }
                Ok(_) => {}
                Err(e) => {
                    let error = sanitize::sanitize_error_text(format!("{e:#}"));
                    tracing::warn!(error = %error, "innertube playlist search failed; trying yt-dlp");
                }
            }
        }
        ytdlp_playlist_search(query).await
    }

    pub async fn search_artists(&self, query: &str) -> Result<Vec<Song>> {
        artist::search_artists(self, query).await
    }

    pub async fn artist_page(&self, channel_id: &str) -> Result<super::ArtistPage> {
        artist::artist_page(self, channel_id).await
    }

    pub async fn playlist_tracks(&self, playlist_id: &str) -> Result<Vec<Song>> {
        let raw = playlist_id
            .strip_prefix(super::PLAYLIST_ID_PREFIX)
            .unwrap_or(playlist_id);
        // Artist-page albums carry `MPRE*` browse IDs under `ytpl:` and resolve via the album endpoint.
        if raw.starts_with("MPRE") {
            return artist::album_tracks(self, raw).await;
        }
        if matches!(self, YtMusicApi::Browser(_)) {
            match self.playlist_tracks_full(raw).await {
                Ok(songs) if !songs.is_empty() => return Ok(songs),
                Ok(_) => {}
                Err(e) => {
                    let error = sanitize::sanitize_error_text(format!("{e:#}"));
                    tracing::warn!(error = %error, "innertube playlist fetch failed; trying yt-dlp");
                }
            }
        }
        ytdlp_playlist_tracks(raw).await
    }

    async fn search_all_sources(
        &self,
        query: &str,
        config: &SearchConfig,
    ) -> Result<(Vec<Song>, bool)> {
        const SEARCH_OP_DEADLINE: Duration = Duration::from_secs(20);
        let deadline = std::time::Instant::now() + SEARCH_OP_DEADLINE;
        let mut songs = Vec::new();
        let mut seen = HashSet::new();
        let mut errors = Vec::new();
        let mut timed_out = false;
        let enabled_sources = config.enabled_public_sources();
        for (index, source) in enabled_sources.iter().copied().enumerate() {
            if std::time::Instant::now() >= deadline {
                timed_out = true;
                tracing::warn!(
                    remaining = enabled_sources.len().saturating_sub(index),
                    "search hit the operation deadline; returning partial results"
                );
                break;
            }
            match self.search_one_source(query, source, config).await {
                Ok(results) => {
                    for song in results {
                        if seen.insert(song.video_id.clone()) {
                            songs.push(song);
                        }
                    }
                }
                Err(e) => {
                    let error = sanitize::sanitize_error_text(format!("{e:#}"));
                    tracing::warn!(source = %source.code(), error = %error, "source search failed");
                    errors.push(format!("{}: {error}", source.code()));
                }
            }
            if songs.len() >= SEARCH_RESULT_LIMIT {
                songs.truncate(SEARCH_RESULT_LIMIT);
                break;
            }
        }
        if songs.is_empty() && !errors.is_empty() {
            bail!("all enabled sources failed ({})", errors.join("; "));
        }
        Ok((songs, timed_out))
    }

    async fn search_one_source(
        &self,
        query: &str,
        source: SearchSource,
        config: &SearchConfig,
    ) -> Result<Vec<Song>> {
        if !config.is_enabled(source) {
            bail!("{} is disabled in Settings → General", source.label());
        }
        match source {
            SearchSource::Youtube => self.search_youtube(query).await,
            SearchSource::SoundCloud => {
                ytdlp_flat_search(
                    SearchSource::SoundCloud,
                    "scsearch",
                    query,
                    SEARCH_RESULT_LIMIT,
                )
                .await
            }
            SearchSource::Audius => audius_search(query, config, SEARCH_RESULT_LIMIT).await,
            SearchSource::Jamendo => jamendo_search(query, config, SEARCH_RESULT_LIMIT).await,
            SearchSource::InternetArchive => archive_search(query, SEARCH_RESULT_LIMIT).await,
            SearchSource::OpenSubsonic => {
                bail!("music server search is handled by the OpenSubsonic actor")
            }
            SearchSource::RadioBrowser => radio_browser_search(query, SEARCH_RESULT_LIMIT).await,
            SearchSource::All => bail!("internal error: nested ALL source search"),
        }
    }

    async fn search_youtube(&self, query: &str) -> Result<Vec<Song>> {
        Ok(self
            .search_youtube_classified(query)
            .await?
            .into_iter()
            .map(|(song, _)| song)
            .collect())
    }

    async fn search_youtube_classified(
        &self,
        query: &str,
    ) -> Result<Vec<(Song, YoutubeSearchKind)>> {
        if auth_search_degraded() {
            return Ok(ytdlp_search(query, SEARCH_RESULT_LIMIT)
                .await?
                .into_iter()
                .map(|song| (song, YoutubeSearchKind::YoutubeVideoSearch))
                .collect());
        }
        match self {
            Self::Browser(c) => {
                search_fallback::authenticated_youtube_search_with_fallback(
                    query,
                    transfer_api::search_catalog_songs(c, query),
                )
                .await
            }
            Self::Anonymous => Ok(ytdlp_search(query, SEARCH_RESULT_LIMIT)
                .await?
                .into_iter()
                .map(|song| (song, YoutubeSearchKind::YoutubeVideoSearch))
                .collect()),
        }
    }

    pub(crate) async fn streaming_continuation(&self, seed_video_id: &str) -> Result<Vec<Song>> {
        let tracks = match self {
            Self::Browser(c) => c
                .get_watch_playlist_from_video_id(VideoID::from_raw(seed_video_id))
                .await
                .context("watch-playlist (authenticated) failed")?,
            Self::Anonymous => {
                let client = transfer_api::anonymous_ytmusic_client().await?;
                client
                    .get_watch_playlist_from_video_id(VideoID::from_raw(seed_video_id))
                    .await
                    .context("watch-playlist (anonymous) failed")?
            }
        };
        Ok(tracks
            .into_iter()
            .map(|t| Song::remote(t.video_id.get_raw(), t.title, t.author, t.duration))
            .collect())
    }
}

pub(crate) async fn ytdlp_search(query: &str, limit: usize) -> Result<Vec<Song>> {
    Box::pin(innertube_search::search_youtube_public(query, limit)).await
}

async fn ytdlp_flat_search(
    source: SearchSource,
    prefix: &str,
    query: &str,
    limit: usize,
) -> Result<Vec<Song>> {
    let limit = limit.clamp(1, 50);
    let spec = format!("ytsearch{limit}:{query}");
    let spec = if prefix == "ytsearch" {
        spec
    } else {
        format!("{prefix}{limit}:{query}")
    };
    let mut cmd = ytmusic_ytdlp_command();
    cmd.arg(&spec)
        .arg("--flat-playlist")
        .arg("--dump-single-json")
        // Delay yt-dlp extractor retries slightly to avoid hammering transient 403/429 windows.
        .arg("--retry-sleep")
        .arg("extractor:1")
        .arg("--no-warnings");
    // Boxed to keep the large subprocess+JSON future off the worker stack.
    let json = Box::pin(crate::tools::run_ytdlp_json(
        cmd,
        YTDLP_SEARCH_TIMEOUT,
        YTDLP_JSON_MAX,
        "search",
    ))
    .await?;
    let entries = json
        .get("entries")
        .and_then(|e| e.as_array())
        .map(Vec::as_slice)
        .unwrap_or_default();
    Ok(entries
        .iter()
        .filter_map(|entry| parse_ytdlp_entry(source, entry))
        .collect())
}

pub(crate) async fn related_tracks(
    seed: &str,
    limit: usize,
    excluded: &HashSet<String>,
    mode: StreamingMode,
) -> Result<Vec<Song>> {
    let limit = limit.clamp(1, 50);
    let mut out = Vec::with_capacity(limit);
    let mut accepted_ids = excluded.clone();
    let mut had_success = false;
    let mut last_err = None;

    for query in streaming_queries(seed, mode) {
        let search_limit = (limit * 2).clamp(limit, 50);
        match ytdlp_search(&query, search_limit).await {
            Ok(songs) => {
                had_success = true;
                for song in songs {
                    if accepted_ids.insert(song.video_id.clone()) {
                        out.push(song);
                        if out.len() >= limit {
                            return Ok(out);
                        }
                    }
                }
            }
            Err(e) => {
                last_err = Some(e);
            }
        }
    }

    if !had_success && let Some(e) = last_err {
        return Err(e).context("related-track search failed");
    }
    Ok(out)
}

pub(crate) async fn related_tracks_from_source(
    seed: &str,
    source: SearchSource,
    config: &SearchConfig,
    limit: usize,
    excluded: &HashSet<String>,
    mode: StreamingMode,
) -> Result<Vec<Song>> {
    match source {
        SearchSource::Youtube => related_tracks(seed, limit, excluded, mode).await,
        SearchSource::SoundCloud
        | SearchSource::Audius
        | SearchSource::Jamendo
        | SearchSource::InternetArchive => {
            if !config.is_enabled(source) {
                bail!("{} is disabled in Settings → General", source.label());
            }
            let limit = limit.clamp(1, 50);
            let mut out = Vec::with_capacity(limit);
            let mut accepted_ids = excluded.clone();
            let mut had_success = false;
            let mut last_err = None;

            for query in streaming_queries(seed, mode) {
                let search_limit = (limit * 2).clamp(limit, 50);
                match provider_search::search(source, &query, config, search_limit).await {
                    Ok(songs) => {
                        had_success = true;
                        for song in songs {
                            if accepted_ids.insert(song.video_id.clone()) {
                                out.push(song);
                                if out.len() >= limit {
                                    return Ok(out);
                                }
                            }
                        }
                    }
                    Err(e) => {
                        last_err = Some(e);
                    }
                }
            }

            if !had_success && let Some(e) = last_err {
                return Err(e).context("provider related-track search failed");
            }
            Ok(out)
        }
        SearchSource::RadioBrowser => {
            bail!("Radio Browser streams are not used for track recommendations")
        }
        SearchSource::OpenSubsonic => {
            bail!("Music server is not used for automatic recommendations")
        }
        SearchSource::All => bail!("internal error: nested ALL streaming source search"),
    }
}

pub(crate) async fn preflight_streaming_picks(
    picks: Vec<Song>,
    fallback: Vec<Song>,
    mode: StreamingMode,
    cfg: &StreamingConfig,
) -> Vec<Song> {
    const PREFLIGHT_DEADLINE: Duration = Duration::from_secs(8);
    let deadline = std::time::Instant::now() + PREFLIGHT_DEADLINE;
    let target = picks.len();
    let mut out = Vec::with_capacity(target);
    let mut taken = HashSet::new();

    for song in picks.iter().chain(fallback.iter()) {
        if out.len() >= target {
            break;
        }
        if !taken.insert(song.video_id.clone()) {
            continue;
        }
        if streaming::sanitize_final_picks(
            vec![song.clone()],
            &[],
            mode,
            cfg,
            &streaming::SessionTaste::default(),
        )
        .is_empty()
        {
            continue;
        }
        if streaming::needs_metadata_preflight(song, mode, cfg) {
            if std::time::Instant::now() >= deadline {
                break;
            }
            let risk = streaming::musicgate::non_music_risk_score(&song.title, &song.artist);
            match song.youtube_id().map(enrich_video_meta) {
                Some(fut) => match fut.await {
                    Ok(meta) => {
                        if reject_enriched(&meta, mode, cfg) {
                            tracing::debug!(
                                id = %song.video_id,
                                title = %song.title,
                                "streaming preflight rejected candidate"
                            );
                            continue;
                        }
                    }
                    Err(e) => {
                        let error = sanitize::sanitize_error_text(format!("{e:#}"));
                        tracing::warn!(
                            id = %song.video_id,
                            error = %error,
                            "streaming preflight metadata lookup failed"
                        );
                        if risk >= 0.55 {
                            continue;
                        }
                    }
                },
                None => continue,
            }
        }
        out.push(song.clone());
    }

    out
}

fn playlist_row(result: ytmapi_rs::parse::SearchResultPlaylist) -> Option<Song> {
    use ytmapi_rs::parse::SearchResultPlaylist as P;
    let (title, author, extra, id) = match result {
        P::Community(p) => (p.title, p.author, p.views, p.playlist_id),
        P::Featured(p) => (p.title, p.author, p.songs, p.playlist_id),
        _ => return None,
    };
    Some(Song::remote(
        format!("{}{}", super::PLAYLIST_ID_PREFIX, id.get_raw()),
        title,
        author,
        extra,
    ))
}

/// YouTube playlist-filtered results page (`sp=EgIQAw==`), flat-extracted via yt-dlp.
async fn ytdlp_playlist_search(query: &str) -> Result<Vec<Song>> {
    let url = reqwest::Url::parse_with_params(
        "https://www.youtube.com/results",
        &[("search_query", query), ("sp", "EgIQAw==")],
    )
    .context("could not build the playlist search URL")?;
    let mut cmd = ytmusic_ytdlp_command();
    cmd.arg(url.as_str())
        .arg("--flat-playlist")
        .arg("--dump-single-json")
        .arg("--no-warnings")
        .arg("--playlist-end")
        .arg("20");
    let json =
        crate::tools::run_ytdlp_json(cmd, YTDLP_SEARCH_TIMEOUT, YTDLP_JSON_MAX, "playlist search")
            .await?;
    Ok(parse_ytdlp_playlist_search(&json))
}

/// Filtered results pages can interleave videos; keep only `list=` URLs or >16-char playlist IDs.
fn parse_ytdlp_playlist_search(json: &serde_json::Value) -> Vec<Song> {
    let entries = json
        .get("entries")
        .and_then(|e| e.as_array())
        .map(Vec::as_slice)
        .unwrap_or_default();
    entries
        .iter()
        .filter_map(|entry| {
            let id = entry.get("id").and_then(serde_json::Value::as_str)?;
            let url = entry
                .get("url")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            if !url.contains("list=") && id.len() <= 16 {
                return None;
            }
            let title = entry
                .get("title")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            if title.trim().is_empty() {
                return None;
            }
            let author = json_string(entry, &["channel", "uploader"]).unwrap_or_default();
            let count = entry
                .get("playlist_count")
                .and_then(serde_json::Value::as_u64)
                .map(|n| format!("{n} tracks"))
                .unwrap_or_default();
            Some(Song::remote(
                format!("{}{id}", super::PLAYLIST_ID_PREFIX),
                title,
                author,
                count,
            ))
        })
        .collect()
}

async fn ytdlp_playlist_tracks(playlist_id: &str) -> Result<Vec<Song>> {
    let json = ytdlp_playlist_json(playlist_id, None).await?;
    let entries = json
        .get("entries")
        .and_then(|e| e.as_array())
        .map(Vec::as_slice)
        .unwrap_or_default();
    Ok(entries
        .iter()
        .filter_map(parse_ytdlp_playlist_track)
        .take(PLAYLIST_TRACKS_MAX)
        .collect())
}

fn parse_ytdlp_playlist_track(entry: &serde_json::Value) -> Option<Song> {
    let id = entry.get("id").and_then(serde_json::Value::as_str)?;
    if !super::is_youtube_video_id(id) {
        tracing::debug!(id = %id, "skipping playlist entry with non-video id");
        return None;
    }
    let title = entry.get("title").and_then(serde_json::Value::as_str)?;
    if title.is_empty() || title == "[Private video]" || title == "[Deleted video]" {
        return None;
    }
    let artist = json_string(entry, &["channel", "uploader"]).unwrap_or_default();
    let duration = entry
        .get("duration")
        .and_then(serde_json::Value::as_f64)
        .filter(|d| d.is_finite() && *d > 0.0)
        .map(format::time)
        .unwrap_or_default();
    Some(Song::from_search(id, title, artist, duration, None))
}

async fn lookup_playlist_row(playlist_id: &str) -> Song {
    let row_id = format!("{}{playlist_id}", super::PLAYLIST_ID_PREFIX);
    match ytdlp_playlist_json(playlist_id, Some("0")).await {
        Ok(json) => {
            let title = json_string(&json, &["title"])
                .filter(|t| !t.trim().is_empty())
                .unwrap_or_else(|| format!("YouTube playlist {playlist_id}"));
            let author = json_string(&json, &["channel", "uploader"]).unwrap_or_default();
            let count = json
                .get("playlist_count")
                .and_then(serde_json::Value::as_u64)
                .map(|n| format!("{n} tracks"))
                .unwrap_or_default();
            Song::remote(row_id, title, author, count)
        }
        Err(e) => {
            let error = sanitize::sanitize_error_text(format!("{e:#}"));
            tracing::warn!(id = %playlist_id, error = %error, "pasted-URL playlist lookup failed");
            Song::remote(row_id, format!("YouTube playlist {playlist_id}"), "", "")
        }
    }
}

/// `items = Some("0")` fetches metadata only; strip InnerTube's `VL` prefix for public playlist URLs.
async fn ytdlp_playlist_json(playlist_id: &str, items: Option<&str>) -> Result<serde_json::Value> {
    let id = playlist_id.strip_prefix("VL").unwrap_or(playlist_id);
    let url = format!("https://www.youtube.com/playlist?list={id}");
    let mut cmd = ytmusic_ytdlp_command();
    cmd.arg(&url)
        .arg("--flat-playlist")
        .arg("--dump-single-json")
        .arg("--no-warnings");
    if let Some(items) = items {
        cmd.arg("--playlist-items").arg(items);
    }
    crate::tools::run_ytdlp_json(
        cmd,
        PLAYLIST_FETCH_TIMEOUT,
        PLAYLIST_JSON_MAX,
        "playlist extraction",
    )
    .await
}

async fn lookup_video_song(video_id: &str) -> Song {
    match enrich_video_meta(video_id).await {
        Ok(meta) if !meta.title.trim().is_empty() => {
            let duration = meta
                .duration_secs
                .map(|s| format::time(f64::from(s)))
                .unwrap_or_default();
            Song::from_search(video_id, meta.title, meta.channel, duration, None)
        }
        Ok(_) => Song::remote(video_id, format!("YouTube {video_id}"), "", ""),
        Err(e) => {
            let error = sanitize::sanitize_error_text(format!("{e:#}"));
            tracing::warn!(id = %video_id, error = %error, "pasted-URL metadata lookup failed");
            Song::remote(video_id, format!("YouTube {video_id}"), "", "")
        }
    }
}

fn json_string(json: &serde_json::Value, keys: &[&str]) -> Option<String> {
    keys.iter()
        .find_map(|key| json.get(key).and_then(serde_json::Value::as_str))
        .map(str::to_owned)
}

fn streaming_queries(seed: &str, mode: StreamingMode) -> Vec<String> {
    let seed = seed.trim();
    if seed.is_empty() {
        return match mode {
            StreamingMode::Focused => vec![
                "popular songs official audio".to_owned(),
                "popular music official video".to_owned(),
            ],
            StreamingMode::Balanced => {
                vec!["popular music radio".to_owned(), "popular songs".to_owned()]
            }
            StreamingMode::Discovery => vec![
                "new music similar songs".to_owned(),
                "popular music radio".to_owned(),
                "deep cuts songs".to_owned(),
            ],
        };
    }

    // Avoid "... mix" queries (which return hour-long compilations); "... radio" surfaces individual tracks.
    let mut queries = Vec::new();

    if let Some((title, artist)) = split_seed(seed) {
        match mode {
            StreamingMode::Focused => {
                push_query(&mut queries, format!("{title} {artist} official audio"));
                push_query(&mut queries, format!("{title} {artist} official video"));
                push_query(&mut queries, format!("{artist} songs"));
                push_query(&mut queries, format!("{artist} radio"));
                push_query(&mut queries, format!("{title} {artist} song"));
            }
            StreamingMode::Balanced => {
                push_query(&mut queries, format!("{seed} radio"));
                push_query(&mut queries, format!("{artist} radio"));
                push_query(&mut queries, format!("{artist} songs"));
                push_query(&mut queries, format!("{artist} similar songs"));
                push_query(&mut queries, format!("{title} {artist}"));
            }
            StreamingMode::Discovery => {
                push_query(&mut queries, format!("{artist} similar songs"));
                push_query(&mut queries, format!("{artist} artist radio"));
                push_query(&mut queries, format!("{artist} deep cuts"));
                push_query(&mut queries, format!("{seed} similar songs"));
                push_query(&mut queries, format!("{title} {artist} official audio"));
                push_query(&mut queries, format!("{artist} songs"));
            }
        }
    } else {
        match mode {
            StreamingMode::Focused => {
                push_query(&mut queries, format!("{seed} official audio"));
                push_query(&mut queries, format!("{seed} official video"));
                push_query(&mut queries, format!("{seed} song"));
            }
            StreamingMode::Balanced => {
                push_query(&mut queries, format!("{seed} radio"));
                push_query(&mut queries, format!("{seed} songs"));
                push_query(&mut queries, format!("{seed} similar songs"));
            }
            StreamingMode::Discovery => {
                push_query(&mut queries, format!("{seed} similar songs"));
                push_query(&mut queries, format!("{seed} artist radio"));
                push_query(&mut queries, format!("{seed} deep cuts"));
                push_query(&mut queries, format!("{seed} songs"));
            }
        }
    }

    queries
}

fn split_seed(seed: &str) -> Option<(&str, &str)> {
    seed.split_once(" — ")
        .or_else(|| seed.split_once(" - "))
        .and_then(|(title, artist)| {
            let title = title.trim();
            let artist = artist.trim();
            (!title.is_empty() && !artist.is_empty()).then_some((title, artist))
        })
}

fn push_query(queries: &mut Vec<String>, query: String) {
    if !queries.iter().any(|q| q == &query) {
        queries.push(query);
    }
}

async fn audius_search(query: &str, config: &SearchConfig, limit: usize) -> Result<Vec<Song>> {
    let app_name = config.effective_audius_app_name();
    let client = provider_client()?;
    let limit = limit.clamp(1, 50).to_string();
    let resp = client
        .get("https://discoveryprovider.audius.co/v1/tracks/search")
        .query(&[
            ("query", query),
            ("app_name", app_name.as_str()),
            ("limit", limit.as_str()),
        ])
        .send()
        .await
        .context("Audius search request failed")?
        .error_for_status()
        .context("Audius search returned an error")?;
    let json: serde_json::Value = http::json_limited(resp, PROVIDER_JSON_MAX)
        .await
        .context("could not parse Audius search response")?;
    let entries = json
        .get("data")
        .and_then(serde_json::Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    Ok(entries
        .iter()
        .filter_map(|entry| parse_audius_track(entry, &app_name))
        .collect())
}

async fn jamendo_search(query: &str, config: &SearchConfig, limit: usize) -> Result<Vec<Song>> {
    let Some(client_id) = config.jamendo_client_id() else {
        bail!("Jamendo client_id is missing. Add it in Settings → General.");
    };
    let client = provider_client()?;
    let limit = limit.clamp(1, 50).to_string();
    let resp = client
        .get("https://api.jamendo.com/v3.0/tracks/")
        .query(&[
            ("client_id", client_id),
            ("format", "json"),
            ("limit", limit.as_str()),
            ("namesearch", query),
            ("audioformat", "mp32"),
        ])
        .send()
        .await
        .context("Jamendo search request failed")?
        .error_for_status()
        .context("Jamendo search returned an error")?;
    let json: serde_json::Value = http::json_limited(resp, PROVIDER_JSON_MAX)
        .await
        .context("could not parse Jamendo search response")?;
    if json
        .pointer("/headers/status")
        .and_then(serde_json::Value::as_str)
        == Some("failed")
    {
        let msg = json
            .pointer("/headers/error_message")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("Jamendo API error");
        bail!("{msg}");
    }
    let entries = json
        .get("results")
        .and_then(serde_json::Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    Ok(entries.iter().filter_map(parse_jamendo_track).collect())
}

async fn archive_search(query: &str, limit: usize) -> Result<Vec<Song>> {
    let client = provider_client()?;
    let rows = limit.clamp(1, 20).to_string();
    let q = format!("{query} AND mediatype:audio");
    let resp = client
        .get("https://archive.org/advancedsearch.php")
        .query(&[
            ("q", q.as_str()),
            ("fl[]", "identifier"),
            ("fl[]", "title"),
            ("fl[]", "creator"),
            ("rows", rows.as_str()),
            ("page", "1"),
            ("output", "json"),
        ])
        .send()
        .await
        .context("Internet Archive search request failed")?
        .error_for_status()
        .context("Internet Archive search returned an error")?;
    let json: serde_json::Value = http::json_limited(resp, PROVIDER_JSON_MAX)
        .await
        .context("could not parse Internet Archive search response")?;
    let docs = json
        .pointer("/response/docs")
        .and_then(serde_json::Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    const ARCHIVE_LOOKUP_CONCURRENCY: usize = 6;
    let mut lookups = Vec::new();
    for doc in docs {
        let Some(identifier) = json_string(doc, &["identifier"]) else {
            continue;
        };
        let title = json_string(doc, &["title"]).unwrap_or_else(|| identifier.clone());
        let artist = json_string(doc, &["creator"]).unwrap_or_default();
        let client = client.clone();
        lookups.push(async move {
            let (file, duration) = archive_audio_file(&client, &identifier).await?;
            let url = archive_file_url(&identifier, &file);
            let url = match super::validate_playable_url(SearchSource::InternetArchive, &url) {
                Ok(url) => url,
                Err(error) => {
                    tracing::debug!(identifier = %identifier, file = %file, %error, "skipping archive result with invalid audio URL");
                    return None;
                }
            };
            Some(Song::from_source(
                SearchSource::InternetArchive,
                format!("{identifier}:{file}"),
                title,
                artist,
                duration.unwrap_or_default(),
                PlayableRef::ArchiveFile {
                    identifier,
                    file,
                    url,
                },
            ))
        });
    }
    let mut out = Vec::new();
    let mut iter = lookups.into_iter();
    loop {
        let chunk: Vec<_> = iter.by_ref().take(ARCHIVE_LOOKUP_CONCURRENCY).collect();
        if chunk.is_empty() {
            break;
        }
        for song in futures::future::join_all(chunk).await.into_iter().flatten() {
            out.push(song);
        }
    }
    Ok(out)
}

async fn radio_browser_search(query: &str, limit: usize) -> Result<Vec<Song>> {
    let client = provider_client()?;
    let limit = limit.clamp(1, 50).to_string();
    let resp = client
        .get("https://de1.api.radio-browser.info/json/stations/search")
        .query(&[
            ("name", query),
            ("limit", limit.as_str()),
            ("hidebroken", "true"),
            ("order", "clickcount"),
            ("reverse", "true"),
        ])
        .send()
        .await
        .context("Radio Browser search request failed")?
        .error_for_status()
        .context("Radio Browser search returned an error")?;
    let json: serde_json::Value = http::json_limited(resp, PROVIDER_JSON_MAX)
        .await
        .context("could not parse Radio Browser search response")?;
    let entries = json.as_array().map(Vec::as_slice).unwrap_or_default();
    Ok(entries.iter().filter_map(parse_radio_station).collect())
}

fn provider_client() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .timeout(PROVIDER_SEARCH_TIMEOUT)
        .user_agent(format!("yututui/{}", env!("CARGO_PKG_VERSION")))
        .build()
        .context("build provider HTTP client")
}

fn parse_ytdlp_entry(source: SearchSource, e: &serde_json::Value) -> Option<Song> {
    let id = e.get("id")?.as_str()?.to_owned();
    let title = e
        .get("title")
        .and_then(|t| t.as_str())
        .unwrap_or("Unknown")
        .to_owned();
    let artist = e
        .get("uploader")
        .or_else(|| e.get("channel"))
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_owned();
    let duration = e
        .get("duration")
        .and_then(serde_json::Value::as_f64)
        .map(format::time)
        .unwrap_or_default();
    if source == SearchSource::Youtube {
        if !super::is_youtube_video_id(&id) {
            tracing::debug!(id = %id, title = %title, "skipping non-video YouTube search entry");
            return None;
        }
        return Some(Song::remote(id, title, artist, duration));
    }
    let raw_url = e
        .get("webpage_url")
        .or_else(|| e.get("url"))
        .and_then(serde_json::Value::as_str)?
        .to_owned();
    let url = match super::validate_playable_url(source, &raw_url) {
        Ok(url) => url,
        Err(error) => {
            tracing::debug!(source = ?source, id = %id, %error, "skipping search entry with invalid playable URL");
            return None;
        }
    };
    Some(Song::from_source(
        source,
        id,
        title,
        artist,
        duration,
        PlayableRef::YtdlpUrl { source, url },
    ))
}

fn parse_audius_track(e: &serde_json::Value, app_name: &str) -> Option<Song> {
    let id = e.get("id")?.as_str()?.to_owned();
    let title = json_string(e, &["title"]).unwrap_or_else(|| "Unknown".to_owned());
    let artist = e
        .get("user")
        .and_then(|u| json_string(u, &["name", "handle"]))
        .unwrap_or_default();
    let duration = e
        .get("duration")
        .and_then(serde_json::Value::as_f64)
        .map(format::time)
        .unwrap_or_default();
    Some(Song::from_source(
        SearchSource::Audius,
        id.clone(),
        title,
        artist,
        duration,
        PlayableRef::AudiusTrackId {
            id,
            app_name: app_name.to_owned(),
        },
    ))
}

fn parse_jamendo_track(e: &serde_json::Value) -> Option<Song> {
    let id = json_string(e, &["id"])?;
    let raw_url = json_string(e, &["audio"])?;
    let url = match super::validate_playable_url(SearchSource::Jamendo, &raw_url) {
        Ok(url) => url,
        Err(error) => {
            tracing::debug!(id = %id, %error, "skipping Jamendo track with invalid audio URL");
            return None;
        }
    };
    let title = json_string(e, &["name"]).unwrap_or_else(|| "Unknown".to_owned());
    let artist = json_string(e, &["artist_name"]).unwrap_or_default();
    let duration = e
        .get("duration")
        .and_then(serde_json::Value::as_f64)
        .map(format::time)
        .unwrap_or_default();
    Some(Song::from_source(
        SearchSource::Jamendo,
        id.clone(),
        title,
        artist,
        duration,
        PlayableRef::JamendoTrackId { id, url },
    ))
}

async fn archive_audio_file(
    client: &reqwest::Client,
    identifier: &str,
) -> Option<(String, Option<String>)> {
    let url = format!("https://archive.org/metadata/{identifier}");
    let resp = client.get(url).send().await.ok()?.error_for_status().ok()?;
    let json: serde_json::Value = http::json_limited(resp, PROVIDER_JSON_MAX).await.ok()?;
    let files = json.get("files")?.as_array()?;
    files
        .iter()
        .filter_map(|file| {
            let name = json_string(file, &["name"])?;
            let lower = name.to_ascii_lowercase();
            let format_name = json_string(file, &["format"])
                .unwrap_or_default()
                .to_ascii_lowercase();
            let playable = ["mp3", "m4a", "ogg", "opus", "flac"]
                .iter()
                .any(|ext| lower.ends_with(&format!(".{ext}")))
                || ["mp3", "mpeg", "ogg", "flac", "opus", "audio"]
                    .iter()
                    .any(|needle| format_name.contains(needle));
            if !playable {
                return None;
            }
            let duration = json_string(file, &["length"]).and_then(|s| {
                s.parse::<f64>()
                    .ok()
                    .filter(|d| d.is_finite() && *d > 0.0)
                    .map(format::time)
            });
            let rank = if lower.ends_with(".mp3") {
                0
            } else if lower.ends_with(".m4a") {
                1
            } else if lower.ends_with(".ogg") || lower.ends_with(".opus") {
                2
            } else {
                3
            };
            Some((rank, name, duration))
        })
        .min_by_key(|(rank, _, _)| *rank)
        .map(|(_, name, duration)| (name, duration))
}

fn archive_file_url(identifier: &str, file: &str) -> String {
    let mut url = reqwest::Url::parse("https://archive.org/download").unwrap();
    if let Ok(mut segments) = url.path_segments_mut() {
        segments.push(identifier).push(file);
    }
    url.to_string()
}

#[cfg(test)]
mod hardening_tests;

#[cfg(test)]
mod tests;
