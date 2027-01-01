//! Windows for user programs.
//!
//! `Window::open` asks the system for a window. Its pixels (32 bits each,
//! 0x00RRGGBB) are ordinary memory of the program: drawing is writing to
//! that memory, and `present` tells the desktop to show the result. Input
//! arrives as events.

use crate::syscall;

pub const KEY_ENTER: u32 = 10;
pub const KEY_BACKSPACE: u32 = 8;
pub const KEY_ESC: u32 = 27;
pub const KEY_UP: u32 = 0x11_0001;
pub const KEY_DOWN: u32 = 0x11_0002;
pub const KEY_LEFT: u32 = 0x11_0003;
pub const KEY_RIGHT: u32 = 0x11_0004;
pub const KEY_PAGE_UP: u32 = 0x11_0005;
pub const KEY_PAGE_DOWN: u32 = 0x11_0006;
pub const KEY_HOME: u32 = 0x11_0007;
pub const KEY_END: u32 = 0x11_0008;
pub const KEY_DELETE: u32 = 0x11_0009;
pub const KEY_TAB: u32 = 9;

pub const LEFT_BUTTON: u32 = 1;
pub const RIGHT_BUTTON: u32 = 2;

pub const GLYPH_W: i32 = 8;
pub const GLYPH_H: i32 = 16;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// Nothing happened within the time given.
    None,
    Key(u32),
    /// Positions are relative to the window's top-left corner.
    MouseDown { x: i32, y: i32, button: u32 },
    MouseUp { x: i32, y: i32, button: u32 },
    MouseMove { x: i32, y: i32, buttons: u32 },
    /// The wheel turned; positive numbers mean down.
    Wheel(i32),
    /// The window has a new size (after `allow_resize`): call `resize`,
    /// then draw everything.
    Resize { width: i32, height: i32 },
    /// Everything should be drawn again: the language has changed.
    Redraw,
}

pub const KEY_F3: u32 = 0x11_0103;
pub const KEY_F5: u32 = 0x11_0105;
pub const KEY_F6: u32 = 0x11_0106;

const FONT_GLYPHS: usize = 768;
static mut FONT: [u8; FONT_GLYPHS * 16] = [0; FONT_GLYPHS * 16];

fn font_row(glyph: u16, row: usize) -> u8 {
    let glyph = if (glyph as usize) < FONT_GLYPHS { glyph } else { b'?' as u16 };
    unsafe { (&raw const FONT).cast::<u8>().add(glyph as usize * 16 + row).read() }
}

/// Colors of emoji; the same list as in the kernel's font_extra.rs.
const COLORS: [u32; 7] = [0xFFCC4D, 0xFF6464, 0x5FD07A, 0x5CC8FF, 0xE8ECF4, 0xFFA040, 0xA9B2C4];

/// How the system shows a character.
#[derive(Clone, Copy)]
struct Look(u32);

impl Look {
    fn glyph(self) -> u16 {
        self.0 as u16
    }

    /// Cells it takes: 0, 1 or 2.
    fn width(self) -> usize {
        (self.0 >> 16 & 3) as usize
    }

    /// The color it brings along, or else `usual`.
    fn color(self, usual: u32) -> u32 {
        match (self.0 >> 20 & 0xF) as usize {
            0 => usual,
            index => COLORS.get(index - 1).copied().unwrap_or(usual),
        }
    }
}

/// Characters already asked about (zero: not yet): Latin letters with
/// accents, then punctuation, arrows and symbols from U+2000 on.
const LATIN: usize = 0x220;
const SYMBOLS: usize = 0x800;
static mut LOOKS: [u32; LATIN + SYMBOLS] = [0; LATIN + SYMBOLS];

fn look(c: char) -> Look {
    let code = c as usize;
    if (0x20..0x7F).contains(&code) {
        return Look(1 << 16 | code as u32);
    }
    let slot = match code {
        _ if code < LATIN => code,
        0x2000.. if code < 0x2000 + SYMBOLS => LATIN + code - 0x2000,
        _ => return Look(syscall(20, code as u32, 0, 0)),
    };
    unsafe {
        let slot = (&raw mut LOOKS).cast::<u32>().add(slot);
        if slot.read() == 0 {
            slot.write(syscall(20, code as u32, 0, 0));
        }
        Look(slot.read())
    }
}

/// Cells a character takes: 0 for marks that only change others, 1, or 2
/// for emoji.
pub fn char_width(c: char) -> usize {
    look(c).width()
}

/// Cells a text takes.
pub fn text_width(text: &str) -> usize {
    text.chars().map(char_width).sum()
}

pub struct Window {
    pixels: *mut u32,
    pub width: i32,
    pub height: i32,
}

pub const SCROLL_W: i32 = 8;

/// Position and height of the thumb on a track `h` pixels high.
pub fn scroll_thumb(h: i32, total: usize, shown: usize, first: usize) -> (i32, i32) {
    let height = (h * shown as i32 / total.max(1) as i32).max(20).min(h);
    let room = total.saturating_sub(shown).max(1);
    ((h - height) * first.min(room) as i32 / room as i32, height)
}

/// First row to show when the thumb is dragged to `y` (its top edge).
pub fn scroll_first(h: i32, total: usize, shown: usize, y: i32) -> usize {
    let (_, height) = scroll_thumb(h, total, shown, 0);
    let (range, room) = ((h - height).max(1), total.saturating_sub(shown));
    (y.clamp(0, range) as usize * room + range as usize / 2) / range as usize
}

impl Window {
    /// Open the program's window. A program can have one.
    pub fn open(width: i32, height: i32, title: &str) -> Option<Window> {
        let size = width as u32 | (height as u32) << 16;
        let pixels = syscall(16, size, title.as_ptr() as u32, title.len() as u32);
        if pixels == 0 || pixels == u32::MAX {
            return None;
        }
        syscall(19, (&raw mut FONT) as u32, FONT_GLYPHS as u32, 0);
        Some(Window { pixels: pixels as *mut u32, width, height })
    }

    /// Let the user change the window's size; `Event::Resize` then tells.
    pub fn allow_resize(&self) {
        syscall(21, 0, 0, 0);
    }

    /// Get a surface of another size; it starts out black.
    pub fn resize(&mut self, width: i32, height: i32) -> bool {
        let done = syscall(22, width as u32 | (height as u32) << 16, 0, 0) == 1;
        if done {
            (self.width, self.height) = (width, height);
        }
        done
    }

    /// A vertical scroll bar: `shown` rows of `total`, from `first` on.
    pub fn scroll_bar(&mut self, x: i32, y: i32, h: i32, total: usize, shown: usize, first: usize, color: u32) {
        if total > shown {
            let (top, height) = scroll_thumb(h, total, shown, first);
            self.fill(x, y + top, SCROLL_W, height, color);
        }
    }

    /// Show everything drawn so far.
    pub fn present(&self) {
        self.present_rect(0, 0, self.width, self.height);
    }

    /// Show one area of the window.
    pub fn present_rect(&self, x: i32, y: i32, w: i32, h: i32) {
        let (x0, y0) = (x.clamp(0, self.width), y.clamp(0, self.height));
        let (x1, y1) = ((x + w).clamp(0, self.width), (y + h).clamp(0, self.height));
        if x1 > x0 && y1 > y0 {
            syscall(17, x0 as u32 | (y0 as u32) << 16, (x1 - x0) as u32 | ((y1 - y0) as u32) << 16, 0);
        }
    }

    /// Wait for the next event, at most `timeout_ms` milliseconds.
    pub fn wait_event(&self, timeout_ms: u32) -> Event {
        let mut raw = [0u32; 4];
        syscall(18, raw.as_mut_ptr() as u32, timeout_ms, 0);
        let [kind, a, b, c] = raw;
        let (x, y) = (a as i32, b as i32);
        match kind {
            1 => Event::Key(a),
            2 => Event::MouseDown { x, y, button: c },
            3 => Event::MouseUp { x, y, button: c },
            5 => Event::Wheel(c as i32),
            7 => Event::Redraw,
            6 => Event::Resize { width: x, height: y },
            4 => Event::MouseMove { x, y, buttons: c },
            _ => Event::None,
        }
    }

    /// The window's pixels from row `y` on, `rows` rows of them, as bytes
    /// (for saving a picture).
    pub fn rows(&self, y: i32, rows: i32) -> &[u8] {
        let (y, rows) = (y.clamp(0, self.height), rows.clamp(0, self.height - y.clamp(0, self.height)));
        unsafe {
            let start = self.pixels.add((y * self.width) as usize) as *const u8;
            core::slice::from_raw_parts(start, (rows * self.width * 4) as usize)
        }
    }

    /// The same, writable (for loading a picture).
    pub fn rows_mut(&mut self, y: i32, rows: i32) -> &mut [u8] {
        let (y, rows) = (y.clamp(0, self.height), rows.clamp(0, self.height - y.clamp(0, self.height)));
        unsafe {
            let start = self.pixels.add((y * self.width) as usize) as *mut u8;
            core::slice::from_raw_parts_mut(start, (rows * self.width * 4) as usize)
        }
    }

    pub fn pixel(&mut self, x: i32, y: i32, color: u32) {
        if x >= 0 && y >= 0 && x < self.width && y < self.height {
            unsafe { self.pixels.add((y * self.width + x) as usize).write(color) };
        }
    }

    pub fn fill(&mut self, x: i32, y: i32, w: i32, h: i32, color: u32) {
        let (x0, y0) = (x.clamp(0, self.width), y.clamp(0, self.height));
        let (x1, y1) = ((x + w).clamp(0, self.width), (y + h).clamp(0, self.height));
        for py in y0..y1 {
            for px in x0..x1 {
                unsafe { self.pixels.add((py * self.width + px) as usize).write(color) };
            }
        }
    }

    /// One-pixel outline.
    pub fn frame(&mut self, x: i32, y: i32, w: i32, h: i32, color: u32) {
        self.fill(x, y, w, 1, color);
        self.fill(x, y + h - 1, w, 1, color);
        self.fill(x, y, 1, h, color);
        self.fill(x + w - 1, y, 1, h, color);
    }

    /// Filled circle.
    pub fn disc(&mut self, cx: i32, cy: i32, radius: i32, color: u32) {
        for dy in -radius..=radius {
            let mut half = 0;
            while (half + 1) * (half + 1) + dy * dy <= radius * radius {
                half += 1;
            }
            self.fill(cx - half, cy + dy, 2 * half + 1, 1, color);
        }
    }

    /// Straight line drawn with a round pen of the given radius.
    pub fn line(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, radius: i32, color: u32) {
        let (dx, dy) = ((x1 - x0).abs(), -(y1 - y0).abs());
        let (sx, sy) = (if x0 < x1 { 1 } else { -1 }, if y0 < y1 { 1 } else { -1 });
        let (mut x, mut y, mut err) = (x0, y0, dx + dy);
        loop {
            if radius == 0 {
                self.pixel(x, y, color);
            } else {
                self.disc(x, y, radius, color);
            }
            if x == x1 && y == y1 {
                break;
            }
            let twice = 2 * err;
            if twice >= dy {
                err += dy;
                x += sx;
            }
            if twice <= dx {
                err += dx;
                y += sy;
            }
        }
    }

    /// Draw text with the system font, each font pixel `scale` pixels
    /// wide and tall. Returns the x position after the text.
    pub fn text_scaled(&mut self, mut x: i32, y: i32, text: &str, scale: i32, color: u32) -> i32 {
        for ch in text.chars() {
            let look = look(ch);
            let color = look.color(color);
            for part in 0..look.width() as u16 {
                for row in 0..GLYPH_H {
                    let bits = font_row(look.glyph() + part, row as usize);
                    for col in 0..GLYPH_W {
                        if bits & (0x80 >> col) != 0 {
                            self.fill(x + col * scale, y + row * scale, scale, scale, color);
                        }
                    }
                }
                x += GLYPH_W * scale;
            }
        }
        x
    }

    pub fn text(&mut self, x: i32, y: i32, text: &str, color: u32) -> i32 {
        self.text_scaled(x, y, text, 1, color)
    }

    /// Text centered inside a rectangle.
    pub fn text_centered(&mut self, x: i32, y: i32, w: i32, h: i32, text: &str, color: u32) {
        let tx = x + (w - text_width(text) as i32 * GLYPH_W) / 2;
        self.text(tx, y + (h - GLYPH_H) / 2, text, color);
    }
}
