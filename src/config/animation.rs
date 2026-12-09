use serde::{Deserialize, Serialize};

/// All effect flags default to `false`; when `master` is off, the animation clock stays idle.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct AnimationsConfig {
    pub master: bool,
    /// Radio-mode override for `master` (`None` inherits `master`).
    /// Excluded from `any_effect`; resolve via `effective` rather than persisting resolved copies.
    pub radio_master: Option<bool>,
    pub title: bool,
    pub heart: bool,
    pub seekbar: bool,
    pub spinner: bool,
    pub eq_bars: bool,
    pub controls: bool,
    pub border: bool,
    pub track_intro: bool,
    pub lyrics: bool,
    pub toast: bool,
    pub volume_flash: bool,
    pub like_burst: bool,
    pub seek_flash: bool,
    pub selection: bool,
    pub stagger: bool,
    pub caret: bool,
    pub tabs: bool,
    pub popup_fade: bool,
    pub activity: bool,
    pub about_fx: bool,
    pub time_glow: bool,
    pub progress_sparkle: bool,
    pub border_chase: bool,
    pub pause_flash: bool,
    pub error_shake: bool,
    pub rain: bool,
    pub donut: bool,
    pub visualizer: bool,
    pub starfield: bool,
    pub bounce: bool,
    pub comets: bool,
    pub snow: bool,
    pub fireflies: bool,
    pub cube: bool,
    pub aquarium: bool,
    pub waves: bool,
    pub fireworks: bool,
    pub life: bool,
    pub pipes: bool,
    pub plasma: bool,
    /// Defaults to `true`; requires terminal focus reporting (DECSET ?1004).
    pub pause_unfocused: bool,
    pub fps: u16,
}

pub const FPS_MIN: u16 = 5;
pub const FPS_MAX: u16 = 60;
pub const FPS_DEFAULT: u16 = 30;

impl Default for AnimationsConfig {
    /// Manual impl so `pause_unfocused` defaults to `true` and `fps` to `FPS_DEFAULT` (not `0`).
    fn default() -> Self {
        Self {
            master: false,
            radio_master: None,
            title: false,
            heart: false,
            seekbar: false,
            spinner: false,
            eq_bars: false,
            controls: false,
            border: false,
            track_intro: false,
            lyrics: false,
            toast: false,
            volume_flash: false,
            like_burst: false,
            seek_flash: false,
            selection: false,
            stagger: false,
            caret: false,
            tabs: false,
            popup_fade: false,
            activity: false,
            about_fx: false,
            time_glow: false,
            progress_sparkle: false,
            border_chase: false,
            pause_flash: false,
            error_shake: false,
            rain: false,
            donut: false,
            visualizer: false,
            starfield: false,
            bounce: false,
            comets: false,
            snow: false,
            fireflies: false,
            cube: false,
            aquarium: false,
            waves: false,
            fireworks: false,
            life: false,
            pipes: false,
            plasma: false,
            pause_unfocused: true,
            fps: FPS_DEFAULT,
        }
    }
}

impl AnimationsConfig {
    pub fn effective_fps(&self) -> u16 {
        self.fps.clamp(FPS_MIN, FPS_MAX)
    }

    pub fn any_effect(&self) -> bool {
        self.title
            || self.heart
            || self.seekbar
            || self.spinner
            || self.eq_bars
            || self.controls
            || self.border
            || self.track_intro
            || self.lyrics
            || self.toast
            || self.volume_flash
            || self.like_burst
            || self.seek_flash
            || self.selection
            || self.stagger
            || self.caret
            || self.tabs
            || self.popup_fade
            || self.activity
            || self.about_fx
            || self.time_glow
            || self.progress_sparkle
            || self.border_chase
            || self.pause_flash
            || self.error_shake
            || self.any_canvas()
    }

    pub fn any_canvas(&self) -> bool {
        self.bounce || self.any_canvas_heavy()
    }

    /// Canvas effects that trigger the reduced draw-fps cap and DEC synchronized update (excludes `bounce`).
    pub fn any_canvas_heavy(&self) -> bool {
        self.rain
            || self.donut
            || self.visualizer
            || self.starfield
            || self.comets
            || self.snow
            || self.fireflies
            || self.cube
            || self.aquarium
            || self.waves
            || self.fireworks
            || self.life
            || self.pipes
            || self.plasma
    }

    pub fn active(&self) -> bool {
        self.master && self.any_effect()
    }

    /// Resolves `master` for `radio` mode; never persist this copy or `radio_master: None` inheritance is lost.
    pub fn effective(self, radio: bool) -> Self {
        Self {
            master: if radio {
                self.radio_master.unwrap_or(self.master)
            } else {
                self.master
            },
            ..self
        }
    }
}
