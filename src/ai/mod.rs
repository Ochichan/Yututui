mod actor;
pub mod client;
mod context;
mod dto;
pub mod model;
mod model_control;
mod protocol;
mod structured;
pub mod tools;
pub mod usage;

pub use actor::{AiHandle, spawn};
pub use dto::{AiContext, AiPick, PlaylistInfo};
pub use model::GeminiModel;
pub use protocol::{AiCmd, AiEvent};

pub(crate) use protocol::EventSink;

#[cfg(test)]
use actor::{
    AiActor, HISTORY_MAX_CHARS, HISTORY_MAX_TURNS, HistoryRole, HistoryTurn, RATE_WINDOW,
    ThinkingGuard, chat_contents, trim_history,
};
#[cfg(test)]
use client::GeminiClient;
#[cfg(test)]
use context::context_summary;
#[cfg(test)]
use std::collections::VecDeque;
#[cfg(test)]
use std::sync::Arc;
#[cfg(test)]
use std::time::{Duration, Instant};
#[cfg(test)]
use structured::{
    FEEDBACK_MAX_TOKENS, RERANK_MAX_TOKENS, ROMANIZE_MAX_TOKENS, build_feedback_request,
    build_rerank_request, build_romanize_request, parse_feedback_patch, parse_rerank_picks,
    parse_romanized_titles,
};
#[cfg(test)]
use tokio::sync::mpsc;

#[cfg(test)]
use crate::romanize::RomanizeItem;

#[cfg(test)]
mod tests;
