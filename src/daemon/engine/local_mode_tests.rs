//! Dedicated-Local-mode daemon regressions kept separate from the size-pinned engine suite.

use super::*;

fn song(id: &str) -> Song {
    Song::remote(id, format!("title-{id}"), "artist", "3:00")
}

#[test]
fn session_snapshot_preserves_local_mode_queue() {
    let mut engine = tests::engine_with_queue(&["local-a", "local-b"]);
    engine.last_mode = LastMode::Local;
    engine.queue.next(false);
    engine.inactive_normal_queue = Some(Arc::new({
        let mut queue = Queue::default();
        queue.set(vec![song("normal")], 0);
        queue.snapshot()
    }));
    engine.inactive_radio_queue = Some(Arc::new({
        let mut queue = Queue::default();
        queue.set(vec![tests::radio_station("radio")], 0);
        queue.snapshot()
    }));

    let cache = engine.session_cache_snapshot();

    assert_eq!(cache.last_mode, LastMode::Local);
    assert_eq!(
        cache.local_queue.as_ref().map(|snapshot| snapshot.cursor),
        Some(1)
    );
    assert_eq!(
        cache
            .normal_queue
            .as_ref()
            .map(|snapshot| snapshot.songs.len()),
        Some(1)
    );
    assert_eq!(
        cache
            .radio_queue
            .as_ref()
            .map(|snapshot| snapshot.songs.len()),
        Some(1)
    );
}
