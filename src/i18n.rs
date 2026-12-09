use std::sync::atomic::{AtomicU8, Ordering};

#[cfg(test)]
use std::cell::Cell;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Language {
    #[default]
    English,
    Korean,
    Japanese,
}

impl Language {
    pub const CYCLE: [Language; 3] = [Language::English, Language::Korean, Language::Japanese];

    pub fn native_name(self) -> &'static str {
        match self {
            Language::English => "English",
            Language::Korean => "한국어",
            Language::Japanese => "日本語",
        }
    }

    pub fn cycled(self, forward: bool) -> Self {
        let i = Self::CYCLE.iter().position(|&l| l == self).unwrap_or(0);
        let n = Self::CYCLE.len();
        let j = if forward {
            (i + 1) % n
        } else {
            (i + n - 1) % n
        };
        Self::CYCLE[j]
    }

    fn from_u8(v: u8) -> Self {
        match v {
            1 => Language::Korean,
            2 => Language::Japanese,
            _ => Language::English,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DjGemLanguage {
    #[default]
    Auto,
    English,
    Korean,
    Japanese,
    ChineseSimplified,
    ChineseTraditional,
}

impl DjGemLanguage {
    pub const CYCLE: [DjGemLanguage; 6] = [
        DjGemLanguage::Auto,
        DjGemLanguage::English,
        DjGemLanguage::Korean,
        DjGemLanguage::Japanese,
        DjGemLanguage::ChineseSimplified,
        DjGemLanguage::ChineseTraditional,
    ];

    pub fn picker_label(self) -> &'static str {
        match self {
            DjGemLanguage::Auto => {
                crate::t!(
                    "Auto (interface)",
                    "자동 (인터페이스)",
                    "自動 (インターフェース)"
                )
            }
            DjGemLanguage::English => "English",
            DjGemLanguage::Korean => "한국어",
            DjGemLanguage::Japanese => "日本語",
            DjGemLanguage::ChineseSimplified => "简体中文",
            DjGemLanguage::ChineseTraditional => "繁體中文",
        }
    }

    pub fn cycled(self, forward: bool) -> Self {
        let i = Self::CYCLE.iter().position(|&l| l == self).unwrap_or(0);
        let n = Self::CYCLE.len();
        let j = if forward {
            (i + 1) % n
        } else {
            (i + n - 1) % n
        };
        Self::CYCLE[j]
    }

    pub fn reply_directive(self) -> Option<String> {
        let named = match self {
            DjGemLanguage::Auto => return None,
            DjGemLanguage::English => "English",
            DjGemLanguage::Korean => "Korean (한국어)",
            DjGemLanguage::Japanese => "Japanese (日本語)",
            DjGemLanguage::ChineseSimplified => "Simplified Chinese (简体中文)",
            DjGemLanguage::ChineseTraditional => "Traditional Chinese (繁體中文)",
        };
        Some(format!(
            "Respond in {named} regardless of the language the user writes in."
        ))
    }

    fn from_u8(v: u8) -> Self {
        match v {
            1 => DjGemLanguage::English,
            2 => DjGemLanguage::Korean,
            3 => DjGemLanguage::Japanese,
            4 => DjGemLanguage::ChineseSimplified,
            5 => DjGemLanguage::ChineseTraditional,
            _ => DjGemLanguage::Auto,
        }
    }
}

static CURRENT: AtomicU8 = AtomicU8::new(Language::English as u8);

// Per-thread override so parallel tests calling `apply_config` cannot race language-sensitive tests.
#[cfg(test)]
std::thread_local! {
    static TEST_CURRENT: Cell<Option<Language>> = const { Cell::new(None) };
}

pub fn set_language(lang: Language) {
    #[cfg(test)]
    if TEST_CURRENT.with(|current| {
        if current.get().is_some() {
            current.set(Some(lang));
            true
        } else {
            false
        }
    }) {
        return;
    }
    CURRENT.store(lang as u8, Ordering::Relaxed);
}

pub fn current() -> Language {
    #[cfg(test)]
    if let Some(lang) = TEST_CURRENT.with(Cell::get) {
        return lang;
    }
    Language::from_u8(CURRENT.load(Ordering::Relaxed))
}

static DJ_GEM: AtomicU8 = AtomicU8::new(DjGemLanguage::Auto as u8);

pub fn set_dj_gem_language(lang: DjGemLanguage) {
    DJ_GEM.store(lang as u8, Ordering::Relaxed);
}

pub fn dj_gem_language() -> DjGemLanguage {
    DjGemLanguage::from_u8(DJ_GEM.load(Ordering::Relaxed))
}

#[macro_export]
macro_rules! t {
    ($en:expr, $ko:expr, $ja:expr $(,)?) => {
        match $crate::i18n::current() {
            $crate::i18n::Language::Korean => $ko,
            $crate::i18n::Language::Japanese => $ja,
            _ => $en,
        }
    };
}

/// Trust boundary mapping wire WhyGem codes to localized copy; unknown model values are omitted.
pub mod why_gem {
    pub fn title() -> &'static str {
        crate::t!("Why this pick", "이 곡을 고른 이유", "この曲を選んだ理由")
    }

    pub fn origin_label() -> &'static str {
        crate::t!("Source", "선곡 출처", "選曲元")
    }

    pub fn role_label() -> &'static str {
        crate::t!("Role", "역할", "役割")
    }

    pub fn confidence_label() -> &'static str {
        crate::t!("Confidence", "확신도", "確信度")
    }

    pub fn no_provenance() -> &'static str {
        crate::t!(
            "No recommendation reason is available for this track.",
            "이 곡에는 추천 이유가 없습니다.",
            "この曲にはおすすめ理由がありません。"
        )
    }

    /// Accepts both title-case and lowercase wire names; unknown values fall back generically.
    pub fn origin(slot: &str) -> &'static str {
        match slot {
            "Focused" | "focused" => {
                crate::t!("Focused station", "집중 스테이션", "集中ステーション")
            }
            "Balanced" | "balanced" => {
                crate::t!("Balanced station", "균형 스테이션", "バランスステーション")
            }
            "Discovery" | "discovery" => crate::t!(
                "Discovery station",
                "발견 스테이션",
                "ディスカバリーステーション"
            ),
            "DJ Gem" | "dj_gem" => "DJ Gem",
            _ => crate::t!("DJ Gem recommendation", "DJ Gem 추천", "DJ Gemのおすすめ"),
        }
    }

    pub fn role(role: &str) -> Option<&'static str> {
        Some(match role {
            "core" => crate::t!("Core", "핵심", "中核"),
            "bridge" => crate::t!("Bridge", "연결", "橋渡し"),
            "adjacent" => crate::t!("Adjacent", "인접", "近接"),
            "discovery" => crate::t!("Discovery", "발견", "発見"),
            "stabilizer" => crate::t!("Stabilizer", "안정", "安定"),
            "recovery" => crate::t!("Recovery", "회복", "回復"),
            _ => return None,
        })
    }

    pub fn reason(code: &str) -> Option<&'static str> {
        Some(match code {
            "co" => crate::t!(
                "It often appears alongside what you have been listening to.",
                "최근 들은 곡과 함께 자주 재생되는 곡이에요.",
                "最近聴いた曲と一緒によく再生される曲です。"
            ),
            "tr" => crate::t!(
                "It makes a smooth transition from the current track.",
                "현재 곡에서 자연스럽게 이어지는 곡이에요.",
                "現在の曲から自然につながる曲です。"
            ),
            "u" => crate::t!(
                "It matches your listening preferences.",
                "평소 감상 취향과 잘 맞는 곡이에요.",
                "普段のリスニング傾向に合う曲です。"
            ),
            "nov" => crate::t!(
                "It adds something new without straying too far.",
                "취향에서 너무 벗어나지 않으면서 새로움을 더해요.",
                "好みから離れすぎず、新鮮さを加える曲です。"
            ),
            "cont" => crate::t!(
                "It continues the current source naturally.",
                "현재 추천 흐름을 자연스럽게 이어 가는 곡이에요.",
                "現在のおすすめの流れを自然に引き継ぐ曲です。"
            ),
            "comp" => crate::t!(
                "You tend to listen through tracks like this.",
                "비슷한 곡을 끝까지 듣는 경향이 있어요.",
                "このような曲を最後まで聴く傾向があります。"
            ),
            "m" => crate::t!(
                "It is a strongly verified official music release.",
                "공식 음악 콘텐츠라는 근거가 충분한 곡이에요.",
                "公式音楽コンテンツである根拠が十分な曲です。"
            ),
            _ => return None,
        })
    }
}

#[cfg(test)]
pub(crate) struct TestLanguageGuard {
    _lock: std::sync::MutexGuard<'static, ()>,
    previous: Option<Language>,
}

#[cfg(test)]
impl Drop for TestLanguageGuard {
    fn drop(&mut self) {
        TEST_CURRENT.with(|current| current.set(self.previous));
    }
}

#[cfg(test)]
pub(crate) fn lock_for_test() -> TestLanguageGuard {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let previous = TEST_CURRENT.with(|current| current.replace(Some(Language::English)));
    TestLanguageGuard {
        _lock: lock,
        previous,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serde_uses_snake_case_tags() {
        assert_eq!(
            serde_json::to_string(&Language::Korean).unwrap(),
            "\"korean\""
        );
        assert_eq!(
            serde_json::to_string(&Language::Japanese).unwrap(),
            "\"japanese\""
        );
        let back: Language = serde_json::from_str("\"english\"").unwrap();
        assert_eq!(back, Language::English);
        let back: Language = serde_json::from_str("\"japanese\"").unwrap();
        assert_eq!(back, Language::Japanese);
    }

    #[test]
    fn cycle_wraps_both_ways() {
        assert_eq!(Language::English.cycled(true), Language::Korean);
        assert_eq!(Language::Korean.cycled(true), Language::Japanese);
        assert_eq!(Language::Japanese.cycled(true), Language::English);
        assert_eq!(Language::English.cycled(false), Language::Japanese);
        assert_eq!(Language::Japanese.cycled(false), Language::Korean);
    }

    #[test]
    fn language_u8_mapping_round_trips() {
        for lang in Language::CYCLE {
            assert_eq!(Language::from_u8(lang as u8), lang);
        }
    }

    #[test]
    fn dj_gem_reply_directive_matches_legacy_and_is_absent_for_auto() {
        assert!(DjGemLanguage::Auto.reply_directive().is_none());
        assert_eq!(
            DjGemLanguage::Korean.reply_directive().unwrap(),
            "Respond in Korean (한국어) regardless of the language the user writes in."
        );
        assert_eq!(
            DjGemLanguage::ChineseSimplified.reply_directive().unwrap(),
            "Respond in Simplified Chinese (简体中文) regardless of the language the user writes in."
        );
    }

    #[test]
    fn dj_gem_language_u8_mapping_round_trips() {
        for lang in DjGemLanguage::CYCLE {
            assert_eq!(DjGemLanguage::from_u8(lang as u8), lang);
        }
    }

    #[test]
    fn dj_gem_serde_uses_snake_case_tags() {
        assert_eq!(
            serde_json::to_string(&DjGemLanguage::ChineseSimplified).unwrap(),
            "\"chinese_simplified\""
        );
        let back: DjGemLanguage = serde_json::from_str("\"chinese_traditional\"").unwrap();
        assert_eq!(back, DjGemLanguage::ChineseTraditional);
    }
}
