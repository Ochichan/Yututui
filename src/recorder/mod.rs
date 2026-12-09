pub(crate) use crate::util::command_barrier as barrier;
pub mod job;
pub(crate) mod ownership;

use std::collections::VecDeque;
use std::path::PathBuf;
use std::time::Instant;

use serde::{Deserialize, Serialize};

use crate::t;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecordingMode {
    Everything,
    Decide,
    #[default]
    Nothing,
}

impl RecordingMode {
    pub const ALL: [RecordingMode; 3] = [
        RecordingMode::Nothing,
        RecordingMode::Decide,
        RecordingMode::Everything,
    ];

    pub fn label(self) -> String {
        match self {
            RecordingMode::Everything => {
                t!("Save all tracks", "모든 트랙 저장", "すべての曲を保存").to_owned()
            }
            RecordingMode::Decide => {
                t!("Decide per track", "트랙별 선택", "曲ごとに選択").to_owned()
            }
            RecordingMode::Nothing => t!("Off", "끄기", "オフ").to_owned(),
        }
    }

    pub fn cycled(self, forward: bool) -> RecordingMode {
        let idx = Self::ALL.iter().position(|m| *m == self).unwrap_or(0);
        let n = Self::ALL.len();
        let next = if forward {
            (idx + 1) % n
        } else {
            (idx + n - 1) % n
        };
        Self::ALL[next]
    }

    pub fn is_off(self) -> bool {
        matches!(self, RecordingMode::Nothing)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordingState {
    Recording,
    Recorded,
    RecordedReachedMaxDuration,
    Saved,
    SaveRequested,
    SavePending,
    DiscardedBelowMinDuration,
    DiscardedCancelled,
    AutomaticSaveBlocked,
    AutomaticSaveRetrying,
}

impl RecordingState {
    pub fn is_recorded(self) -> bool {
        matches!(
            self,
            RecordingState::Recorded
                | RecordingState::RecordedReachedMaxDuration
                | RecordingState::AutomaticSaveBlocked
        )
    }

    pub fn label(self) -> String {
        match self {
            RecordingState::Recording => t!("Recording…", "녹음 중…", "録音中…").to_owned(),
            RecordingState::Recorded => t!("Ready", "준비됨", "準備完了").to_owned(),
            RecordingState::RecordedReachedMaxDuration => t!(
                "Ready (max length)",
                "준비됨 (최대 길이)",
                "準備完了 (最大長)"
            )
            .to_owned(),
            RecordingState::Saved => t!("Saved", "저장됨", "保存済み").to_owned(),
            RecordingState::SaveRequested => t!(
                "Preparing durable save…",
                "내구성 저장 준비 중…",
                "永続保存を準備中…"
            )
            .to_owned(),
            RecordingState::SavePending => t!(
                "Saving / queued for recovery…",
                "저장 중 / 복구 대기 중…",
                "保存中 / 復旧待機中…"
            )
            .to_owned(),
            RecordingState::DiscardedBelowMinDuration => {
                t!("Too short", "너무 짧음", "短すぎ").to_owned()
            }
            RecordingState::DiscardedCancelled => t!("Discarded", "버림", "破棄").to_owned(),
            RecordingState::AutomaticSaveBlocked => t!(
                "Automatic save blocked — action needed",
                "자동 저장 차단 — 조치 필요",
                "自動保存ブロック — 要対応"
            )
            .to_owned(),
            RecordingState::AutomaticSaveRetrying => {
                t!("Retrying save…", "저장 재시도 중…", "保存を再試行中…").to_owned()
            }
        }
    }
}

pub struct OpenSegment {
    pub id: u64,
    pub temp_path: PathBuf,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub raw: String,
    pub station: Option<String>,
    pub started_at: Instant,
    pub incomplete: bool,
    pub ext: &'static str,
}

#[derive(Clone)]
pub(crate) struct RecorderFinalizePlan {
    pub(crate) reached_max: bool,
    pub(crate) force_incomplete: bool,
    pub(crate) duration_secs: u32,
    pub(crate) minimum_duration_secs: u32,
    pub(crate) automatic_final_dir: Option<PathBuf>,
}

#[derive(Clone, Debug)]
pub(crate) struct RecorderSaveRequest {
    pub(crate) final_dir: PathBuf,
    pub(crate) automatic: bool,
    pub(crate) bypass_limits: bool,
}

#[derive(Clone)]
pub(crate) struct PlannedOpenSegment {
    pub(crate) id: u64,
    pub(crate) temp_path: PathBuf,
    pub(crate) title: Option<String>,
    pub(crate) artist: Option<String>,
    pub(crate) raw: String,
    pub(crate) station: Option<String>,
    pub(crate) started_at: Instant,
    pub(crate) incomplete: bool,
    pub(crate) ext: &'static str,
}

impl PlannedOpenSegment {
    pub(crate) fn into_open_segment(self) -> OpenSegment {
        OpenSegment {
            id: self.id,
            temp_path: self.temp_path,
            title: self.title,
            artist: self.artist,
            raw: self.raw,
            station: self.station,
            started_at: self.started_at,
            incomplete: self.incomplete,
            ext: self.ext,
        }
    }
}

#[derive(Clone)]
pub struct RecorderTransitionPlan {
    pub(crate) transition_id: u64,
    pub(crate) expected_current_id: Option<u64>,
    pub(crate) expected_temp_seq: u64,
    pub(crate) expected_saw_first_title: bool,
    pub(crate) finalize: Option<RecorderFinalizePlan>,
    pub(crate) open: Option<PlannedOpenSegment>,
    pub(crate) saw_first_title: bool,
    pub(crate) close_barrier: Option<barrier::CommandBarrier>,
    pub(crate) open_barrier: Option<barrier::CommandBarrier>,
    pub(crate) transport_fenced: bool,
}

#[derive(Debug, Clone)]
pub struct RecordedTrack {
    pub id: u64,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub raw: String,
    pub station: Option<String>,
    pub temp_path: PathBuf,
    pub ext: &'static str,
    pub duration_secs: u32,
    pub state: RecordingState,
    pub final_path: Option<PathBuf>,
    pub(crate) automatic_final_dir: Option<PathBuf>,
    pub(crate) close_barrier: Option<barrier::CommandBarrier>,
    pub(crate) save_request: Option<RecorderSaveRequest>,
}

impl RecordedTrack {
    pub fn display(&self) -> String {
        let base = self.raw.trim();
        if base.is_empty() {
            match (&self.artist, &self.title) {
                (Some(a), Some(t)) => format!("{a} - {t}"),
                (_, Some(t)) => t.clone(),
                _ => "—".to_owned(),
            }
        } else {
            base.to_owned()
        }
    }
}

pub struct RecorderState {
    pub supported: bool,
    pub current: Option<OpenSegment>,
    pub saw_first_title: bool,
    pub temp_seq: u64,
    owner: ownership::OwnerNamespace,
    pub capacity_blocked: bool,
    pub(crate) capacity_blocked_id: Option<u64>,
    pub(crate) capacity_owner_settled: bool,
    pub(crate) capacity_probe_pending: bool,
    pub(crate) execution_blocked: bool,
    pub(crate) pending_transition: Option<RecorderTransitionPlan>,
    pub(crate) restart_unblock_pending: bool,
    pub(crate) retirement_barrier: Option<barrier::CommandBarrier>,
    pub(crate) transport_recovery_active: bool,
    pub(crate) capacity_retry_id: Option<u64>,
    pub health_warning: Option<String>,
    pub(crate) health_sticky: bool,
    pub(crate) shutdown_bypass_attempted: bool,
    pub history: VecDeque<RecordedTrack>,
    pub temp_dir: PathBuf,
}

impl Default for RecorderState {
    fn default() -> Self {
        Self {
            supported: false,
            current: None,
            saw_first_title: false,
            temp_seq: 0,
            owner: ownership::OwnerNamespace::default(),
            capacity_blocked: false,
            capacity_blocked_id: None,
            capacity_owner_settled: false,
            capacity_probe_pending: false,
            execution_blocked: false,
            pending_transition: None,
            restart_unblock_pending: false,
            retirement_barrier: None,
            transport_recovery_active: false,
            capacity_retry_id: None,
            health_warning: None,
            health_sticky: false,
            shutdown_bypass_attempted: false,
            history: VecDeque::new(),
            temp_dir: PathBuf::new(),
        }
    }
}

impl RecorderState {
    pub fn is_recording(&self) -> bool {
        self.current.is_some()
    }

    pub fn next_temp(&mut self, ext: &'static str) -> (u64, PathBuf) {
        self.temp_seq += 1;
        let id = self.temp_seq;
        let path = self.temp_path(id, ext);
        (id, path)
    }

    pub fn temp_path(&self, id: u64, ext: &str) -> PathBuf {
        self.owner.path(&self.temp_dir, id, ext)
    }

    pub(crate) fn ensure_owner_active(&self) -> std::io::Result<()> {
        self.owner.ensure_active(&self.temp_dir).map(|_| ())
    }
}

/// Passthrough container extension for mpv `stream-record`; unrecognized streams fall back to untaggable `mkv`.
pub fn codec_to_ext(audio_codec: Option<&str>, file_format: Option<&str>) -> &'static str {
    let codec = audio_codec.unwrap_or_default().to_ascii_lowercase();
    if codec.contains("mp3") {
        return "mp3";
    }
    if codec.contains("aac") {
        return "aac";
    }
    if codec.contains("vorbis") {
        return "ogg";
    }
    if codec.contains("opus") {
        return "opus";
    }
    if codec.contains("flac") {
        return "flac";
    }
    let fmt = file_format.unwrap_or_default().to_ascii_lowercase();
    if fmt.contains("mp3") {
        return "mp3";
    }
    if fmt.contains("aac") || fmt.contains("adts") {
        return "aac";
    }
    if fmt.contains("ogg") || fmt.contains("vorbis") {
        return "ogg";
    }
    if fmt.contains("opus") {
        return "opus";
    }
    if fmt.contains("flac") {
        return "flac";
    }
    "mkv"
}

pub fn ext_is_taggable(ext: &str) -> bool {
    matches!(ext, "mp3" | "aac" | "ogg" | "opus" | "flac")
}

pub fn track_filename_base(title: Option<&str>, raw: &str) -> String {
    let base = if raw.trim().is_empty() {
        title.unwrap_or("")
    } else {
        raw
    };
    sanitize_track_filename(base)
}

pub fn sanitize_track_filename(base: &str) -> String {
    let mut cleaned = String::with_capacity(base.len());
    for ch in base.chars() {
        let bad = ch.is_control()
            || matches!(
                ch,
                '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\0'
            );
        cleaned.push(if bad { ' ' } else { ch });
    }
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let trimmed = collapsed.trim_matches(|c: char| c == '.' || c == ' ');
    // Cap by UTF-8 bytes to stay under 255-byte filesystem limits with headroom for `.ext` and ` (N)`.
    const FILENAME_MAX_BYTES: usize = 200;
    let mut capped = String::with_capacity(FILENAME_MAX_BYTES);
    for ch in trimmed.chars() {
        if capped.len() + ch.len_utf8() > FILENAME_MAX_BYTES {
            break;
        }
        capped.push(ch);
    }
    let mut capped = capped
        .trim_matches(|c: char| c == '.' || c == ' ')
        .to_owned();
    if capped.is_empty() {
        "Untitled".to_owned()
    } else {
        if windows_device_name(&capped) {
            while capped.len() > FILENAME_MAX_BYTES - 1 {
                capped.pop();
            }
            capped.insert(0, '_');
        }
        capped
    }
}

fn windows_device_name(name: &str) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || stem
            .strip_prefix("COM")
            .or_else(|| stem.strip_prefix("LPT"))
            .is_some_and(|number| {
                matches!(
                    number,
                    "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                )
            })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_track_filename_avoids_windows_device_names() {
        assert_eq!(sanitize_track_filename("CON"), "_CON");
        assert_eq!(sanitize_track_filename("con.txt"), "_con.txt");
        assert_eq!(sanitize_track_filename("COM1"), "_COM1");
        assert_eq!(sanitize_track_filename("lpt9.mix"), "_lpt9.mix");
        assert_eq!(sanitize_track_filename("COM¹"), "_COM¹");
        assert_eq!(sanitize_track_filename("lpt².mix"), "_lpt².mix");
        assert_eq!(sanitize_track_filename("CON .txt"), "_CON .txt");
        assert_eq!(sanitize_track_filename("COM10"), "COM10");
    }

    #[test]
    fn codec_maps_common_streams() {
        assert_eq!(codec_to_ext(Some("mp3"), None), "mp3");
        assert_eq!(codec_to_ext(Some("aac"), None), "aac");
        assert_eq!(codec_to_ext(Some("aac_latm"), None), "aac");
        assert_eq!(codec_to_ext(Some("vorbis"), None), "ogg");
        assert_eq!(codec_to_ext(Some("opus"), None), "opus");
        assert_eq!(codec_to_ext(Some("flac"), None), "flac");
        assert_eq!(codec_to_ext(None, Some("mp3")), "mp3");
        assert_eq!(codec_to_ext(None, Some("hls")), "mkv");
        assert_eq!(codec_to_ext(None, None), "mkv");
        assert!(ext_is_taggable("mp3"));
        assert!(!ext_is_taggable("mkv"));
    }
}
