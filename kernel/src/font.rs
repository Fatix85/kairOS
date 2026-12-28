//! 8x16 screen font.
//!
//! The base 256 glyphs are copied from the video card ROM by the boot
//! loader, so the kernel carries no font of its own. The ROM set (code page
//! 437) covers Western European letters. Letters it lacks are built here by
//! adding accents to base letters; typographic marks and emoji come from
//! font_extra.rs. An emoji takes two cells and two glyphs, left and right.

use crate::font_extra::{COLORS, NARROW, SAME, WIDE};
use crate::util::Racy;

pub const GLYPH_H: usize = 16;
pub const GLYPH_W: usize = 8;
const ROM_GLYPHS: usize = 256;

#[derive(Clone, Copy)]
enum Mark {
    Acute,
    Dot,
    Caron,
    Ogonek(u8, u8),
    Stroke,
    Grave,
    Circumflex,
    Diaeresis,
    Tilde,
    Ring,
    DoubleAcute,
    Breve,
    Comma,
    Apostrophe,
    Slash,
    Macron,
}

/// Derived glyphs: (character, base letter, accent). Glyph number is
/// 256 + position in this table.
const DERIVED: &[(char, u8, Mark)] = &[
    ('ą', b'a', Mark::Ogonek(0x0C, 0x07)),
    ('ć', b'c', Mark::Acute),
    ('ę', b'e', Mark::Ogonek(0x18, 0x0E)),
    ('ł', b'l', Mark::Stroke),
    ('ń', b'n', Mark::Acute),
    ('ś', b's', Mark::Acute),
    ('ź', b'z', Mark::Acute),
    ('ż', b'z', Mark::Dot),
    ('Ą', b'A', Mark::Ogonek(0x0C, 0x07)),
    ('Ć', b'C', Mark::Acute),
    ('Ę', b'E', Mark::Ogonek(0x0C, 0x07)),
    ('Ł', b'L', Mark::Stroke),
    ('Ń', b'N', Mark::Acute),
    ('Ó', b'O', Mark::Acute),
    ('Ś', b'S', Mark::Acute),
    ('Ź', b'Z', Mark::Acute),
    ('Ż', b'Z', Mark::Dot),
    ('č', b'c', Mark::Caron),
    ('ě', b'e', Mark::Caron),
    ('ň', b'n', Mark::Caron),
    ('ř', b'r', Mark::Caron),
    ('š', b's', Mark::Caron),
    ('ž', b'z', Mark::Caron),
    ('Č', b'C', Mark::Caron),
    ('Š', b'S', Mark::Caron),
    ('Ž', b'Z', Mark::Caron),
    ('ý', b'y', Mark::Acute),
    ('Á', b'A', Mark::Acute),
    ('Í', b'I', Mark::Acute),
    ('Ú', b'U', Mark::Acute),
    ('À', b'A', Mark::Grave),
    ('È', b'E', Mark::Grave),
    ('Ì', b'I', Mark::Grave),
    ('Ò', b'O', Mark::Grave),
    ('Ù', b'U', Mark::Grave),
    ('Â', b'A', Mark::Circumflex),
    ('Ê', b'E', Mark::Circumflex),
    ('Î', b'I', Mark::Circumflex),
    ('Ô', b'O', Mark::Circumflex),
    ('Û', b'U', Mark::Circumflex),
    ('Ë', b'E', Mark::Diaeresis),
    ('Ï', b'I', Mark::Diaeresis),
    ('Ÿ', b'Y', Mark::Diaeresis),
    ('ã', b'a', Mark::Tilde),
    ('õ', b'o', Mark::Tilde),
    ('Ã', b'A', Mark::Tilde),
    ('Õ', b'O', Mark::Tilde),
    ('ů', b'u', Mark::Ring),
    ('Ů', b'U', Mark::Ring),
    ('ő', b'o', Mark::DoubleAcute),
    ('ű', b'u', Mark::DoubleAcute),
    ('Ő', b'O', Mark::DoubleAcute),
    ('Ű', b'U', Mark::DoubleAcute),
    ('ă', b'a', Mark::Breve),
    ('Ă', b'A', Mark::Breve),
    ('ğ', b'g', Mark::Breve),
    ('Ğ', b'G', Mark::Breve),
    ('ș', b's', Mark::Comma),
    ('ț', b't', Mark::Comma),
    ('Ș', b'S', Mark::Comma),
    ('Ț', b'T', Mark::Comma),
    ('ş', b's', Mark::Comma),
    ('ţ', b't', Mark::Comma),
    ('Ş', b'S', Mark::Comma),
    ('Ţ', b'T', Mark::Comma),
    ('ď', b'd', Mark::Apostrophe),
    ('ť', b't', Mark::Apostrophe),
    ('ľ', b'l', Mark::Apostrophe),
    ('Ľ', b'L', Mark::Apostrophe),
    ('ø', b'o', Mark::Slash),
    ('Ø', b'O', Mark::Slash),
    ('Ď', b'D', Mark::Caron),
    ('Ť', b'T', Mark::Caron),
    ('Ň', b'N', Mark::Caron),
    ('Ř', b'R', Mark::Caron),
    ('Ě', b'E', Mark::Caron),
    ('Ý', b'Y', Mark::Acute),
    ('Ĺ', b'L', Mark::Acute),
    ('Ŕ', b'R', Mark::Acute),
    ('ŕ', b'r', Mark::Acute),
    ('ā', b'a', Mark::Macron),
    ('ē', b'e', Mark::Macron),
    ('ī', b'i', Mark::Macron),
    ('ō', b'o', Mark::Macron),
    ('ū', b'u', Mark::Macron),
    ('Ā', b'A', Mark::Macron),
    ('Ē', b'E', Mark::Macron),
    ('Ō', b'O', Mark::Macron),
    ('ė', b'e', Mark::Dot),
];

const FIRST_NARROW: usize = ROM_GLYPHS + DERIVED.len();
const FIRST_WIDE: usize = FIRST_NARROW + NARROW.len();
const GLYPHS: usize = FIRST_WIDE + 2 * WIDE.len();

/// Total number of glyphs: ROM set, derived ones, marks, emoji halves.
pub const COUNT: u16 = GLYPHS as u16;

static FONT: Racy<[u8; GLYPHS * GLYPH_H]> = Racy::new([0; GLYPHS * GLYPH_H]);

/// Bitmap rows of one glyph (bit 7 is the leftmost pixel).
pub fn glyph(index: u16) -> &'static [u8] {
    let i = if (index as usize) < GLYPHS { index as usize } else { b'?' as usize };
    &FONT.get()[i * GLYPH_H..(i + 1) * GLYPH_H]
}

fn apply(g: &mut [u8], upper: bool, mark: Mark) {
    // Lower-case accents sit in rows 2-3, above the x-height; upper-case
    // ones in rows 0-1, right above the capital.
    let top = if upper { 0 } else { 2 };
    match mark {
        Mark::Acute => {
            g[top] |= 0x0C;
            g[top + 1] |= 0x18;
        }
        Mark::Dot => {
            g[top] |= 0x18;
            if !upper {
                g[top + 1] |= 0x18;
            }
        }
        Mark::Caron => {
            g[top] |= 0x66;
            g[top + 1] |= 0x3C;
        }
        Mark::Ogonek(a, b) => {
            g[12] |= a;
            g[13] |= b;
        }
        Mark::Grave => {
            g[top] |= 0x30;
            g[top + 1] |= 0x18;
        }
        Mark::Circumflex => {
            g[top] |= 0x18;
            g[top + 1] |= 0x66;
        }
        Mark::Diaeresis => g[top] |= 0x66,
        Mark::Tilde => {
            g[top] |= 0x76;
            g[top + 1] |= if upper { 0 } else { 0x6E };
        }
        Mark::Ring => {
            g[top - top.min(1)] |= 0x18;
            g[top] |= 0x24;
            g[top + 1] |= 0x18;
        }
        Mark::DoubleAcute => {
            g[top] |= 0x36;
            g[top + 1] |= 0x6C;
        }
        Mark::Breve => {
            g[top] |= 0x66;
            g[top + 1] |= 0x3C;
        }
        Mark::Macron => g[top + !upper as usize] |= 0x7E,
        Mark::Comma => {
            g[13] |= 0x18;
            g[14] |= 0x30;
        }
        Mark::Apostrophe => {
            g[2] |= 0x03;
            g[3] |= 0x03;
            g[4] |= 0x02;
        }
        Mark::Slash => {
            // Corner to corner over the letter.
            let first = if upper { 2 } else { 5 };
            for (i, row) in g[first..12].iter_mut().enumerate() {
                *row |= 0x80 >> (6 - (i * 6 / (11 - first)).min(6));
            }
        }
        Mark::Stroke if upper => {
            g[5] |= 0x18;
            g[6] |= 0x30;
            g[7] |= 0xC0;
        }
        Mark::Stroke => {
            g[5] |= 0x06;
            g[6] |= 0x0C;
            g[7] |= 0x30;
            g[8] |= 0x60;
        }
    }
}

/// The font used when there is no BIOS to copy one from (UEFI): the same
/// 256 characters, made by tools/font.py.
static BUILT_IN: [u8; ROM_GLYPHS * GLYPH_H] = *include_bytes!("font8x16.bin");

pub fn init(rom_font: *const u8) {
    let font = FONT.get();
    if rom_font.is_null() {
        font[..ROM_GLYPHS * GLYPH_H].copy_from_slice(&BUILT_IN);
    } else {
        unsafe {
            core::ptr::copy_nonoverlapping(rom_font, font.as_mut_ptr(), ROM_GLYPHS * GLYPH_H);
        }
    }
    for (i, &(_, base, mark)) in DERIVED.iter().enumerate() {
        let src = base as usize * GLYPH_H;
        let dst = (ROM_GLYPHS + i) * GLYPH_H;
        font.copy_within(src..src + GLYPH_H, dst);
        // The dot of an i gives way to the accent.
        if base == b'i' {
            font[dst..dst + 4].fill(0);
        }
        apply(&mut font[dst..dst + GLYPH_H], base.is_ascii_uppercase(), mark);
    }
    for (i, (_, rows, _)) in NARROW.iter().enumerate() {
        let at = (FIRST_NARROW + i) * GLYPH_H;
        font[at..at + GLYPH_H].copy_from_slice(rows);
    }
    for (i, (_, rows, _)) in WIDE.iter().enumerate() {
        let at = (FIRST_WIDE + 2 * i) * GLYPH_H;
        for (y, row) in rows.iter().enumerate() {
            font[at + y] = (row >> 8) as u8;
            font[at + GLYPH_H + y] = *row as u8;
        }
    }
}

/// Characters that map straight to a code page 437 glyph.
const CP437: &[(char, u8)] = &[
    ('Ç', 0x80), ('ü', 0x81), ('é', 0x82), ('â', 0x83), ('ä', 0x84), ('à', 0x85),
    ('å', 0x86), ('ç', 0x87), ('ê', 0x88), ('ë', 0x89), ('è', 0x8A), ('ï', 0x8B),
    ('î', 0x8C), ('ì', 0x8D), ('Ä', 0x8E), ('Å', 0x8F), ('É', 0x90), ('æ', 0x91),
    ('Æ', 0x92), ('ô', 0x93), ('ö', 0x94), ('ò', 0x95), ('û', 0x96), ('ù', 0x97),
    ('ÿ', 0x98), ('Ö', 0x99), ('Ü', 0x9A), ('¢', 0x9B), ('£', 0x9C), ('¥', 0x9D),
    ('á', 0xA0), ('í', 0xA1), ('ó', 0xA2), ('ú', 0xA3), ('ñ', 0xA4), ('Ñ', 0xA5),
    ('¿', 0xA8), ('¬', 0xAA), ('½', 0xAB), ('¼', 0xAC), ('¡', 0xAD), ('«', 0xAE),
    ('»', 0xAF), ('ß', 0xE1), ('µ', 0xE6), ('±', 0xF1), ('°', 0xF8), ('·', 0xFA),
    ('²', 0xFD), ('│', 0xB3), ('┐', 0xBF), ('└', 0xC0), ('─', 0xC4), ('═', 0xCD),
    ('┘', 0xD9), ('┌', 0xDA), ('█', 0xDB), ('▄', 0xDC), ('▀', 0xDF), ('░', 0xB0),
    ('▒', 0xB1), ('▓', 0xB2), ('•', 0x07), ('→', 0x1A), ('←', 0x1B), ('↑', 0x18),
    ('↓', 0x19), ('√', 0xFB),
    ('♥', 0x03), ('♦', 0x04), ('♣', 0x05), ('♠', 0x06), ('◘', 0x08), ('○', 0x09),
    ('◙', 0x0A), ('♂', 0x0B), ('♀', 0x0C), ('♪', 0x0D), ('♫', 0x0E), ('☼', 0x0F),
    ('►', 0x10), ('◄', 0x11), ('↕', 0x12), ('‼', 0x13), ('¶', 0x14), ('§', 0x15),
    ('▬', 0x16), ('↨', 0x17), ('∟', 0x1C), ('↔', 0x1D), ('▲', 0x1E), ('▼', 0x1F),
    ('ƒ', 0x9F), ('ª', 0xA6), ('º', 0xA7), ('⌐', 0xA9), ('┤', 0xB4), ('╡', 0xB5),
    ('╢', 0xB6), ('╖', 0xB7), ('╕', 0xB8), ('╣', 0xB9), ('║', 0xBA), ('╗', 0xBB),
    ('╝', 0xBC), ('╜', 0xBD), ('╛', 0xBE), ('┴', 0xC1), ('┬', 0xC2), ('├', 0xC3),
    ('┼', 0xC5), ('╞', 0xC6), ('╟', 0xC7), ('╚', 0xC8), ('╔', 0xC9), ('╩', 0xCA),
    ('╦', 0xCB), ('╠', 0xCC), ('╬', 0xCE), ('╧', 0xCF), ('╨', 0xD0), ('╤', 0xD1),
    ('╥', 0xD2), ('╙', 0xD3), ('╘', 0xD4), ('╒', 0xD5), ('╓', 0xD6), ('╫', 0xD7),
    ('╪', 0xD8), ('▌', 0xDD), ('▐', 0xDE), ('α', 0xE0), ('Γ', 0xE2), ('π', 0xE3),
    ('Σ', 0xE4), ('σ', 0xE5), ('τ', 0xE7), ('Φ', 0xE8), ('Θ', 0xE9), ('Ω', 0xEA),
    ('δ', 0xEB), ('∞', 0xEC), ('φ', 0xED), ('ε', 0xEE), ('∩', 0xEF), ('≡', 0xF0),
    ('≥', 0xF2), ('≤', 0xF3), ('÷', 0xF6), ('≈', 0xF7), ('ⁿ', 0xFC), ('■', 0xFE),
    ('∑', 0xE4), ('θ', 0xE9), ('∅', 0xED),
];

/// Characters that only change the ones next to them, or nothing at all.
fn invisible(code: u32) -> bool {
    matches!(code, 0xAD | 0x300..=0x36F | 0x200B..=0x200F | 0x2028..=0x202E | 0x2060..=0x2064 | 0x20E3
        | 0xFE00..=0xFE0F | 0xFEFF | 0x1F3FB..=0x1F3FF | 0xE0020..=0xE007F)
}

/// How many cells a character takes: 0, 1 or 2.
pub fn width(c: char) -> usize {
    match c {
        '\0'..='~' => 1,
        _ if invisible(c as u32) => 0,
        _ if glyph_for(c) as usize >= FIRST_WIDE => 2,
        _ => 1,
    }
}

/// The color a glyph brings along (emoji), as an index into COLORS.
pub fn color(glyph: u16) -> Option<u8> {
    let picture = (glyph as usize).checked_sub(FIRST_WIDE)? / 2;
    WIDE.get(picture).map(|&(_, _, color)| color)
}

/// The same as 0xRRGGBB.
pub fn tint(glyph: u16) -> Option<u32> {
    color(glyph).map(|index| COLORS[index as usize])
}

/// Map a Unicode character to a glyph number; for a character two cells
/// wide, the number of its left half (the right one follows).
pub fn glyph_for(c: char) -> u16 {
    if (' '..='~').contains(&c) {
        return c as u16;
    }
    let c = SAME.iter().find(|&&(from, _)| from == c).map_or(c, |&(_, to)| to);
    if (' '..='~').contains(&c) {
        return c as u16;
    }
    if matches!(c as u32, 0xA0 | 0x2000..=0x200A | 0x202F | 0x205F | 0x3000) {
        return b' ' as u16;
    }
    if let Some(&(_, glyph)) = CP437.iter().find(|&&(ch, _)| ch == c) {
        return glyph as u16;
    }
    if let Some(i) = DERIVED.iter().position(|&(ch, _, _)| ch == c) {
        return (ROM_GLYPHS + i) as u16;
    }
    if let Some(i) = NARROW.iter().position(|&(ch, _, _)| ch == c) {
        return (FIRST_NARROW + i) as u16;
    }
    if let Some(i) = WIDE.iter().position(|&(ch, _, _)| ch == c) {
        return (FIRST_WIDE + 2 * i) as u16;
    }
    // An empty box, unlike a real question mark.
    if c.is_control() { b'?' as u16 } else { (FIRST_WIDE - 1) as u16 }
}

/// ASCII stand-in for VGA text mode, which cannot show derived glyphs.
pub fn ascii_fallback(glyph: u16) -> u8 {
    match glyph as usize {
        i if i < ROM_GLYPHS => glyph as u8,
        i if i < FIRST_NARROW => DERIVED[i - ROM_GLYPHS].1,
        i if i < FIRST_WIDE => NARROW[i - FIRST_NARROW].2,
        _ => b'*',
    }
}
