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
}

pub const KEY_F5: u32 = 0x11_0105;

const FONT_GLYPHS: usize = 320;
static mut FONT: [u8; FONT_GLYPHS * 16] = [0; FONT_GLYPHS * 16];

fn font_row(glyph: u16, row: usize) -> u8 {
    let glyph = if (glyph as usize) < FONT_GLYPHS { glyph } else { b'?' as u16 };
    unsafe { (&raw const FONT).cast::<u8>().add(glyph as usize * 16 + row).read() }
}

/// Glyph numbers of characters already looked up, plus one (zero means
/// "not asked yet"). Covers Latin letters with accents.
const CACHED: usize = 0x180;
static mut GLYPHS: [u16; CACHED] = [0; CACHED];

/// Which glyph of the system font shows this character.
pub fn glyph_for(c: char) -> u16 {
    let code = c as usize;
    if (0x20..0x7F).contains(&code) {
        return code as u16;
    }
    if code >= CACHED {
        return syscall(20, code as u32, 0, 0) as u16;
    }
    let slot = unsafe { (&raw mut GLYPHS).cast::<u16>().add(code) };
    let cached = unsafe { slot.read() };
    if cached != 0 {
        return cached - 1;
    }
    let glyph = syscall(20, code as u32, 0, 0) as u16;
    unsafe { slot.write(glyph + 1) };
    glyph
}

pub struct Window {
    pixels: *mut u32,
    pub width: i32,
    pub height: i32,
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
            let glyph = glyph_for(ch);
            for row in 0..GLYPH_H {
                let bits = font_row(glyph, row as usize);
                for col in 0..GLYPH_W {
                    if bits & (0x80 >> col) != 0 {
                        self.fill(x + col * scale, y + row * scale, scale, scale, color);
                    }
                }
            }
            x += GLYPH_W * scale;
        }
        x
    }

    pub fn text(&mut self, x: i32, y: i32, text: &str, color: u32) -> i32 {
        self.text_scaled(x, y, text, 1, color)
    }

    /// Text centered inside a rectangle.
    pub fn text_centered(&mut self, x: i32, y: i32, w: i32, h: i32, text: &str, color: u32) {
        let tx = x + (w - text.chars().count() as i32 * GLYPH_W) / 2;
        self.text(tx, y + (h - GLYPH_H) / 2, text, color);
    }
}
