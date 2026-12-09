use serde::{Deserialize, Serialize};

use crate::t;

/// `High` caps remote album art at 768px; `Original` preserves source dimensions.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AlbumArtQuality {
    Standard,
    #[default]
    High,
    Original,
}

impl AlbumArtQuality {
    pub fn cycled(self, forward: bool) -> Self {
        match (self, forward) {
            (Self::Standard, true) => Self::High,
            (Self::High, true) => Self::Original,
            (Self::Original, true) => Self::Standard,
            (Self::Standard, false) => Self::Original,
            (Self::High, false) => Self::Standard,
            (Self::Original, false) => Self::High,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Standard => t!(
                "Standard · up to 640 px",
                "표준 · 최대 640 px",
                "標準 · 最大 640 px"
            ),
            Self::High => t!(
                "High · up to 768 px",
                "고화질 · 최대 768 px",
                "高画質 · 最大 768 px"
            ),
            Self::Original => t!("Original source", "원본 화질", "オリジナル画質"),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum VideoOverlay {
    #[default]
    Compact,
    Large,
    Fullscreen,
}

impl VideoOverlay {
    pub fn cycled(self, forward: bool) -> Self {
        match (self, forward) {
            (Self::Compact, true) => Self::Large,
            (Self::Large, true) => Self::Fullscreen,
            (Self::Fullscreen, true) => Self::Compact,
            (Self::Compact, false) => Self::Fullscreen,
            (Self::Large, false) => Self::Compact,
            (Self::Fullscreen, false) => Self::Large,
        }
    }

    pub fn toggled(self) -> Self {
        self.cycled(true)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Compact => t!("top-right · 30%", "우상단 · 30%", "右上 · 30%"),
            Self::Large => t!("center · 50%", "가운데 · 50%", "中央 · 50%"),
            Self::Fullscreen => t!("fullscreen", "전체화면", "全画面"),
        }
    }

    pub fn mpv_window_args(self) -> Vec<String> {
        match self {
            Self::Compact => vec![
                "--ontop".to_owned(),
                "--no-border".to_owned(),
                "--autofit=30%".to_owned(),
                "--geometry=-20+20".to_owned(),
            ],
            Self::Large => vec![
                "--ontop".to_owned(),
                "--no-border".to_owned(),
                "--autofit=50%".to_owned(),
            ],
            Self::Fullscreen => vec!["--fullscreen".to_owned()],
        }
    }
}

/// `Top` renders only on Player; `Bottom` docks above the footer on every screen.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PlayerBarPosition {
    Top,
    #[default]
    Bottom,
}

impl PlayerBarPosition {
    pub fn toggled(self) -> Self {
        match self {
            Self::Top => Self::Bottom,
            Self::Bottom => Self::Top,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Top => t!("Top (classic)", "상단 (클래식)", "上部 (クラシック)"),
            Self::Bottom => t!("Bottom (docked)", "하단 (도킹)", "下部 (ドッキング)"),
        }
    }
}
