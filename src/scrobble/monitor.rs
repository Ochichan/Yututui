use std::time::Instant;

use super::service::ScrobbleTrack;

/// Cap a single observation interval so sleep/stall gaps credit at most 5s.
const MAX_CREDIT_STEP: f64 = 5.0;
const NOW_PLAYING_AFTER: f64 = 5.0;
/// Discontinuity landing at/below this position counts as a restart rather than a seek.
const RESTART_EPSILON: f64 = 5.0;
/// Last.fm scrobble threshold cap (4 minutes).
const FOUR_MINUTES: f64 = 240.0;
pub(crate) const MAX_PRESERVED_CREDIT: f64 = FOUR_MINUTES;
/// Last.fm minimum scrobbleable track length (30s).
const MIN_TRACK_LEN: f64 = 30.0;

#[derive(Debug, Clone)]
pub struct Observation {
    pub track: Option<ObservedTrack>,
    pub playing: bool,
    pub stopped: bool,
    pub position: f64,
    pub position_epoch: u64,
    pub rate: f64,
    pub at: Instant,
    pub wall_unix: i64,
}

impl Observation {
    pub(crate) fn credit_until(&self, next: &Self) -> f64 {
        if !self.playing {
            return 0.0;
        }
        let elapsed = next.at.saturating_duration_since(self.at).as_secs_f64();
        let rate = crate::util::finite_or(self.rate, 1.0).clamp(0.0, 4.0);
        elapsed.min(MAX_CREDIT_STEP) * rate
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ObservedTrack {
    pub key: String,
    pub open_subsonic_item: Option<crate::open_subsonic::OpenSubsonicItemRef>,
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    pub duration: Option<f64>,
    pub is_live: bool,
    pub is_local: bool,
    pub origin_url: Option<String>,
    pub liked: bool,
}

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

struct Listen {
    track: ObservedTrack,
    started_unix: i64,
    accumulated: f64,
    last_at: Instant,
    was_playing: bool,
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

    fn announceable(&self, local_files_ok: bool) -> bool {
        !self.track.is_live
            && !self.track.title.trim().is_empty()
            && !self.track.artist.trim().is_empty()
            && (!self.track.is_local || local_files_ok)
    }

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

    /// `preserved_credit` replaces (not adds to) the single-gap credit for coalesced heartbeats.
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

        if let Some(l) = self.current.as_mut() {
            if l.was_playing {
                let credit = preserved_credit.unwrap_or_else(|| {
                    let dt = obs.at.saturating_duration_since(l.last_at).as_secs_f64();
                    let rate = crate::util::finite_or(l.last_rate, 1.0).clamp(0.0, 4.0);
                    dt.min(MAX_CREDIT_STEP) * rate
                });
                l.accumulated += credit;
            }
            l.last_at = obs.at;
            l.last_rate = crate::util::finite_or(obs.rate, 1.0);
        }

        match (&obs.track, obs.stopped) {
            (None, _) | (_, true) => {
                self.current = None;
            }
            (Some(new_track), false) => match self.current.as_mut() {
                Some(l) if l.track.key == new_track.key => {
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
                    l.track = new_track.clone();

                    if obs.position_epoch != l.last_epoch {
                        l.last_epoch = obs.position_epoch;
                        if obs.position <= RESTART_EPSILON && l.scrobbled {
                            *l = Listen::arm(new_track.clone(), obs);
                        }
                    }
                    l.was_playing = obs.playing;
                }
                _ => {
                    self.current = Some(Listen::arm(new_track.clone(), obs));
                }
            },
        }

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
        sim.epoch += 1;
        sim.advance(1.0);
        let second = sim.play(&t, 99, 0.0);
        let s = scrobbles(&second);
        assert_eq!(s.len(), 1, "second loop scrobbles again");
        assert!(
            s[0].started_unix > first_ts,
            "fresh listen, fresh timestamp"
        );
        assert_eq!(now_playings(&second), 1);
    }
}
