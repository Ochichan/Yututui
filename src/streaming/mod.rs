pub mod candidate;
mod canonical;
pub mod config;
mod cooccurrence;
pub(crate) mod musicgate;
pub mod pack;
mod rerank;
mod score;
pub mod taste;

use std::collections::HashMap;
use std::collections::HashSet;
use std::time::Duration;

use crate::api::Song;
use crate::library::Library;
use crate::queue::Queue;
use crate::signals::Signals;
use crate::streaming::musicgate::GateAction;

pub use candidate::{Candidate, CandidateSource};
pub use config::{CuratingMode, ModeProfile, StreamingConfig, StreamingMode};
pub use cooccurrence::Cooc;
pub use pack::PackedCand;
pub use score::{GateVerdict, classify_pool};
pub use taste::{
    SeedBias, SeedPolarity, SessionTaste, TasteCounts, TasteEdit, TasteError, TasteOutcome,
    TasteSnapshot, project_taste,
};

pub use crate::playback_policy::AutoplayRefill;
use crate::playback_policy::RefillSeedTrack;

pub fn plan_autoplay_refill(
    active: bool,
    refill_pending: bool,
    force: bool,
    remaining: usize,
    since_last: Option<Duration>,
    current: Option<&Song>,
) -> Option<AutoplayRefill> {
    let current = current.map(|song| RefillSeedTrack {
        title: &song.title,
        artist: &song.artist,
        video_id: &song.video_id,
        is_radio_station: song.is_radio_station(),
    });
    crate::playback_policy::plan_autoplay_refill(
        active,
        refill_pending,
        force,
        remaining,
        since_last,
        current,
    )
}

pub fn station_recent_context(
    queue: &Queue,
    library: &Library,
    profile: &ModeProfile,
) -> (Vec<String>, Vec<String>) {
    let mut recent_track_ids: Vec<String> = queue
        .ordered_iter()
        .filter(|song| !song.is_radio_station())
        .map(|song| song.video_id.clone())
        .collect();
    recent_track_ids.extend(
        library
            .history
            .iter()
            .filter(|s| !s.is_radio_station())
            .take(profile.history_block_horizon)
            .map(|s| s.video_id.clone()),
    );

    // Cooldown expects most-recent last; history is newest-first.
    let mut recent_artist_keys: Vec<String> = library
        .history
        .iter()
        .filter(|s| !s.is_radio_station())
        .take(crate::playback_policy::STREAMING_RECENT_ARTISTS)
        .map(|s| crate::signals::normalize_artist(&s.artist))
        .collect();
    recent_artist_keys.reverse();
    if let Some(cur) = queue.current()
        && !cur.is_radio_station()
    {
        push_artist_key(&mut recent_artist_keys, &cur.artist);
    }
    for song in queue
        .ordered_iter()
        .skip(queue.cursor_pos().saturating_add(1))
        .filter(|song| !song.is_radio_station())
        .take(8)
    {
        push_artist_key(&mut recent_artist_keys, &song.artist);
    }
    (recent_track_ids, recent_artist_keys)
}

fn push_artist_key(keys: &mut Vec<String>, artist: &str) {
    let key = crate::signals::normalize_artist(artist);
    if !key.is_empty() {
        keys.push(key);
    }
}

pub fn exclude_ids(
    streaming: &StreamingConfig,
    queue: &Queue,
    library: &Library,
    seed_video_id: &str,
) -> Vec<String> {
    let profile = streaming.mode.profile(streaming);
    let mut ids: HashSet<String> = queue
        .ordered_iter()
        .filter(|song| !song.is_radio_station())
        .map(|song| song.video_id.clone())
        .collect();
    ids.insert(seed_video_id.to_owned());
    let favorite_ids: HashSet<&str> = library
        .favorites
        .iter()
        .filter(|song| !song.is_radio_station())
        .map(|s| s.video_id.as_str())
        .collect();
    for (idx, song) in library
        .history
        .iter()
        .filter(|song| !song.is_radio_station())
        .enumerate()
    {
        let inside_horizon = idx < profile.history_block_horizon;
        let protected_old_favorite =
            profile.allow_old_liked_repeats && favorite_ids.contains(song.video_id.as_str());
        if inside_horizon || !protected_old_favorite {
            ids.insert(song.video_id.clone());
        }
    }
    ids.into_iter().collect()
}

#[derive(Debug, Clone)]
pub struct StationState {
    pub mode: StreamingMode,
    pub seed_video_id: String,
    pub seed_artist_key: String,
    pub recent_track_ids: Vec<String>,
    /// Most-recent last.
    pub recent_artist_keys: Vec<String>,
    pub banned_track_ids: HashSet<String>,
    pub banned_artist_keys: HashSet<String>,
    pub seed_bias: SeedBias,
    pub favorite_artist_keys: HashSet<String>,
    pub session_artist_bias: HashMap<String, f32>,
    pub temporary_novelty_boost: f32,
    pub temporary_familiarity_boost: f32,
}

pub fn plan_local(
    pool: Vec<Candidate>,
    st: &StationState,
    sig: &Signals,
    cooc: &Cooc,
    cfg: &StreamingConfig,
    n: usize,
    now: i64,
) -> Vec<Song> {
    let scored = score::filter_and_score(pool, st, sig, cooc, cfg, now);
    rerank::select(scored, st, cooc, cfg, n)
}

pub fn shortlist_for_ai(
    pool: Vec<Candidate>,
    st: &StationState,
    sig: &Signals,
    cooc: &Cooc,
    cfg: &StreamingConfig,
    k: usize,
    now: i64,
) -> Vec<Candidate> {
    let scored = score::filter_and_score(pool, st, sig, cooc, cfg, now);
    rerank::mmr_topk(scored, st, cooc, cfg, k)
}

pub fn merge_ai_picks(
    ids: &[String],
    shortlist: &[Song],
    local_pick: &[Song],
    n: usize,
) -> Vec<Song> {
    let valid: HashMap<&str, &Song> = shortlist.iter().map(|s| (s.video_id.as_str(), s)).collect();
    let mut out: Vec<Song> = Vec::new();
    let mut taken: HashSet<String> = HashSet::new();
    for id in ids {
        if out.len() >= n {
            break;
        }
        if let Some(&song) = valid.get(id.as_str())
            && taken.insert(song.video_id.clone())
        {
            out.push(song.clone());
        }
    }
    for song in local_pick {
        if out.len() >= n {
            break;
        }
        if taken.insert(song.video_id.clone()) {
            out.push(song.clone());
        }
    }
    out
}

pub fn merge_ai_picks_with_confidence(
    ids: &[String],
    shortlist: &[Song],
    local_pick: &[Song],
    n: usize,
    conf: Option<f32>,
) -> Vec<Song> {
    let ai_slots = ai_slots_for_confidence(n, conf);
    let ai_first = merge_ai_picks(ids, shortlist, local_pick, ai_slots);
    if ai_first.len() >= n {
        return ai_first;
    }
    let ai_ids: Vec<String> = ai_first.iter().map(|s| s.video_id.clone()).collect();
    merge_ai_picks(&ai_ids, shortlist, local_pick, n)
}

pub fn ai_slots_for_confidence(n: usize, conf: Option<f32>) -> usize {
    match conf {
        Some(c) if c < 0.45 => n.div_ceil(3),
        Some(c) if c < 0.75 => n.div_ceil(2),
        _ => n,
    }
}

pub fn sanitize_final_picks(
    picks: Vec<Song>,
    fallback: &[Song],
    mode: StreamingMode,
    cfg: &StreamingConfig,
    taste: &SessionTaste,
) -> Vec<Song> {
    let target = picks.len();
    let mut out = Vec::with_capacity(target);
    let mut taken: HashSet<String> = HashSet::new();
    for song in picks.iter().chain(fallback.iter()) {
        if out.len() >= target {
            break;
        }
        if taken.contains(&song.video_id) || reject_final_song(song, mode, cfg, taste) {
            continue;
        }
        taken.insert(song.video_id.clone());
        out.push(song.clone());
    }
    out
}

fn reject_final_song(
    song: &Song,
    mode: StreamingMode,
    cfg: &StreamingConfig,
    taste: &SessionTaste,
) -> bool {
    if taste.rejects_song(song) {
        return true;
    }
    if let Some(duration) = candidate::parse_duration_secs(&song.duration)
        && cfg.duration_out_of_bounds(duration)
    {
        return true;
    }
    if !cfg.gate.enabled {
        return false;
    }
    let decision = musicgate::decide(
        &song.title,
        &song.artist,
        CandidateSource::YtdlpStreaming,
        mode,
    );
    if decision.action == GateAction::Reject {
        return true;
    }
    mode == StreamingMode::Focused && musicgate::gimmick_reason(&song.title).is_some()
}

pub fn final_preflight_needed(
    picks: &[Song],
    fallback: &[Song],
    mode: StreamingMode,
    cfg: &StreamingConfig,
) -> bool {
    picks
        .iter()
        .chain(fallback.iter())
        .any(|song| needs_metadata_preflight(song, mode, cfg))
}

pub fn needs_metadata_preflight(song: &Song, mode: StreamingMode, cfg: &StreamingConfig) -> bool {
    if !cfg.gate.enabled || song.youtube_id().is_none() || song.is_local() {
        return false;
    }
    let decision = musicgate::decide(
        &song.title,
        &song.artist,
        CandidateSource::YtdlpStreaming,
        mode,
    );
    if decision.action != GateAction::Keep {
        return true;
    }
    if mode == StreamingMode::Focused && musicgate::gimmick_reason(&song.title).is_some() {
        return true;
    }
    let risk = musicgate::non_music_risk_score(&song.title, &song.artist);
    let music_tier = musicgate::music_tier_score(&song.title, &song.artist);
    let duration_unknown = candidate::parse_duration_secs(&song.duration).is_none();
    risk >= 0.35 || (duration_unknown && music_tier <= 0.0 && risk >= 0.15)
}

pub fn should_call_ai(
    shortlist: &[Candidate],
    skip_streak: usize,
    cfg: &config::StreamingConfig,
) -> bool {
    if shortlist.len() < 2 {
        return false;
    }
    let profile = cfg.mode.profile(cfg);
    if !cfg.ai.smart_gate || profile.ai_always_call || skip_streak >= 1 {
        return true;
    }
    if cfg.ai.ambiguity_gap >= 0.0 && source_entropy(shortlist) < 0.65 {
        return true;
    }
    match top_two_base_score_gap(shortlist) {
        Some(gap) => gap < cfg.ai.ambiguity_gap,
        None => false,
    }
}

pub struct AiCacheKeyParts<'a> {
    pub seed_artist: &'a str,
    pub mode: StreamingMode,
    pub recent_ids: &'a [String],
    pub candidate_ids: &'a [String],
    pub station_query: &'a str,
    pub avoid_artist_keys: &'a [String],
    pub recovery_line: Option<&'a str>,
    pub skip_streak: usize,
    pub profile_version: u32,
    pub prompt_recipe_hash: u64,
    pub taste_epoch: u64,
}

pub fn ai_cache_key(parts: AiCacheKeyParts<'_>) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    parts.seed_artist.hash(&mut h);
    parts.mode.hash(&mut h);
    parts.recent_ids.hash(&mut h);
    parts.station_query.hash(&mut h);
    parts.avoid_artist_keys.hash(&mut h);
    parts.recovery_line.hash(&mut h);
    parts.skip_streak.hash(&mut h);
    parts.profile_version.hash(&mut h);
    parts.prompt_recipe_hash.hash(&mut h);
    parts.taste_epoch.hash(&mut h);
    let mut sorted: Vec<&String> = parts.candidate_ids.iter().collect();
    sorted.sort();
    sorted.hash(&mut h);
    h.finish()
}

pub fn ai_recipe_hash(recipe: config::AiSlotRecipe) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    recipe.familiar_min.hash(&mut h);
    recipe.bridge_min.hash(&mut h);
    recipe.discovery_min.hash(&mut h);
    recipe.familiar_max.hash(&mut h);
    recipe.discovery_max.hash(&mut h);
    recipe.max_same_artist.hash(&mut h);
    h.finish()
}

pub fn ai_roles_match_recipe(
    roles: &[Option<String>],
    mode: StreamingMode,
    cfg: &StreamingConfig,
) -> bool {
    if roles.is_empty() {
        return false;
    }
    let recipe = mode.profile(cfg).ai_recipe;
    let required = recipe.familiar_min + recipe.bridge_min + recipe.discovery_min;
    if roles.len() < required {
        return true;
    }
    let familiar = roles
        .iter()
        .filter(|r| matches!(r.as_deref(), Some("core" | "stabilizer")))
        .count();
    let bridge = roles
        .iter()
        .filter(|r| matches!(r.as_deref(), Some("bridge" | "adjacent")))
        .count();
    let discovery = roles
        .iter()
        .filter(|r| matches!(r.as_deref(), Some("discovery")))
        .count();
    familiar >= recipe.familiar_min.min(roles.len())
        && bridge >= recipe.bridge_min.min(roles.len())
        && discovery >= recipe.discovery_min.min(roles.len())
        && familiar <= recipe.familiar_max.max(recipe.familiar_min)
        && discovery <= recipe.discovery_max.max(recipe.discovery_min)
}

fn top_two_base_score_gap(cands: &[Candidate]) -> Option<f32> {
    let (mut top, mut second) = (f32::MIN, f32::MIN);
    let mut seen = 0usize;
    for c in cands {
        seen += 1;
        if c.base_score > top {
            second = top;
            top = c.base_score;
        } else if c.base_score > second {
            second = c.base_score;
        }
    }
    (seen >= 2).then_some(top - second)
}

fn source_entropy(cands: &[Candidate]) -> f32 {
    if cands.is_empty() {
        return 0.0;
    }
    let mut counts: HashMap<CandidateSource, usize> = HashMap::new();
    for c in cands {
        *counts.entry(c.source).or_default() += 1;
    }
    if counts.len() <= 1 {
        return 0.0;
    }
    let n = cands.len() as f32;
    let h = counts
        .values()
        .map(|&count| {
            let p = count as f32 / n;
            -p * p.ln()
        })
        .sum::<f32>();
    h / (counts.len() as f32).ln()
}

/// `source_rank` is per-source list position, not interleaved order.
pub fn pool_from_tagged(tagged: Vec<(Song, CandidateSource)>) -> Vec<Candidate> {
    let mut ranks: HashMap<CandidateSource, usize> = HashMap::new();
    tagged
        .into_iter()
        .map(|(song, source)| {
            let rank = ranks.entry(source).or_insert(0);
            let cand = Candidate::from_song(song, source, *rank);
            *rank += 1;
            cand
        })
        .collect()
}

#[cfg(test)]
pub fn pool_from_songs(songs: Vec<Song>, source: CandidateSource) -> Vec<Candidate> {
    songs
        .into_iter()
        .enumerate()
        .map(|(rank, song)| Candidate::from_song(song, source, rank))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(id: &str, artist: &str) -> Song {
        Song::remote(id, format!("t-{id}"), artist, "3:00")
    }

    fn station(seed: &str) -> StationState {
        StationState {
            mode: StreamingMode::Balanced,
            seed_video_id: seed.to_owned(),
            seed_artist_key: "seed artist".to_owned(),
            recent_track_ids: vec![seed.to_owned()],
            recent_artist_keys: Vec::new(),
            banned_track_ids: HashSet::new(),
            banned_artist_keys: HashSet::new(),
            seed_bias: SeedBias::default(),
            favorite_artist_keys: HashSet::new(),
            session_artist_bias: HashMap::new(),
            temporary_novelty_boost: 0.0,
            temporary_familiarity_boost: 0.0,
        }
    }

    #[test]
    fn plan_local_on_empty_pool_is_empty() {
        let picks = plan_local(
            Vec::new(),
            &station("seed"),
            &Signals::default(),
            &Cooc::default(),
            &StreamingConfig::default(),
            5,
            0,
        );
        assert!(picks.is_empty());
    }

    #[test]
    fn sanitize_final_picks_drops_a_banned_pick_that_reached_admission() {
        let banned = song("blocked", "x");
        let ok = song("ok", "y");
        let mut taste = SessionTaste::default();
        assert_eq!(
            taste.apply(TasteEdit::ban_track(&banned).expect("id")),
            TasteOutcome::Applied
        );
        let out = sanitize_final_picks(
            vec![banned.clone(), ok.clone()],
            &[],
            StreamingMode::Balanced,
            &StreamingConfig::default(),
            &taste,
        );
        let ids: Vec<&str> = out.iter().map(|s| s.video_id.as_str()).collect();
        assert_eq!(ids, vec!["ok"]);
        let empty = sanitize_final_picks(
            vec![banned],
            &[],
            StreamingMode::Balanced,
            &StreamingConfig::default(),
            &taste,
        );
        assert!(empty.is_empty());
    }

    #[test]
    fn final_preflight_needed_only_for_risky_public_candidates() {
        let cfg = StreamingConfig::default();
        let official = Song::remote(
            "official",
            "Artist - Song (Official Audio)",
            "Artist - Topic",
            "3:10",
        );
        assert!(!final_preflight_needed(
            std::slice::from_ref(&official),
            &[],
            StreamingMode::Balanced,
            &cfg
        ));

        let review = Song::remote(
            "review",
            "Artist Song review and analysis",
            "Review Channel",
            "3:10",
        );
        assert!(final_preflight_needed(
            std::slice::from_ref(&review),
            &[],
            StreamingMode::Balanced,
            &cfg
        ));
    }
}
