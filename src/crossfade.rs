use std::num::NonZeroU8;
use std::time::Duration;

use crate::player::PlaybackLoad;

const MAX_TENTHS: u8 = 30;

/// A configured crossfade length, 0.1s to 3.0s in tenths.
///
/// Zero is unrepresentable. It lives in [`LocalCrossfade::Off`].
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct CrossfadeSecs(NonZeroU8);

impl CrossfadeSecs {
    pub const MAX: Self = Self(NonZeroU8::new(MAX_TENTHS).expect("MAX_TENTHS is non-zero"));

    pub const fn from_tenths(tenths: u8) -> Option<Self> {
        match NonZeroU8::new(tenths) {
            Some(tenths) if tenths.get() <= MAX_TENTHS => Some(Self(tenths)),
            _ => None,
        }
    }

    pub const fn tenths(self) -> u8 {
        self.0.get()
    }

    pub fn as_secs_f64(self) -> f64 {
        f64::from(self.0.get()) / 10.0
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum LocalCrossfade {
    #[default]
    Off,
    On(CrossfadeSecs),
}

impl LocalCrossfade {
    pub fn from_secs(secs: f64) -> Self {
        let tenths = (crate::util::finite_or(secs, 0.0) * 10.0).round();
        Self::from_tenths(tenths.clamp(0.0, f64::from(MAX_TENTHS)) as u8)
    }

    /// Tenths past [`CrossfadeSecs::MAX`] saturate.
    pub const fn from_tenths(tenths: u8) -> Self {
        match CrossfadeSecs::from_tenths(tenths) {
            Some(secs) => Self::On(secs),
            None if tenths > MAX_TENTHS => Self::On(CrossfadeSecs::MAX),
            None => Self::Off,
        }
    }

    /// Wire values are rejected rather than saturated, so both owners answer a raw out-of-range
    /// request with the same error instead of silently storing the maximum.
    pub const fn from_remote_tenths(tenths: u8) -> Option<Self> {
        if tenths > MAX_TENTHS {
            None
        } else {
            Some(Self::from_tenths(tenths))
        }
    }

    pub const fn is_off(self) -> bool {
        matches!(self, Self::Off)
    }

    pub const fn tenths(self) -> u8 {
        match self {
            Self::Off => 0,
            Self::On(secs) => secs.tenths(),
        }
    }

    pub fn as_secs_f64(self) -> f64 {
        f64::from(self.tenths()) / 10.0
    }

    pub const fn nudge(self, steps: i8) -> Self {
        Self::from_tenths(self.tenths().saturating_add_signed(steps))
    }

    pub fn label(self) -> String {
        match self {
            Self::Off => crate::t!("Off", "꺼짐", "オフ").to_owned(),
            Self::On(_) => format!("{:.1}s", self.as_secs_f64()),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FadeLength(NonZeroU8);

impl FadeLength {
    #[cfg(test)]
    pub(crate) fn from_tenths(tenths: u8) -> Option<Self> {
        CrossfadeSecs::from_tenths(tenths).map(|secs| Self(secs.0))
    }

    pub fn as_secs_f64(self) -> f64 {
        f64::from(self.0.get()) / 10.0
    }

    pub fn duration(self) -> Duration {
        Duration::from_millis(u64::from(self.0.get()) * 100)
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum TrackHandoff {
    /// `loadfile <target> replace` on the deck that owns the transport.
    #[default]
    Cut,
    /// Start the incoming file on a second deck and ramp both for `fade`.
    Overlap { fade: FadeLength },
}

/// Whether this build and this machine can hold two audio outputs at once.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum OverlapSupport {
    #[default]
    Untried,
    Available,
    Unavailable(OverlapBlocker),
}

impl OverlapSupport {
    pub const fn is_available(self) -> bool {
        matches!(self, Self::Available)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OverlapBlocker {
    SingleDeckTransport,
    Mpv,
    /// Exclusive-mode device or ALSA `hw:` refused a second open.
    OutputBusy,
    VideoOverlay,
}

impl OverlapBlocker {
    /// Doctor's untranslated reason line.
    pub const fn reason(self) -> &'static str {
        match self {
            Self::SingleDeckTransport => "single-deck transport",
            Self::Mpv => "mpv cannot hold a second guarded deck",
            Self::OutputBusy => "the audio output refused a second open",
            Self::VideoOverlay => "the video overlay owns audio",
        }
    }
}

pub fn overlap_support() -> OverlapSupport {
    if crate::player::mpv::second_deck_supported() {
        OverlapSupport::Available
    } else {
        OverlapSupport::Unavailable(OverlapBlocker::Mpv)
    }
}

pub fn remaining_in_overlap_window(duration: Option<f64>, position: f64, fade_secs: f64) -> bool {
    let Some(duration) = duration.filter(|secs| secs.is_finite() && *secs > 0.0) else {
        return false;
    };
    if !position.is_finite() || !fade_secs.is_finite() || fade_secs <= 0.0 {
        return false;
    }
    let remaining = duration - position;
    remaining > 0.0 && remaining <= fade_secs
}

/// Immutable inputs used to decide whether progress should start a local overlap.
pub(crate) struct OverlapDueInput<'a> {
    pub paused: bool,
    pub video_overlay: bool,
    pub setting: LocalCrossfade,
    pub support: OverlapSupport,
    pub duration: Option<f64>,
    pub position: f64,
    pub already_fired: bool,
    pub outgoing: Option<&'a PlaybackLoad>,
    pub next: Option<&'a PlaybackLoad>,
}

/// Return the effective fade when a progress report should advance into a local overlap.
pub(crate) fn overlap_due(input: OverlapDueInput<'_>) -> Option<FadeLength> {
    if input.paused
        || input.video_overlay
        || input.setting.is_off()
        || input.already_fired
        || !remaining_in_overlap_window(input.duration, input.position, input.setting.as_secs_f64())
    {
        return None;
    }
    let next = input.next?;
    match handoff(
        input.outgoing,
        input.duration,
        next,
        input.setting,
        input.support,
    ) {
        TrackHandoff::Overlap { fade } => Some(fade),
        TrackHandoff::Cut => None,
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdvanceCause {
    Manual,
    EndOfTrack,
}

impl AdvanceCause {
    pub const fn from_outgoing(outgoing: Option<bool>) -> Self {
        match outgoing {
            Some(true) => Self::EndOfTrack,
            _ => Self::Manual,
        }
    }
}

pub fn handoff_for_advance(
    cause: AdvanceCause,
    outgoing: Option<&PlaybackLoad>,
    outgoing_duration: Option<f64>,
    incoming: &PlaybackLoad,
    setting: LocalCrossfade,
    support: OverlapSupport,
    video_overlay: bool,
) -> TrackHandoff {
    if matches!(cause, AdvanceCause::Manual) {
        return TrackHandoff::Cut;
    }
    let support = if video_overlay {
        OverlapSupport::Unavailable(OverlapBlocker::VideoOverlay)
    } else {
        support
    };
    handoff(outgoing, outgoing_duration, incoming, setting, support)
}

pub fn handoff(
    outgoing: Option<&PlaybackLoad>,
    outgoing_duration: Option<f64>,
    incoming: &PlaybackLoad,
    setting: LocalCrossfade,
    support: OverlapSupport,
) -> TrackHandoff {
    let LocalCrossfade::On(setting) = setting else {
        return TrackHandoff::Cut;
    };
    if !support.is_available() {
        return TrackHandoff::Cut;
    }
    let Some(outgoing) = outgoing else {
        return TrackHandoff::Cut;
    };
    if outgoing.source_context().is_live() || incoming.source_context().is_live() {
        return TrackHandoff::Cut;
    }
    let (Some(from), Some(to)) = (
        outgoing.destination().local_file_path(),
        incoming.destination().local_file_path(),
    ) else {
        return TrackHandoff::Cut;
    };
    let Some(duration) = outgoing_duration.filter(|secs| secs.is_finite() && *secs > 0.0) else {
        return TrackHandoff::Cut;
    };
    if !distinct_files(from, to) {
        return TrackHandoff::Cut;
    }
    let max_fade_tenths = ((duration / 2.0) * 10.0).min(f64::from(MAX_TENTHS)) as u8;
    match CrossfadeSecs::from_tenths(setting.tenths().min(max_fade_tenths)) {
        Some(fade) => TrackHandoff::Overlap {
            fade: FadeLength(fade.0),
        },
        None => TrackHandoff::Cut,
    }
}

/// Canonicalize because the raw string is not identity.
fn distinct_files(from: &str, to: &str) -> bool {
    from != to
        && match (std::fs::canonicalize(from), std::fs::canonicalize(to)) {
            (Ok(from), Ok(to)) => from != to,
            _ => false,
        }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FadeGain(f64);

impl FadeGain {
    pub const fn get(self) -> f64 {
        self.0
    }
}

/// Equal-power `(outgoing, incoming)` gains at `elapsed` into a `length` fade.
pub fn envelope(elapsed: Duration, length: FadeLength) -> (FadeGain, FadeGain) {
    let progress = (elapsed.as_secs_f64() / length.as_secs_f64()).clamp(0.0, 1.0);
    let angle = progress * std::f64::consts::FRAC_PI_2;
    (FadeGain(angle.cos()), FadeGain(angle.sin()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::playback_target::{CredentialedPlaybackRef, PlaybackDestination};
    use crate::player::MediaSourceContext;

    struct LocalPair {
        dir: std::path::PathBuf,
        first: String,
        second: String,
    }

    impl LocalPair {
        fn create(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("ytt-xfade-{}-{name}", std::process::id()));
            std::fs::create_dir_all(&dir).expect("temp dir");
            let first = dir.join("a.flac");
            let second = dir.join("b.flac");
            std::fs::write(&first, b"a").expect("write a");
            std::fs::write(&second, b"b").expect("write b");
            Self {
                first: first.to_string_lossy().into_owned(),
                second: second.to_string_lossy().into_owned(),
                dir,
            }
        }
    }

    impl Drop for LocalPair {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    fn on_demand(target: &str) -> PlaybackLoad {
        PlaybackLoad::from_destination(
            PlaybackDestination::direct(target),
            MediaSourceContext::OnDemand,
        )
    }

    fn live(target: &str) -> PlaybackLoad {
        PlaybackLoad::from_destination(
            PlaybackDestination::direct(target),
            MediaSourceContext::Live,
        )
    }

    fn credentialed() -> PlaybackLoad {
        PlaybackLoad::from_destination(
            PlaybackDestination::Credentialed(CredentialedPlaybackRef::OpenSubsonic {
                backend_id: "backend".to_owned(),
                account_scope_id: "account".to_owned(),
                item_id: "item".to_owned(),
            }),
            MediaSourceContext::OnDemand,
        )
    }

    fn decide(outgoing: Option<&PlaybackLoad>, incoming: &PlaybackLoad) -> TrackHandoff {
        handoff(
            outgoing,
            Some(240.0),
            incoming,
            LocalCrossfade::from_tenths(15),
            OverlapSupport::Available,
        )
    }

    #[test]
    fn every_non_local_transition_cuts() {
        let pair = LocalPair::create("cuts");
        let local = on_demand(&pair.first);
        let other = on_demand(&pair.second);
        let cdn = on_demand("https://rr3---sn-x.googlevideo.com/videoplayback?id=1");
        let station = live("https://stream.example/live.mp3");
        for (case, outgoing, incoming) in [
            ("cold start", None, &other),
            ("http prefetch incoming", Some(&local), &cdn),
            ("http prefetch outgoing", Some(&cdn), &other),
            ("credentialed incoming", Some(&local), &credentialed()),
            ("credentialed outgoing", Some(&credentialed()), &other),
            ("radio incoming", Some(&local), &station),
            ("radio outgoing", Some(&station), &other),
            ("self reload", Some(&local), &local),
        ] {
            assert_eq!(decide(outgoing, incoming), TrackHandoff::Cut, "{case}");
        }
    }

    #[test]
    fn the_envelope_holds_equal_power_across_the_fade() {
        let fade = FadeLength(NonZeroU8::new(20).expect("test fade is non-zero"));
        assert_eq!(fade.duration(), Duration::from_millis(2000));
        assert!((fade.as_secs_f64() - 2.0).abs() < 1e-9);

        let (out, incoming) = envelope(Duration::ZERO, fade);
        assert!((out.get() - 1.0).abs() < 1e-9);
        assert!(incoming.get().abs() < 1e-9);

        let (out, incoming) = envelope(Duration::from_millis(1000), fade);
        assert!((out.get() - std::f64::consts::FRAC_1_SQRT_2).abs() < 1e-9);
        assert!((incoming.get() - std::f64::consts::FRAC_1_SQRT_2).abs() < 1e-9);

        for elapsed in [0, 500, 1000, 1500, 2000, 9000] {
            let (out, incoming) = envelope(Duration::from_millis(elapsed), fade);
            let power = out.get().powi(2) + incoming.get().powi(2);
            assert!((power - 1.0).abs() < 1e-9, "{elapsed}ms power {power}");
        }

        let (out, incoming) = envelope(fade.duration(), fade);
        assert!(out.get().abs() < 1e-9);
        assert!((incoming.get() - 1.0).abs() < 1e-9);
    }
}
