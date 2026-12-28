//! 8x16 screen font.
//!
//! The base 256 glyphs are copied from the video card ROM by the boot
//! loader, so the kernel carries no font of its own. The ROM set (code page
//! 437) covers Western European letters. Letters it lacks are built here by
//! adding accents to base letters.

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
];

const GLYPHS: usize = ROM_GLYPHS + DERIVED.len();

/// Total number of glyphs (ROM set plus derived ones).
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
        apply(&mut font[dst..dst + GLYPH_H], base.is_ascii_uppercase(), mark);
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
];

/// Map a Unicode character to a glyph number.
pub fn glyph_for(c: char) -> u16 {
    let code = c as u32;
    if (0x20..0x7F).contains(&code) {
        return code as u16;
    }
    if let Some(&(_, glyph)) = CP437.iter().find(|&&(ch, _)| ch == c) {
        return glyph as u16;
    }
    if let Some(i) = DERIVED.iter().position(|&(ch, _, _)| ch == c) {
        return (ROM_GLYPHS + i) as u16;
    }
    b'?' as u16
}

/// ASCII stand-in for VGA text mode, which cannot show derived glyphs.
pub fn ascii_fallback(glyph: u16) -> u8 {
    if glyph < 256 {
        glyph as u8
    } else {
        DERIVED.get(glyph as usize - 256).map_or(b'?', |&(_, base, _)| base)
    }
}
