//! Direct InnerTube `WEB` search client matching `www.youtube.com/results` ranking without
//! spawning a `yt-dlp` subprocess.

use std::collections::HashSet;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

use super::{CHROME_USER_AGENT, get_visitor_data, http_client, is_youtube_video_id};

const SEARCH_ENDPOINT: &str = "https://www.youtube.com/youtubei/v1/search?prettyPrint=false";
const SEARCH_TIMEOUT: Duration = Duration::from_secs(5);
const WEB_CLIENT_NAME: &str = "WEB";
const WEB_CLIENT_ID: &str = "1";
const WEB_CLIENT_VERSION: &str = "2.20260401.00.00";
const MAX_CONTINUATIONS: usize = 2;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InnerTubeVideo {
    pub video_id: String,
    pub title: String,
    pub artist: String,
    pub duration: String,
}

/// Search public YouTube videos via the `WEB` InnerTube endpoint without a filter override so
/// top-ranked official music videos match `www.youtube.com/results` 1-for-1.
pub async fn search_videos(query: &str, limit: usize) -> Result<Vec<InnerTubeVideo>> {
    let limit = limit.clamp(1, 50);
    let visitor_data = get_visitor_data(false).await;
    let mut results = Vec::with_capacity(limit.min(32));
    let mut seen = HashSet::with_capacity(limit.min(32));

    let first_body = post_search(Some(query), None, visitor_data.as_deref()).await?;
    let mut continuation = extract_page_videos(&first_body, limit, &mut seen, &mut results);

    // One initial page (~18-22 videos) matches youtube.com's first viewport in a single ~450 ms
    // round-trip; only chase continuations when the first page came back sparse (e.g. shelves).
    let target_min = limit.min(18);
    let mut pages = 0usize;
    while results.len() < target_min && pages < MAX_CONTINUATIONS {
        let Some(token) = continuation.take() else {
            break;
        };
        pages += 1;
        match post_search(None, Some(&token), visitor_data.as_deref()).await {
            Ok(body) => {
                continuation = extract_page_videos(&body, limit, &mut seen, &mut results);
            }
            Err(error) => {
                tracing::debug!(%error, page = pages, "InnerTube search continuation failed");
                break;
            }
        }
    }

    Ok(results)
}

async fn post_search(
    query: Option<&str>,
    continuation: Option<&str>,
    visitor_data: Option<&str>,
) -> Result<Value> {
    let mut client_ctx = json!({
        "clientName": WEB_CLIENT_NAME,
        "clientVersion": WEB_CLIENT_VERSION,
        "hl": "en",
    });
    if let Some(vd) = visitor_data
        && let Some(obj) = client_ctx.as_object_mut()
    {
        obj.insert("visitorData".to_owned(), Value::String(vd.to_owned()));
    }
    let mut payload = json!({
        "context": { "client": client_ctx },
    });
    if let Some(obj) = payload.as_object_mut() {
        if let Some(q) = query {
            obj.insert("query".to_owned(), Value::String(q.to_owned()));
        }
        if let Some(token) = continuation {
            obj.insert("continuation".to_owned(), Value::String(token.to_owned()));
        }
    }

    let mut req = http_client()
        .post(SEARCH_ENDPOINT)
        .timeout(SEARCH_TIMEOUT)
        .header(reqwest::header::USER_AGENT, CHROME_USER_AGENT)
        .header(reqwest::header::ORIGIN, "https://www.youtube.com")
        .header(reqwest::header::REFERER, "https://www.youtube.com/")
        .header(reqwest::header::ACCEPT_LANGUAGE, "en-US,en;q=0.9")
        .header("X-YouTube-Client-Name", WEB_CLIENT_ID)
        .header("X-YouTube-Client-Version", WEB_CLIENT_VERSION)
        .json(&payload);
    if let Some(vd) = visitor_data {
        req = req.header("X-Goog-Visitor-Id", vd);
    }

    let resp = req
        .send()
        .await
        .context("InnerTube search HTTP request failed")?;
    let status = resp.status();
    if !status.is_success() {
        bail!("InnerTube search returned HTTP {status}");
    }
    resp.json::<Value>()
        .await
        .context("InnerTube search response was not valid JSON")
}

pub(crate) fn extract_page_videos(
    body: &Value,
    limit: usize,
    seen: &mut HashSet<String>,
    out: &mut Vec<InnerTubeVideo>,
) -> Option<String> {
    let mut continuation = None;

    if let Some(sections) = body
        .get("contents")
        .and_then(|c| c.get("twoColumnSearchResultsRenderer"))
        .and_then(|r| r.get("primaryContents"))
        .and_then(|p| p.get("sectionListRenderer"))
        .and_then(|s| s.get("contents"))
        .and_then(Value::as_array)
    {
        collect_section_items(sections, limit, seen, out, &mut continuation);
    }

    if let Some(commands) = body
        .get("onResponseReceivedCommands")
        .and_then(Value::as_array)
    {
        for cmd in commands {
            if let Some(items) = cmd
                .get("appendContinuationItemsAction")
                .and_then(|a| a.get("continuationItems"))
                .and_then(Value::as_array)
            {
                collect_section_items(items, limit, seen, out, &mut continuation);
            }
        }
    }

    continuation
}

fn collect_section_items(
    sections: &[Value],
    limit: usize,
    seen: &mut HashSet<String>,
    out: &mut Vec<InnerTubeVideo>,
    continuation: &mut Option<String>,
) {
    for section in sections {
        if let Some(items) = section
            .get("itemSectionRenderer")
            .and_then(|r| r.get("contents"))
            .and_then(Value::as_array)
        {
            for item in items {
                if out.len() >= limit {
                    return;
                }
                if let Some(renderer) = item.get("videoRenderer")
                    && let Some(video) = parse_video_renderer(renderer)
                    && seen.insert(video.video_id.clone())
                {
                    out.push(video);
                }
            }
        }
        if continuation.is_none()
            && let Some(token) = section
                .get("continuationItemRenderer")
                .and_then(|c| c.get("continuationEndpoint"))
                .and_then(|e| e.get("continuationCommand"))
                .and_then(|c| c.get("token"))
                .and_then(Value::as_str)
                .filter(|t| !t.is_empty())
        {
            *continuation = Some(token.to_owned());
        }
    }
}

fn parse_video_renderer(renderer: &Value) -> Option<InnerTubeVideo> {
    if renderer.get("upcomingEventData").is_some() {
        return None;
    }
    let video_id = renderer.get("videoId")?.as_str()?.trim();
    if !is_youtube_video_id(video_id) {
        return None;
    }
    let title = extract_text(renderer.get("title")?)?;
    let artist = renderer
        .get("ownerText")
        .and_then(extract_first_run_or_text)
        .or_else(|| {
            renderer
                .get("longBylineText")
                .and_then(extract_first_run_or_text)
        })
        .or_else(|| {
            renderer
                .get("shortBylineText")
                .and_then(extract_first_run_or_text)
        })
        .unwrap_or_else(|| "Unknown".to_owned());
    let duration = renderer
        .get("lengthText")
        .and_then(extract_text)
        .unwrap_or_default();
    Some(InnerTubeVideo {
        video_id: video_id.to_owned(),
        title,
        artist,
        duration,
    })
}

fn extract_text(value: &Value) -> Option<String> {
    if let Some(simple) = value.get("simpleText").and_then(Value::as_str) {
        let trimmed = simple.trim();
        return (!trimmed.is_empty()).then(|| trimmed.to_owned());
    }
    let runs = value.get("runs")?.as_array()?;
    let mut joined = String::new();
    for run in runs {
        if let Some(text) = run.get("text").and_then(Value::as_str) {
            joined.push_str(text);
        }
    }
    let trimmed = joined.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

fn extract_first_run_or_text(value: &Value) -> Option<String> {
    if let Some(first) = value
        .get("runs")
        .and_then(Value::as_array)
        .and_then(|runs| runs.first())
        .and_then(|run| run.get("text"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Some(first.to_owned());
    }
    extract_text(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_ordered_videos_skips_premieres_and_dedupes() {
        let page1 = json!({
            "contents": {
                "twoColumnSearchResultsRenderer": {
                    "primaryContents": {
                        "sectionListRenderer": {
                            "contents": [
                                {
                                    "itemSectionRenderer": {
                                        "contents": [
                                            {
                                                "videoRenderer": {
                                                    "videoId": "upcoming123",
                                                    "title": { "runs": [{ "text": "Premiere" }] },
                                                    "upcomingEventData": { "startTime": "9999999999" }
                                                }
                                            },
                                            {
                                                "videoRenderer": {
                                                    "videoId": "aAkMkVFwAoo",
                                                    "title": { "runs": [{ "text": "Mariah Carey - All I Want" }] },
                                                    "ownerText": { "runs": [{ "text": "MariahCareyVEVO" }] },
                                                    "lengthText": { "simpleText": "4:03" }
                                                }
                                            },
                                            {
                                                "videoRenderer": {
                                                    "videoId": "aAkMkVFwAoo",
                                                    "title": { "runs": [{ "text": "Duplicate" }] },
                                                    "ownerText": { "runs": [{ "text": "Dup" }] }
                                                }
                                            },
                                            {
                                                "videoRenderer": {
                                                    "videoId": "E8gmARGvPlI",
                                                    "title": { "simpleText": "Last Christmas" },
                                                    "longBylineText": { "runs": [{ "text": "WhamVEVO" }] },
                                                    "lengthText": { "simpleText": "4:39" }
                                                }
                                            }
                                        ]
                                    }
                                },
                                {
                                    "continuationItemRenderer": {
                                        "continuationEndpoint": {
                                            "continuationCommand": { "token": "next-page-token" }
                                        }
                                    }
                                }
                            ]
                        }
                    }
                }
            }
        });

        let mut seen = HashSet::new();
        let mut out = Vec::new();
        let token = extract_page_videos(&page1, 10, &mut seen, &mut out);
        assert_eq!(token.as_deref(), Some("next-page-token"));
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].video_id, "aAkMkVFwAoo");
        assert_eq!(out[0].artist, "MariahCareyVEVO");
        assert_eq!(out[0].duration, "4:03");
        assert_eq!(out[1].video_id, "E8gmARGvPlI");
        assert_eq!(out[1].artist, "WhamVEVO");

        let page2 = json!({
            "onResponseReceivedCommands": [{
                "appendContinuationItemsAction": {
                    "continuationItems": [{
                        "itemSectionRenderer": {
                            "contents": [{
                                "videoRenderer": {
                                    "videoId": "lY5V4hSLWY8",
                                    "title": { "runs": [{ "text": "ChoCo" }] },
                                    "shortBylineText": { "runs": [{ "text": "Artist" }] },
                                    "lengthText": { "simpleText": "3:31" }
                                }
                            }]
                        }
                    }]
                }
            }]
        });
        let token2 = extract_page_videos(&page2, 10, &mut seen, &mut out);
        assert_eq!(token2, None);
        assert_eq!(out.len(), 3);
        assert_eq!(out[2].video_id, "lY5V4hSLWY8");
    }

    #[test]
    fn respects_limit_of_one_without_collecting_extra_items() {
        let page = json!({
            "contents": {
                "twoColumnSearchResultsRenderer": {
                    "primaryContents": {
                        "sectionListRenderer": {
                            "contents": [{
                                "itemSectionRenderer": {
                                    "contents": [
                                        {
                                            "videoRenderer": {
                                                "videoId": "aAkMkVFwAoo",
                                                "title": { "simpleText": "First" },
                                                "ownerText": { "runs": [{ "text": "Artist 1" }] },
                                                "lengthText": { "simpleText": "3:00" }
                                            }
                                        },
                                        {
                                            "videoRenderer": {
                                                "videoId": "E8gmARGvPlI",
                                                "title": { "simpleText": "Second" },
                                                "ownerText": { "runs": [{ "text": "Artist 2" }] },
                                                "lengthText": { "simpleText": "4:00" }
                                            }
                                        }
                                    ]
                                }
                            }]
                        }
                    }
                }
            }
        });
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        let _ = extract_page_videos(&page, 1, &mut seen, &mut out);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].video_id, "aAkMkVFwAoo");
    }
}
