//! List scroll state: wheel moves viewport independently of selection; selection moves nudge viewport by scrolloff.

use std::cell::Cell;

pub const SCROLLOFF: usize = 2;

/// Uses `Cell` because render holds `&App` while updating viewport and offset.
#[derive(Debug, Default)]
pub struct ScrollState {
    offset: Cell<usize>,
    prev_sel: Cell<usize>,
    viewport: Cell<u16>,
    follow_tail: Cell<bool>,
}

impl ScrollState {
    pub fn reset(&self) {
        self.offset.set(0);
        self.prev_sel.set(0);
        self.follow_tail.set(false);
    }

    pub fn scroll_to_end(&self) {
        self.follow_tail.set(true);
    }

    pub fn wheel(&self, up: bool, delta: usize, len: usize) {
        let viewport = self.viewport.get() as usize;
        if viewport == 0 {
            return;
        }
        let max = len.saturating_sub(viewport);
        let cur = self.offset.get();
        let next = if up {
            cur.saturating_sub(delta)
        } else {
            cur.saturating_add(delta).min(max)
        };
        self.follow_tail.set(false);
        self.offset.set(next);
    }

    pub fn set_offset(&self, offset: usize, len: usize) {
        let viewport = self.viewport.get() as usize;
        if viewport == 0 {
            return;
        }
        self.follow_tail.set(false);
        self.offset.set(offset.min(len.saturating_sub(viewport)));
    }

    pub fn offset(&self) -> usize {
        self.offset.get()
    }

    pub fn viewport(&self) -> usize {
        self.viewport.get() as usize
    }

    pub fn resolve(&self, selected: usize, viewport: u16, len: usize, scrolloff: usize) -> usize {
        self.viewport.set(viewport);
        let viewport = viewport as usize;
        let max = len.saturating_sub(viewport);
        let mut off = self.offset.get().min(max);
        if selected != self.prev_sel.get() {
            off = scroll_to_cursor(off, selected, viewport, len, scrolloff);
        }
        self.offset.set(off);
        self.prev_sel.set(selected);
        off
    }

    pub fn view(&self, viewport: u16, len: usize) -> usize {
        self.viewport.set(viewport);
        let max = len.saturating_sub(viewport as usize);
        let off = self.offset.get().min(max);
        self.offset.set(off);
        off
    }

    pub fn view_tail(&self, viewport: u16, len: usize) -> usize {
        let first_render = self.viewport.get() == 0;
        self.viewport.set(viewport);
        let max = len.saturating_sub(viewport as usize);
        let follow_tail = self.follow_tail.get();
        self.follow_tail.set(false);
        let off = if first_render || follow_tail {
            max
        } else {
            self.offset.get().min(max)
        };
        self.offset.set(off);
        off
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScrollbarThumb {
    pub start: u16,
    pub len: u16,
}

pub fn scrollbar_thumb(
    content_len: usize,
    viewport: usize,
    track_len: u16,
    position: usize,
) -> Option<ScrollbarThumb> {
    if content_len <= viewport || track_len == 0 {
        return None;
    }
    let track = track_len as usize;
    let max_offset = content_len - viewport;
    let thumb_len = viewport
        .saturating_mul(track)
        .div_ceil(content_len)
        .clamp(1, track);
    let travel = track.saturating_sub(thumb_len);
    let pos = position.min(max_offset);
    let start = pos.saturating_mul(track) / content_len;
    Some(ScrollbarThumb {
        start: start.min(travel) as u16,
        len: thumb_len as u16,
    })
}

/// `grab` is the pointer's row offset inside the thumb so mid-thumb drags do not jump.
pub fn offset_from_scrollbar_row(
    row: u16,
    grab: u16,
    content_len: usize,
    viewport: usize,
    track_len: u16,
) -> usize {
    let Some(thumb) = scrollbar_thumb(content_len, viewport, track_len, 0) else {
        return 0;
    };
    let track = track_len as usize;
    let max_offset = content_len - viewport;
    let thumb_len = thumb.len as usize;
    let travel = track.saturating_sub(thumb_len);
    if travel == 0 {
        return 0;
    }
    let grab = (grab as usize).min(thumb_len.saturating_sub(1));
    let row = (row as usize).min(track.saturating_sub(1));
    let thumb_start = row.saturating_sub(grab).min(travel);
    if thumb_start == travel {
        return max_offset;
    }
    (thumb_start.saturating_mul(content_len) + track / 2)
        .checked_div(track)
        .unwrap_or(0)
        .min(max_offset)
}

pub fn scroll_to_cursor(
    offset: usize,
    cursor: usize,
    viewport: usize,
    len: usize,
    scrolloff: usize,
) -> usize {
    if viewport == 0 {
        return 0;
    }
    let max = len.saturating_sub(viewport);
    // Cap padding to half the viewport so top and bottom limits cannot cross.
    let pad = scrolloff.min(viewport.saturating_sub(1) / 2);
    let top_limit = cursor.saturating_sub(pad);
    let bot_limit = (cursor + pad + 1).saturating_sub(viewport);
    let hi = top_limit.max(bot_limit);
    offset.clamp(bot_limit, hi).min(max)
}
