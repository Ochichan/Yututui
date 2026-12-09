use crate::streaming::candidate::CandidateSource;
use crate::streaming::config::StreamingMode;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum GateAction {
    Keep,
    Demote,
    Reject,
}

#[derive(Debug, Clone, Copy)]
pub struct MusicGateDecision {
    pub action: GateAction,
    pub reason: Option<&'static str>,
    pub risk: f32,
    pub confidence: f32,
}

/// Whole-word matches only; omits collision-prone song words (review, news, lesson, trailer, commentary, edit).
const NON_MUSIC_WORDS: &[(&str, &str)] = &[
    ("reacts", "reaction video"),
    ("reacting", "reaction video"),
    ("podcast", "podcast"),
    ("tutorial", "tutorial"),
    ("interview", "interview"),
    ("vlog", "vlog"),
    ("documentary", "documentary"),
    ("gameplay", "gameplay"),
    ("unboxing", "unboxing"),
    ("mukbang", "mukbang"),
];

/// Substring phrases; omits bare "reaction" to avoid song titles like "Chain Reaction".
const NON_MUSIC_PHRASES: &[(&str, &str)] = &[
    ("how to ", "tutorial"),
    ("behind the scenes", "behind the scenes"),
    ("making of", "making of"),
    ("press conference", "press conference"),
    ("reaction video", "reaction video"),
    ("(reaction", "reaction video"),
    ("[reaction", "reaction video"),
    ("| reaction", "reaction video"),
    ("reaction to", "reaction video"),
    ("reacts to", "reaction video"),
    ("reacting to", "reaction video"),
    ("first time hearing", "reaction video"),
    ("#shorts", "youtube shorts"),
    ("| shorts", "youtube shorts"),
    ("리액션", "reaction video"),
    ("처음 듣고 반응", "reaction video"),
    ("처음 듣는", "reaction video"),
    ("해설", "commentary"),
    ("분석", "analysis"),
    ("인터뷰", "interview"),
    ("팟캐스트", "podcast"),
    ("브이로그", "vlog"),
    ("튜토리얼", "tutorial"),
    ("リアクション", "reaction video"),
    ("解説", "commentary"),
    ("インタビュー", "interview"),
    ("ポッドキャスト", "podcast"),
];

const RISK_PHRASES: &[(&str, &str, f32)] = &[
    ("review", "review", 0.35),
    ("commentary", "commentary", 0.50),
    ("explained", "explainer", 0.45),
    ("analysis", "analysis", 0.40),
    ("news", "news", 0.35),
    ("trailer", "trailer", 0.35),
    ("lesson", "tutorial", 0.35),
    ("top 10", "listicle", 0.45),
    ("episode", "episode", 0.35),
    ("podcast", "podcast", 0.75),
    ("interview", "interview", 0.70),
    ("reaction", "reaction video", 0.70),
    ("リビュー", "review", 0.35),
    ("レビュー", "review", 0.35),
];

/// Hard-reject gimmick markers; softer cuts (live, cover, acoustic, instrumental) stay in `version_penalty`.
const GIMMICK_MARKERS: &[(&str, &str)] = &[
    ("karaoke", "karaoke"),
    ("nightcore", "nightcore"),
    ("8d audio", "8d audio"),
    ("8d version", "8d audio"),
    (" 8d", "8d audio"),
    ("sped up", "sped up"),
    ("sped-up", "sped up"),
    ("slowed + reverb", "slowed reverb"),
    ("slowed+reverb", "slowed reverb"),
    ("slowed reverb", "slowed reverb"),
];

pub fn non_music_reason(title: &str, channel: &str) -> Option<&'static str> {
    if is_trusted_music_channel(channel) {
        return None;
    }
    let t = title.to_lowercase();
    for &(word, reason) in NON_MUSIC_WORDS {
        if title_has_word(&t, word) {
            return Some(reason);
        }
    }
    for &(phrase, reason) in NON_MUSIC_PHRASES {
        if t.contains(phrase) {
            return Some(reason);
        }
    }
    // Only "podcast" is rejected on channel names to avoid false positives.
    if title_has_word(&channel.to_lowercase(), "podcast") {
        return Some("podcast channel");
    }
    None
}

pub fn decide(
    title: &str,
    channel: &str,
    source: CandidateSource,
    mode: StreamingMode,
) -> MusicGateDecision {
    if let Some(reason) = altered_version_reason(title) {
        let action = match mode {
            StreamingMode::Focused | StreamingMode::Balanced => GateAction::Reject,
            StreamingMode::Discovery => GateAction::Demote,
        };
        return MusicGateDecision {
            action,
            reason: Some(reason),
            risk: 0.85,
            confidence: 0.90,
        };
    }
    if is_trusted_music_channel(channel) {
        return MusicGateDecision {
            action: GateAction::Keep,
            reason: None,
            risk: 0.0,
            confidence: 0.95,
        };
    }
    if let Some(reason) = non_music_reason(title, channel) {
        return MusicGateDecision {
            action: GateAction::Reject,
            reason: Some(reason),
            risk: 0.95,
            confidence: 0.90,
        };
    }

    let risk = non_music_risk_score(title, channel);
    let music_tier = music_tier_score(title, channel);
    let action = if source == CandidateSource::YtdlpStreaming && risk >= 0.85 {
        GateAction::Reject
    } else if source == CandidateSource::YtdlpStreaming && risk >= 0.55 && music_tier <= 0.0 {
        match mode {
            StreamingMode::Focused => GateAction::Reject,
            StreamingMode::Balanced | StreamingMode::Discovery => GateAction::Demote,
        }
    } else if risk >= 0.35 && music_tier <= 0.0 {
        GateAction::Demote
    } else {
        GateAction::Keep
    };

    MusicGateDecision {
        action,
        reason: (action != GateAction::Keep).then_some(risk_reason(title, channel)),
        risk,
        confidence: risk.max(music_tier),
    }
}

pub fn non_music_risk_score(title: &str, channel: &str) -> f32 {
    if is_trusted_music_channel(channel) {
        return 0.0;
    }
    if non_music_reason(title, channel).is_some() {
        return 0.95;
    }
    let t = title.to_lowercase();
    let c = channel.to_lowercase();
    let mut risk = 0.0f32;
    for &(phrase, _, w) in RISK_PHRASES {
        if t.contains(phrase) || c.contains(phrase) {
            risk = risk.max(w);
        }
    }
    if title_has_word(&c, "podcast") {
        risk = risk.max(0.80);
    }
    if t.contains("1 hour") || t.contains("one hour") || t.contains("full album") {
        risk = risk.max(0.50);
    }
    risk.min(1.0)
}

fn risk_reason(title: &str, channel: &str) -> &'static str {
    if let Some(reason) = non_music_reason(title, channel) {
        return reason;
    }
    let text = format!("{} {}", title.to_lowercase(), channel.to_lowercase());
    for &(phrase, reason, _) in RISK_PHRASES {
        if text.contains(phrase) {
            return reason;
        }
    }
    "non-music risk"
}

pub fn gimmick_reason(title: &str) -> Option<&'static str> {
    let t = title.to_lowercase();
    GIMMICK_MARKERS
        .iter()
        .find(|(m, _)| t.contains(m))
        .map(|&(_, reason)| reason)
}

pub fn altered_version_reason(title: &str) -> Option<&'static str> {
    let t = title.to_lowercase();
    for (needle, reason) in [
        ("karaoke", "karaoke"),
        ("backing track", "backing track"),
        ("instrumental", "instrumental"),
        ("off vocal", "instrumental"),
        ("no vocal", "instrumental"),
        ("cover", "cover"),
        ("nightcore", "nightcore"),
        ("8d audio", "8d audio"),
        ("8d version", "8d audio"),
        (" 8d", "8d audio"),
        ("sped up", "sped up"),
        ("sped-up", "sped up"),
        ("slowed", "slowed"),
        ("slowed + reverb", "slowed reverb"),
        ("slowed+reverb", "slowed reverb"),
        ("slowed reverb", "slowed reverb"),
        ("remix", "remix"),
        ("acoustic", "acoustic"),
    ] {
        if t.contains(needle) {
            return Some(reason);
        }
    }
    if live_version_marker(&t) {
        return Some("live");
    }
    None
}

fn live_version_marker(lower_title: &str) -> bool {
    lower_title.contains("(live")
        || lower_title.contains("[live")
        || lower_title.contains(" live at ")
        || lower_title.contains(" live from ")
        || lower_title.contains(" live in ")
        || lower_title.contains(" live on ")
        || lower_title.contains(" live version")
        || lower_title.ends_with(" live")
}

pub fn music_tier_score(title: &str, channel: &str) -> f32 {
    if is_trusted_music_channel(channel) {
        return 1.0;
    }
    let t = title.to_lowercase();
    const STRONG: &[&str] = &[
        "official audio",
        "official music video",
        "official video",
        "official mv",
    ];
    const WEAK: &[&str] = &[
        "official",
        "music video",
        "lyric video",
        "lyrics",
        "visualizer",
        "m/v",
        " mv",
    ];
    if STRONG.iter().any(|m| t.contains(m)) {
        0.7
    } else if WEAK.iter().any(|m| t.contains(m)) {
        0.4
    } else {
        0.0
    }
}

pub fn is_trusted_music_channel(channel: &str) -> bool {
    let c = channel.to_lowercase();
    c.ends_with("- topic") || c.ends_with("-topic") || c.contains("vevo")
}

fn title_has_word(haystack: &str, word: &str) -> bool {
    let bytes = haystack.as_bytes();
    let mut from = 0;
    while let Some(pos) = haystack[from..].find(word) {
        let start = from + pos;
        let end = start + word.len();
        let before_ok = start == 0 || !bytes[start - 1].is_ascii_alphabetic();
        let after_ok = end >= bytes.len() || !bytes[end].is_ascii_alphabetic();
        if before_ok && after_ok {
            return true;
        }
        from = start + 1;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_non_music_keyword_hits() {
        let cases = [
            ("Artist - Song (Reaction)", "Reactor", "reaction video"),
            ("My reaction to this", "X", "reaction video"),
            ("The Joe Show Podcast #12", "Some Channel", "podcast"),
            ("Episode 5", "The Music Podcast", "podcast channel"),
            ("Guitar Tutorial for Beginners", "X", "tutorial"),
            ("How to play piano", "X", "tutorial"),
            ("Exclusive Interview", "X", "interview"),
            ("Tour Vlog day 3", "X", "vlog"),
            ("Cool dance #shorts", "X", "youtube shorts"),
        ];
        for (title, channel, want) in cases {
            assert_eq!(
                non_music_reason(title, channel),
                Some(want),
                "{title:?} / {channel:?}"
            );
        }
    }
}
