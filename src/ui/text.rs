use std::borrow::Cow;

use unicode_segmentation::UnicodeSegmentation;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

const SPACES_POOL: &str = "                                                                                                                                                                                                                                                                ";

pub fn spaces(n: usize) -> Cow<'static, str> {
    if n <= SPACES_POOL.len() {
        Cow::Borrowed(&SPACES_POOL[..n])
    } else {
        Cow::Owned(" ".repeat(n))
    }
}

pub fn truncate_str_to_width(s: &str, max: usize) -> (&str, usize) {
    if s.is_ascii() {
        let mut w = 0usize;
        let mut end = 0usize;
        for (idx, b) in s.bytes().enumerate() {
            let cw = usize::from((0x20..0x7f).contains(&b));
            if w + cw > max {
                return (&s[..end], w);
            }
            w += cw;
            end = idx + 1;
        }
        return (s, w);
    }
    let mut w = 0usize;
    let mut end = 0usize;
    for (idx, g) in s.grapheme_indices(true) {
        let gw = UnicodeWidthStr::width(g);
        if w + gw > max {
            return (&s[..end], w);
        }
        w += gw;
        end = idx + g.len();
    }
    (s, w)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditableWindow {
    pub before: String,
    pub after: String,
}

/// `width` includes 1 cell for the caret; fills left/right alternately without splitting graphemes.
pub fn editable_window_slices(value: &str, cursor: usize, width: usize) -> (&str, &str) {
    let text_width = width.saturating_sub(1);
    if text_width == 0 {
        return ("", "");
    }

    let cursor = previous_grapheme_boundary(value, cursor.min(value.len()));
    if UnicodeWidthStr::width(value) <= text_width {
        return (&value[..cursor], &value[cursor..]);
    }

    let before_str = &value[..cursor];
    let after_str = &value[cursor..];
    let mut before_iter = before_str.grapheme_indices(true).rev().peekable();
    let mut after_iter = after_str.grapheme_indices(true).peekable();
    let mut left_byte = cursor;
    let mut right_byte = 0usize;
    let mut left_width = 0usize;
    let mut right_width = 0usize;
    let mut left_blocked = false;
    let mut right_blocked = false;

    while left_width + right_width < text_width && !(left_blocked && right_blocked) {
        let prefer_left = left_width <= right_width;
        let mut added = false;
        for use_left in [prefer_left, !prefer_left] {
            if use_left {
                if left_blocked {
                    continue;
                }
                let Some(&(idx, g)) = before_iter.peek() else {
                    continue;
                };
                let candidate_width = UnicodeWidthStr::width(g);
                if left_width + right_width + candidate_width <= text_width {
                    before_iter.next();
                    left_byte = idx;
                    left_width += candidate_width;
                    added = true;
                    break;
                }
                left_blocked = true;
            } else {
                if right_blocked {
                    continue;
                }
                let Some(&(idx, g)) = after_iter.peek() else {
                    continue;
                };
                let candidate_width = UnicodeWidthStr::width(g);
                if left_width + right_width + candidate_width <= text_width {
                    after_iter.next();
                    right_byte = idx + g.len();
                    right_width += candidate_width;
                    added = true;
                    break;
                }
                right_blocked = true;
            }
        }
        if !added
            && (left_blocked || before_iter.peek().is_none())
            && (right_blocked || after_iter.peek().is_none())
        {
            break;
        }
    }

    (&before_str[left_byte..], &after_str[..right_byte])
}

/// Keep the graphemes nearest `cursor` visible inside a one-line editor.
///
/// `width` includes the caret's one terminal cell. When the full value does not fit, cells are
/// filled alternately to the left and right of the caret, then naturally backfilled from the side
/// that still has room. This makes the caret visible without keeping another scroll offset and
/// never slices a wide or multi-scalar grapheme.
pub fn editable_window(value: &str, cursor: usize, width: usize) -> EditableWindow {
    let (before, after) = editable_window_slices(value, cursor, width);
    EditableWindow {
        before: before.to_owned(),
        after: after.to_owned(),
    }
}

pub fn masked_editable_window(value: &str, cursor: usize, width: usize) -> EditableWindow {
    let cursor = previous_grapheme_boundary(value, cursor.min(value.len()));
    let before_count = value[..cursor].graphemes(true).count();
    let grapheme_count = value.graphemes(true).count();
    let masked = "•".repeat(grapheme_count);
    editable_window(&masked, "•".repeat(before_count).len(), width)
}

pub fn editable_value(
    value: &str,
    cursor: usize,
    width: usize,
    caret: char,
    masked: bool,
) -> String {
    let window = if masked {
        masked_editable_window(value, cursor, width)
    } else {
        editable_window(value, cursor, width)
    };
    format!("{}{caret}{}", window.before, window.after)
}

fn previous_grapheme_boundary(value: &str, cursor: usize) -> usize {
    if cursor == value.len() {
        return cursor;
    }
    value
        .grapheme_indices(true)
        .map(|(index, _)| index)
        .take_while(|&index| index <= cursor)
        .last()
        .unwrap_or(0)
}

pub struct StackStr<const N: usize> {
    buf: [u8; N],
    len: usize,
}

impl<const N: usize> StackStr<N> {
    pub const fn new() -> Self {
        Self {
            buf: [0; N],
            len: 0,
        }
    }

    pub fn as_str(&self) -> &str {
        std::str::from_utf8(&self.buf[..self.len]).unwrap_or("")
    }

    pub const fn len(&self) -> usize {
        self.len
    }

    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn clear(&mut self) {
        self.len = 0;
    }

    pub fn push_str(&mut self, s: &str) {
        let bytes = s.as_bytes();
        if self.len + bytes.len() <= N {
            self.buf[self.len..self.len + bytes.len()].copy_from_slice(bytes);
            self.len += bytes.len();
        }
    }
}

impl<const N: usize> Default for StackStr<N> {
    fn default() -> Self {
        Self::new()
    }
}

impl<const N: usize> std::fmt::Write for StackStr<N> {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        let bytes = s.as_bytes();
        let avail = N.saturating_sub(self.len);
        if bytes.len() <= avail {
            self.buf[self.len..self.len + bytes.len()].copy_from_slice(bytes);
            self.len += bytes.len();
            Ok(())
        } else {
            let mut take = avail;
            while take > 0 && !s.is_char_boundary(take) {
                take -= 1;
            }
            self.buf[self.len..self.len + take].copy_from_slice(&bytes[..take]);
            self.len += take;
            Ok(())
        }
    }
}

const PRINTABLE_ASCII: &str = " !\"#$%&'()*+,-./0123456789:;<=>?@ABCDEFGHIJKLMNOPQRSTUVWXYZ[\\]^_`abcdefghijklmnopqrstuvwxyz{|}~";

#[inline]
fn grapheme_cell_width(grapheme: &str) -> u16 {
    if grapheme.len() == 1 {
        1
    } else {
        let base = UnicodeWidthStr::width(grapheme) as u16;
        let marks = grapheme
            .chars()
            .filter(|&c| matches!(c, '\u{FF9E}' | '\u{FF9F}'))
            .count() as u16;
        base.saturating_add(marks)
    }
}

#[inline]
pub(crate) const fn paragraph_line_offset(
    line_width: u16,
    area_width: u16,
    alignment: ratatui::layout::Alignment,
) -> u16 {
    match alignment {
        ratatui::layout::Alignment::Center => (area_width / 2).saturating_sub(line_width / 2),
        ratatui::layout::Alignment::Right => area_width.saturating_sub(line_width),
        ratatui::layout::Alignment::Left => 0,
    }
}

pub(crate) fn paragraph_truncated_width<'a>(
    segments: impl IntoIterator<Item = &'a str>,
    max_width: u16,
) -> u16 {
    let mut used = 0u16;
    for text in segments {
        if text.is_ascii() {
            for b in text.bytes() {
                if b.is_ascii_control() {
                    continue;
                }
                if used >= max_width {
                    return used;
                }
                used += 1;
            }
        } else {
            for grapheme in text.graphemes(true) {
                if grapheme.contains(char::is_control) {
                    continue;
                }
                let w = grapheme_cell_width(grapheme);
                if w == 0 {
                    continue;
                }
                if used.saturating_add(w) > max_width {
                    return used;
                }
                used = used.saturating_add(w);
            }
        }
    }
    used
}

/// Matches `Paragraph::render_line` without resetting wide-grapheme continuation cells; returns `(next_x, truncated)`.
pub(crate) fn write_paragraph_text(
    buf: &mut ratatui::buffer::Buffer,
    mut x: u16,
    y: u16,
    right: u16,
    text: &str,
    style: ratatui::style::Style,
) -> (u16, bool) {
    let area = buf.area;
    if y < area.top() || y >= area.bottom() {
        return (x, false);
    }
    let limit = right.min(area.right());
    let row_base = usize::from(y - area.y) * usize::from(area.width);
    if text.is_ascii() {
        for b in text.bytes() {
            if b.is_ascii_control() {
                continue;
            }
            if x >= limit {
                return (x, true);
            }
            if x >= area.left() {
                let idx = usize::from(b - 0x20);
                let sym = &PRINTABLE_ASCII[idx..idx + 1];
                buf.content[row_base + usize::from(x - area.x)]
                    .set_symbol(sym)
                    .set_style(style);
            }
            x = x.saturating_add(1);
        }
        return (x, false);
    }
    for grapheme in text.graphemes(true) {
        if grapheme.contains(char::is_control) {
            continue;
        }
        let w = grapheme_cell_width(grapheme);
        if w == 0 {
            continue;
        }
        if x.saturating_add(w) > limit {
            return (x, true);
        }
        if x >= area.left() {
            buf.content[row_base + usize::from(x - area.x)]
                .set_symbol(grapheme)
                .set_style(style);
        }
        x = x.saturating_add(w);
    }
    (x, false)
}

pub fn pad_to_width(s: &str, width: usize) -> String {
    let pad = width.saturating_sub(UnicodeWidthStr::width(s));
    let mut out = String::with_capacity(s.len() + pad);
    out.push_str(s);
    for _ in 0..pad {
        out.push(' ');
    }
    out
}

pub fn truncate_to_width(s: &str, max: usize) -> String {
    if UnicodeWidthStr::width(s) <= max {
        return s.to_owned();
    }
    let mut out = String::new();
    let mut w = 0usize;
    for ch in s.chars() {
        let cw = UnicodeWidthChar::width(ch).unwrap_or(0);
        if w + cw > max {
            break;
        }
        out.push(ch);
        w += cw;
    }
    out
}

pub fn tail_to_width(s: &str, max: usize) -> String {
    if UnicodeWidthStr::width(s) <= max {
        return s.to_owned();
    }
    if max == 0 {
        return String::new();
    }
    let available = max.saturating_sub(1);
    let mut reversed = Vec::new();
    let mut width = 0usize;
    for ch in s.chars().rev() {
        let ch_width = UnicodeWidthChar::width(ch).unwrap_or(0);
        if width + ch_width > available {
            break;
        }
        reversed.push(ch);
        width += ch_width;
    }
    let mut out = String::from("…");
    out.extend(reversed.into_iter().rev());
    out
}

pub fn middle_to_width(s: &str, max: usize) -> String {
    if UnicodeWidthStr::width(s) <= max {
        return s.to_owned();
    }
    if max == 0 {
        return String::new();
    }
    if max == 1 {
        return "…".to_owned();
    }

    let available = max - 1;
    let head_limit = available.div_ceil(2);
    let tail_limit = available / 2;

    let mut head_end = 0usize;
    let mut head_width = 0usize;
    for (index, character) in s.char_indices() {
        let width = UnicodeWidthChar::width(character).unwrap_or(0);
        if head_width.saturating_add(width) > head_limit {
            break;
        }
        head_end = index + character.len_utf8();
        head_width = head_width.saturating_add(width);
    }

    let mut tail_start = s.len();
    let mut tail_width = 0usize;
    for (index, character) in s.char_indices().rev() {
        if index < head_end {
            break;
        }
        let width = UnicodeWidthChar::width(character).unwrap_or(0);
        if tail_width.saturating_add(width) > tail_limit {
            break;
        }
        tail_start = index;
        tail_width = tail_width.saturating_add(width);
    }

    format!("{}…{}", &s[..head_end], &s[tail_start..])
}

pub fn wrap_to_width(text: &str, width: usize) -> Vec<String> {
    let width = width.max(1);
    let mut out: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut cur_w = 0usize;
    for word in text.split_whitespace() {
        let word_w = UnicodeWidthStr::width(word);
        if cur.is_empty() {
            push_word(&mut out, &mut cur, &mut cur_w, word, width);
        } else if cur_w + 1 + word_w <= width {
            cur.push(' ');
            cur.push_str(word);
            cur_w += 1 + word_w;
        } else {
            out.push(std::mem::take(&mut cur));
            cur_w = 0;
            push_word(&mut out, &mut cur, &mut cur_w, word, width);
        }
    }
    if !cur.is_empty() || out.is_empty() {
        out.push(cur);
    }
    out
}

fn push_word(out: &mut Vec<String>, cur: &mut String, cur_w: &mut usize, word: &str, width: usize) {
    for ch in word.chars() {
        let ch_w = UnicodeWidthChar::width(ch).unwrap_or(0);
        if *cur_w > 0 && *cur_w + ch_w > width {
            out.push(std::mem::take(cur));
            *cur_w = 0;
        }
        cur.push(ch);
        *cur_w += ch_w;
    }
}

pub fn ellipsize_owned_to_width(s: String, max: usize) -> String {
    if UnicodeWidthStr::width(s.as_str()) <= max {
        return s;
    }
    if max == 0 {
        return String::new();
    }
    let mut out = truncate_to_width(&s, max - 1);
    out.push('…');
    out
}

pub fn truncate_owned_to_width(mut s: String, max: usize) -> String {
    if UnicodeWidthStr::width(s.as_str()) <= max {
        return s;
    }
    let mut w = 0usize;
    let mut end = 0usize;
    for (idx, ch) in s.char_indices() {
        let cw = UnicodeWidthChar::width(ch).unwrap_or(0);
        if w + cw > max {
            break;
        }
        w += cw;
        end = idx + ch.len_utf8();
    }
    s.truncate(end);
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editable_window_uses_display_width_and_grapheme_boundaries() {
        let value = "가나e\u{301}다라";
        let cursor = "가나e\u{301}".len();
        let window = editable_window(value, cursor, 7);
        assert_eq!(window.before, "나e\u{301}");
        assert_eq!(window.after, "다");
        assert!(UnicodeWidthStr::width(window.before.as_str()) <= 4);
        assert!(UnicodeWidthStr::width(window.after.as_str()) <= 2);

        let family = "👨‍👩‍👧‍👦!";
        let window = editable_window(family, "👨‍👩‍👧‍👦".len(), 4);
        assert_eq!(window.before, "👨‍👩‍👧‍👦");
        assert_eq!(window.after, "!");
    }

    #[test]
    fn editable_window_reserves_the_only_cell_for_the_caret() {
        assert_eq!(
            editable_window("abc", 2, 1),
            EditableWindow {
                before: String::new(),
                after: String::new(),
            }
        );
    }

    #[test]
    fn middle_truncation_keeps_both_identifier_ends() {
        assert_eq!(middle_to_width("head-0123456789-tail", 12), "head-0…-tail");
        assert_eq!(middle_to_width("가나다라마바사", 9), "가나…바사");
        assert_eq!(middle_to_width("abcdef", 1), "…");
        assert_eq!(middle_to_width("abcdef", 0), "");
        assert_eq!(middle_to_width("short", 8), "short");
    }

    #[test]
    fn tail_window_keeps_the_editable_cjk_suffix_visible() {
        assert_eq!(tail_to_width("abcdef", 4), "…def");
        assert_eq!(tail_to_width("가나다라마", 5), "…라마");
        assert_eq!(
            UnicodeWidthStr::width(tail_to_width("가나다라마", 4).as_str()),
            3
        );
        assert_eq!(tail_to_width("anything", 0), "");
    }
}
