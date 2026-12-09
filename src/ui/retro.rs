use std::sync::OnceLock;

use ratatui::Frame;

use crate::app::App;

/// Last-pass CP437/ASCII scrubber for basic TTYs; every replacement is width 1 so layouts never reflow.
pub fn scrub_frame(frame: &mut Frame, app: &App) {
    if !app.retro_mode() {
        return;
    }
    let buf = frame.buffer_mut();
    for cell in &mut buf.content {
        let sym = cell.symbol();
        if sym.len() == 1 && sym.as_bytes()[0] < 0x80 {
            continue;
        }
        if let Some(symbol) = ascii_replacement(sym) {
            cell.set_symbol(symbol);
        }
    }
}

fn ascii_replacement(symbol: &str) -> Option<&'static str> {
    if retro_supported(symbol) {
        return None;
    }
    let base = symbol.chars().next()?;
    Some(replacement_for(base))
}

/// Maps an unsupported grapheme's base char to a width-1 CP437 glyph, dropping combining marks.
fn replacement_for(c: char) -> &'static str {
    if let Some(shade) = braille_replacement(c) {
        return shade;
    }
    if let Some(s) = printable_ascii(c) {
        return s;
    }
    if let Some(s) = cp437_static(c) {
        return s;
    }
    match c {
        '┌' | '┐' | '└' | '┘' | '╭' | '╮' | '╰' | '╯' | '╔' | '╗' | '╚' | '╝' | '┏' | '┓' | '┗'
        | '┛' | '┬' | '┴' | '├' | '┤' | '┼' => "+",
        '─' | '━' | '═' | '╌' | '╍' | '┄' | '┅' | '┈' | '┉' | '—' | '–' | '−' => {
            "-"
        }
        '│' | '┃' | '║' | '╎' | '╏' | '┆' | '┇' | '┊' | '┋' | '▏' | '▕' => {
            "|"
        }
        '▶' | '▸' | '➤' => "►",
        '⇥' => "→",
        // Keep hollow arrows distinct from filled CP437 ►/◄.
        '›' | '»' | '▷' => ">",
        '◀' | '◂' => "◄",
        '⇤' => "←",
        '‹' | '«' | '◁' => "<",
        '↗' | '➚' | '⤴' => "→",
        '‖' | 'Ⅱ' => "║",
        '©' => "c",
        '®' => "r",
        '™' => "t",
        '♥' | '★' | '☆' | '✦' | '✧' | '⋆' | '✨' | '♪' | '♫' | '♬' => "*",
        '✗' | '✕' | '×' => "x",
        '✓' | '✔' => "v",
        '⚠' => "!",
        '•' | '·' | '°' | '…' => ".",
        '●' | '◉' | '⬤' => "•",
        '○' | '◯' | '◦' => "o",
        '◆' | '◇' => "♦",
        'ı' => "i",
        '▒' | '░' | '▧' => "/",
        '█' | '▄' | '▀' | '▁' | '▂' | '▃' | '▅' | '▆' | '▇' | '▔' => "#",
        '⌕' => "/",
        '▾' | '▿' | '▽' => "v",
        '👍' => "+",
        '👎' => "-",
        '🤔' => "?",
        '🔀' => "S",
        '🔁' => "R",
        '🔂' => "1",
        '⬇' => "v",
        _ => "?",
    }
}

/// Grades U+2800..=U+28FF by raised dot count (low byte is the 8-dot bitmask).
fn braille_replacement(c: char) -> Option<&'static str> {
    let cp = c as u32;
    if !(0x2800..=0x28FF).contains(&cp) {
        return None;
    }
    const SHADES: [&str; 9] = [" ", ".", ".", ":", ":", "+", "*", "*", "#"];
    Some(SHADES[(cp - 0x2800).count_ones() as usize])
}

fn printable_ascii(c: char) -> Option<&'static str> {
    const PRINTABLE: &str = concat!(
        " !\"#$%&'()*+,-./0123456789:;<=>?",
        "@ABCDEFGHIJKLMNOPQRSTUVWXYZ[\\]^_",
        "`abcdefghijklmnopqrstuvwxyz{|}~",
    );
    let i = (c as usize).checked_sub(0x20)?;
    PRINTABLE.get(i..i + 1)
}

fn cp437_table() -> &'static [(char, &'static str)] {
    static TABLE: OnceLock<Vec<(char, &'static str)>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut entries: Vec<(char, &'static str)> = Vec::with_capacity(256);
        for table in [CP437_GRAPHICS, CP437_PRINTABLE] {
            for (i, c) in table.char_indices() {
                if !entries.iter().any(|(existing, _)| *existing == c) {
                    entries.push((c, &table[i..i + c.len_utf8()]));
                }
            }
        }
        entries.sort_unstable_by_key(|(c, _)| *c);
        entries
    })
}

fn cp437_static(c: char) -> Option<&'static str> {
    let table = cp437_table();
    table
        .binary_search_by_key(&c, |(ch, _)| *ch)
        .ok()
        .map(|idx| table[idx].1)
}
pub(crate) fn retro_supported(symbol: &str) -> bool {
    if symbol.is_ascii() {
        return true;
    }
    let mut chars = symbol.chars();
    let Some(c) = chars.next() else {
        return true;
    };
    chars.next().is_none() && cp437_static(c).is_some()
}

// CP437 C0-range display glyphs (VGA text mode).
const CP437_GRAPHICS: &str = "☺☻♥♦♣♠•◘○◙♂♀♪♫☼►◄↕‼¶§▬↨↑↓→←∟↔▲▼⌂";

const CP437_PRINTABLE: &str = concat!(
    " !\"#$%&'()*+,-./0123456789:;<=>?",
    "@ABCDEFGHIJKLMNOPQRSTUVWXYZ[\\]^_",
    "`abcdefghijklmnopqrstuvwxyz{|}~",
    "ÇüéâäàåçêëèïîìÄÅÉæÆôöòûùÿÖÜ¢£¥₧ƒ",
    "áíóúñÑªº¿⌐¬½¼¡«»",
    "░▒▓│┤╡╢╖╕╣║╗╝╜╛┐",
    "└┴┬├─┼╞╟╚╔╩╦╠═╬╧",
    "╨╤╥╙╘╒╓╫╪┘┌",
    "█▄▌▐▀αßΓπΣσµτΦΘΩδ∞φε∩",
    "≡±≥≤⌠⌡÷≈°∙·√ⁿ²■\u{00A0}",
);

#[cfg(test)]
mod tests {
    use super::{CP437_GRAPHICS, CP437_PRINTABLE, ascii_replacement};
    use unicode_width::UnicodeWidthStr;

    #[test]
    fn every_replacement_is_one_cell_wide_and_cp437_safe() {
        let samples = [
            "▶",
            "⇥",
            "✗",
            "✓",
            "⚠",
            "…",
            "●",
            "◆",
            "ı",
            "▧",
            "▁",
            "⌕",
            "👍",
            "👎",
            "🤔",
            "🔀",
            "🔁",
            "🔂",
            "⬇",
            "⠀",
            "⠿",
            "⣿",
            "|\u{332}\u{305}",
            "✨",
            "한",
            "🖱",
        ];
        for s in samples {
            let Some(r) = ascii_replacement(s) else {
                panic!("{s:?} should need a replacement");
            };
            assert_eq!(
                UnicodeWidthStr::width(r),
                1,
                "{s:?} → {r:?} must be one cell"
            );
            assert!(
                r.is_ascii() || CP437_GRAPHICS.contains(r) || CP437_PRINTABLE.contains(r),
                "{s:?} → {r:?} must itself be retro-supported"
            );
        }
    }
}
