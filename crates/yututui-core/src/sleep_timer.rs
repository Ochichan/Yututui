use std::time::{Duration, Instant};

pub const SLEEP_DEFAULT_MINUTES: u32 = 30;
pub const SLEEP_DEFAULT_FADE_SECS: u32 = 30;
pub const SLEEP_MAX_MINUTES: u32 = 12 * 60;
pub const SLEEP_FADE_MIN_STEPS: u32 = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SleepTimer {
    pub deadline: Instant,
    pub fade: Duration,
    pub pre_fade_volume: Option<i64>,
    pub fading: bool,
    /// Last volume sent by this timer; mismatch detects a manual change and cancels the fade only.
    pub last_sent: Option<i64>,
}

impl SleepTimer {
    pub fn armed(now: Instant, minutes: u32, fade_secs: u32) -> Self {
        let minutes = minutes.min(SLEEP_MAX_MINUTES);
        Self {
            deadline: now + Duration::from_secs(u64::from(minutes) * 60),
            fade: Duration::from_secs(u64::from(fade_secs)),
            pre_fade_volume: None,
            fading: false,
            last_sent: None,
        }
    }

    pub fn remaining_secs(&self, now: Instant) -> Option<u64> {
        self.deadline
            .checked_duration_since(now)
            .map(|d| d.as_secs())
    }

    pub fn fired(&self, now: Instant) -> bool {
        now >= self.deadline
    }

    pub fn advance(&mut self, now: Instant, current_volume: i64) -> SleepStep {
        if self.fired(now) {
            return SleepStep::Fired;
        }
        if self.fade.is_zero() {
            return SleepStep::Idle;
        }
        if self.fading && self.last_sent != Some(current_volume) {
            self.fading = false;
            self.pre_fade_volume = None;
            self.last_sent = None;
            return SleepStep::Idle;
        }
        let fade_start = self
            .deadline
            .checked_sub(self.fade)
            .unwrap_or(self.deadline);
        if now < fade_start {
            return SleepStep::Idle;
        }
        if !self.fading {
            self.fading = true;
            self.pre_fade_volume = Some(current_volume);
        }
        let pre = self.pre_fade_volume.unwrap_or(current_volume);
        let remaining = self.deadline.saturating_duration_since(now);
        let elapsed = self.fade.saturating_sub(remaining);
        // At least `SLEEP_FADE_MIN_STEPS` steps; `ceil` ensures the first tick steps below pre-fade volume.
        let steps = (self.fade.as_secs().max(SLEEP_FADE_MIN_STEPS as u64)).max(1);
        let step_secs = self.fade.as_secs_f64() / steps as f64;
        let step_index = ((elapsed.as_secs_f64() / step_secs).ceil() as u64).min(steps);
        let next = pre - ((pre as f64) * (step_index as f64 / steps as f64)).round() as i64;
        let next = next.max(0);
        if self.last_sent == Some(next) {
            return SleepStep::Idle;
        }
        self.last_sent = Some(next);
        SleepStep::Volume(next)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SleepStep {
    Idle,
    Volume(i64),
    Fired,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t0() -> Instant {
        Instant::now()
    }

    #[test]
    fn armed_clamps_minutes_to_ceiling() {
        let timer = SleepTimer::armed(t0(), SLEEP_MAX_MINUTES + 500, 0);
        assert!(
            timer
                .remaining_secs(t0())
                .is_some_and(|s| s <= 60 * 60 * 12)
        );
    }

    #[test]
    fn zero_fade_fires_without_steps() {
        let mut timer = SleepTimer::armed(t0(), 1, 0);
        assert_eq!(timer.advance(t0(), 80), SleepStep::Idle);
        let at_deadline = timer.deadline;
        assert_eq!(timer.advance(at_deadline, 80), SleepStep::Fired);
        assert_eq!(timer.pre_fade_volume, None);
    }

    #[test]
    fn fade_descends_then_fires_with_restore_volume() {
        let now = t0();
        let mut timer = SleepTimer::armed(now, 1, 10);
        let before = timer.deadline - timer.fade - Duration::from_millis(1);
        assert_eq!(timer.advance(before, 100), SleepStep::Idle);
        let mut seen = Vec::new();
        for i in 0..12 {
            let now = timer.deadline - timer.fade + Duration::from_secs(i);
            match timer.advance(now, 100) {
                SleepStep::Volume(v) => seen.push(v),
                SleepStep::Fired => break,
                SleepStep::Idle => {}
            }
        }
        assert_eq!(timer.pre_fade_volume, Some(100));
        assert!(
            seen.windows(2).all(|w| w[0] >= w[1]),
            "fade must descend: {seen:?}"
        );
        assert!(
            seen.last().is_some_and(|v| *v <= 11),
            "final step: {seen:?}"
        );
        assert_eq!(timer.advance(timer.deadline, 0), SleepStep::Fired);
    }

    #[test]
    fn manual_volume_change_cancels_fade_but_keeps_deadline() {
        let now = t0();
        let mut timer = SleepTimer::armed(now, 1, 10);
        let fade_start = timer.deadline - timer.fade;
        let first = match timer.advance(fade_start, 100) {
            SleepStep::Volume(v) => v,
            other => panic!("expected a volume step, got {other:?}"),
        };
        let _ = first;
        assert_eq!(
            timer.advance(fade_start + Duration::from_secs(2), 55),
            SleepStep::Idle
        );
        assert!(!timer.fading);
        assert_eq!(timer.pre_fade_volume, None);
        assert_eq!(timer.advance(timer.deadline, 55), SleepStep::Fired);
    }

    #[test]
    fn remaining_secs_counts_down_and_ends() {
        let now = t0();
        let timer = SleepTimer::armed(now, 1, 0);
        assert_eq!(timer.remaining_secs(now), Some(60));
        assert_eq!(
            timer.remaining_secs(now + Duration::from_secs(30)),
            Some(30)
        );
        assert_eq!(timer.remaining_secs(timer.deadline), Some(0));
        assert_eq!(
            timer.remaining_secs(timer.deadline + Duration::from_secs(1)),
            None
        );
    }
}
