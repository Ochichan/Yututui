pub mod actor;
pub(crate) mod artifact_identity;
pub(crate) mod artifact_move;
pub mod checkpoint;
pub mod cli;
mod context;
pub mod csv;
mod download_cli;
pub mod download_plan;
pub mod json;
pub(crate) mod library_modes;
pub(crate) mod library_publish;
pub(crate) mod local_playlist;
mod match_cache;
pub mod matching;
mod organize_cli;
pub mod organize_plan;
mod report_cli;
pub mod review_action;
mod review_cli;
pub mod session;

mod engine;

pub use engine::{JobCtx, JobError, run_job, write_reviewed_local_job};
pub(crate) use engine::{run_job_with_store, write_reviewed_local_job_with_store};

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TransferSource {
    SpotifyPlaylist { id: String },
    SpotifyLiked,
    YtmPlaylist { id: String },
    LocalPlaylist { key: String },
    File { path: PathBuf },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TransferDest {
    YtmNewPlaylist {
        name: Option<String>,
    },
    YtmExistingPlaylist {
        name: String,
    },
    /// Applied oldest-first to preserve like timeline order.
    YtmLikes,
    LocalPlaylist {
        name: Option<String>,
    },
    SpotifyNewPlaylist {
        name: Option<String>,
    },
    SpotifyMirrorPlaylist {
        id: String,
    },
    File {
        path: PathBuf,
        format: FileFormat,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileFormat {
    Json,
    Csv,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ImportMediaKind {
    #[default]
    Track,
    MusicVideo,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JobSpec {
    pub source: TransferSource,
    pub dest: TransferDest,
    #[serde(default)]
    pub media_kind: ImportMediaKind,
    pub dry_run: bool,
    pub min_score: f32,
    pub take_best: bool,
    /// TUI fast-import threshold for safe ambiguous auto-accept; unset for CLI.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_accept_ambiguous_min_score: Option<f32>,
    /// Existing checkpoints deserialize to Strict via Default.
    #[serde(default)]
    pub match_policy: MatchPolicy,
    #[serde(default)]
    pub allow_user_videos: bool,
    #[serde(default)]
    pub cache_mode: TransferCacheMode,
    pub rematch: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum MatchPolicy {
    #[default]
    Strict,
    Balanced,
    Aggressive,
    Exhaustive,
}

impl std::str::FromStr for MatchPolicy {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "strict" => Ok(Self::Strict),
            "balanced" => Ok(Self::Balanced),
            "aggressive" => Ok(Self::Aggressive),
            "exhaustive" => Ok(Self::Exhaustive),
            other => Err(format!(
                "--policy expects `strict`, `balanced`, `aggressive`, or `exhaustive` (got `{other}`)"
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum TransferCacheMode {
    #[default]
    Use,
    Refresh,
    Off,
}

impl TransferCacheMode {
    pub fn read_enabled(self) -> bool {
        matches!(self, Self::Use)
    }

    pub fn write_enabled(self) -> bool {
        !matches!(self, Self::Off)
    }
}

impl std::str::FromStr for TransferCacheMode {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "use" => Ok(Self::Use),
            "refresh" => Ok(Self::Refresh),
            "off" => Ok(Self::Off),
            other => Err(format!(
                "--cache expects `use`, `refresh`, or `off` (got `{other}`)"
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    Fetching,
    Matching,
    Writing,
    Done,
    Failed,
}

impl Stage {
    pub fn label(self) -> &'static str {
        match self {
            Stage::Fetching => "fetching",
            Stage::Matching => "matching",
            Stage::Writing => "writing",
            Stage::Done => "done",
            Stage::Failed => "failed",
        }
    }
}

#[derive(Debug, Clone)]
pub struct TransferProgress {
    pub job_id: String,
    pub stage: Stage,
    pub done: u32,
    pub total: u32,
    pub matched: u32,
    pub auto_accepted: u32,
    pub ambiguous: u32,
    pub not_found: u32,
    pub written: u32,
    pub current: String,
}

pub fn new_job_id(kind: &str) -> String {
    let mut bytes = [0u8; 2];
    if getrandom::fill(&mut bytes).is_err() {
        // Fall back to clock nanos if OS RNG fails rather than panicking the transfer actor.
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.subsec_nanos())
            .unwrap_or(0);
        bytes = [(nanos >> 8) as u8, nanos as u8];
    }
    format!(
        "{kind}-{}-{:02x}{:02x}",
        crate::signals::unix_now(),
        bytes[0],
        bytes[1]
    )
}
