//! Console: a character grid drawn on the linear framebuffer (VBE graphics
//! mode) or, as a fallback, in 80x25 VGA text mode.
//!
//! The console remembers the contents of every cell, so scrolling never
//! reads video memory (slow on real hardware) and redraws only the cells
//! that actually changed.
//!
//! Every public function runs with interrupts disabled, which makes the
//! console safe to use from several threads and from interrupt handlers.

use crate::boot::BootInfo;
use crate::font::{self, GLYPH_H, GLYPH_W};
use crate::port::outb;
use crate::serial;
use crate::util::{self, Racy};
use core::fmt;

// --- palette -----------------------------------------------------------------

pub const BG: u8 = 0;
pub const FG: u8 = 1;
pub const DIM: u8 = 2;
pub const AMBER: u8 = 3;
pub const GREEN: u8 = 4;
pub const RED: u8 = 5;
pub const CYAN: u8 = 6;
pub const BAR: u8 = 7;
pub const WHITE: u8 = 8;
pub const PANIC_BG: u8 = 9;
const COLORS: usize = 10;

/// Colors as 0xRRGGBB.
const PALETTE_RGB: [u32; COLORS] = [
    0x0B1020, // background
    0xD7DCE6, // text
    0x7A8499, // dimmed text
    0xF2A33A, // amber (accent)
    0x7BD88F, // green
    0xFF6B6B, // red
    0x5CC8FF, // cyan
    0x1B2540, // status bar
    0xFFFFFF, // white
    0x6E1423, // panic screen background
];

/// Closest matches in the 16-color VGA text palette.
const PALETTE_VGA: [u8; COLORS] = [0x0, 0x7, 0x8, 0xE, 0xA, 0xC, 0xB, 0x1, 0xF, 0x4];

// --- state -------------------------------------------------------------------

const MAX_COLS: usize = 160;
const MAX_ROWS: usize = 64;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Cell {
    glyph: u16,
    fg: u8,
    bg: u8,
}

const BLANK: Cell = Cell { glyph: 0, fg: 0, bg: 0 };

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    None,
    Framebuffer,
    VgaText,
    /// The grid lives in a desktop window; the window manager draws it.
    Window,
}

struct Console {
    mode: Mode,
    // Framebuffer. While its memory cannot be reached (above 4 GB, before
    // paging is on) `fb` is null and only the grid is kept.
    fb: *mut u8,
    fb_phys: u64,
    fb_size: u32,
    /// Side of the square of screen pixels that shows one pixel; `width`
    /// and `height` count these squares.
    scale: usize,
    pitch: usize,
    width: usize,
    height: usize,
    bytes_pp: usize,
    colors: [u32; COLORS],
    // character grid
    cols: usize,
    rows: usize,
    top: usize, // first console row; the status bar sits above it
    cx: usize,
    cy: usize,
    fg: u8,
    bg: u8,
    cursor: bool,
    cells: [Cell; MAX_COLS * MAX_ROWS],
}

static CON: Racy<Console> = Racy::new(Console {
    mode: Mode::None,
    fb: core::ptr::null_mut(),
    fb_phys: 0,
    fb_size: 0,
    scale: 0, // all zeros here keep the grid out of the kernel file
    pitch: 0,
    width: 0,
    height: 0,
    bytes_pp: 0,
    colors: [0; COLORS],
    cols: 0,
    rows: 0,
    top: 0,
    cx: 0,
    cy: 0,
    fg: 0,
    bg: 0,
    cursor: false,
    cells: [BLANK; MAX_COLS * MAX_ROWS],
});

/// How many times to enlarge the picture so that text stays readable on
/// very dense screens: the most that still leaves 1440x810 or more.
fn scale_for(width: usize, height: usize) -> usize {
    (width / 1440).min(height / 810).clamp(1, 4)
}

impl Console {
    fn init(&mut self, info: &BootInfo) {
        let bpp = info.fb_bpp as usize;
        if (info.fb_addr != 0 || info.fb_addr_high != 0) && (bpp == 32 || bpp == 24) && info.fb_width >= 320 {
            self.mode = Mode::Framebuffer;
            self.fb_phys = (info.fb_addr_high as u64) << 32 | info.fb_addr as u64;
            self.fb_size = info.fb_pitch.saturating_mul(info.fb_height);
            if info.fb_addr_high == 0 {
                self.fb = info.fb_addr as *mut u8;
            }
            self.scale = scale_for(info.fb_width as usize, info.fb_height as usize);
            self.pitch = info.fb_pitch as usize;
            self.width = info.fb_width as usize / self.scale;
            self.height = info.fb_height as usize / self.scale;
            self.bytes_pp = bpp / 8;
            *SHIFTS.get() = (info.fb_rpos, info.fb_gpos, info.fb_bpos);
            for (i, rgb) in PALETTE_RGB.iter().enumerate() {
                let (r, g, b) = ((rgb >> 16) & 0xFF, (rgb >> 8) & 0xFF, rgb & 0xFF);
                self.colors[i] = (r << info.fb_rpos) | (g << info.fb_gpos) | (b << info.fb_bpos);
            }
            self.cols = (self.width / GLYPH_W).min(MAX_COLS);
            self.rows = (self.height / GLYPH_H).min(MAX_ROWS);
        } else {
            // Without a picture, UEFI leaves nothing to write text to; the
            // grid is kept and the serial port still gets everything.
            self.mode = if info.firmware == 1 { Mode::None } else { Mode::VgaText };
            self.cols = 80;
            self.rows = 25;
        }
        self.top = 1;
        self.fg = FG;
        self.bg = BG;
        self.cx = 0;
        self.cy = self.top;
        self.fill_screen(BG);
    }

    /// Fill the whole screen and reset the grid.
    fn fill_screen(&mut self, bg: u8) {
        match self.mode {
            Mode::Framebuffer => {
                let color = self.colors[bg as usize];
                for y in 0..self.height {
                    self.fill_span(0, y, self.width, color);
                }
            }
            Mode::VgaText => {
                let attr = (PALETTE_VGA[bg as usize] << 4) | PALETTE_VGA[FG as usize];
                for i in 0..80 * 25 {
                    unsafe {
                        let p = (0xB8000 as *mut u8).add(i * 2);
                        p.write_volatile(b' ');
                        p.add(1).write_volatile(attr);
                    }
                }
            }
            Mode::Window => crate::wm::terminal_changed(0, 0, self.cols, self.rows),
            Mode::None => {}
        }
        let blank = Cell { glyph: 0, fg: FG, bg };
        for cell in self.cells.iter_mut() {
            *cell = blank;
        }
    }

    #[inline]
    fn fill_span(&mut self, x: usize, y: usize, len: usize, color: u32) {
        for line in 0..self.scale {
            self.fill_line(x * self.scale, y * self.scale + line, len * self.scale, color);
        }
    }

    /// The same in actual screen pixels.
    #[inline]
    fn fill_line(&mut self, x: usize, y: usize, len: usize, color: u32) {
        if self.fb.is_null() {
            return;
        }
        unsafe {
            let mut p = self.fb.add(y * self.pitch + x * self.bytes_pp);
            if self.bytes_pp == 4 {
                for _ in 0..len {
                    (p as *mut u32).write_volatile(color);
                    p = p.add(4);
                }
            } else {
                for _ in 0..len {
                    p.write_volatile(color as u8);
                    p.add(1).write_volatile((color >> 8) as u8);
                    p.add(2).write_volatile((color >> 16) as u8);
                    p = p.add(3);
                }
            }
        }
    }

    fn draw_cell(&mut self, col: usize, row: usize) {
        let cell = self.cells[row * MAX_COLS + col];
        match self.mode {
            Mode::Framebuffer if self.scale > 1 => {
                let fg = self.colors[cell.fg as usize];
                let bg = self.colors[cell.bg as usize];
                let (x, y) = (col * GLYPH_W, row * GLYPH_H);
                for (dy, bits) in font::glyph(cell.glyph).iter().enumerate() {
                    for dx in 0..GLYPH_W {
                        self.fill_span(x + dx, y + dy, 1, if bits & (0x80 >> dx) != 0 { fg } else { bg });
                    }
                }
            }
            Mode::Framebuffer if self.fb.is_null() => {}
            Mode::Framebuffer => {
                let fg = self.colors[cell.fg as usize];
                let bg = self.colors[cell.bg as usize];
                let bitmap = font::glyph(cell.glyph);
                let (x, y) = (col * GLYPH_W, row * GLYPH_H);
                for (dy, bits) in bitmap.iter().enumerate() {
                    unsafe {
                        let mut p = self.fb.add((y + dy) * self.pitch + x * self.bytes_pp);
                        for dx in 0..GLYPH_W {
                            let color = if bits & (0x80 >> dx) != 0 { fg } else { bg };
                            if self.bytes_pp == 4 {
                                (p as *mut u32).write_volatile(color);
                            } else {
                                p.write_volatile(color as u8);
                                p.add(1).write_volatile((color >> 8) as u8);
                                p.add(2).write_volatile((color >> 16) as u8);
                            }
                            p = p.add(self.bytes_pp);
                        }
                    }
                }
            }
            Mode::VgaText => {
                let ch = match font::ascii_fallback(cell.glyph) {
                    0 => b' ',
                    c => c,
                };
                let attr = (PALETTE_VGA[cell.bg as usize] << 4) | PALETTE_VGA[cell.fg as usize];
                unsafe {
                    let p = (0xB8000 as *mut u8).add((row * 80 + col) * 2);
                    p.write_volatile(ch);
                    p.add(1).write_volatile(attr);
                }
            }
            Mode::Window => crate::wm::terminal_changed(col, row, 1, 1),
            Mode::None => {}
        }
    }

    fn set_cell(&mut self, col: usize, row: usize, cell: Cell) {
        if col >= self.cols || row >= self.rows {
            return;
        }
        let slot = &mut self.cells[row * MAX_COLS + col];
        if *slot != cell {
            *slot = cell;
            self.draw_cell(col, row);
        }
    }

    fn scroll(&mut self) {
        for row in self.top..self.rows - 1 {
            for col in 0..self.cols {
                let below = self.cells[(row + 1) * MAX_COLS + col];
                self.set_cell(col, row, below);
            }
        }
        let blank = Cell { glyph: 0, fg: self.fg, bg: self.bg };
        for col in 0..self.cols {
            self.set_cell(col, self.rows - 1, blank);
        }
    }

    fn newline(&mut self) {
        self.cx = 0;
        if self.cy + 1 >= self.rows {
            self.scroll();
        } else {
            self.cy += 1;
        }
    }

    fn put_glyph(&mut self, glyph: u16) {
        if self.cx >= self.cols {
            self.newline();
        }
        let cell = Cell { glyph, fg: self.fg, bg: self.bg };
        self.set_cell(self.cx, self.cy, cell);
        self.cx += 1;
    }

    fn put_char(&mut self, c: char) {
        match c {
            '\n' => self.newline(),
            '\r' => self.cx = 0,
            '\t' => {
                let next = (self.cx / 8 + 1) * 8;
                while self.cx < next.min(self.cols) {
                    self.put_glyph(b' ' as u16);
                }
            }
            '\x08' => {
                if self.cx > 0 {
                    self.cx -= 1;
                }
            }
            _ => self.put_glyph(font::glyph_for(c)),
        }
    }

    fn hide_cursor(&mut self) {
        let drawn = matches!(self.mode, Mode::Framebuffer | Mode::Window);
        if self.cursor && drawn && self.cx < self.cols {
            self.draw_cell(self.cx, self.cy);
        }
    }

    fn show_cursor(&mut self) {
        if !self.cursor {
            return;
        }
        match self.mode {
            Mode::Framebuffer if self.cx < self.cols => {
                let color = self.colors[AMBER as usize];
                let (x, y) = (self.cx * GLYPH_W, self.cy * GLYPH_H);
                for dy in 13..15 {
                    self.fill_span(x, y + dy, GLYPH_W, color);
                }
            }
            Mode::Window if self.cx < self.cols => {
                crate::wm::terminal_changed(self.cx, self.cy, 1, 1);
            }
            Mode::VgaText => {
                let pos = (self.cy * 80 + self.cx.min(79)) as u16;
                outb(0x3D4, 0x0F);
                outb(0x3D5, pos as u8);
                outb(0x3D4, 0x0E);
                outb(0x3D5, (pos >> 8) as u8);
            }
            _ => {}
        }
    }

    fn write_str(&mut self, s: &str) {
        self.hide_cursor();
        for c in s.chars() {
            self.put_char(c);
        }
        self.show_cursor();
    }

    fn clear(&mut self) {
        self.hide_cursor();
        let blank = Cell { glyph: 0, fg: FG, bg: BG };
        for row in self.top..self.rows {
            for col in 0..self.cols {
                self.set_cell(col, row, blank);
            }
        }
        self.cx = 0;
        self.cy = self.top;
        self.show_cursor();
    }

    /// Text anywhere on the grid, without moving the cursor.
    fn write_at(&mut self, mut col: usize, row: usize, s: &str, fg: u8, bg: u8) {
        for c in s.chars() {
            self.set_cell(col, row, Cell { glyph: font::glyph_for(c), fg, bg });
            col += 1;
        }
    }
}

// --- public interface --------------------------------------------------------

pub fn init(info: &BootInfo) {
    CON.get().init(info);
}

pub fn write_str(s: &str) {
    util::without_interrupts(|| CON.get().write_str(s));
}

pub fn clear() {
    util::without_interrupts(|| CON.get().clear());
}

pub fn set_fg(color: u8) {
    CON.get().fg = color;
}

pub fn cols() -> usize {
    CON.get().cols
}

pub fn cursor(on: bool) {
    util::without_interrupts(|| {
        let con = CON.get();
        con.hide_cursor();
        con.cursor = on;
        con.show_cursor();
    });
}

/// Put a font glyph by number (bypassing Unicode mapping).
pub fn put_glyph(glyph: u16) {
    util::without_interrupts(|| {
        let con = CON.get();
        con.hide_cursor();
        con.put_glyph(glyph);
        con.show_cursor();
    });
}

/// Physical address and size in bytes of the framebuffer, if there is one.
pub fn framebuffer() -> Option<(u64, u32)> {
    let con = CON.get();
    match con.mode {
        Mode::Framebuffer => Some((con.fb_phys, con.fb_size)),
        _ => None,
    }
}

/// Tell the console that the framebuffer now lives at another address
/// (used once, when paging moves it into the kernel device window), or
/// that it cannot be reached at all.
pub fn relocate_framebuffer(addr: Option<u32>) {
    let con = CON.get();
    if con.mode != Mode::Framebuffer {
        return;
    }
    let Some(addr) = addr else {
        con.mode = Mode::None;
        return;
    };
    let first_time = con.fb.is_null();
    con.fb = addr as *mut u8;
    if first_time {
        // Show what has been written so far.
        for y in 0..con.height {
            con.fill_span(0, y, con.width, con.colors[BG as usize]);
        }
        for row in 0..con.rows {
            for col in 0..con.cols {
                con.draw_cell(col, row);
            }
        }
    }
}

/// Everything the graphics layer needs to know about the screen.
#[derive(Clone, Copy)]
pub struct Video {
    pub addr: u32,
    pub pitch: usize,
    pub width: usize,
    pub height: usize,
    pub bytes_pp: usize,
    /// Screen pixels per pixel, in each direction.
    pub scale: usize,
    pub shifts: (u32, u32, u32),
}

static SHIFTS: Racy<(u32, u32, u32)> = Racy::new((16, 8, 0));

pub fn video() -> Option<Video> {
    let con = CON.get();
    (con.mode == Mode::Framebuffer).then(|| Video {
        addr: con.fb as u32,
        pitch: con.pitch,
        width: con.width,
        height: con.height,
        bytes_pp: con.bytes_pp,
        scale: con.scale,
        shifts: *SHIFTS.get(),
    })
}

/// Move the console into a desktop window of the given size in cells.
/// From here on the window manager draws it.
pub fn enter_window(cols: usize, rows: usize) {
    util::without_interrupts(|| {
        let con = CON.get();
        con.mode = Mode::Window;
        con.cols = cols.min(MAX_COLS);
        con.rows = rows.min(MAX_ROWS);
        con.top = 0;
        con.cx = 0;
        con.cy = 0;
        con.fill_screen(BG);
    });
}

/// Grid size in cells: (columns, rows).
pub fn grid() -> (usize, usize) {
    let con = CON.get();
    (con.cols, con.rows)
}

/// One cell for the window manager: (glyph, foreground, background) with
/// colors as 0xRRGGBB.
pub fn cell(col: usize, row: usize) -> (u16, u32, u32) {
    let c = CON.get().cells[row * MAX_COLS + col];
    (c.glyph, PALETTE_RGB[c.fg as usize], PALETTE_RGB[c.bg as usize])
}

/// Where the text cursor is, if it is showing.
pub fn cursor_cell() -> Option<(usize, usize)> {
    let con = CON.get();
    (con.cursor && con.cx < con.cols).then_some((con.cx, con.cy))
}

/// Status bar in the top row of the screen.
pub fn status_bar(left: &str, right: &str) {
    util::without_interrupts(|| draw_status_bar(left, right));
}

fn draw_status_bar(left: &str, right: &str) {
    let con = CON.get();
    // On the desktop the window manager draws its own bar.
    if matches!(con.mode, Mode::None | Mode::Window) {
        return;
    }
    let cols = con.cols;
    let right_len = right.chars().count();
    let left_len = left.chars().count();
    let right_col = cols.saturating_sub(right_len + 1);
    for col in 0..cols {
        let in_left = col >= 1 && col < 1 + left_len;
        let in_right = col >= right_col && col < right_col + right_len;
        if !in_left && !in_right {
            con.set_cell(col, 0, Cell { glyph: 0, fg: FG, bg: BAR });
        }
    }
    con.write_at(1, 0, left, AMBER, BAR);
    if right_col > 1 + left_len {
        con.write_at(right_col, 0, right, FG, BAR);
    }
}

fn enlarged(scale: usize) -> &'static str {
    match scale {
        1 => "",
        2 => " enlarged 2 times",
        3 => " enlarged 3 times",
        _ => " enlarged 4 times",
    }
}

/// Describe the current video mode.
pub fn describe(out: &mut dyn fmt::Write) -> fmt::Result {
    let con = CON.get();
    match con.mode {
        Mode::Framebuffer => write!(
            out,
            "{}x{}{}, {} bits per pixel, {}x{} character console",
            con.width * con.scale,
            con.height * con.scale,
            enlarged(con.scale),
            con.bytes_pp * 8,
            con.cols,
            con.rows
        ),
        Mode::Window => write!(
            out,
            "{}x{}{}, {} bits per pixel, desktop",
            con.width * con.scale,
            con.height * con.scale,
            enlarged(con.scale),
            con.bytes_pp * 8
        ),
        Mode::VgaText => write!(out, "VGA text mode 80x25"),
        Mode::None => write!(out, "none"),
    }
}

/// Emergency screen: everything red, cursor at the top.
pub fn panic_screen() {
    let con = CON.get();
    if con.mode == Mode::None {
        return;
    }
    con.cursor = false;
    con.top = 0;
    if con.mode == Mode::Window {
        // Take the whole screen back from the desktop.
        con.mode = Mode::Framebuffer;
        con.cols = (con.width / GLYPH_W).min(MAX_COLS);
        con.rows = (con.height / GLYPH_H).min(MAX_ROWS);
    }
    con.fill_screen(PANIC_BG);
    con.fg = WHITE;
    con.bg = PANIC_BG;
    con.cx = 0;
    con.cy = 1;
}

// --- kprint! / kprintln! -----------------------------------------------------

struct Writer;

impl fmt::Write for Writer {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        serial::write_str(s);
        write_str(s);
        Ok(())
    }
}

pub fn _print(args: fmt::Arguments) {
    let _ = fmt::Write::write_fmt(&mut Writer, args);
}

#[macro_export]
macro_rules! kprint {
    ($($arg:tt)*) => { $crate::console::_print(format_args!($($arg)*)) };
}

#[macro_export]
macro_rules! kprintln {
    () => { $crate::kprint!("\n") };
    ($($arg:tt)*) => {{
        $crate::console::_print(format_args!($($arg)*));
        $crate::kprint!("\n");
    }};
}

/// Print text in the given color, then switch back to the default.
#[macro_export]
macro_rules! kcolor {
    ($color:expr, $($arg:tt)*) => {{
        $crate::console::set_fg($color);
        $crate::console::_print(format_args!($($arg)*));
        $crate::console::set_fg($crate::console::FG);
    }};
}
