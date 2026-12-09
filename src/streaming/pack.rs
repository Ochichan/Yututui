use std::collections::HashSet;
use std::hash::{Hash, Hasher};

use crate::streaming::candidate::Candidate;

#[derive(Debug, Clone)]
pub struct PackedCand {
    pub cid: String,
    pub video_id: String,
}

pub fn build_cands_block(shortlist: &[Candidate], seed: &str) -> (String, Vec<PackedCand>) {
    let order = interleaved_order(shortlist, seed);

    let mut taken: HashSet<String> = HashSet::new();
    let mut map: Vec<PackedCand> = Vec::with_capacity(shortlist.len());
    let mut s = String::from("CANDS\n");
    for &i in &order {
        let c = &shortlist[i];
        let cid = unique_cid(c.video_id(), &mut taken);
        let f = &c.features;
        s.push_str(&format!(
            "{cid}|a={artist}|t={title}|src={src}|co={co}|tr={tr}|u={u}|nov={nov}|cont={cont}|comp={comp}|m={m}|ver={ver}\n",
            artist = clean(&c.song.artist, 40),
            title = clean(&c.song.title, 60),
            src = source_tag(c.source),
            co = pct(f.cooc),
            tr = pct(f.transition),
            u = pct(f.seed_affinity),
            nov = pct(f.novelty),
            cont = pct(f.continuation),
            comp = pct(f.completion),
            m = pct(f.music_tier),
            ver = version_label(&c.song.title),
        ));
        map.push(PackedCand {
            cid,
            video_id: c.video_id().to_owned(),
        });
    }
    (s, map)
}

/// Interleaves score thirds shuffled by seed hash to avoid LLM position bias.
fn interleaved_order(shortlist: &[Candidate], seed: &str) -> Vec<usize> {
    let n = shortlist.len();
    if n == 0 {
        return Vec::new();
    }
    let mut by_score: Vec<usize> = (0..n).collect();
    by_score.sort_by(|&a, &b| shortlist[b].base_score.total_cmp(&shortlist[a].base_score));

    let chunk = n.div_ceil(3).max(1);
    let buckets: Vec<Vec<usize>> = by_score
        .chunks(chunk)
        .map(|c| {
            let mut v = c.to_vec();
            v.sort_by_key(|&i| hash64(&format!("{seed}|{}", shortlist[i].video_id())));
            v
        })
        .collect();

    let mut order = Vec::with_capacity(n);
    let mut cursor = vec![0usize; buckets.len()];
    while order.len() < n {
        for (bi, b) in buckets.iter().enumerate() {
            if let Some(&idx) = b.get(cursor[bi]) {
                order.push(idx);
                cursor[bi] += 1;
            }
        }
    }
    order
}

/// Opaque base36 id (not rank or video_id) so the reranker cannot infer order.
fn unique_cid(video_id: &str, taken: &mut HashSet<String>) -> String {
    for k in 0..64 {
        let key = if k == 0 {
            video_id.to_owned()
        } else {
            format!("{video_id}#{k}")
        };
        let cid = base36(hash64(&key), 3);
        if taken.insert(cid.clone()) {
            return cid;
        }
    }
    let cid = base36(hash64(video_id), 6);
    taken.insert(cid.clone());
    cid
}

fn hash64(s: &str) -> u64 {
    // DefaultHasher::new() uses fixed keys for cross-run determinism.
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}

fn base36(mut n: u64, len: usize) -> String {
    const ALPH: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut out = vec![b'0'; len];
    for slot in out.iter_mut().rev() {
        *slot = ALPH[(n % 36) as usize];
        n /= 36;
    }
    String::from_utf8(out).unwrap_or_default()
}

fn pct(x: f32) -> i32 {
    (x.clamp(0.0, 1.0) * 100.0).round() as i32
}

fn clean(s: &str, max: usize) -> String {
    s.chars()
        .take(max)
        .collect::<String>()
        .replace(['|', '\n', '\r'], " ")
        .trim()
        .to_owned()
}

fn source_tag(src: crate::streaming::candidate::CandidateSource) -> &'static str {
    use crate::streaming::candidate::CandidateSource as S;
    match src {
        S::WatchPlaylist => "ytm_continuation",
        S::ArtistTop => "artist_top",
        S::MoodPlaylist => "mood",
        S::LikedNeighbor => "liked",
        S::HistoryCooc => "cooc",
        S::YtdlpStreaming => "search",
    }
}

fn version_label(title: &str) -> &'static str {
    let t = title.to_lowercase();
    if t.contains("live") {
        "live"
    } else if t.contains("acoustic") {
        "acoustic"
    } else if t.contains("remix") {
        "remix"
    } else if t.contains("cover") {
        "cover"
    } else if t.contains("instrumental") {
        "instrumental"
    } else {
        "song"
    }
}
