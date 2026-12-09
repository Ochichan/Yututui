use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum GeminiModel {
    Flash,
    #[default]
    FlashLite,
    Latest,
}

impl GeminiModel {
    pub const CYCLE: [GeminiModel; 3] = [
        GeminiModel::Flash,
        GeminiModel::FlashLite,
        GeminiModel::Latest,
    ];

    pub fn api_id(self) -> &'static str {
        match self {
            GeminiModel::Flash => "gemini-2.5-flash",
            GeminiModel::FlashLite => "gemini-2.5-flash-lite",
            GeminiModel::Latest => "gemini-flash-latest",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            GeminiModel::Flash => "Flash",
            GeminiModel::FlashLite => "Flash Lite",
            GeminiModel::Latest => "Latest",
        }
    }

    pub fn fallback(self) -> Option<Self> {
        match self {
            GeminiModel::Latest => Some(GeminiModel::Flash),
            GeminiModel::Flash => Some(GeminiModel::FlashLite),
            GeminiModel::FlashLite => None,
        }
    }

    pub fn cycled(self, forward: bool) -> Self {
        let i = Self::CYCLE.iter().position(|&m| m == self).unwrap_or(0);
        let n = Self::CYCLE.len();
        let j = if forward {
            (i + 1) % n
        } else {
            (i + n - 1) % n
        };
        Self::CYCLE[j]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api_ids_are_2_5_generation() {
        assert_eq!(GeminiModel::Flash.api_id(), "gemini-2.5-flash");
        assert_eq!(GeminiModel::FlashLite.api_id(), "gemini-2.5-flash-lite");
        assert_eq!(GeminiModel::Latest.api_id(), "gemini-flash-latest");
    }

    #[test]
    fn fallback_chain_terminates() {
        assert_eq!(GeminiModel::Latest.fallback(), Some(GeminiModel::Flash));
        assert_eq!(GeminiModel::Flash.fallback(), Some(GeminiModel::FlashLite));
        assert_eq!(GeminiModel::FlashLite.fallback(), None);
    }

    #[test]
    fn serializes_snake_case() {
        assert_eq!(
            serde_json::to_string(&GeminiModel::FlashLite).unwrap(),
            "\"flash_lite\""
        );
        let back: GeminiModel = serde_json::from_str("\"latest\"").unwrap();
        assert_eq!(back, GeminiModel::Latest);
    }
}
