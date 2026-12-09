use std::collections::HashMap;
use std::collections::VecDeque;

use crate::streaming::config::CoocConfig;

#[derive(Debug, Default)]
pub struct Cooc {
    edges: HashMap<String, HashMap<String, f32>>,
}

impl Cooc {
    /// Requires the raw play log with repeats; deduplicating destroys repeat-play SPPMI affinity.
    pub fn build(play_log: &VecDeque<(String, i64)>, cfg: &CoocConfig) -> Self {
        let gap = cfg.session_gap_min.max(0).saturating_mul(60);
        let window = cfg.window.max(1);

        let mut co: HashMap<String, HashMap<String, f32>> = HashMap::new();
        let add = |co: &mut HashMap<String, HashMap<String, f32>>, a: &str, b: &str, w: f32| {
            *co.entry(a.to_owned())
                .or_default()
                .entry(b.to_owned())
                .or_insert(0.0) += w;
        };

        let events: Vec<&(String, i64)> = play_log.iter().collect();
        let mut start = 0usize;
        while start < events.len() {
            let mut end = start + 1;
            while end < events.len()
                && end - start < cfg.session_max.max(1)
                && events[end].1.saturating_sub(events[end - 1].1) <= gap
            {
                end += 1;
            }
            let session = &events[start..end];
            for i in 0..session.len() {
                let a = session[i].0.as_str();
                for (off, ev) in session.iter().enumerate().skip(i + 1).take(window) {
                    let b = ev.0.as_str();
                    if a == b {
                        continue;
                    }
                    let dist = (off - i) as f32;
                    let w = 1.0 / dist;
                    add(&mut co, a, b, w);
                    add(&mut co, b, a, w * cfg.reverse.max(0.0));
                }
            }
            start = end;
        }

        Self::from_counts(co, cfg.sppmi_k.max(1.0))
    }

    fn from_counts(co: HashMap<String, HashMap<String, f32>>, k: f32) -> Self {
        let mut total = 0.0f32;
        let mut rowsum: HashMap<&str, f32> = HashMap::new();
        let mut colsum: HashMap<&str, f32> = HashMap::new();
        for (a, row) in &co {
            for (b, &w) in row {
                total += w;
                *rowsum.entry(a.as_str()).or_insert(0.0) += w;
                *colsum.entry(b.as_str()).or_insert(0.0) += w;
            }
        }
        let shift = k.ln();
        let mut edges: HashMap<String, HashMap<String, f32>> = HashMap::new();
        if total > 0.0 {
            for (a, row) in &co {
                for (b, &w) in row {
                    let (ra, cb) = (rowsum[a.as_str()], colsum[b.as_str()]);
                    if ra <= 0.0 || cb <= 0.0 {
                        continue;
                    }
                    let pmi = (w * total / (ra * cb)).ln();
                    let sppmi = (pmi - shift).max(0.0);
                    if sppmi > 0.0 {
                        edges.entry(a.clone()).or_default().insert(b.clone(), sppmi);
                    }
                }
            }
        }
        Cooc { edges }
    }

    pub fn weight(&self, a: &str, b: &str) -> f32 {
        self.edges
            .get(a)
            .and_then(|m| m.get(b))
            .copied()
            .unwrap_or(0.0)
    }

    pub fn affinity(&self, id: &str, context: &[String]) -> f32 {
        context
            .iter()
            .map(|c| self.weight(c, id))
            .fold(0.0, f32::max)
    }

    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.edges.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn log(events: &[(&str, i64)]) -> VecDeque<(String, i64)> {
        events.iter().map(|(v, t)| ((*v).to_owned(), *t)).collect()
    }

    #[test]
    fn affinity_takes_the_strongest_context_edge() {
        let cfg = CoocConfig::default();
        let pl = log(&[("seed", 0), ("target", 10), ("seed", 100), ("target", 110)]);
        let c = Cooc::build(&pl, &cfg);
        let direct = c.weight("seed", "target");
        assert!(direct > 0.0);
        assert_eq!(
            c.affinity("target", &["seed".to_owned(), "other".to_owned()]),
            direct
        );
    }
}
