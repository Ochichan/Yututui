use serde::{Deserialize, Serialize};

use crate::util::finite_or;

pub const BANDS: usize = 10;

pub const BAND_FREQS: [u32; BANDS] = [31, 62, 125, 250, 500, 1000, 2000, 4000, 8000, 16000];

pub fn band_label(i: usize) -> String {
    format!("eq{i}")
}

pub const BAND_GAIN_MIN: f64 = -12.0;
pub const BAND_GAIN_MAX: f64 = 12.0;

/// Clamps and rounds to whole dB; coalesces NaN/inf so mpv does not reject `af` on `g=NaN`.
pub fn clamp_band(g: f64) -> f64 {
    finite_or(g, 0.0)
        .clamp(BAND_GAIN_MIN, BAND_GAIN_MAX)
        .round()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum EqPreset {
    #[default]
    Flat,
    BassBoost,
    TrebleBoost,
    Vocal,
    Rock,
    Jazz,
    Custom,
}

impl EqPreset {
    pub const CYCLE: [EqPreset; 6] = [
        EqPreset::Flat,
        EqPreset::BassBoost,
        EqPreset::TrebleBoost,
        EqPreset::Vocal,
        EqPreset::Rock,
        EqPreset::Jazz,
    ];

    pub fn cycled(self) -> Self {
        let cur = Self::CYCLE.iter().position(|&p| p == self).unwrap_or(0);
        Self::CYCLE[(cur + 1) % Self::CYCLE.len()]
    }

    pub fn label(self) -> &'static str {
        match self {
            EqPreset::Flat => "Flat",
            EqPreset::BassBoost => "Bass",
            EqPreset::TrebleBoost => "Treble",
            EqPreset::Vocal => "Vocal",
            EqPreset::Rock => "Rock",
            EqPreset::Jazz => "Jazz",
            EqPreset::Custom => "Custom",
        }
    }

    pub fn gains(self) -> [f64; BANDS] {
        // Bands:        31   62  125  250  500   1k   2k   4k   8k  16k
        match self {
            EqPreset::Flat | EqPreset::Custom => [0.0; BANDS],
            EqPreset::BassBoost => [6.0, 5.0, 4.0, 2.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
            EqPreset::TrebleBoost => [0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 2.0, 4.0, 5.0, 6.0],
            EqPreset::Vocal => [-2.0, -1.0, 0.0, 1.0, 3.0, 3.0, 2.0, 1.0, 0.0, -1.0],
            EqPreset::Rock => [4.0, 3.0, 1.0, 0.0, -1.0, 0.0, 1.0, 2.0, 3.0, 3.0],
            EqPreset::Jazz => [3.0, 2.0, 1.0, 2.0, -1.0, -1.0, 0.0, 1.0, 2.0, 3.0],
        }
    }
}

/// Emits all ten `@eqN` labels whenever any band is non-zero so live `af-command` edits
/// can target any band without rebuilding the filter graph (which clicks).
pub fn build_af_string(bands: &[f64; BANDS], normalize: bool) -> Option<String> {
    let bands: [f64; BANDS] = std::array::from_fn(|i| clamp_band(bands[i]));
    let mut filters: Vec<String> = Vec::new();
    if normalize {
        filters.push("dynaudnorm".to_owned());
    }
    if bands.iter().any(|g| g.abs() > f64::EPSILON) {
        for (i, (&freq, &gain)) in BAND_FREQS.iter().zip(bands.iter()).enumerate() {
            filters.push(format!(
                "@{}:equalizer=f={freq}:width_type=o:width=2:g={gain}",
                band_label(i)
            ));
        }
    }
    if filters.is_empty() {
        None
    } else {
        Some(filters.join(","))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preset_round_trips_as_snake_case() {
        let json = serde_json::to_string(&EqPreset::BassBoost).unwrap();
        assert_eq!(json, "\"bass_boost\"");
        let back: EqPreset = serde_json::from_str("\"treble_boost\"").unwrap();
        assert_eq!(back, EqPreset::TrebleBoost);
    }
}
