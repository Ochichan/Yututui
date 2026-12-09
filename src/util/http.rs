use anyhow::{Context, Result, bail};
use serde::de::DeserializeOwned;

/// Do not fall back to `Client::new()` on error; that would silently drop the no-redirect policy and timeout.
pub(crate) fn build_no_redirect_client(
    user_agent: &str,
    timeout: std::time::Duration,
) -> reqwest::Result<reqwest::Client> {
    reqwest::Client::builder()
        .user_agent(user_agent)
        .timeout(timeout)
        .redirect(reqwest::redirect::Policy::none())
        .build()
}

pub async fn read_response_limited(
    mut resp: reqwest::Response,
    max_bytes: usize,
) -> Result<Vec<u8>> {
    if let Some(len) = resp.content_length()
        && len > max_bytes as u64
    {
        bail!("response too large: {len} bytes > {max_bytes} bytes");
    }

    let mut out = Vec::new();
    while let Some(chunk) = resp.chunk().await.context("read response body")? {
        if out.len().saturating_add(chunk.len()) > max_bytes {
            bail!("response too large: more than {max_bytes} bytes");
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

pub async fn json_limited<T: DeserializeOwned>(
    resp: reqwest::Response,
    max_bytes: usize,
) -> Result<T> {
    let bytes = read_response_limited(resp, max_bytes).await?;
    serde_json::from_slice(&bytes).context("decode limited JSON response")
}
