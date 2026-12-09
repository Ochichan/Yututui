use unicode_normalization::char::is_combining_mark;
use unicode_segmentation::UnicodeSegmentation;

/// UTF-8 byte offset normalized to a preceding extended-grapheme boundary on every read or edit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TextCursor {
    byte: usize,
}

impl TextCursor {
    pub fn at_end(text: &str) -> Self {
        Self { byte: text.len() }
    }

    pub fn from_byte_index(byte: usize) -> Self {
        Self { byte }
    }

    pub fn byte_index(self, text: &str) -> usize {
        preceding_grapheme_boundary(text, self.byte)
    }

    pub fn move_to_start(&mut self) -> bool {
        let changed = self.byte != 0;
        self.byte = 0;
        changed
    }

    pub fn move_to_end(&mut self, text: &str) -> bool {
        let end = text.len();
        let changed = self.byte_index(text) != end;
        self.byte = end;
        changed
    }

    pub fn move_left(&mut self, text: &str) -> bool {
        let current = self.byte_index(text);
        let next = previous_grapheme_start(text, current);
        self.byte = next;
        next != current
    }

    pub fn move_right(&mut self, text: &str) -> bool {
        let current = self.byte_index(text);
        let next = next_grapheme_end(text, current);
        self.byte = next;
        next != current
    }

    pub fn move_word_left(&mut self, text: &str) -> bool {
        let current = self.byte_index(text);
        let next = previous_word_start(text, current);
        self.byte = next;
        next != current
    }

    pub fn move_word_right(&mut self, text: &str) -> bool {
        let current = self.byte_index(text);
        let next = next_word_start(text, current);
        self.byte = next;
        next != current
    }

    pub fn insert_char(&mut self, buffer: &mut String, ch: char) {
        let current = self.byte_index(buffer);
        buffer.insert(current, ch);
        let intended = current + ch.len_utf8();
        // A joiner can merge with the next grapheme; advance to the next grapheme boundary.
        self.byte = following_grapheme_boundary(buffer, intended);
    }

    pub fn delete_previous_grapheme(&mut self, buffer: &mut String) -> bool {
        let current = self.byte_index(buffer);
        let start = previous_grapheme_start(buffer, current);
        self.byte = start;
        if start == current {
            return false;
        }
        buffer.replace_range(start..current, "");
        true
    }

    pub fn delete_previous_word(&mut self, buffer: &mut String) -> bool {
        let current = self.byte_index(buffer);
        let start = previous_word_start(buffer, current);
        self.byte = start;
        if start == current {
            return false;
        }
        buffer.replace_range(start..current, "");
        true
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Segment {
    Word,
    Symbol,
}

fn grapheme_segment(grapheme: &str) -> Option<Segment> {
    let ch = grapheme.chars().next()?;
    if ch.is_whitespace() {
        None
    } else if ch.is_alphanumeric() || ch == '_' || is_combining_mark(ch) {
        Some(Segment::Word)
    } else {
        Some(Segment::Symbol)
    }
}

fn preceding_grapheme_boundary(text: &str, requested: usize) -> usize {
    let requested = requested.min(text.len());
    if requested == text.len() {
        return requested;
    }
    text.grapheme_indices(true)
        .map(|(index, _)| index)
        .take_while(|index| *index <= requested)
        .last()
        .unwrap_or(0)
}

fn following_grapheme_boundary(text: &str, requested: usize) -> usize {
    let requested = requested.min(text.len());
    if requested == 0 || requested == text.len() {
        return requested;
    }
    text.grapheme_indices(true)
        .map(|(index, _)| index)
        .find(|index| *index >= requested)
        .unwrap_or(text.len())
}

fn previous_grapheme_start(text: &str, current: usize) -> usize {
    if current == 0 {
        return 0;
    }
    text[..current]
        .grapheme_indices(true)
        .next_back()
        .map_or(0, |(index, _)| index)
}

fn next_grapheme_end(text: &str, current: usize) -> usize {
    if current >= text.len() {
        return text.len();
    }
    text[current..]
        .graphemes(true)
        .next()
        .map_or(text.len(), |grapheme| current + grapheme.len())
}

fn previous_word_start(text: &str, current: usize) -> usize {
    let mut cursor = current;
    while cursor > 0 {
        let previous = previous_grapheme_start(text, cursor);
        if grapheme_segment(&text[previous..cursor]).is_some() {
            break;
        }
        cursor = previous;
    }
    if cursor == 0 {
        return 0;
    }
    let previous = previous_grapheme_start(text, cursor);
    let wanted = grapheme_segment(&text[previous..cursor]);
    cursor = previous;
    while cursor > 0 {
        let previous = previous_grapheme_start(text, cursor);
        if grapheme_segment(&text[previous..cursor]) != wanted {
            break;
        }
        cursor = previous;
    }
    cursor
}

fn next_word_start(text: &str, current: usize) -> usize {
    let mut cursor = current;
    if cursor >= text.len() {
        return text.len();
    }
    let end = next_grapheme_end(text, cursor);
    let wanted = grapheme_segment(&text[cursor..end]);
    if wanted.is_none() {
        while cursor < text.len() {
            let end = next_grapheme_end(text, cursor);
            if grapheme_segment(&text[cursor..end]).is_some() {
                break;
            }
            cursor = end;
        }
        return cursor;
    }
    while cursor < text.len() {
        let end = next_grapheme_end(text, cursor);
        if grapheme_segment(&text[cursor..end]) != wanted {
            break;
        }
        cursor = end;
    }
    while cursor < text.len() {
        let end = next_grapheme_end(text, cursor);
        if grapheme_segment(&text[cursor..end]).is_some() {
            break;
        }
        cursor = end;
    }
    cursor
}

pub fn delete_previous_word(buffer: &mut String) -> bool {
    TextCursor::at_end(buffer).delete_previous_word(buffer)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_whether_the_buffer_changed() {
        let mut empty = String::new();
        assert!(!delete_previous_word(&mut empty));
        let mut value = "word".to_owned();
        assert!(delete_previous_word(&mut value));
    }

    #[test]
    fn word_movement_distinguishes_words_symbols_and_spaces() {
        let value = "foo/bar  baz";
        let mut cursor = TextCursor::default();
        assert!(cursor.move_word_right(value));
        assert_eq!(cursor.byte_index(value), 3);
        assert!(cursor.move_word_right(value));
        assert_eq!(cursor.byte_index(value), 4);
        assert!(cursor.move_word_right(value));
        assert_eq!(cursor.byte_index(value), 9);
        assert!(cursor.move_word_left(value));
        assert_eq!(cursor.byte_index(value), 4);
        assert!(cursor.move_word_left(value));
        assert_eq!(cursor.byte_index(value), 3);
    }
}
