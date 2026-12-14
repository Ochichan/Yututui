//! Newline-delimited JSON local-socket protocol; v7 one-shot wire shapes are frozen (additive only).

use serde::{Deserialize, Serialize};

use crate::config::Config;
use crate::queue::Repeat;
use crate::search_source::SearchSource;
use crate::streaming::StreamingMode;

mod command;
#[cfg(test)]
mod freeze;
mod model;
mod model_player;
mod model_settings;
mod queue_delta;
mod session;

pub(crate) use command::RequestRetryClass;
pub use command::{
    BanTarget, DEFAULT_EXPORT_SCHEMA, ListeningRemoteAction, REMOTE_MAX_EXPORT_DIRECTORY_BYTES,
    REMOTE_MAX_QUERY_BYTES, REMOTE_MAX_TOPICS, REMOTE_MAX_TRACK_IDS, RemoteCommand,
    RemoteSettingChange,
};
pub use model::{ArtworkRef, LyricLineModel, TrackModel, WhyGemModel};
pub use model_player::{AbLoopModel, ChapterModel, EqModel, PlayerModel, QueueModel};
pub use model_settings::{
    ActionInfoModel, AnimationsModel, AudioSettingsModel, KeymapSettingsModel,
    LongFormSeekEffective, LongFormSeekReason, PlaybackSettingsModel, SearchSettingsModel,
    SettingsModelV8, StorageSettingsModel, StreamingSettingsModel, ThemePresetModel,
    ThemeSettingsModel, UiSettingsModel,
};
pub use queue_delta::QueueDelta;
pub use session::{
    ClientFrame, ClientOp, HelloAck, HelloBody, HelloRequest, PushEvent, ServerFrame, Topic,
};

/// Current protocol version; one-shot accepts `PROTOCOL_VERSION_V7..=PROTOCOL_VERSION`.
pub const PROTOCOL_VERSION: u8 = 8;

/// Frozen legacy one-shot version and default for descriptors omitting `protocol_version`.
pub const PROTOCOL_VERSION_V7: u8 = 7;

/// Matches the session-frame cap so a 999-item `status` queue (~150 KiB) fits without unbounded reads.
pub const MAX_ONESHOT_REPLY_BYTES: usize = 256 * 1024;

pub const CONFIRMATION_LOST_REASON: &str = "confirmation_lost";

/// Clients may auto-retry ambiguous mutations only when the owner advertises this capability.
pub const RETAINED_REQUEST_OUTCOMES_CAPABILITY: &str = "retained-request-outcomes-v1";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InstanceMode {
    #[default]
    StandaloneTui,
    Daemon,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToggleState {
    #[default]
    Toggle,
    On,
    Off,
}

impl ToggleState {
    pub fn resolve(self, current: bool) -> bool {
        match self {
            ToggleState::On => true,
            ToggleState::Off => false,
            ToggleState::Toggle => !current,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemoteRequest {
    pub version: u8,
    pub token: String,
    /// Stable ID for retaining mutation outcomes within the 60 s window on one advertised owner.
    /// Optional for v7 wire compatibility; `Status` executes afresh.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
    pub command: RemoteCommand,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteResponse {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<StatusSnapshot>,
}

impl RemoteResponse {
    pub fn ok(message: String) -> Self {
        Self {
            ok: true,
            reason: Some("ok".to_string()),
            message: Some(message),
            status: None,
        }
    }

    pub fn err(reason: &str) -> Self {
        Self {
            ok: false,
            reason: Some(reason.to_string()),
            message: None,
            status: None,
        }
    }

    pub fn err_with_message(reason: &str, message: String) -> Self {
        Self {
            ok: false,
            reason: Some(reason.to_string()),
            message: Some(message),
            status: None,
        }
    }

    pub fn status(snapshot: StatusSnapshot) -> Self {
        Self {
            ok: true,
            reason: Some("ok".to_string()),
            message: Some(snapshot.human_line()),
            status: Some(snapshot),
        }
    }
}

/// Set only on same-ID mutation replay; omitted otherwise for v7/v8 wire stability.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct RemoteResponseEnvelope {
    #[serde(flatten)]
    pub response: RemoteResponse,
    #[serde(default, skip_serializing_if = "is_false")]
    pub retained_replay: bool,
}

fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatusSnapshot {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub paused: bool,
    pub volume: i64,
    /// 1-based queue position (`0` when empty).
    pub position: usize,
    pub total: usize,
    #[serde(alias = "radio")]
    pub streaming: bool,
    #[serde(default)]
    pub owner_mode: InstanceMode,
    #[serde(default)]
    pub settings: SettingsSnapshot,
    #[serde(default)]
    pub queue: Vec<QueueItemSnapshot>,
    #[serde(default)]
    pub shuffle: bool,
    #[serde(default)]
    pub repeat: Repeat,
    #[serde(default)]
    pub elapsed_ms: Option<u64>,
    #[serde(default)]
    pub duration_ms: Option<u64>,
    /// True only for live streams (duration may be absent mid-load); omitted when false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_live: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub queue_rev: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track_id: Option<String>,
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub position_epoch: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artwork: Option<ArtworkRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub personal_sync: Option<crate::sync::service::SyncStatusReport>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sleep_remaining_secs: Option<u64>,
    #[serde(default, skip_serializing_if = "is_zero_usize")]
    pub banned_tracks: usize,
    #[serde(default, skip_serializing_if = "is_zero_usize")]
    pub banned_artists: usize,
    #[serde(default, skip_serializing_if = "is_zero_usize")]
    pub seed_terms: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ab_loop: Option<AbLoopModel>,
}

fn is_zero_u64(value: &u64) -> bool {
    *value == 0
}

fn is_zero_usize(value: &usize) -> bool {
    *value == 0
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct QueueItemSnapshot {
    pub title: String,
    pub artist: String,
    pub duration: String,
    pub current: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SettingsSnapshot {
    pub autoplay_streaming: bool,
    pub streaming_mode: StreamingMode,
    pub streaming_source: SearchSource,
    pub speed_tenths: u16,
    pub seek_seconds: u16,
    pub normalize: bool,
    pub gapless: bool,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "local_crossfade_secs"
    )]
    pub local_crossfade_secs: Option<crate::crossfade::CrossfadeSecs>,
    pub ai_enabled: bool,
    pub radio_mode: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub long_form_seek: Option<LongFormSeekRuntimeSnapshot>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LongFormSeekRuntimeSnapshot {
    pub effective: LongFormSeekEffective,
    pub reason: LongFormSeekReason,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_failure: Option<LongFormSeekReason>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_cleanup_ms: Option<u64>,
}

impl SettingsSnapshot {
    pub fn from_config(config: &Config, radio_mode: bool) -> Self {
        let search = config.effective_search();
        Self {
            autoplay_streaming: config.effective_autoplay_streaming(),
            streaming_mode: config.streaming.mode,
            streaming_source: search.normalized_streaming_source(search.streaming_source),
            speed_tenths: speed_tenths(config.effective_speed()),
            seek_seconds: config.effective_seek_seconds().round() as u16,
            normalize: config.effective_normalize(),
            gapless: config.effective_gapless(),
            local_crossfade_secs: match config.effective_local_crossfade() {
                crate::crossfade::LocalCrossfade::Off => None,
                crate::crossfade::LocalCrossfade::On(secs) => Some(secs),
            },
            ai_enabled: config.effective_ai_enabled(),
            radio_mode,
            long_form_seek: None,
        }
    }
}

mod local_crossfade_secs {
    use serde::{Deserialize, Deserializer, Serializer};

    use crate::crossfade::{CrossfadeSecs, LocalCrossfade};

    pub fn serialize<S>(value: &Option<CrossfadeSecs>, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        match value {
            Some(secs) => serializer.serialize_f64(secs.as_secs_f64()),
            None => serializer.serialize_none(),
        }
    }

    pub fn deserialize<'de, D>(deserializer: D) -> Result<Option<CrossfadeSecs>, D::Error>
    where
        D: Deserializer<'de>,
    {
        let Some(secs) = Option::<f64>::deserialize(deserializer)? else {
            return Ok(None);
        };
        match LocalCrossfade::from_secs(secs) {
            LocalCrossfade::Off => Ok(None),
            LocalCrossfade::On(secs) => Ok(Some(secs)),
        }
    }
}

impl Default for SettingsSnapshot {
    fn default() -> Self {
        Self::from_config(&Config::default(), false)
    }
}

fn speed_tenths(speed: f64) -> u16 {
    (speed * 10.0).round() as u16
}

impl StatusSnapshot {
    pub fn human_line(&self) -> String {
        let state = if self.paused { "paused" } else { "playing" };
        let track = match (&self.title, &self.artist) {
            (Some(t), Some(a)) => format!("{t} — {a}"),
            (Some(t), None) => t.clone(),
            _ => "nothing playing".to_string(),
        };
        let pos = if self.total > 0 {
            format!("  •  {}/{}", self.position, self.total)
        } else {
            String::new()
        };
        let streaming = if self.streaming {
            "  •  streaming on"
        } else {
            ""
        };
        format!("[{state}] {track}  •  vol {}%{pos}{streaming}", self.volume)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstanceFile {
    pub app_pid: u32,
    pub endpoint: String,
    pub token: String,
    pub created_unix: u64,
    #[serde(default)]
    pub mode: InstanceMode,
    #[serde(default = "legacy_protocol_version")]
    pub protocol_version: u8,
    #[serde(default)]
    pub capabilities: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_terminal: Option<HostTerminalHint>,
}

fn legacy_protocol_version() -> u8 {
    PROTOCOL_VERSION_V7
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostTerminalHint {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub term_program: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub term: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub windowid: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wt_session: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub konsole_dbus_service: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub konsole_dbus_session: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guake_tab_uuid: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tmux: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tty: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wayland: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x11: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssh: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub console_hwnd: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal_host_pid: Option<u32>,
}

impl HostTerminalHint {
    pub fn capture_from_env() -> Self {
        Self::capture_with(|k| std::env::var(k).ok().filter(|v| !v.is_empty()))
    }

    pub fn capture_with(env: impl Fn(&str) -> Option<String>) -> Self {
        let flag = |k: &str| env(k).is_some().then_some(true);
        Self {
            term_program: env("TERM_PROGRAM"),
            term: env("TERM"),
            windowid: env("WINDOWID"),
            wt_session: env("WT_SESSION"),
            konsole_dbus_service: env("KONSOLE_DBUS_SERVICE"),
            konsole_dbus_session: env("KONSOLE_DBUS_SESSION"),
            guake_tab_uuid: env("GUAKE_TAB_UUID"),
            tmux: env("TMUX"),
            tty: capture_tty(),
            wayland: flag("WAYLAND_DISPLAY"),
            x11: flag("DISPLAY"),
            ssh: flag("SSH_CONNECTION"),
            console_hwnd: None,
            terminal_host_pid: None,
        }
    }
}

#[cfg(target_os = "linux")]
fn capture_tty() -> Option<String> {
    std::fs::read_link("/proc/self/fd/0")
        .ok()
        .map(|p| p.to_string_lossy().into_owned())
        .filter(|p| p.starts_with("/dev/"))
}

#[cfg(not(target_os = "linux"))]
fn capture_tty() -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_terminal_hint_round_trips_and_stays_absent_when_none() {
        let mut file = InstanceFile {
            app_pid: 7,
            endpoint: "sock".to_string(),
            token: "tok".to_string(),
            created_unix: 1,
            mode: InstanceMode::StandaloneTui,
            protocol_version: PROTOCOL_VERSION,
            capabilities: vec!["status".to_string()],
            host_terminal: None,
        };
        let line = serde_json::to_string(&file).unwrap();
        assert!(
            !line.contains("host_terminal"),
            "absent hint must not appear on the wire: {line}"
        );

        file.host_terminal = Some(HostTerminalHint {
            term_program: Some("WezTerm".to_string()),
            windowid: Some("0x1234".to_string()),
            x11: Some(true),
            ..HostTerminalHint::default()
        });
        let line = serde_json::to_string(&file).unwrap();
        let back: InstanceFile = serde_json::from_str(&line).unwrap();
        assert_eq!(back.host_terminal, file.host_terminal);
        assert!(
            !line.contains("wt_session"),
            "absent hint fields must be skipped too: {line}"
        );
    }

    #[test]
    fn legacy_descriptor_without_host_terminal_parses_as_none() {
        let legacy = r#"{"app_pid":7,"endpoint":"sock","token":"tok","created_unix":1,"mode":"standalone_tui","protocol_version":7,"capabilities":[]}"#;
        let back: InstanceFile = serde_json::from_str(legacy).unwrap();
        assert_eq!(back.host_terminal, None);
    }

    #[test]
    fn host_terminal_hint_captures_env_shapes() {
        let env_of = |vars: &'static [(&'static str, &'static str)]| {
            move |k: &str| {
                vars.iter()
                    .find(|(name, _)| *name == k)
                    .map(|(_, v)| (*v).to_string())
            }
        };

        let yakuake = HostTerminalHint::capture_with(env_of(&[
            ("KONSOLE_DBUS_SERVICE", "org.kde.yakuake"),
            ("DISPLAY", ":0"),
            ("TERM", "xterm-256color"),
        ]));
        assert_eq!(
            yakuake.konsole_dbus_service.as_deref(),
            Some("org.kde.yakuake")
        );
        assert_eq!(yakuake.x11, Some(true));
        assert_eq!(yakuake.wayland, None);
        assert_eq!(yakuake.ssh, None);

        let ssh = HostTerminalHint::capture_with(env_of(&[(
            "SSH_CONNECTION",
            "10.0.0.1 22 10.0.0.2 22",
        )]));
        assert_eq!(ssh.ssh, Some(true));
        assert_eq!(ssh.term_program, None);

        let empty_is_absent = HostTerminalHint::capture_with(|_| None);
        assert_eq!(
            empty_is_absent,
            HostTerminalHint {
                tty: capture_tty(),
                ..HostTerminalHint::default()
            }
        );
    }

    #[test]
    fn toggle_state_resolves() {
        assert!(ToggleState::On.resolve(false));
        assert!(!ToggleState::Off.resolve(true));
        assert!(ToggleState::Toggle.resolve(false));
        assert!(!ToggleState::Toggle.resolve(true));
    }

    #[test]
    fn request_round_trips() {
        let req = RemoteRequest {
            version: PROTOCOL_VERSION,
            token: "abc".to_string(),
            request_id: None,
            command: RemoteCommand::Streaming {
                state: ToggleState::On,
            },
        };
        let line = serde_json::to_string(&req).unwrap();
        let back: RemoteRequest = serde_json::from_str(&line).unwrap();
        assert_eq!(
            back.command,
            RemoteCommand::Streaming {
                state: ToggleState::On
            }
        );
        assert_eq!(back.version, PROTOCOL_VERSION);
    }

    #[test]
    fn command_tag_is_snake_case() {
        let line = serde_json::to_string(&RemoteCommand::TogglePause).unwrap();
        assert!(line.contains("\"toggle_pause\""), "got {line}");
    }

    #[test]
    fn volume_and_seek_commands_round_trip() {
        for cmd in [
            RemoteCommand::SetVolume { percent: 42 },
            RemoteCommand::SeekTo { ms: 91_500 },
        ] {
            let line = serde_json::to_string(&cmd).unwrap();
            let back: RemoteCommand = serde_json::from_str(&line).unwrap();
            assert_eq!(back, cmd, "got {line}");
        }
    }

    #[test]
    fn personal_export_command_is_an_additive_round_trip() {
        let command = RemoteCommand::ExportPersonalData {
            directory: std::env::temp_dir().to_string_lossy().into_owned(),
            schema: None,
        };
        let line = serde_json::to_string(&command).unwrap();
        let back: RemoteCommand = serde_json::from_str(&line).unwrap();
        assert_eq!(back, command);
    }

    #[test]
    fn revision_checked_queue_commands_are_additive_v8_shapes() {
        let cases = [
            (
                RemoteCommand::QueuePlayIfRevision {
                    position: 3,
                    expected_rev: 41,
                },
                r#"{"cmd":"queue_play_if_revision","position":3,"expected_rev":41}"#,
            ),
            (
                RemoteCommand::QueueRemoveIfRevision {
                    position: 0,
                    expected_rev: 42,
                },
                r#"{"cmd":"queue_remove_if_revision","position":0,"expected_rev":42}"#,
            ),
        ];
        for (command, expected) in cases {
            let line = serde_json::to_string(&command).unwrap();
            assert_eq!(line, expected);
            assert_eq!(
                serde_json::from_str::<RemoteCommand>(&line).unwrap(),
                command
            );
        }
    }

    #[test]
    fn legacy_status_without_position_fields_still_parses() {
        let line = r#"{"title":"Song","artist":"A","paused":false,"volume":50,"position":1,"total":2,"streaming":false}"#;
        let snap: StatusSnapshot = serde_json::from_str(line).unwrap();
        assert_eq!(snap.elapsed_ms, None);
        assert_eq!(snap.duration_ms, None);
        assert_eq!(snap.artwork, None);
        assert_eq!(snap.banned_tracks, 0);
        assert_eq!(snap.banned_artists, 0);
        assert_eq!(snap.seed_terms, 0);
    }

    #[test]
    fn search_commands_carry_query() {
        let line = serde_json::to_string(&RemoteCommand::Play {
            query: "hello".to_string(),
        })
        .unwrap();
        assert!(line.contains("\"play\""), "got {line}");
        assert!(line.contains("\"hello\""), "got {line}");
    }

    #[test]
    fn response_omits_none_fields() {
        let line = serde_json::to_string(&RemoteResponse::err("queue_empty")).unwrap();
        assert!(line.contains("\"ok\":false"));
        assert!(line.contains("queue_empty"));
        assert!(!line.contains("message"));
        assert!(!line.contains("status"));
    }

    #[test]
    fn response_error_message_is_additive_and_keeps_machine_reason() {
        let response = RemoteResponse::err_with_message(
            "personal_export_failed",
            "destination is not writable".to_string(),
        );
        let line = serde_json::to_string(&response).unwrap();
        assert!(line.contains(r#""reason":"personal_export_failed""#));
        assert!(line.contains(r#""message":"destination is not writable""#));
        let back: RemoteResponse = serde_json::from_str(&line).unwrap();
        assert_eq!(back, response);
    }

    #[test]
    fn status_human_line_handles_empty() {
        let snap = StatusSnapshot {
            title: None,
            artist: None,
            paused: false,
            volume: 80,
            position: 0,
            total: 0,
            streaming: false,
            owner_mode: InstanceMode::StandaloneTui,
            settings: SettingsSnapshot::default(),
            queue: Vec::new(),
            shuffle: false,
            repeat: Repeat::Off,
            elapsed_ms: None,
            duration_ms: None,
            is_live: false,
            queue_rev: None,
            track_id: None,
            position_epoch: 0,
            artwork: None,
            personal_sync: None,
            sleep_remaining_secs: None,
            banned_tracks: 0,
            banned_artists: 0,
            seed_terms: 0,
            ab_loop: None,
        };
        let line = snap.human_line();
        assert!(line.contains("nothing playing"));
        assert!(line.contains("vol 80%"));
    }

    #[test]
    fn status_json_exposes_owner_mode_and_additive_taste_counts() {
        let mut snap = StatusSnapshot {
            title: None,
            artist: None,
            paused: false,
            volume: 80,
            position: 0,
            total: 0,
            streaming: false,
            owner_mode: InstanceMode::Daemon,
            settings: SettingsSnapshot::default(),
            queue: Vec::new(),
            shuffle: false,
            repeat: Repeat::Off,
            elapsed_ms: None,
            duration_ms: None,
            is_live: false,
            queue_rev: None,
            track_id: None,
            position_epoch: 0,
            artwork: None,
            personal_sync: None,
            sleep_remaining_secs: None,
            banned_tracks: 0,
            banned_artists: 0,
            seed_terms: 0,
            ab_loop: None,
        };
        let line = serde_json::to_string(&RemoteResponse::status(snap.clone())).unwrap();
        assert!(line.contains("\"owner_mode\":\"daemon\""), "got {line}");
        assert!(!line.contains("banned_tracks"), "got {line}");
        assert!(!line.contains("banned_artists"), "got {line}");
        assert!(!line.contains("seed_terms"), "got {line}");

        snap.banned_tracks = 2;
        snap.banned_artists = 1;
        snap.seed_terms = 3;
        let line = serde_json::to_string(&RemoteResponse::status(snap)).unwrap();
        assert!(line.contains("\"banned_tracks\":2"), "got {line}");
        assert!(line.contains("\"banned_artists\":1"), "got {line}");
        assert!(line.contains("\"seed_terms\":3"), "got {line}");
    }

    #[test]
    fn compact_settings_runtime_diagnostics_are_additive_and_privacy_safe() {
        let mut legacy = serde_json::to_value(SettingsSnapshot::default()).unwrap();
        legacy
            .as_object_mut()
            .expect("settings object")
            .remove("long_form_seek");
        let old: SettingsSnapshot = serde_json::from_value(legacy).unwrap();
        assert!(old.long_form_seek.is_none());
        let old_line = serde_json::to_string(&old).unwrap();
        assert!(!old_line.contains("long_form_seek"));

        let mut current = old;
        current.long_form_seek = Some(LongFormSeekRuntimeSnapshot {
            effective: LongFormSeekEffective::DiskActive,
            reason: LongFormSeekReason::AutoUncachedSeek,
            last_failure: Some(LongFormSeekReason::ProbeFailed),
            last_cleanup_ms: Some(275),
        });
        let line = serde_json::to_string(&current).unwrap();
        assert!(line.contains(r#""effective":"disk_active""#));
        assert!(line.contains(r#""last_failure":"probe_failed""#));
        for sensitive in ["url", "token", "path", "media_id"] {
            assert!(!line.contains(sensitive), "unexpected {sensitive}: {line}");
        }
    }

    #[test]
    fn legacy_instance_file_defaults_to_standalone_v3_shape() {
        let line = r#"{"app_pid":7,"endpoint":"sock","token":"tok","created_unix":1}"#;
        let file: InstanceFile = serde_json::from_str(line).unwrap();
        assert_eq!(file.mode, InstanceMode::StandaloneTui);
        assert_eq!(file.protocol_version, PROTOCOL_VERSION_V7);
        assert!(file.capabilities.is_empty());
    }
}
