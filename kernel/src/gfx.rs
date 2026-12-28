//! Graphics: an off-screen back buffer, drawing primitives and the mouse
//! pointer.
//!
//! Everything is drawn into the back buffer first and then copied to the
//! screen in one go, so half-drawn windows never show. Pixels in the back
//! buffer are already in the screen's own format.

use crate::console::{self, Video};
use crate::font::{self, GLYPH_H, GLYPH_W};
use crate::memory;
use crate::util::Racy;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Rect {
        Rect { x, y, w, h }
    }

    pub fn right(&self) -> i32 {
        self.x + self.w
    }

    pub fn bottom(&self) -> i32 {
        self.y + self.h
    }

    pub fn is_empty(&self) -> bool {
        self.w <= 0 || self.h <= 0
    }

    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }

    pub fn covers(&self, other: &Rect) -> bool {
        other.x >= self.x && other.y >= self.y && other.right() <= self.right() && other.bottom() <= self.bottom()
    }

    pub fn intersect(&self, other: &Rect) -> Rect {
        let x = self.x.max(other.x);
        let y = self.y.max(other.y);
        Rect::new(x, y, self.right().min(other.right()) - x, self.bottom().min(other.bottom()) - y)
    }

    /// Smallest rectangle containing both.
    pub fn union(&self, other: &Rect) -> Rect {
        if self.is_empty() {
            return *other;
        }
        if other.is_empty() {
            return *self;
        }
        let x = self.x.min(other.x);
        let y = self.y.min(other.y);
        Rect::new(x, y, self.right().max(other.right()) - x, self.bottom().max(other.bottom()) - y)
    }
}

struct Gfx {
    video: Option<Video>,
    back: *mut u32,
}

static GFX: Racy<Gfx> = Racy::new(Gfx { video: None, back: core::ptr::null_mut() });

/// Set up the back buffer. Fails in text mode or when memory is short.
pub fn init() -> bool {
    let Some(video) = console::video() else {
        return false;
    };
    let bytes = video.width * video.height * 4;
    let Some(back) = memory::alloc_contiguous(bytes.div_ceil(memory::FRAME_SIZE as usize)) else {
        return false;
    };
    *GFX.get() = Gfx { video: Some(video), back: back as *mut u32 };
    true
}

fn video() -> Video {
    GFX.get().video.expect("graphics not initialized")
}

pub fn screen() -> Rect {
    let v = video();
    Rect::new(0, 0, v.width as i32, v.height as i32)
}

/// Convert 0xRRGGBB to the screen's pixel format.
pub fn rgb(color: u32) -> u32 {
    let (r, g, b) = video().shifts;
    (((color >> 16) & 0xFF) << r) | (((color >> 8) & 0xFF) << g) | ((color & 0xFF) << b)
}

/// Blend two 0xRRGGBB colors: `t` runs from 0 (all `a`) to 256 (all `b`).
pub fn mix(a: u32, b: u32, t: u32) -> u32 {
    let channel = |shift: u32| {
        let (ca, cb) = ((a >> shift) & 0xFF, (b >> shift) & 0xFF);
        ((ca * (256 - t) + cb * t) >> 8) << shift
    };
    channel(16) | channel(8) | channel(0)
}

fn row(y: i32) -> *mut u32 {
    unsafe { GFX.get().back.add(y as usize * video().width) }
}

/// Fill a rectangle. `clip` limits where pixels may change.
pub fn fill(clip: &Rect, rect: Rect, color: u32) {
    let r = rect.intersect(clip).intersect(&screen());
    if r.is_empty() {
        return;
    }
    let pixel = rgb(color);
    for y in r.y..r.bottom() {
        let line = unsafe { core::slice::from_raw_parts_mut(row(y).add(r.x as usize), r.w as usize) };
        line.fill(pixel);
    }
}

/// One-pixel outline.
pub fn outline(clip: &Rect, rect: Rect, color: u32) {
    fill(clip, Rect::new(rect.x, rect.y, rect.w, 1), color);
    fill(clip, Rect::new(rect.x, rect.bottom() - 1, rect.w, 1), color);
    fill(clip, Rect::new(rect.x, rect.y, 1, rect.h), color);
    fill(clip, Rect::new(rect.right() - 1, rect.y, 1, rect.h), color);
}

/// Vertical gradient between two colors over the height of `rect`.
pub fn gradient(clip: &Rect, rect: Rect, top: u32, bottom: u32) {
    let r = rect.intersect(clip).intersect(&screen());
    for y in r.y..r.bottom() {
        let t = ((y - rect.y) * 256 / rect.h.max(1)) as u32;
        fill(clip, Rect::new(r.x, y, r.w, 1), mix(top, bottom, t));
    }
}

/// Filled circle.
pub fn disc(clip: &Rect, cx: i32, cy: i32, radius: i32, color: u32) {
    let limit = clip.intersect(&screen());
    for dy in -radius..=radius {
        let y = cy + dy;
        if y < limit.y || y >= limit.bottom() {
            continue;
        }
        // Half-width of the circle on this line.
        let mut half = 0;
        while (half + 1) * (half + 1) + dy * dy <= radius * radius {
            half += 1;
        }
        fill(clip, Rect::new(cx - half, y, 2 * half + 1, 1), color);
    }
}

/// Darken what is already drawn: `keep` of 256 parts of the brightness
/// stay. Used for window shadows.
pub fn shade(clip: &Rect, rect: Rect, keep: u32) {
    let r = rect.intersect(clip).intersect(&screen());
    if r.is_empty() {
        return;
    }
    let (rs, gs, bs) = video().shifts;
    for y in r.y..r.bottom() {
        let line = unsafe { core::slice::from_raw_parts_mut(row(y).add(r.x as usize), r.w as usize) };
        for pixel in line {
            let dim = |shift: u32| ((((*pixel >> shift) & 0xFF) * keep) >> 8) << shift;
            *pixel = dim(rs) | dim(gs) | dim(bs);
        }
    }
}

/// Copy 0x00RRGGBB pixels from a program's window into place. `src` holds
/// rows of `src_width` pixels and corresponds to the top-left of `dst`.
pub fn blit(clip: &Rect, dst: Rect, src: *const u32, src_width: usize) {
    let r = dst.intersect(clip).intersect(&screen());
    if r.is_empty() {
        return;
    }
    let native = video().shifts == (16, 8, 0);
    for y in r.y..r.bottom() {
        unsafe {
            let from = src.add((y - dst.y) as usize * src_width + (r.x - dst.x) as usize);
            let to = row(y).add(r.x as usize);
            if native {
                core::ptr::copy_nonoverlapping(from, to, r.w as usize);
            } else {
                for i in 0..r.w as usize {
                    to.add(i).write(rgb(from.add(i).read()));
                }
            }
        }
    }
}

/// Like `blit`, with every pixel of the source shown as a square of `zoom`
/// pixels.
pub fn blit_zoomed(clip: &Rect, dst: Rect, src: *const u32, src_width: usize, zoom: i32) {
    let r = dst.intersect(clip).intersect(&screen());
    for y in r.y..r.bottom() {
        unsafe {
            let from = src.add(((y - dst.y) / zoom) as usize * src_width);
            let to = row(y);
            for x in r.x..r.right() {
                to.add(x as usize).write(rgb(from.add(((x - dst.x) / zoom) as usize).read()));
            }
        }
    }
}

/// Draw one font glyph. With `bg` the whole cell is painted; without it
/// only the glyph's own pixels are.
pub fn glyph(clip: &Rect, x: i32, y: i32, index: u16, fg: u32, bg: Option<u32>) {
    let cell = Rect::new(x, y, GLYPH_W as i32, GLYPH_H as i32);
    let limit = cell.intersect(clip).intersect(&screen());
    if limit.is_empty() {
        return;
    }
    let (fg, bg) = (rgb(fg), bg.map(rgb));
    let bitmap = font::glyph(index);
    for py in limit.y..limit.bottom() {
        let bits = bitmap[(py - y) as usize];
        let line = row(py);
        for px in limit.x..limit.right() {
            let lit = bits & (0x80 >> (px - x)) != 0;
            let color = if lit { Some(fg) } else { bg };
            if let Some(color) = color {
                unsafe { line.add(px as usize).write(color) };
            }
        }
    }
}

/// Draw text with a transparent background; returns the x after it.
pub fn text(clip: &Rect, mut x: i32, y: i32, s: &str, color: u32) -> i32 {
    for c in s.chars() {
        let first = font::glyph_for(c);
        for part in 0..font::width(c) as u16 {
            glyph(clip, x, y, first + part, font::tint(first).unwrap_or(color), None);
            x += GLYPH_W as i32;
        }
    }
    x
}

pub fn text_width(s: &str) -> i32 {
    (s.chars().map(font::width).sum::<usize>() * GLYPH_W) as i32
}

/// Put one pixel, enlarged as the screen needs, straight onto the screen.
unsafe fn put(v: &Video, x: usize, y: usize, color: u32) {
    for line in 0..v.scale {
        let mut p = (v.addr as *mut u8).add((y * v.scale + line) * v.pitch + x * v.scale * v.bytes_pp);
        for _ in 0..v.scale {
            if v.bytes_pp == 4 {
                (p as *mut u32).write_volatile(color);
            } else {
                p.write_volatile(color as u8);
                p.add(1).write_volatile((color >> 8) as u8);
                p.add(2).write_volatile((color >> 16) as u8);
            }
            p = p.add(v.bytes_pp);
        }
    }
}

/// Copy `count` pixels of one line to the screen, each as a square.
unsafe fn present_enlarged(v: &Video, src: *const u32, x: usize, y: usize, count: usize) {
    if v.bytes_pp != 4 {
        for i in 0..count {
            put(v, x + i, y, src.add(i).read());
        }
        return;
    }
    // Line by line, left to right: the order screens take fastest.
    for line in 0..v.scale {
        let mut p = (v.addr as *mut u8).add((y * v.scale + line) * v.pitch + x * v.scale * 4) as *mut u32;
        for i in 0..count {
            let pixel = src.add(i).read();
            for _ in 0..v.scale {
                p.write(pixel);
                p = p.add(1);
            }
        }
    }
}

/// Copy part of the back buffer to the screen.
pub fn present(rect: &Rect) {
    let v = video();
    let r = rect.intersect(&screen());
    if r.is_empty() {
        return;
    }
    if v.scale > 1 {
        for y in r.y..r.bottom() {
            unsafe { present_enlarged(&v, row(y).add(r.x as usize), r.x as usize, y as usize, r.w as usize) };
        }
        return;
    }
    for y in r.y..r.bottom() {
        unsafe {
            let src = row(y).add(r.x as usize);
            let dst = (v.addr as *mut u8).add(y as usize * v.pitch + r.x as usize * v.bytes_pp);
            if v.bytes_pp == 4 {
                core::ptr::copy_nonoverlapping(src, dst as *mut u32, r.w as usize);
            } else {
                for i in 0..r.w as usize {
                    let pixel = src.add(i).read();
                    let p = dst.add(i * 3);
                    p.write_volatile(pixel as u8);
                    p.add(1).write_volatile((pixel >> 8) as u8);
                    p.add(2).write_volatile((pixel >> 16) as u8);
                }
            }
        }
    }
}

// --- mouse pointer -----------------------------------------------------------

/// Arrow shape: X is the outline, a dot is the fill, a space is see-through.
const POINTER: [&[u8]; 18] = [
    b"X           ",
    b"XX          ",
    b"X.X         ",
    b"X..X        ",
    b"X...X       ",
    b"X....X      ",
    b"X.....X     ",
    b"X......X    ",
    b"X.......X   ",
    b"X........X  ",
    b"X.........X ",
    b"X......XXXXX",
    b"X...X..X    ",
    b"X..X X..X   ",
    b"X.X  X..X   ",
    b"XX    X..X  ",
    b"X     X..X  ",
    b"       XX   ",
];

/// Screen area covered by the pointer when its tip is at (x, y).
pub fn pointer_rect(x: i32, y: i32) -> Rect {
    Rect::new(x, y, POINTER[0].len() as i32, POINTER.len() as i32)
}

/// Draw the pointer straight onto the screen, on top of everything. It is
/// never part of the back buffer; erasing it means presenting what is
/// underneath again.
pub fn draw_pointer(x: i32, y: i32) {
    let v = video();
    let (outline, fill) = (rgb(0x0B1020), rgb(0xFFFFFF));
    for (dy, line) in POINTER.iter().enumerate() {
        for (dx, &kind) in line.iter().enumerate() {
            let (px, py) = (x + dx as i32, y + dy as i32);
            if kind == b' ' || !screen().contains(px, py) {
                continue;
            }
            let color = if kind == b'X' { outline } else { fill };
            unsafe { put(&v, px as usize, py as usize, color) };
        }
    }
}
