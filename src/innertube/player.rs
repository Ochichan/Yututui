//! InnerTube `player` endpoint audio stream resolution using the `VISIONOS` client.
//!
//! `VISIONOS` returns direct, unthrottled HTTPS adaptive audio streams (typically Opus `itag=251`
//! or AAC `itag=140`) without requiring a JS signature decipherer or PO token. Any gated, private,
//! age-restricted, or unsupported video cleanly returns `None` so callers fall back to `yt-dlp`.

use std::time::Duration;

use reqwest::Url;
use serde_json::{Value, json};

use super::{get_visitor_data, http_client, is_youtube_video_id};

const PLAYER_ENDPOINT: &str = "https://www.youtube.com/youtubei/v1/player?prettyPrint=false";
const PLAYER_TIMEOUT: Duration = Duration::from_millis(2_500);
const VISIONOS_CLIENT_NAME: &str = "VISIONOS";
const VISIONOS_CLIENT_ID: &str = "101";
const VISIONOS_CLIENT_VERSION: &str = "1.02";
const VISIONOS_USER_AGENT: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) \
    AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Safari/605.1.15";

/// Extract a canonical 11-character YouTube video ID from a watch, shorts, embed, live, or
/// `youtu.be` URL. Returns `None` for already-resolved CDN URLs, local paths, or other hosts.
pub fn extract_youtube_watch_id(raw: &str) -> Option<String> {
    let url = Url::parse(raw.trim()).ok()?;
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    let host = url.host_str()?.trim_end_matches('.').to_ascii_lowercase();
    let candidate = if host == "youtu.be" {
        url.path_segments()?.next().map(str::to_owned)
    } else if matches!(
        host.as_str(),
        "youtube.com" | "www.youtube.com" | "music.youtube.com" | "m.youtube.com"
    ) {
        let mut segments = url.path_segments()?;
        match segments.next() {
            Some("watch") => url
                .query_pairs()
                .find_map(|(k, v)| (k == "v").then(|| v.into_owned())),
            Some("shorts" | "embed" | "live") => segments.next().map(str::to_owned),
            _ => None,
        }
    } else {
        None
    }?;
    is_youtube_video_id(&candidate).then_some(candidate)
}

enum PlayerAttempt {
    Resolved(String),
    LoginRequired,
    Unavailable,
}

pub(crate) async fn resolve_audio_stream(video_id: &str) -> Option<String> {
    if !is_youtube_video_id(video_id) {
        return None;
    }
    let visitor_data = get_visitor_data(false).await;
    match resolve_attempt(video_id, visitor_data.as_deref()).await {
        PlayerAttempt::Resolved(url) => Some(url),
        PlayerAttempt::LoginRequired => {
            let refreshed = get_visitor_data(true).await;
            match resolve_attempt(video_id, refreshed.as_deref()).await {
                PlayerAttempt::Resolved(url) => Some(url),
                PlayerAttempt::LoginRequired | PlayerAttempt::Unavailable => None,
            }
        }
        PlayerAttempt::Unavailable => None,
    }
}

async fn resolve_attempt(video_id: &str, visitor_data: Option<&str>) -> PlayerAttempt {
    let mut client_ctx = json!({
        "clientName": VISIONOS_CLIENT_NAME,
        "clientVersion": VISIONOS_CLIENT_VERSION,
        "deviceMake": "Apple",
        "deviceModel": "RealityDevice17,1",
        "osName": "visionOS",
        "osVersion": "26.5.23O471",
        "hl": "en",
        "utcOffsetMinutes": 0,
    });
    if let Some(vd) = visitor_data
        && let Some(obj) = client_ctx.as_object_mut()
    {
        obj.insert("visitorData".to_owned(), Value::String(vd.to_owned()));
    }
    let payload = json!({
        "videoId": video_id,
        "context": { "client": client_ctx },
        "contentCheckOk": true,
        "racyCheckOk": true,
    });

    let mut req = http_client()
        .post(PLAYER_ENDPOINT)
        .timeout(PLAYER_TIMEOUT)
        .header(reqwest::header::USER_AGENT, VISIONOS_USER_AGENT)
        .header(reqwest::header::ORIGIN, "https://www.youtube.com")
        .header("X-YouTube-Client-Name", VISIONOS_CLIENT_ID)
        .header("X-YouTube-Client-Version", VISIONOS_CLIENT_VERSION)
        .json(&payload);
    if let Some(vd) = visitor_data {
        req = req.header("X-Goog-Visitor-Id", vd);
    }

    let resp = match req.send().await {
        Ok(resp) if resp.status().is_success() => resp,
        Ok(resp) => {
            tracing::debug!(
                video_id,
                status = %resp.status(),
                "InnerTube player returned non-success status"
            );
            return PlayerAttempt::Unavailable;
        }
        Err(error) => {
            tracing::debug!(video_id, %error, "InnerTube player request failed");
            return PlayerAttempt::Unavailable;
        }
    };

    let body: Value = match resp.json().await {
        Ok(body) => body,
        Err(error) => {
            tracing::debug!(video_id, %error, "InnerTube player response was not valid JSON");
            return PlayerAttempt::Unavailable;
        }
    };

    let status = body
        .get("playabilityStatus")
        .and_then(|ps| ps.get("status"))
        .and_then(Value::as_str)
        .unwrap_or("");
    if status == "LOGIN_REQUIRED" {
        return PlayerAttempt::LoginRequired;
    }
    if status != "OK" {
        tracing::debug!(video_id, status, "InnerTube player status not OK");
        return PlayerAttempt::Unavailable;
    }

    match select_best_audio_url(&body) {
        Some(url) => PlayerAttempt::Resolved(url),
        None => PlayerAttempt::Unavailable,
    }
}

pub(crate) fn select_best_audio_url(body: &Value) -> Option<String> {
    let streaming = body.get("streamingData")?;

    if let Some(adaptive) = streaming.get("adaptiveFormats").and_then(Value::as_array) {
        let best_adaptive = adaptive
            .iter()
            .filter_map(|fmt| {
                let url = fmt.get("url").and_then(Value::as_str)?.trim();
                if url.is_empty() {
                    return None;
                }
                let mime = fmt
                    .get("mimeType")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_ascii_lowercase();
                if !mime.starts_with("audio/") {
                    return None;
                }
                let audio_track = fmt.get("audioTrack");
                let not_auto_dubbed = audio_track
                    .and_then(|t| t.get("isAutoDubbed"))
                    .and_then(Value::as_bool)
                    != Some(true);
                let is_default_track = audio_track
                    .and_then(|t| t.get("audioIsDefault"))
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                let codec_rank: u8 = if mime.starts_with("audio/webm") {
                    2
                } else if mime.starts_with("audio/mp4") {
                    1
                } else {
                    0
                };
                let bitrate = fmt
                    .get("averageBitrate")
                    .or_else(|| fmt.get("bitrate"))
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                Some((
                    (not_auto_dubbed, is_default_track, codec_rank, bitrate),
                    url.to_owned(),
                ))
            })
            .max_by_key(|(rank, _)| *rank)
            .map(|(_, url)| url);

        if best_adaptive.is_some() {
            return best_adaptive;
        }
    }

    if let Some(formats) = streaming.get("formats").and_then(Value::as_array) {
        let best_muxed = formats
            .iter()
            .filter_map(|fmt| {
                let url = fmt.get("url").and_then(Value::as_str)?.trim();
                if url.is_empty() {
                    return None;
                }
                let bitrate = fmt
                    .get("averageBitrate")
                    .or_else(|| fmt.get("bitrate"))
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                Some((bitrate, url.to_owned()))
            })
            .max_by_key(|(bitrate, _)| *bitrate)
            .map(|(_, url)| url);
        if best_muxed.is_some() {
            return best_muxed;
        }
    }

    streaming
        .get("hlsManifestUrl")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|url| !url.is_empty())
        .map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_youtube_watch_ids_from_all_public_hosts_and_ignores_cdn() {
        assert_eq!(
            extract_youtube_watch_id("https://music.youtube.com/watch?v=aAkMkVFwAoo").as_deref(),
            Some("aAkMkVFwAoo")
        );
        assert_eq!(
            extract_youtube_watch_id("https://www.youtube.com/watch?v=E8gmARGvPlI&list=PL1")
                .as_deref(),
            Some("E8gmARGvPlI")
        );
        assert_eq!(
            extract_youtube_watch_id("https://youtu.be/lY5V4hSLWY8?t=12").as_deref(),
            Some("lY5V4hSLWY8")
        );
        assert_eq!(
            extract_youtube_watch_id("https://m.youtube.com/shorts/bMhDJ0S0OBA").as_deref(),
            Some("bMhDJ0S0OBA")
        );
        assert_eq!(
            extract_youtube_watch_id("https://rr1---sn-abc.googlevideo.com/videoplayback?id=1"),
            None
        );
        assert_eq!(extract_youtube_watch_id("/tmp/local.flac"), None);
        assert_eq!(
            extract_youtube_watch_id("https://music.youtube.com/watch?v=short"),
            None
        );
    }

    #[test]
    fn selects_default_original_highest_bitrate_opus_over_aac_and_dubs() {
        let body = json!({
            "playabilityStatus": { "status": "OK" },
            "streamingData": {
                "adaptiveFormats": [
                    {
                        "mimeType": "video/webm; codecs=\"vp9\"",
                        "bitrate": 2_000_000,
                        "url": "https://rr1.googlevideo.com/video-only"
                    },
                    {
                        "mimeType": "audio/mp4; codecs=\"mp4a.40.2\"",
                        "averageBitrate": 130_000,
                        "url": "https://rr1.googlevideo.com/aac-140"
                    },
                    {
                        "mimeType": "audio/webm; codecs=\"opus\"",
                        "averageBitrate": 160_000,
                        "audioTrack": { "audioIsDefault": false, "isAutoDubbed": true },
                        "url": "https://rr1.googlevideo.com/opus-dubbed"
                    },
                    {
                        "mimeType": "audio/webm; codecs=\"opus\"",
                        "averageBitrate": 135_000,
                        "audioTrack": { "audioIsDefault": true, "isAutoDubbed": false },
                        "url": "https://rr1.googlevideo.com/opus-original"
                    },
                    {
                        "mimeType": "audio/webm; codecs=\"opus\"",
                        "averageBitrate": 190_000,
                        "signatureCipher": "s=abc"
                    }
                ]
            }
        });
        assert_eq!(
            select_best_audio_url(&body).as_deref(),
            Some("https://rr1.googlevideo.com/opus-original")
        );
    }

    #[test]
    fn falls_back_to_muxed_then_hls_manifest_when_no_direct_adaptive_audio() {
        let muxed = json!({
            "streamingData": {
                "adaptiveFormats": [],
                "formats": [
                    { "bitrate": 400_000, "url": "https://rr1.googlevideo.com/muxed-lo" },
                    { "bitrate": 900_000, "url": "https://rr1.googlevideo.com/muxed-hi" }
                ],
                "hlsManifestUrl": "https://manifest.googlevideo.com/live.m3u8"
            }
        });
        assert_eq!(
            select_best_audio_url(&muxed).as_deref(),
            Some("https://rr1.googlevideo.com/muxed-hi")
        );

        let hls_only = json!({
            "streamingData": {
                "hlsManifestUrl": "https://manifest.googlevideo.com/live.m3u8"
            }
        });
        assert_eq!(
            select_best_audio_url(&hls_only).as_deref(),
            Some("https://manifest.googlevideo.com/live.m3u8")
        );
    }
}
