use std::time::{Duration, Instant};

use crate::remote::proto::{
    InstanceMode, LyricLineModel, PlayerModel, PushEvent, QueueModel, TrackModel,
};
use crate::theme::ThemeConfig;

const TOAST_DURATION: Duration = Duration::from_millis(2_500);
const VIZ_RISE_STEP: f64 = 0.22;
const VIZ_DECAY_STEP: f64 = 0.14;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnStatus {
    Connecting,
    StartingDaemon,
    Online { owner_mode: InstanceMode },
    Offline { reason: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LowerDrawer {
    #[default]
    UpNext,
    Lyrics,
    Hidden,
}

impl LowerDrawer {
    pub const fn next(self) -> Self {
        match self {
            Self::UpNext => Self::Lyrics,
            Self::Lyrics => Self::Hidden,
            Self::Hidden => Self::UpNext,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastKind {
    Info,
    Error,
}

#[derive(Debug, Clone)]
pub struct ToastMessage {
    pub text: String,
    pub kind: ToastKind,
    pub expires_at: Instant,
}

#[derive(Debug, Clone, Copy)]
struct PlayheadAnchor {
    elapsed_ms: u64,
    captured_at: Instant,
}

pub struct DeckState {
    pub theme: ThemeConfig,
    pub conn: ConnStatus,
    pub player: Option<PlayerModel>,
    pub queue: Option<QueueModel>,
    pub lyrics_video_id: Option<String>,
    pub lyrics: Vec<LyricLineModel>,
    pub drawer: LowerDrawer,
    pub art_allowed: bool,
    pub show_art: bool,
    pub show_visualizer: bool,
    pub focused: bool,
    pub up_next_cursor: usize,
    pub up_next_scroll: usize,
    pub anim_frame: u64,
    pub viz_energy: f64,
    pub toast: Option<ToastMessage>,
    anchor: Option<PlayheadAnchor>,
}

impl DeckState {
    pub fn new(theme: ThemeConfig, show_art: bool, show_visualizer: bool) -> Self {
        Self {
            theme,
            conn: ConnStatus::Connecting,
            player: None,
            queue: None,
            lyrics_video_id: None,
            lyrics: Vec::new(),
            drawer: LowerDrawer::default(),
            art_allowed: show_art,
            show_art,
            show_visualizer,
            focused: true,
            up_next_cursor: 0,
            up_next_scroll: 0,
            anim_frame: 0,
            viz_energy: 0.0,
            toast: None,
            anchor: None,
        }
    }

    pub fn is_online(&self) -> bool {
        matches!(self.conn, ConnStatus::Online { .. })
    }

    pub fn is_playing(&self) -> bool {
        self.is_online()
            && self
                .player
                .as_ref()
                .is_some_and(|player| player.track.is_some() && !player.paused)
    }

    pub fn current_track(&self) -> Option<&TrackModel> {
        self.player
            .as_ref()
            .and_then(|player| player.track.as_ref())
    }

    pub fn set_connecting(&mut self) {
        self.conn = ConnStatus::Connecting;
    }

    pub fn set_starting_daemon(&mut self) {
        self.conn = ConnStatus::StartingDaemon;
    }

    pub fn set_online(&mut self, owner_mode: InstanceMode) {
        self.conn = ConnStatus::Online { owner_mode };
    }

    pub fn set_offline(&mut self, reason: String) {
        self.conn = ConnStatus::Offline { reason };
        self.player = None;
        self.queue = None;
        self.lyrics_video_id = None;
        self.lyrics.clear();
        self.anchor = None;
        self.up_next_cursor = 0;
        self.up_next_scroll = 0;
    }

    pub fn set_toast(&mut self, text: impl Into<String>, kind: ToastKind, now: Instant) {
        self.toast = Some(ToastMessage {
            text: text.into(),
            kind,
            expires_at: now + TOAST_DURATION,
        });
    }

    pub fn active_toast(&self, now: Instant) -> Option<&ToastMessage> {
        self.toast.as_ref().filter(|toast| now < toast.expires_at)
    }

    pub fn clear_expired_toast(&mut self, now: Instant) {
        if self
            .toast
            .as_ref()
            .is_some_and(|toast| now >= toast.expires_at)
        {
            self.toast = None;
        }
    }

    pub fn apply_push_event(&mut self, event: PushEvent, now: Instant) {
        match event {
            PushEvent::PlayerSnapshot { model } => {
                let prev_video = self
                    .player
                    .as_ref()
                    .and_then(|player| player.track.as_ref())
                    .map(|track| track.video_id.as_str());
                let next_video = model.track.as_ref().map(|track| track.video_id.as_str());
                if prev_video != next_video {
                    self.up_next_cursor = 0;
                    self.up_next_scroll = 0;
                }
                self.anchor = model.elapsed_ms.map(|elapsed_ms| PlayheadAnchor {
                    elapsed_ms,
                    captured_at: now,
                });
                self.player = Some(*model);
                self.clamp_up_next_cursor();
            }
            PushEvent::QueueSnapshot { model } => {
                self.queue = Some(model);
                self.clamp_up_next_cursor();
            }
            PushEvent::QueueDelta { delta } => {
                if !self.queue.as_mut().is_some_and(|queue| delta.apply(queue)) {
                    self.queue = None;
                }
                self.clamp_up_next_cursor();
            }
            PushEvent::LyricsSnapshot { video_id, lines } => {
                self.lyrics_video_id = video_id;
                self.lyrics = lines;
            }
            PushEvent::OwnerChanged { mode } => {
                self.conn = ConnStatus::Online { owner_mode: mode };
            }
            PushEvent::ShuttingDown => {
                self.set_offline("owner shutting down".to_owned());
            }
            PushEvent::SettingsSnapshot { .. } => {}
        }
    }

    pub fn apply_position_refresh(
        &mut self,
        track_id: Option<&str>,
        elapsed_ms: Option<u64>,
        duration_ms: Option<u64>,
        paused: bool,
        position_epoch: u64,
        now: Instant,
    ) {
        let Some(player) = self.player.as_mut() else {
            return;
        };
        let current_id = player.track.as_ref().map(|track| track.video_id.as_str());
        if !refresh_is_current(track_id, position_epoch, current_id, player.position_epoch) {
            return;
        }
        player.paused = paused;
        if duration_ms.is_some() {
            player.duration_ms = duration_ms;
        }
        if position_epoch != player.position_epoch {
            player.elapsed_ms = None;
            self.anchor = None;
        }
        player.position_epoch = position_epoch;
        if let Some(ms) = elapsed_ms {
            player.elapsed_ms = Some(ms);
            self.anchor = Some(PlayheadAnchor {
                elapsed_ms: ms,
                captured_at: now,
            });
        }
    }

    pub fn elapsed_ms(&self, now: Instant) -> Option<u64> {
        let player = self.player.as_ref()?;
        let anchor = self.anchor?;
        if player.paused {
            return Some(clamp_to_duration(anchor.elapsed_ms, player.duration_ms));
        }
        let speed = f64::from(player.speed_tenths.max(1)) / 10.0;
        let delta_ms = (now
            .saturating_duration_since(anchor.captured_at)
            .as_secs_f64()
            * 1000.0
            * speed)
            .round() as u64;
        let interpolated = anchor.elapsed_ms.saturating_add(delta_ms);
        Some(clamp_to_duration(interpolated, player.duration_ms))
    }

    pub fn duration_ms(&self) -> Option<u64> {
        let player = self.player.as_ref()?;
        player
            .duration_ms
            .or_else(|| player.track.as_ref().and_then(|track| track.duration_ms))
    }

    pub fn upcoming_tracks(&self) -> Vec<(usize, &TrackModel)> {
        let (Some(player), Some(queue)) = (self.player.as_ref(), self.queue.as_ref()) else {
            return Vec::new();
        };
        let start = if player.track.is_some() {
            player.queue_pos.saturating_add(1)
        } else {
            0
        };
        if start >= queue.items.len() {
            return Vec::new();
        }
        queue.items[start..]
            .iter()
            .enumerate()
            .map(|(offset, track)| (start + offset, track))
            .collect()
    }

    pub fn move_up_next(&mut self, delta: isize) {
        let len = self.upcoming_tracks().len();
        if len == 0 {
            self.up_next_cursor = 0;
            self.up_next_scroll = 0;
            return;
        }
        let current = self.up_next_cursor.min(len - 1) as isize;
        let next = (current + delta).clamp(0, (len - 1) as isize) as usize;
        self.up_next_cursor = next;
    }

    pub fn selected_up_next_queue_index(&self) -> Option<(usize, u64)> {
        let queue = self.queue.as_ref()?;
        let upcoming = self.upcoming_tracks();
        let (queue_index, _) = *upcoming.get(self.up_next_cursor)?;
        Some((queue_index, queue.rev))
    }

    pub fn active_lyric_index(&self, now: Instant) -> Option<usize> {
        let current_video = self.current_track().map(|track| track.video_id.as_str());
        if self.lyrics.is_empty() || self.lyrics_video_id.as_deref() != current_video {
            return None;
        }
        let elapsed = self.elapsed_ms(now)?;
        let mut active = None;
        for (idx, line) in self.lyrics.iter().enumerate() {
            if let Some(ms) = line.ms
                && ms <= elapsed
            {
                active = Some(idx);
            }
        }
        active.or(Some(0))
    }

    pub fn tick_animation(&mut self, now: Instant) {
        self.clear_expired_toast(now);
        self.anim_frame = self.anim_frame.wrapping_add(1);
        let active_viz = self.show_visualizer && self.is_playing();
        if active_viz {
            self.viz_energy = (self.viz_energy + VIZ_RISE_STEP).min(1.0);
        } else if self.viz_energy > 0.0 {
            self.viz_energy = (self.viz_energy - VIZ_DECAY_STEP).max(0.0);
        }
    }

    pub fn wants_fast_tick(&self) -> bool {
        if !self.focused {
            return false;
        }
        matches!(
            self.conn,
            ConnStatus::Connecting | ConnStatus::StartingDaemon
        ) || (self.show_visualizer && self.is_playing())
            || self.viz_energy > 0.0
    }

    pub fn wants_clock_tick(&self, now: Instant) -> bool {
        self.is_playing() || self.active_toast(now).is_some()
    }

    fn clamp_up_next_cursor(&mut self) {
        let len = self.upcoming_tracks().len();
        if len == 0 {
            self.up_next_cursor = 0;
            self.up_next_scroll = 0;
        } else if self.up_next_cursor >= len {
            self.up_next_cursor = len - 1;
        }
    }
}

fn clamp_to_duration(ms: u64, duration_ms: Option<u64>) -> u64 {
    match duration_ms {
        Some(duration) if duration > 0 => ms.min(duration),
        _ => ms,
    }
}

// The owner increments the epoch with wrapping_add on every discontinuity.
pub(super) fn refresh_is_current(
    track: Option<&str>,
    epoch: u64,
    current_track: Option<&str>,
    current_epoch: u64,
) -> bool {
    track.is_some() && track == current_track && epoch.wrapping_sub(current_epoch) < 1 << 63
}
