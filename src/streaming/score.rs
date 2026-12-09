use std::collections::HashSet;

use crate::signals::Signals;
use crate::streaming::StationState;
use crate::streaming::candidate::{Candidate, CandidateSource, FeatureScores};
use crate::streaming::canonical;
use crate::streaming::config::{StreamingConfig, StreamingMode, VersionPolicy};
use crate::streaming::cooccurrence::Cooc;
use crate::streaming::musicgate::{self, GateAction};

const SECS_PER_DAY: f32 = 86_400.0;
const NEVER_PLAYED_DAYS: f32 = 3650.0;
const GATE_DEMOTE_PENALTY: f32 = 0.18;

struct RawFeatures {
    cooc: f32,
    seed_affinity: f32,
    novelty: f32,
    continuation: f32,
    completion: f32,
    music_tier: f32,
    seed_bias: f32,
    version_penalty: f32,
    gate_risk: f32,
    transition: f32,
}

pub fn filter_and_score(
    pool: Vec<Candidate>,
    st: &StationState,
    sig: &Signals,
    cooc: &Cooc,
    cfg: &StreamingConfig,
    now: i64,
) -> Vec<Candidate> {
    let recent: HashSet<&str> = st.recent_track_ids.iter().map(String::as_str).collect();
    let mut kept: Vec<Candidate> = pool
        .into_iter()
        .filter(|c| passes(c, st, sig, cfg, &recent))
        .collect();
    block_gimmicks(&mut kept, st, cfg);
    dedup_by_canonical(&mut kept);
    if kept.is_empty() {
        return kept;
    }

    let feats: Vec<RawFeatures> = kept
        .iter()
        .map(|c| raw_features(c, st, sig, cooc, cfg, now))
        .collect();
    let cooc_n = normalize(&column(&feats, |f| f.cooc));
    let aff_n = normalize(&column(&feats, |f| f.seed_affinity));
    let nov_n = normalize(&column(&feats, |f| f.novelty));
    let cont_n = normalize(&column(&feats, |f| f.continuation));
    let comp_n = normalize(&column(&feats, |f| f.completion));
    let trans_n = normalize(&column(&feats, |f| f.transition));

    let profile = st.mode.profile(cfg);
    let w = &profile.weights;
    for (i, c) in kept.iter_mut().enumerate() {
        c.novelty = nov_n[i];
        c.base_score = w.cooccurrence * cooc_n[i]
            + w.seed_affinity * aff_n[i]
            + w.novelty * nov_n[i]
            + w.ytm_continuation * cont_n[i]
            + w.completion * comp_n[i]
            + w.music_tier * feats[i].music_tier
            + crate::streaming::taste::SEED_BIAS_WEIGHT * feats[i].seed_bias
            - w.dislike_penalty * feats[i].version_penalty
            - GATE_DEMOTE_PENALTY * feats[i].gate_risk;
        // `transition` is evidence-only for the reranker and excluded from `base_score`.
        c.features = FeatureScores {
            cooc: cooc_n[i],
            seed_affinity: aff_n[i],
            novelty: nov_n[i],
            continuation: cont_n[i],
            completion: comp_n[i],
            music_tier: feats[i].music_tier,
            transition: trans_n[i],
        };
    }
    kept
}

#[derive(Debug, Clone)]
pub struct GateVerdict {
    pub video_id: String,
    pub title: String,
    pub source: CandidateSource,
    pub kept: bool,
    pub reason: &'static str,
}

impl GateVerdict {
    fn kept(c: &Candidate) -> Self {
        Self {
            video_id: c.video_id().to_owned(),
            title: c.song.title.clone(),
            source: c.source,
            kept: true,
            reason: "kept",
        }
    }

    fn rejected(c: &Candidate, reason: &'static str) -> Self {
        Self {
            video_id: c.video_id().to_owned(),
            title: c.song.title.clone(),
            source: c.source,
            kept: false,
            reason,
        }
    }
}

pub fn classify_pool(
    pool: &[Candidate],
    st: &StationState,
    sig: &Signals,
    cfg: &StreamingConfig,
) -> Vec<GateVerdict> {
    let recent: HashSet<&str> = st.recent_track_ids.iter().map(String::as_str).collect();
    let mut verdicts = Vec::with_capacity(pool.len());

    let mut survivors: Vec<&Candidate> = Vec::new();
    for c in pool {
        match reject_reason(c, st, sig, cfg, &recent) {
            Some(reason) => verdicts.push(GateVerdict::rejected(c, reason)),
            None => survivors.push(c),
        }
    }

    if gimmick_block_active(survivors.len(), st, cfg)
        && survivors
            .iter()
            .any(|c| musicgate::gimmick_reason(&c.song.title).is_none())
    {
        let mut kept_survivors = Vec::with_capacity(survivors.len());
        for c in survivors {
            match musicgate::gimmick_reason(&c.song.title) {
                Some(reason) => verdicts.push(GateVerdict::rejected(c, reason)),
                None => kept_survivors.push(c),
            }
        }
        survivors = kept_survivors;
    }

    // Dedup after filters so a rejected copy never shadows a surviving duplicate.
    let mut seen: HashSet<&str> = HashSet::new();
    for c in survivors {
        if seen.insert(&c.canonical_key) {
            verdicts.push(GateVerdict::kept(c));
        } else {
            verdicts.push(GateVerdict::rejected(c, "duplicate"));
        }
    }

    verdicts
}

fn passes(
    c: &Candidate,
    st: &StationState,
    sig: &Signals,
    cfg: &StreamingConfig,
    recent: &HashSet<&str>,
) -> bool {
    reject_reason(c, st, sig, cfg, recent).is_none()
}

fn reject_reason(
    c: &Candidate,
    st: &StationState,
    sig: &Signals,
    cfg: &StreamingConfig,
    recent: &HashSet<&str>,
) -> Option<&'static str> {
    let id = c.video_id();
    if id.is_empty() {
        return Some("no id");
    }
    if id == st.seed_video_id {
        return Some("seed");
    }
    if recent.contains(id) {
        return Some("already heard");
    }
    if st.banned_track_ids.contains(id) {
        return Some("banned track");
    }
    if sig.is_disliked(id) {
        return Some("disliked");
    }
    if st.banned_artist_keys.contains(&c.artist_key) {
        return Some("banned artist");
    }
    if let Some(d) = c.duration_secs
        && cfg.duration_out_of_bounds(d)
    {
        return Some("bad duration");
    }
    if cfg.gate.enabled {
        let decision = musicgate::decide(&c.song.title, &c.song.artist, c.source, st.mode);
        let watch_exempt =
            c.source == CandidateSource::WatchPlaylist && !cfg.gate.gate_watch_playlist;
        let altered = musicgate::altered_version_reason(&c.song.title).is_some();
        if decision.action == GateAction::Reject && (!watch_exempt || altered) {
            return decision.reason;
        }
    }
    None
}

fn block_gimmicks(kept: &mut Vec<Candidate>, st: &StationState, cfg: &StreamingConfig) {
    if !gimmick_block_active(kept.len(), st, cfg) {
        return;
    }
    if kept
        .iter()
        .any(|c| musicgate::gimmick_reason(&c.song.title).is_none())
    {
        kept.retain(|c| musicgate::gimmick_reason(&c.song.title).is_none());
    }
}

fn gimmick_block_active(survivor_count: usize, st: &StationState, cfg: &StreamingConfig) -> bool {
    let profile = st.mode.profile(cfg);
    cfg.gate.enabled
        && (st.mode == StreamingMode::Focused || cfg.gate.block_altered_versions)
        && survivor_count >= profile.gate_min_pool
}

fn dedup_by_canonical(kept: &mut Vec<Candidate>) {
    kept.sort_by(|a, b| {
        b.source
            .provenance_weight()
            .total_cmp(&a.source.provenance_weight())
            .then(a.source_rank.cmp(&b.source_rank))
    });
    let mut seen: HashSet<String> = HashSet::new();
    kept.retain(|c| seen.insert(c.canonical_key.clone()));
}

fn raw_features(
    c: &Candidate,
    st: &StationState,
    sig: &Signals,
    cooc: &Cooc,
    cfg: &StreamingConfig,
    now: i64,
) -> RawFeatures {
    let profile = st.mode.profile(cfg);
    let id = c.video_id();
    let cooc_aff = cooc.affinity(id, &st.recent_track_ids);

    let mut transition = cooc.affinity(id, std::slice::from_ref(&st.seed_video_id));
    if c.artist_key == st.seed_artist_key {
        transition += 0.5;
    }

    let mut seed_affinity = sig.artist_weight(&c.artist_key);
    seed_affinity += st
        .session_artist_bias
        .get(&c.artist_key)
        .copied()
        .unwrap_or(0.0);
    if st.favorite_artist_keys.contains(&c.artist_key) {
        seed_affinity += 1.0;
    }
    if c.artist_key == st.seed_artist_key {
        seed_affinity += 0.5;
    }
    if st.temporary_familiarity_boost > 0.0
        && (st.favorite_artist_keys.contains(&c.artist_key)
            || sig.artist_weight(&c.artist_key) > 0.0)
    {
        seed_affinity += st.temporary_familiarity_boost;
    }

    let play_count = sig.play_count(id);
    let unfamiliarity = 1.0 / (1.0 + (1.0 + play_count as f32).ln());
    let days_since = match sig.last_played_at(id) {
        // Saturating subtraction prevents overflow on corrupt persisted timestamps.
        Some(t) => (now.saturating_sub(t).max(0) as f32) / SECS_PER_DAY,
        None => NEVER_PLAYED_DAYS,
    };
    let recency_of_play = recency_factor(days_since, cfg.recency_half_life_days);
    let novelty = (unfamiliarity * (1.0 - recency_of_play) + st.temporary_novelty_boost).max(0.0);

    let continuation = c.source.provenance_weight() * profile.source_mix.prior(c.source)
        / (1.0 + c.source_rank as f32);
    let completion = sig.completion_rate(id);
    let music_tier = musicgate::music_tier_score(&c.song.title, &c.song.artist);
    let version_penalty = version_penalty_for_mode(&c.song.title, profile.version_policy);
    let gate = if cfg.gate.enabled {
        musicgate::decide(&c.song.title, &c.song.artist, c.source, st.mode)
    } else {
        musicgate::MusicGateDecision {
            action: GateAction::Keep,
            reason: None,
            risk: 0.0,
            confidence: 0.0,
        }
    };
    let gate_risk = if gate.action == GateAction::Demote {
        gate.risk * gate.confidence.max(0.5)
    } else {
        0.0
    };

    RawFeatures {
        cooc: cooc_aff,
        seed_affinity,
        novelty,
        continuation,
        completion,
        music_tier,
        seed_bias: st.seed_bias.score(c),
        version_penalty,
        gate_risk,
        transition,
    }
}

fn version_penalty_for_mode(title: &str, policy: VersionPolicy) -> f32 {
    let penalty = canonical::version_penalty(title);
    match policy {
        VersionPolicy::StrictCanonical => (penalty * 1.35).min(1.0),
        VersionPolicy::Normal => penalty,
        VersionPolicy::AllowDeepCuts => {
            if musicgate::gimmick_reason(title).is_some() {
                penalty
            } else {
                penalty * 0.45
            }
        }
    }
}

fn recency_factor(days: f32, half_life_days: f32) -> f32 {
    if half_life_days <= 0.0 {
        1.0
    } else {
        0.5f32.powf(days / half_life_days)
    }
}

fn column(feats: &[RawFeatures], f: impl Fn(&RawFeatures) -> f32) -> Vec<f32> {
    feats.iter().map(f).collect()
}

/// Min-max normalize to [0, 1]; constant columns map to 0.5.
fn normalize(vals: &[f32]) -> Vec<f32> {
    let mut lo = f32::INFINITY;
    let mut hi = f32::NEG_INFINITY;
    for &v in vals {
        lo = lo.min(v);
        hi = hi.max(v);
    }
    let range = hi - lo;
    if range <= f32::EPSILON {
        return vec![0.5; vals.len()];
    }
    // Coalesce NaN to column min so total_cmp cannot sort a corrupt feature to the top.
    vals.iter()
        .map(|&v| (crate::util::finite_or_f32(v, lo) - lo) / range)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::Song;
    use crate::streaming::candidate::CandidateSource;

    fn cand(id: &str, title: &str, artist: &str, rank: usize) -> Candidate {
        Candidate::from_song(
            Song::remote(id, title, artist, "3:00"),
            CandidateSource::YtdlpStreaming,
            rank,
        )
    }

    fn station(seed: &str) -> StationState {
        StationState {
            mode: Default::default(),
            seed_video_id: seed.to_owned(),
            seed_artist_key: "seedartist".to_owned(),
            recent_track_ids: vec![seed.to_owned()],
            recent_artist_keys: Vec::new(),
            banned_track_ids: HashSet::new(),
            banned_artist_keys: HashSet::new(),
            seed_bias: crate::streaming::SeedBias::default(),
            favorite_artist_keys: HashSet::new(),
            session_artist_bias: std::collections::HashMap::new(),
            temporary_novelty_boost: 0.0,
            temporary_familiarity_boost: 0.0,
        }
    }

    #[test]
    fn hard_filters_drop_disqualified_candidates() {
        let cfg = StreamingConfig::default();
        let mut st = station("seed");
        st.banned_track_ids.insert("banned".to_owned());
        st.banned_artist_keys.insert("blocked".to_owned());
        let mut sig = Signals::default();
        sig.toggle_dislike("hated", "z", 0);

        let pool = vec![
            cand("seed", "Seed", "a", 0),
            cand("banned", "B", "a", 0),
            cand("hated", "H", "a", 0),
            cand("byblocked", "X", "Blocked", 0),
            cand("tiny", "Skit", "a", 0),
            cand("ok", "Good", "a", 0),
        ];
        let mut pool = pool;
        pool[4].duration_secs = Some(5);

        let scored = filter_and_score(pool, &st, &sig, &Cooc::default(), &cfg, 1000);
        let ids: Vec<&str> = scored.iter().map(Candidate::video_id).collect();
        assert_eq!(ids, vec!["ok"]);
    }

    #[test]
    fn never_played_is_more_novel_than_recently_overplayed() {
        let cfg = StreamingConfig::default();
        let st = station("seed");
        let mut sig = Signals::default();
        for _ in 0..20 {
            sig.record_play("stale", "a", 1.0, 1000);
        }
        let pool = vec![cand("fresh", "F", "a", 0), cand("stale", "S", "a", 0)];
        let scored = filter_and_score(pool, &st, &sig, &Cooc::default(), &cfg, 1000);
        let fresh = scored.iter().find(|c| c.video_id() == "fresh").unwrap();
        let stale = scored.iter().find(|c| c.video_id() == "stale").unwrap();
        assert!(fresh.novelty > stale.novelty);
    }

    #[test]
    fn more_like_seed_promotes_a_near_tie() {
        let cfg = StreamingConfig::default();
        let mut taste = crate::streaming::SessionTaste::default();
        assert_eq!(
            taste.apply(crate::streaming::TasteEdit::parse_seed("jazz").expect("term")),
            crate::streaming::TasteOutcome::Applied
        );
        let mut st = station("seed");
        st.seed_bias = crate::streaming::project_taste(&taste, &[]).seed_bias;
        let pool = vec![
            cand("hit", "Late Jazz Night", "Same Artist", 0),
            cand("miss", "Plain Rock Tune", "Same Artist", 0),
        ];
        let scored = filter_and_score(pool, &st, &Signals::default(), &Cooc::default(), &cfg, 0);
        let hit = scored.iter().find(|c| c.video_id() == "hit").unwrap();
        let miss = scored.iter().find(|c| c.video_id() == "miss").unwrap();
        assert!(
            hit.base_score > miss.base_score,
            "more-like jazz should lift the matching title ({hit} vs {miss})",
            hit = hit.base_score,
            miss = miss.base_score
        );
    }

    #[test]
    fn musicgate_disabled_keeps_non_music() {
        let mut cfg = StreamingConfig::default();
        cfg.gate.enabled = false;
        let st = station("seed");
        let pool = vec![cand("r", "Big Reaction Video", "Chan", 0)];
        let scored = filter_and_score(pool, &st, &Signals::default(), &Cooc::default(), &cfg, 0);
        assert_eq!(scored.len(), 1, "gate off → non-music passes");
    }

    #[test]
    fn gimmick_blocking_drops_nightcore_in_focused_mode() {
        let cfg = StreamingConfig::default();
        let mut st = station("seed");
        st.mode = StreamingMode::Focused;
        let mut pool = vec![cand("ng", "Song (Nightcore)", "A", 0)];
        pool.extend(
            (0..7).map(|i| cand(&format!("s{i}"), &format!("Track {i}"), &format!("B{i}"), 0)),
        );
        let scored = filter_and_score(pool, &st, &Signals::default(), &Cooc::default(), &cfg, 0);
        let ids: Vec<&str> = scored.iter().map(Candidate::video_id).collect();
        assert!(!ids.contains(&"ng"), "nightcore dropped in Focused mode");
        assert_eq!(ids.len(), 7);
    }

    #[test]
    fn classify_pool_labels_kept_and_rejected_with_reasons() {
        let cfg = StreamingConfig::default();
        let st = station("seed");
        let pool = vec![
            cand("seed", "Seed", "a", 0),
            cand("react", "Big Reaction Video", "Chan", 0),
            cand("ok", "Real Song", "Band", 0),
        ];
        let verdicts = classify_pool(&pool, &st, &Signals::default(), &cfg);
        let by_id = |id: &str| verdicts.iter().find(|v| v.video_id == id).unwrap();
        assert_eq!(
            verdicts.len(),
            pool.len(),
            "exactly one verdict per candidate"
        );
        assert!(!by_id("seed").kept);
        assert_eq!(by_id("seed").reason, "seed");
        assert!(!by_id("react").kept);
        assert_eq!(by_id("react").reason, "reaction video");
        assert!(by_id("ok").kept);
        assert_eq!(by_id("ok").reason, "kept");
    }

    #[test]
    fn classify_pool_flags_canonical_duplicates() {
        let cfg = StreamingConfig::default();
        let st = station("seed");
        let pool = vec![
            cand("a", "Hit Song", "Band", 0),
            cand("b", "Hit Song (Official Video)", "Band", 1),
        ];
        let verdicts = classify_pool(&pool, &st, &Signals::default(), &cfg);
        let kept: Vec<&str> = verdicts
            .iter()
            .filter(|v| v.kept)
            .map(|v| v.video_id.as_str())
            .collect();
        let dups: Vec<&str> = verdicts
            .iter()
            .filter(|v| v.reason == "duplicate")
            .map(|v| v.video_id.as_str())
            .collect();
        assert_eq!(kept, vec!["a"]);
        assert_eq!(dups, vec!["b"]);
    }

    #[test]
    fn altered_versions_demote_without_starving_discovery_pool() {
        let cfg = StreamingConfig::default();
        let mut st = station("seed");
        st.mode = StreamingMode::Discovery;
        let pool = vec![
            cand("ng1", "A (Nightcore)", "A", 0),
            cand("ng2", "B (Karaoke)", "B", 0),
        ];
        let scored = filter_and_score(pool, &st, &Signals::default(), &Cooc::default(), &cfg, 0);
        assert_eq!(scored.len(), 2, "Discovery demotes but does not starve");
    }
}
