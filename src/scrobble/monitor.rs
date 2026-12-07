//! The listen state machine: pure, clock-injected, fully unit-testable.
//!
//! Both run loops feed it [`Observation`]s derived from the same [`crate::media::MediaSnapshot`]
//! they publish to the OS media session (~1 Hz while playing via mpv `TimePos`, plus every
//! state-changing event). It computes its own transitions keyed on the track `key` — the
//! media diff is too coarse for scrobbling (it reports `track: true` for a duration-only
//! refresh of the same track) — and emits [`ScrobbleAction`]s at exactly the right moments:
//!
//! - **NowPlaying** once per (re-)armed listen, after 5s of accumulated play (a skip storm
//!   therefore emits zero network traffic).
//! - **Scrobble** the moment accumulated listening crosses `min(duration/2, 4min)` — not at
//!   track end — so the durable queue append happens seconds after the threshold and a
//!   crash/quit mid-listen loses nothing.
//! - **Love** when the current track's like flag flips.
//!
//! Accumulation is wall-clock × rate ("track-seconds"), credited in ≤5s steps: pauses
//! credit nothing, seeks neither add nor reset, and a suspend/sleep gap credits at most
//! one step no matter how long the machine was away.

use std::time::Instant;

use super::service::ScrobbleTrack;

/// Longest interval a single observation may credit. mpv reports ~1 Hz while playing, so
/// anything larger means we were paused-without-events, stalled, or asleep — credit it as
/// one ordinary step instead of trusting the gap.
const MAX_CREDIT_STEP: f64 = 5.0;
/// Accumulated play needed before the now-playing announcement (the skip-storm guard).
const NOW_PLAYING_AFTER: f64 = 5.0;
/// A position discontinuity landing at/below this is a "restart" (repeat-one or
/// seek-to-start); above it is an ordinary seek.
const RESTART_EPSILON: f64 = 5.0;
/// The scrobble threshold caps at 4 minutes regardless of track length (Last.fm rule).
const FOUR_MINUTES: f64 = 240.0;
pub(crate) const MAX_PRESERVED_CREDIT: f64 = FOUR_MINUTES;
/// Tracks at/below 30s never scrobble (Last.fm rule).
const MIN_TRACK_LEN: f64 = 30.0;

/// A point-in-time view of playback, derived from `MediaSnapshot` by the caller (which
/// also injects both clocks, keeping this module deterministic under test).
#[derive(Debug, Clone)]
pub struct Observation {
    pub track: Option<ObservedTrack>,
    /// `status == Playing`.
    pub playing: bool,
    /// `status == Stopped` (idle / queue empty).
    pub stopped: bool,
    /// Playback position in seconds as of this observation.
    pub position: f64,
    /// Bumped by the core on every position discontinuity (seek / restart).
    pub position_epoch: u64,
    /// Playback speed multiplier.
    pub rate: f64,
    /// Monotonic observe time (drives accumulation).
    pub at: Instant,
    /// Wall-clock unix seconds (stamps listen starts).
    pub wall_unix: i64,
}

impl Observation {
    /// Track-seconds that the normal monitor would credit between two adjacent observations.
    /// Pending-delivery coalescing sums this evidence so a saturated actor inbox does not turn a
    /// long stretch of healthy 1 Hz heartbeats into one capped five-second gap.
    pub(crate) fn credit_until(&self, next: &Self) -> f64 {
        if !self.playing {
            return 0.0;
        }
        let elapsed = next.at.saturating_duration_since(self.at).as_secs_f64();
        let rate = crate::util::finite_or(self.rate, 1.0).clamp(0.0, 4.0);
        elapsed.min(MAX_CREDIT_STEP) * rate
    }
}

/// The track fields scrobbling cares about, snapshot-derived.
#[derive(Debug, Clone, PartialEq)]
pub struct ObservedTrack {
    /// Stable identity (the queue `video_id`).
    pub key: String,
    /// Exact server item for OpenSubsonic-origin playback. No credential or URL is carried.
    pub open_subsonic_item: Option<crate::open_subsonic::OpenSubsonicItemRef>,
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    /// Seconds; `None` until mpv (or the catalog) reports it.
    pub duration: Option<f64>,
    /// Live radio — never scrobbled, never announced.
    pub is_live: bool,
    /// `key` starts with `local:`. Gated by the `local_files` setting.
    pub is_local: bool,
    /// Shareable URL when the track has one.
    pub origin_url: Option<String>,
    /// Current in-app favorite state (drives love sync).
    pub liked: bool,
}

/// What the monitor asks the actor to do. `Scrobble` must be appended to the durable
/// queue before any network attempt — that ordering is the crash-safety story.
#[derive(Debug, Clone, PartialEq)]
pub enum ScrobbleAction {
    NowPlaying(ScrobbleTrack),
    Scrobble(ScrobbleTrack),
    Love {
        artist: String,
        title: String,
        love: bool,
    },
}

/// One armed listen.
struct Listen {
    track: ObservedTrack,
    /// Scrobble timestamp: when this listen STARTED (re-set on repeat-one re-arm).
    started_unix: i64,
    /// Listened track-seconds (wall Δ × rate, credited in capped steps).
    accumulated: f64,
    last_at: Instant,
    /// Whether the *previous* observation was playing — the gate for crediting the gap
    /// that just elapsed.
    was_playing: bool,
    /// The rate in effect during that gap.
    last_rate: f64,
    last_epoch: u64,
    last_liked: bool,
    now_playing_sent: bool,
    scrobbled: bool,
}

impl Listen {
    fn arm(track: ObservedTrack, obs: &Observation) -> Self {
        Self {
            last_liked: track.liked,
            track,
            started_unix: obs.wall_unix,
            accumulated: 0.0,
            last_at: obs.at,
            was_playing: obs.playing,
            last_rate: obs.rate,
            last_epoch: obs.position_epoch,
            now_playing_sent: false,
            scrobbled: false,
        }
    }

    fn scrobble_track(&self) -> ScrobbleTrack {
        ScrobbleTrack {
            key: self.track.key.clone(),
            open_subsonic_item: self.track.open_subsonic_item.clone(),
            artist: self.track.artist.clone(),
            title: self.track.title.clone(),
            album: self.track.album.clone(),
            duration_secs: self.track.duration.map(|d| d.round() as u32),
            origin_url: self.track.origin_url.clone(),
            started_unix: self.started_unix,
        }
    }

    /// Track metadata good enough to announce/love: real title + artist, not live, and
    /// local files only when the setting allows. Duration is deliberately NOT required —
    /// mpv reports it within ~1s and the scrobble gate re-checks it anyway.
    fn announceable(&self, local_files_ok: bool) -> bool {
        !self.track.is_live
            && !self.track.title.trim().is_empty()
            && !self.track.artist.trim().is_empty()
            && (!self.track.is_local || local_files_ok)
    }

    /// Fully scrobble-eligible: announceable and longer than 30s.
    fn scrobble_eligible(&self, local_files_ok: bool) -> bool {
        self.announceable(local_files_ok)
            && self
                .track
                .duration
                .is_some_and(|d| d.is_finite() && d > MIN_TRACK_LEN)
    }

    fn threshold(&self) -> Option<f64> {
        self.track
            .duration
            .map(|d| (d / 2.0).min(FOUR_MINUTES))
            .filter(|t| *t > 0.0)
    }
}

/// See the module docs for the full spec.
#[derive(Default)]
pub struct ScrobbleMonitor {
    current: Option<Listen>,
}

impl ScrobbleMonitor {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn observe(&mut self, obs: &Observation, local_files_ok: bool) -> Vec<ScrobbleAction> {
        self.observe_inner(obs, local_files_ok, None)
    }

    /// Apply an observation whose immediately preceding compatible heartbeats were coalesced by
    /// the bounded delivery queue. `preserved_credit` replaces (rather than augments) the usual
    /// single-gap calculation and is capped at the largest possible scrobble threshold.
    pub(crate) fn observe_with_preserved_credit(
        &mut self,
        obs: &Observation,
        local_files_ok: bool,
        preserved_credit: f64,
    ) -> Vec<ScrobbleAction> {
        self.observe_inner(
            obs,
            local_files_ok,
            Some(crate::util::finite_or(preserved_credit, 0.0).clamp(0.0, MAX_PRESERVED_CREDIT)),
        )
    }

    fn observe_inner(
        &mut self,
        obs: &Observation,
        local_files_ok: bool,
        preserved_credit: Option<f64>,
    ) -> Vec<ScrobbleAction> {
        let mut actions = Vec::new();

        // Phase 1 — credit the gap that just elapsed to the armed listen (whatever
        // happens to it next: even a track we're about to leave earned this time).
        if let Some(l) = self.current.as_mut() {
            if l.was_playing {
                let credit = preserved_credit.unwrap_or_else(|| {
                    let dt = obs.at.saturating_duration_since(l.last_at).as_secs_f64();
                    // Guard a non-finite rate: a NaN would poison `accumulated` and wedge the
                    // scrobble threshold math for the rest of the listen.
                    let rate = crate::util::finite_or(l.last_rate, 1.0).clamp(0.0, 4.0);
                    dt.min(MAX_CREDIT_STEP) * rate
                });
                l.accumulated += credit;
            }
            l.last_at = obs.at;
            l.last_rate = crate::util::finite_or(obs.rate, 1.0);
        }

        // Phase 2 — transitions, keyed on track identity (our own diff, not media::diff).
        match (&obs.track, obs.stopped) {
            (None, _) | (_, true) => {
                // Track left / went idle. If the threshold was crossed, the Scrobble
                // action already fired at crossing time; an under-threshold listen is
                // discarded silently (correct per the rules — skips are free).
                self.current = None;
            }
            (Some(new_track), false) => {
                match self.current.as_mut() {
                    Some(l) if l.track.key == new_track.key => {
                        // Same track. A like flip is worth reporting before anything else
                        // mutates the listen (uses the freshest metadata below either way).
                        if new_track.liked != l.last_liked {
                            l.last_liked = new_track.liked;
                            if l.announceable(local_files_ok) {
                                actions.push(ScrobbleAction::Love {
                                    artist: new_track.artist.clone(),
                                    title: new_track.title.clone(),
                                    love: new_track.liked,
                                });
                            }
                        }
                        // Metadata refresh in place (duration arriving from mpv, romanized
                        // titles, stream now-playing updates…) — never re-arms.
                        l.track = new_track.clone();

                        // Position discontinuity?
                        if obs.position_epoch != l.last_epoch {
                            l.last_epoch = obs.position_epoch;
                            if obs.position <= RESTART_EPSILON && l.scrobbled {
                                // Repeat-one (or manual restart after a full listen):
                                // the previous loop's scrobble is queued; start counting
                                // the next listen from zero with a fresh timestamp.
                                *l = Listen::arm(new_track.clone(), obs);
                            }
                            // Restart before the threshold, or a plain seek: keep the
                            // listen — accumulated time and the start timestamp survive
                            // (one listen's worth of listening = one scrobble).
                        }
                        l.was_playing = obs.playing;
                    }
                    _ => {
                        // New track (or nothing was armed): arm even while duration is
                        // still unknown — eligibility is evaluated lazily each observe.
                        self.current = Some(Listen::arm(new_track.clone(), obs));
                    }
                }
            }
        }

        // Phases 3+4 — eligibility gates and emissions.
        if let Some(l) = self.current.as_mut() {
            if !l.now_playing_sent
                && l.announceable(local_files_ok)
                && l.accumulated >= NOW_PLAYING_AFTER
            {
                l.now_playing_sent = true;
                actions.push(ScrobbleAction::NowPlaying(l.scrobble_track()));
            }
            if !l.scrobbled
                && l.scrobble_eligible(local_files_ok)
                && l.threshold().is_some_and(|t| l.accumulated >= t)
            {
                l.scrobbled = true;
                actions.push(ScrobbleAction::Scrobble(l.scrobble_track()));
            }
        }

        actions
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn track(key: &str, duration: Option<f64>) -> ObservedTrack {
        ObservedTrack {
            key: key.to_owned(),
            open_subsonic_item: None,
            title: format!("title-{key}"),
            artist: "artist".to_owned(),
            album: Some("album".to_owned()),
            duration,
            is_live: false,
            is_local: false,
            origin_url: None,
            liked: false,
        }
    }

    /// A deterministic observation stream: each `tick` advances both clocks by 1s.
    struct Sim {
        monitor: ScrobbleMonitor,
        now: Instant,
        unix: i64,
        epoch: u64,
    }

    impl Sim {
        fn new() -> Self {
            Self {
                monitor: ScrobbleMonitor::new(),
                now: Instant::now(),
                unix: 1_751_400_000,
                epoch: 1,
            }
        }

        fn obs(&self, track: Option<ObservedTrack>, playing: bool, position: f64) -> Observation {
            Observation {
                stopped: track.is_none(),
                track,
                playing,
                position,
                position_epoch: self.epoch,
                rate: 1.0,
                at: self.now,
                wall_unix: self.unix,
            }
        }

        fn advance(&mut self, secs: f64) {
            self.now += Duration::from_secs_f64(secs);
            self.unix += secs as i64;
        }

        /// Observe `t` playing for `secs` seconds at 1 Hz, collecting actions.
        fn play(&mut self, t: &ObservedTrack, secs: u32, start_pos: f64) -> Vec<ScrobbleAction> {
            let mut out = Vec::new();
            for i in 0..=secs {
                out.extend(self.monitor.observe(
                    &self.obs(Some(t.clone()), true, start_pos + f64::from(i)),
                    true,
                ));
                if i < secs {
                    self.advance(1.0);
                }
            }
            out
        }
    }

    fn scrobbles(actions: &[ScrobbleAction]) -> Vec<&ScrobbleTrack> {
        actions
            .iter()
            .filter_map(|a| match a {
                ScrobbleAction::Scrobble(t) => Some(t),
                _ => None,
            })
            .collect()
    }

    fn now_playings(actions: &[ScrobbleAction]) -> usize {
        actions
            .iter()
            .filter(|a| matches!(a, ScrobbleAction::NowPlaying(_)))
            .count()
    }

    #[test]
    fn repeat_one_rearms_and_scrobbles_each_loop() {
        let mut sim = Sim::new();
        let t = track("r", Some(100.0));
        let first = sim.play(&t, 99, 0.0);
        assert_eq!(scrobbles(&first).len(), 1);
        let first_ts = scrobbles(&first)[0].started_unix;
        // mpv loops: epoch bump, position back to ~0, same track, already scrobbled.
        sim.epoch += 1;
        sim.advance(1.0);
        let second = sim.play(&t, 99, 0.0);
        let s = scrobbles(&second);
        assert_eq!(s.len(), 1, "second loop scrobbles again");
        assert!(
            s[0].started_unix > first_ts,
            "fresh listen, fresh timestamp"
        );
        // And now-playing re-announces on the new loop.
        assert_eq!(now_playings(&second), 1);
    }
}
