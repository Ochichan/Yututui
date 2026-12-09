use std::path::PathBuf;

use serde::Serialize;

use crate::ai::GeminiModel;
use crate::ai::client::UsageMetadata;
use crate::util::safe_fs;

/// USD per 1M (input, output) tokens; `Latest` is priced as Flash.
fn price_per_million(model: GeminiModel) -> (f64, f64) {
    match model {
        GeminiModel::FlashLite => (0.10, 0.40),
        GeminiModel::Flash => (0.30, 2.50),
        GeminiModel::Latest => (0.30, 2.50),
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct AiUsageRecord {
    pub ts: i64,
    pub kind: &'static str,
    pub model: String,
    pub input_tokens: u32,
    pub output_tokens: u32,
    pub thought_tokens: u32,
    pub cached_tokens: u32,
    pub total_tokens: u32,
    pub latency_ms: u64,
    pub valid_json: bool,
    pub picked_count: usize,
    pub used_fallback: bool,
    pub est_cost_usd: f64,
}

impl AiUsageRecord {
    pub fn new(
        kind: &'static str,
        model: GeminiModel,
        usage: Option<&UsageMetadata>,
        latency_ms: u64,
        valid_json: bool,
        picked_count: usize,
        used_fallback: bool,
    ) -> Self {
        let u = usage.cloned().unwrap_or_default();
        let input = u.prompt_token_count;
        let output = u
            .candidates_token_count
            .saturating_add(u.thoughts_token_count);
        let (in_price, out_price) = price_per_million(model);
        let est_cost_usd = (input as f64 / 1e6) * in_price + (output as f64 / 1e6) * out_price;
        Self {
            ts: crate::signals::unix_now(),
            kind,
            model: model.api_id().to_owned(),
            input_tokens: input,
            output_tokens: output,
            thought_tokens: u.thoughts_token_count,
            cached_tokens: u.cached_content_token_count,
            total_tokens: u.total_token_count,
            latency_ms,
            valid_json,
            picked_count,
            used_fallback,
            est_cost_usd,
        }
    }
}

fn log_path() -> Option<PathBuf> {
    crate::paths::data_dir().map(|d| d.join("ai_usage.jsonl"))
}

pub fn append(record: &AiUsageRecord) {
    let Some(path) = log_path() else {
        return;
    };
    let line = match serde_json::to_string(record) {
        Ok(s) => s,
        Err(e) => {
            tracing::warn!(error = %e, "ai usage: serialize failed");
            return;
        }
    };
    if let Err(e) = safe_fs::append_private_jsonl(&path, &line) {
        tracing::warn!(error = %e, "ai usage: append failed");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_usage_is_zero_cost() {
        let r = AiUsageRecord::new("rerank", GeminiModel::FlashLite, None, 0, false, 0, true);
        assert_eq!(r.est_cost_usd, 0.0);
        assert_eq!(r.total_tokens, 0);
    }
}
