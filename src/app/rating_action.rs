use std::sync::Arc;

use super::{App, Cmd, PersistCmd};
use crate::api::Song;
use crate::personal_state::Rating;

impl App {
    pub(in crate::app) fn toggle_song_favorite_rating(&mut self, song: &Song) -> Vec<Cmd> {
        let change = crate::rating::toggle_liked(
            Arc::make_mut(&mut self.library),
            Arc::make_mut(&mut self.signals),
            song,
            crate::signals::unix_now(),
        );
        self.persist_song_rating_change(change)
    }

    pub(in crate::app) fn ensure_song_liked_rating(&mut self, song: &Song) -> Vec<Cmd> {
        let change = crate::rating::set(
            Arc::make_mut(&mut self.library),
            Arc::make_mut(&mut self.signals),
            song,
            Rating::Liked,
            crate::signals::unix_now(),
        );
        self.persist_song_rating_change(change)
    }

    pub(in crate::app) fn neutralize_song_ratings(&mut self, songs: &[Song]) -> Vec<Cmd> {
        let now = crate::signals::unix_now();
        let mut changed = false;
        for song in songs {
            changed |= crate::rating::set(
                Arc::make_mut(&mut self.library),
                Arc::make_mut(&mut self.signals),
                song,
                Rating::Neutral,
                now,
            )
            .changed();
        }
        self.persist_any_song_rating_change(changed)
    }

    fn persist_song_rating_change(&mut self, change: crate::rating::RatingChange) -> Vec<Cmd> {
        self.persist_any_song_rating_change(change.changed())
    }

    fn persist_any_song_rating_change(&mut self, changed: bool) -> Vec<Cmd> {
        if changed {
            self.dirty = true;
            vec![Cmd::Persist(PersistCmd::Library)]
        } else {
            Vec::new()
        }
    }
}
