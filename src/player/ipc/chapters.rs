use crate::player::{Chapter, chapter_policy};

pub(super) fn parse_chapter_list(value: &serde_json::Value) -> Vec<Chapter> {
    let Some(entries) = value.as_array() else {
        return Vec::new();
    };
    let mut out: Vec<Chapter> = entries
        .iter()
        .filter_map(|entry| {
            let title = entry.get("title")?.as_str().unwrap_or_default();
            let start = entry.get("time")?.as_f64()?;
            (start.is_finite() && start >= 0.0).then_some(Chapter {
                title: title.to_owned(),
                start_secs: start,
            })
        })
        .collect();
    out.sort_by(|a, b| a.start_secs.total_cmp(&b.start_secs));
    out.dedup_by(|a, b| (a.start_secs - b.start_secs).abs() < chapter_policy::MIN_CHAPTER_SECS);
    out.truncate(chapter_policy::MAX_CHAPTERS);
    out
}

#[cfg(test)]
mod chapter_tests {
    use super::*;
    use serde_json::json;

    fn parse(json: serde_json::Value) -> Vec<Chapter> {
        parse_chapter_list(&json)
    }

    #[test]
    fn caps_and_dedups_noise_boundaries() {
        let mut entries = vec![
            json!({ "title": "a", "time": 10.0 }),
            json!({ "title": "b", "time": 10.4 }),
        ];
        for i in 0..10_000 {
            entries.push(json!({ "title": format!("c{i}"), "time": (i as f64 + 1.0) * 1000.0 }));
        }
        let chapters = parse(json!(entries));
        assert_eq!(chapters.len(), chapter_policy::MAX_CHAPTERS);
        assert_eq!(chapters[0].start_secs, 10.0);
        assert!(
            chapters
                .windows(2)
                .all(|w| w[0].start_secs < w[1].start_secs)
        );
    }
}
