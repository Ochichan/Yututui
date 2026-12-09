use std::time::Duration;

use crate::Repeat;

pub const VOLUME_STEP: i64 = 5;
/// Hard ceiling enforced across all volume paths (mpv permits > 100).
pub const VOLUME_MAX: i64 = 100;

pub const AUTOPLAY_THRESHOLD: usize = 3;
pub const AUTOPLAY_COOLDOWN: Duration = Duration::from_secs(60);
pub const AUTOPLAY_MAX_FAILURES: u8 = 3;
pub const STREAMING_POOL_COUNT: usize = 40;
pub const STREAMING_FALLBACK_COUNT: usize = 8;
pub const STREAMING_RECENT_ARTISTS: usize = 12;
pub const MAX_CONSECUTIVE_PLAY_ERRORS: u8 = 3;

/// Cap on the per-session healed-track set; cleared when full to bound memory.
pub const HEAL_ATTEMPTED_MAX: usize = 512;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutoplayRefill {
    pub seed: String,
    pub seed_video_id: String,
}

#[derive(Debug, Clone, Copy)]
pub struct RefillSeedTrack<'a> {
    pub title: &'a str,
    pub artist: &'a str,
    pub video_id: &'a str,
    pub is_radio_station: bool,
}

/// Forced refills bypass only queue-length and cooldown gates; disabled streaming, in-flight refill,
/// missing track, and radio remain hard stops.
pub fn plan_autoplay_refill(
    active: bool,
    refill_pending: bool,
    force: bool,
    remaining: usize,
    since_last: Option<Duration>,
    current: Option<RefillSeedTrack<'_>>,
) -> Option<AutoplayRefill> {
    if !active || refill_pending {
        return None;
    }
    if !force && remaining > AUTOPLAY_THRESHOLD {
        return None;
    }
    if !force && since_last.is_some_and(|elapsed| elapsed < AUTOPLAY_COOLDOWN) {
        return None;
    }
    let current = current.filter(|track| !track.is_radio_station)?;
    Some(AutoplayRefill {
        seed: format!("{} — {}", current.title, current.artist),
        seed_video_id: current.video_id.to_owned(),
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlaybackModeState {
    pub repeat: Repeat,
    /// Saved music-mode preference, not Local/Radio-projected effective streaming.
    pub autoplay_streaming: bool,
}

impl PlaybackModeState {
    pub const fn new(repeat: Repeat, autoplay_streaming: bool) -> Self {
        Self {
            repeat,
            autoplay_streaming,
        }
    }

    /// Cycling only blocks `Off -> All` while streaming is on so a legacy `All + streaming` state
    /// can still cycle through `One` to `Off`; either mode can always be turned off explicitly.
    pub fn transition(
        self,
        action: PlaybackModeAction,
    ) -> Result<PlaybackModeTransition, PlaybackModeTransitionError> {
        let state = match action {
            PlaybackModeAction::CycleRepeat => {
                if self.repeat == Repeat::Off && self.autoplay_streaming {
                    return Err(PlaybackModeTransitionError::IncompatiblePlaybackModes);
                }
                Self::new(self.repeat.cycled(), self.autoplay_streaming)
            }
            PlaybackModeAction::SetRepeat(repeat) => {
                if repeat.is_on() && self.autoplay_streaming {
                    return Err(PlaybackModeTransitionError::IncompatiblePlaybackModes);
                }
                Self::new(repeat, self.autoplay_streaming)
            }
            PlaybackModeAction::SetStreaming(streaming) => {
                if streaming && self.repeat.is_on() {
                    return Err(PlaybackModeTransitionError::IncompatiblePlaybackModes);
                }
                Self::new(self.repeat, streaming)
            }
        };

        Ok(PlaybackModeTransition {
            changed: state != self,
            state,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaybackModeAction {
    CycleRepeat,
    SetRepeat(Repeat),
    SetStreaming(bool),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlaybackModeTransition {
    pub state: PlaybackModeState,
    pub changed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaybackModeTransitionError {
    IncompatiblePlaybackModes,
}

/// On config load, `repeat` wins if both flags are set.
pub fn streaming_enabled_with_repeat(autoplay_streaming: bool, repeat: Repeat) -> bool {
    autoplay_streaming && !repeat.is_on()
}

#[inline]
fn finite_or(value: f64, default: f64) -> f64 {
    if value.is_finite() { value } else { default }
}

/// Coalesce NaN/±inf/negative mpv timestamps to `0.0` before interpolation or UI ratios.
#[inline]
pub fn norm_position(secs: f64) -> f64 {
    finite_or(secs, 0.0).max(0.0)
}

/// Collapse NaN/±inf/negative durations to `0.0` (unknown).
#[inline]
pub fn norm_duration(secs: f64) -> f64 {
    norm_position(secs)
}

/// Map `0.0..=1.0` widget volume to `0..=VOLUME_MAX`; returns `None` on non-finite input to avoid muting.
#[inline]
pub fn volume_percent_from_unit(unit: f64) -> Option<i64> {
    if !unit.is_finite() {
        return None;
    }
    Some((unit.clamp(0.0, 1.0) * 100.0).round() as i64)
}

/// Clamp mpv percent event to `0..=VOLUME_MAX`; returns `None` on non-finite input.
#[inline]
pub fn norm_volume_event(percent: f64) -> Option<i64> {
    if !percent.is_finite() {
        return None;
    }
    Some((percent.round() as i64).clamp(0, VOLUME_MAX))
}

/// Fallback seek ceiling when track duration is unknown.
pub const MAX_SEEK_SECONDS: f64 = 24.0 * 3600.0;

#[inline]
pub fn clamp_seek_target(pos: f64, duration: Option<f64>) -> f64 {
    let mut t = norm_position(pos).min(MAX_SEEK_SECONDS);
    if let Some(d) = duration {
        let d = norm_duration(d);
        if d > 0.0 {
            t = t.min(d);
        }
    }
    t
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Expected {
        Accepted(PlaybackModeState, bool),
        Incompatible,
    }

    #[test]
    fn playback_mode_transition_truth_table_is_exhaustive() {
        use PlaybackModeAction::{CycleRepeat, SetRepeat, SetStreaming};
        use Repeat::{All, Off, One};

        const fn accepted(repeat: Repeat, streaming: bool, changed: bool) -> Expected {
            Expected::Accepted(PlaybackModeState::new(repeat, streaming), changed)
        }

        let rows = [
            (
                PlaybackModeState::new(Off, false),
                [
                    accepted(All, false, true),
                    accepted(Off, false, false),
                    accepted(All, false, true),
                    accepted(One, false, true),
                    accepted(Off, false, false),
                    accepted(Off, true, true),
                ],
            ),
            (
                PlaybackModeState::new(All, false),
                [
                    accepted(One, false, true),
                    accepted(Off, false, true),
                    accepted(All, false, false),
                    accepted(One, false, true),
                    accepted(All, false, false),
                    Expected::Incompatible,
                ],
            ),
            (
                PlaybackModeState::new(One, false),
                [
                    accepted(Off, false, true),
                    accepted(Off, false, true),
                    accepted(All, false, true),
                    accepted(One, false, false),
                    accepted(One, false, false),
                    Expected::Incompatible,
                ],
            ),
            (
                PlaybackModeState::new(Off, true),
                [
                    Expected::Incompatible,
                    accepted(Off, true, false),
                    Expected::Incompatible,
                    Expected::Incompatible,
                    accepted(Off, false, true),
                    accepted(Off, true, false),
                ],
            ),
            (
                PlaybackModeState::new(All, true),
                [
                    accepted(One, true, true),
                    accepted(Off, true, true),
                    Expected::Incompatible,
                    Expected::Incompatible,
                    accepted(All, false, true),
                    Expected::Incompatible,
                ],
            ),
            (
                PlaybackModeState::new(One, true),
                [
                    accepted(Off, true, true),
                    accepted(Off, true, true),
                    Expected::Incompatible,
                    Expected::Incompatible,
                    accepted(One, false, true),
                    Expected::Incompatible,
                ],
            ),
        ];
        let actions = [
            CycleRepeat,
            SetRepeat(Off),
            SetRepeat(All),
            SetRepeat(One),
            SetStreaming(false),
            SetStreaming(true),
        ];

        for (state, expected) in rows {
            for (action, expected) in actions.into_iter().zip(expected) {
                let actual = match state.transition(action) {
                    Ok(result) => Expected::Accepted(result.state, result.changed),
                    Err(PlaybackModeTransitionError::IncompatiblePlaybackModes) => {
                        Expected::Incompatible
                    }
                };
                assert_eq!(actual, expected, "state={state:?}, action={action:?}");
            }
        }
    }

    #[test]
    fn clamp_seek_target_bounds_unknown_duration_and_respects_known() {
        assert_eq!(clamp_seek_target(1e18, None), MAX_SEEK_SECONDS);
        assert_eq!(clamp_seek_target(f64::INFINITY, None), 0.0);
        assert_eq!(clamp_seek_target(-5.0, None), 0.0);
        assert_eq!(clamp_seek_target(f64::NAN, None), 0.0);
        assert_eq!(clamp_seek_target(90.0, None), 90.0);
        assert_eq!(clamp_seek_target(90.0, Some(180.0)), 90.0);
        assert_eq!(clamp_seek_target(999.0, Some(180.0)), 180.0);
        assert_eq!(clamp_seek_target(500.0, Some(0.0)), 500.0);
    }

    #[test]
    fn positions_and_durations_reject_non_finite_and_negative() {
        assert_eq!(norm_position(42.5), 42.5);
        assert_eq!(norm_position(0.0), 0.0);
        assert_eq!(norm_position(-3.0), 0.0);
        assert_eq!(norm_position(f64::NAN), 0.0);
        assert_eq!(norm_position(f64::INFINITY), 0.0);
        assert_eq!(norm_position(f64::NEG_INFINITY), 0.0);
        assert_eq!(norm_duration(180.0), 180.0);
        assert_eq!(norm_duration(f64::NAN), 0.0);
    }

    #[test]
    fn unit_volume_maps_clamps_and_ignores_nan() {
        assert_eq!(volume_percent_from_unit(0.0), Some(0));
        assert_eq!(volume_percent_from_unit(0.5), Some(50));
        assert_eq!(volume_percent_from_unit(1.0), Some(100));
        assert_eq!(volume_percent_from_unit(1.5), Some(100));
        assert_eq!(volume_percent_from_unit(-0.2), Some(0));
        assert_eq!(volume_percent_from_unit(f64::NAN), None);
        assert_eq!(volume_percent_from_unit(f64::INFINITY), None);
    }

    #[test]
    fn config_seed_tiebreak_drops_streaming_when_repeat_is_on() {
        assert!(streaming_enabled_with_repeat(true, Repeat::Off));
        assert!(!streaming_enabled_with_repeat(true, Repeat::All));
        assert!(!streaming_enabled_with_repeat(true, Repeat::One));
        assert!(!streaming_enabled_with_repeat(false, Repeat::Off));
        assert!(!streaming_enabled_with_repeat(false, Repeat::All));
    }

    #[test]
    fn volume_event_clamps_and_ignores_non_finite() {
        assert_eq!(norm_volume_event(73.0), Some(73));
        assert_eq!(norm_volume_event(73.4), Some(73));
        assert_eq!(norm_volume_event(73.6), Some(74));
        assert_eq!(norm_volume_event(150.0), Some(VOLUME_MAX));
        assert_eq!(norm_volume_event(-5.0), Some(0));
        assert_eq!(norm_volume_event(f64::NAN), None);
        assert_eq!(norm_volume_event(f64::INFINITY), None);
    }

    #[test]
    fn autoplay_refill_admission_truth_table() {
        let track = RefillSeedTrack {
            title: "Current Track",
            artist: "Current Artist",
            video_id: "seed-id",
            is_radio_station: false,
        };
        let radio = RefillSeedTrack {
            is_radio_station: true,
            ..track
        };
        let recent = AUTOPLAY_COOLDOWN - Duration::from_nanos(1);

        for active in [false, true] {
            for refill_pending in [false, true] {
                for force in [false, true] {
                    for remaining in [AUTOPLAY_THRESHOLD, AUTOPLAY_THRESHOLD + 1] {
                        for since_last in [None, Some(recent), Some(AUTOPLAY_COOLDOWN)] {
                            for current_kind in 0..3 {
                                let current = match current_kind {
                                    0 => Some(track),
                                    1 => Some(radio),
                                    _ => None,
                                };
                                let cooldown_elapsed = match since_last {
                                    Some(elapsed) => elapsed >= AUTOPLAY_COOLDOWN,
                                    None => true,
                                };
                                let expected = active
                                    && !refill_pending
                                    && (force || remaining <= AUTOPLAY_THRESHOLD)
                                    && (force || cooldown_elapsed)
                                    && current_kind == 0;

                                let actual = plan_autoplay_refill(
                                    active,
                                    refill_pending,
                                    force,
                                    remaining,
                                    since_last,
                                    current,
                                );
                                assert_eq!(
                                    actual.is_some(),
                                    expected,
                                    "active={active} pending={refill_pending} force={force} \
                                     remaining={remaining} since_last={since_last:?} \
                                     current_kind={current_kind}"
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn autoplay_refill_captures_the_owner_effect_payload() {
        let current = RefillSeedTrack {
            title: "Current Track",
            artist: "Current Artist",
            video_id: "seed-id",
            is_radio_station: false,
        };
        assert_eq!(
            plan_autoplay_refill(true, false, false, 0, None, Some(current)),
            Some(AutoplayRefill {
                seed: "Current Track — Current Artist".to_owned(),
                seed_video_id: "seed-id".to_owned(),
            })
        );
    }
}
