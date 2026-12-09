use std::fmt::Write as _;

fn write_time(out: &mut impl std::fmt::Write, secs: f64) {
    let total = secs.max(0.0) as u64;
    let (h, m, s) = (total / 3600, (total % 3600) / 60, total % 60);
    if h > 0 {
        let _ = write!(out, "{h}:{m:02}:{s:02}");
    } else {
        let _ = write!(out, "{m}:{s:02}");
    }
}

pub fn time(secs: f64) -> String {
    let mut out = String::with_capacity(8);
    write_time(&mut out, secs);
    out
}

pub fn write_seekbar_label(pos: Option<f64>, dur: Option<f64>, out: &mut impl std::fmt::Write) {
    write_time(out, pos.unwrap_or(0.0));
    let _ = out.write_str(" / ");
    match dur {
        Some(d) if d > 0.0 => write_time(out, d),
        _ => {
            let _ = out.write_str("--:--");
        }
    }
}

pub fn seekbar_ratio(pos: Option<f64>, dur: Option<f64>) -> f64 {
    match dur {
        // `NaN.clamp(..)` stays NaN and panics ratatui's `Gauge::ratio`.
        Some(d) if d > 0.0 => (super::finite_or(pos.unwrap_or(0.0), 0.0) / d).clamp(0.0, 1.0),
        _ => 0.0,
    }
}

pub fn seekbar_label(pos: Option<f64>, dur: Option<f64>) -> String {
    let mut out = String::with_capacity(20);
    write_seekbar_label(pos, dur, &mut out);
    out
}

/// Nominal timeshift scale for rendering the live radio backoff bar.
const RADIO_RENDER_WINDOW_SECS: f64 = 600.0;

pub fn radio_seekbar(pos: Option<f64>, behind: Option<f64>, synced: Option<bool>) -> (f64, String) {
    match (pos, behind, synced) {
        (_, Some(b), Some(false)) => {
            let b = crate::util::finite_or(b, 0.0);
            let ratio = (1.0 - b / RADIO_RENDER_WINDOW_SECS).clamp(0.05, 1.0);
            let mut label = String::with_capacity(24);
            write_time(&mut label, pos.unwrap_or(0.0));
            write!(label, " · -{}s", b as i64).expect("writing to String cannot fail");
            (ratio, label)
        }
        (_, Some(_), _) | (Some(_), None, _) => {
            let mut label = String::with_capacity(16);
            write_time(&mut label, pos.unwrap_or(0.0));
            label.push_str(" · LIVE");
            (1.0, label)
        }
        (None, None, _) => (0.0, seekbar_label(pos, None)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn radio_seekbar_full_bar_and_live_label_at_the_edge() {
        assert_eq!(
            radio_seekbar(Some(75.0), Some(3.0), Some(true)),
            (1.0, "1:15 · LIVE".to_owned())
        );
        assert_eq!(
            radio_seekbar(Some(75.0), None, None),
            (1.0, "1:15 · LIVE".to_owned())
        );
    }

    #[test]
    fn radio_seekbar_backs_off_proportionally_when_behind() {
        let (ratio, label) = radio_seekbar(Some(75.0), Some(60.0), Some(false));
        assert_eq!(label, "1:15 · -60s");
        assert!((ratio - 0.9).abs() < 1e-9);
        let (ratio, label) = radio_seekbar(Some(75.0), Some(100_000.0), Some(false));
        assert_eq!(label, "1:15 · -100000s");
        assert_eq!(ratio, 0.05);
    }
}
