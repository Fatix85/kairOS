//! Text editor. Opens the file named in its start-up text, or
//! /home/notes.txt. F5 saves.
#![no_std]
#![no_main]

use kairos::gui::*;
use kairos::*;

const W: i32 = 616;
const H: i32 = 424;
const STATUS_H: i32 = 24;
const HINT_H: i32 = 22;
const MARGIN: i32 = 8;
const TEXT_Y: i32 = STATUS_H + 6;

/// Columns and rows of text that fit a window.
fn grid(window: &Window) -> (usize, usize) {
    let cols = (window.width - 2 * MARGIN - SCROLL_W) / GLYPH_W;
    let rows = (window.height - TEXT_Y - HINT_H - 4) / GLYPH_H;
    (cols.max(1) as usize, rows.max(1) as usize)
}

const BG: u32 = 0x0E1428;
const BAR: u32 = 0x1B2540;
const TEXT: u32 = 0xD7DCE6;
const DIM: u32 = 0x7A8499;
const AMBER: u32 = 0xF2A33A;
const GREEN: u32 = 0x7BD88F;
const RED: u32 = 0xFF6B6B;

const CAPACITY: usize = 32 * 1024;
const MAX_ROWS: usize = 2048;

/// A row as shown on screen: byte range in the text, and whether it ends
/// at a line break (or the end of the text) rather than at the right edge.
#[derive(Clone, Copy)]
struct Row {
    start: usize,
    end: usize,
    hard: bool,
}

static mut BUFFER: [u8; CAPACITY] = [0; CAPACITY];
static mut ROW_TABLE: [Row; MAX_ROWS] = [Row { start: 0, end: 0, hard: false }; MAX_ROWS];

struct Editor {
    text: &'static mut [u8; CAPACITY],
    rows: &'static mut [Row; MAX_ROWS],
    row_count: usize,
    len: usize,
    cursor: usize,
    /// First row shown.
    top: usize,
    /// Columns and rows of the window.
    cols: usize,
    lines: usize,
    /// Scrolled by hand: leave the cursor out of view until a key is pressed.
    loose: bool,
    path: Text<96>,
    state: Both,
    state_color: u32,
}

fn char_len(lead: u8) -> usize {
    match lead {
        0xF0..=0xFF => 4,
        0xE0..=0xEF => 3,
        0xC0..=0xDF => 2,
        _ => 1,
    }
}

impl Editor {
    /// Split the text into screen rows, wrapping at the right edge.
    fn layout(&mut self) {
        let mut count = 0;
        let (mut start, mut col, mut i) = (0, 0, 0);
        while i < self.len && count < MAX_ROWS - 1 {
            let byte = self.text[i];
            if byte == b'\n' {
                self.rows[count] = Row { start, end: i, hard: true };
                count += 1;
                i += 1;
                start = i;
                col = 0;
                continue;
            }
            let width = self.char_at(i).map_or(1, char_width);
            if col + width > self.cols {
                self.rows[count] = Row { start, end: i, hard: false };
                count += 1;
                start = i;
                col = 0;
            }
            col += width;
            i += char_len(byte);
        }
        self.rows[count] = Row { start, end: self.len, hard: true };
        self.row_count = count + 1;
    }

    fn char_at(&self, at: usize) -> Option<char> {
        let end = (at + char_len(self.text[at])).min(self.len);
        core::str::from_utf8(&self.text[at..end]).ok()?.chars().next()
    }

    fn slice(&self, start: usize, end: usize) -> &str {
        core::str::from_utf8(&self.text[start..end.min(self.len)]).unwrap_or("?")
    }

    /// Row and column of the cursor.
    fn position(&self) -> (usize, usize) {
        let row = (0..self.row_count)
            .find(|&r| {
                let row = self.rows[r];
                self.cursor >= row.start && (self.cursor < row.end || (self.cursor == row.end && row.hard))
            })
            .unwrap_or(self.row_count - 1);
        (row, self.slice(self.rows[row].start, self.cursor).chars().count())
    }

    /// Byte position of column `col` in `row`, or the row's end if shorter.
    fn locate(&self, row: usize, col: usize) -> usize {
        let Row { start, end, hard } = self.rows[row];
        let text = self.slice(start, end);
        let offset = text.char_indices().nth(col).map(|(i, _)| i);
        match offset {
            Some(offset) => start + offset,
            // The end of a wrapped row is the start of the next one, so
            // stop one character short of it.
            None if !hard => start + text.char_indices().last().map_or(0, |(i, _)| i),
            None => end,
        }
    }

    fn insert(&mut self, bytes: &[u8]) {
        if self.len + bytes.len() > CAPACITY {
            return;
        }
        self.text.copy_within(self.cursor..self.len, self.cursor + bytes.len());
        self.text[self.cursor..self.cursor + bytes.len()].copy_from_slice(bytes);
        self.len += bytes.len();
        self.cursor += bytes.len();
        self.modified();
    }

    fn step_back(&self) -> usize {
        let mut i = self.cursor.saturating_sub(1);
        while i > 0 && self.text[i] & 0xC0 == 0x80 {
            i -= 1;
        }
        i
    }

    fn backspace(&mut self) {
        if self.cursor == 0 {
            return;
        }
        let from = self.step_back();
        self.text.copy_within(self.cursor..self.len, from);
        self.len -= self.cursor - from;
        self.cursor = from;
        self.modified();
    }

    fn modified(&mut self) {
        self.state = ("modified", "zmieniony");
        self.state_color = AMBER;
    }

    fn key(&mut self, key: u32) {
        self.loose = false;
        match key {
            KEY_F5 => self.save(),
            KEY_ENTER => self.insert(b"\n"),
            KEY_BACKSPACE => self.backspace(),
            9 => self.insert(b"    "),
            KEY_LEFT => self.cursor = self.step_back(),
            KEY_RIGHT if self.cursor < self.len => self.cursor += char_len(self.text[self.cursor]),
            KEY_UP | KEY_DOWN => {
                let (row, col) = self.position();
                let target = if key == KEY_UP { row.checked_sub(1) } else { Some(row + 1) };
                if let Some(target) = target.filter(|&t| t < self.row_count) {
                    self.cursor = self.locate(target, col);
                }
            }
            KEY_PAGE_UP | KEY_PAGE_DOWN => {
                let (row, col) = self.position();
                let step = self.lines.saturating_sub(1).max(1);
                let target = if key == KEY_PAGE_UP { row.saturating_sub(step) } else { (row + step).min(self.row_count - 1) };
                self.cursor = self.locate(target, col);
            }
            KEY_HOME => self.cursor = self.rows[self.position().0].start,
            KEY_END => self.cursor = self.locate(self.position().0, usize::MAX),
            KEY_DELETE if self.cursor < self.len => {
                self.cursor += char_len(self.text[self.cursor]);
                self.backspace();
            }
            _ => {
                if let Some(c) = char::from_u32(key).filter(|c| !c.is_control()) {
                    let mut encoded = [0u8; 4];
                    self.insert(c.encode_utf8(&mut encoded).as_bytes());
                }
            }
        }
    }

    fn save(&mut self) {
        if fs::write(self.path.as_str(), &self.text[..self.len]) {
            self.state = ("saved", "zapisany");
            self.state_color = GREEN;
        } else {
            self.state = ("could not save", "nie udało się zapisać");
            self.state_color = RED;
        }
    }

    fn draw(&mut self, window: &mut Window) {
        (self.cols, self.lines) = grid(window);
        self.layout();
        let (row, col) = self.position();
        let (width, height) = (window.width, window.height);
        // Scroll just enough to keep the cursor in view.
        if self.loose {
            self.top = self.top.min(self.row_count.saturating_sub(self.lines));
        } else if row < self.top {
            self.top = row;
        } else if row >= self.top + self.lines {
            self.top = row + 1 - self.lines;
        }

        window.fill(0, 0, width, height, BG);
        window.fill(0, 0, width, STATUS_H, BAR);
        window.text(MARGIN, 4, self.path.as_str(), TEXT);
        let state_x = width - MARGIN - text_width(pick(self.state)) as i32 * GLYPH_W;
        window.text(state_x, 4, pick(self.state), self.state_color);

        for line in 0..self.lines.min(self.row_count - self.top) {
            let Row { start, end, .. } = self.rows[self.top + line];
            let y = TEXT_Y + line as i32 * GLYPH_H;
            window.text(MARGIN, y, core::str::from_utf8(&self.text[start..end]).unwrap_or("?"), TEXT);
        }
        if (self.top..self.top + self.lines).contains(&row) {
            let cursor_y = TEXT_Y + (row - self.top) as i32 * GLYPH_H;
            let x = text_width(self.slice(self.rows[row].start, self.cursor)) as i32 * GLYPH_W;
            window.fill(MARGIN + x, cursor_y, 2, GLYPH_H, AMBER);
        }
        let track = height - HINT_H - STATUS_H - 4;
        window.scroll_bar(width - SCROLL_W - 2, STATUS_H + 2, track, self.row_count, self.lines, self.top, DIM);

        window.fill(0, height - HINT_H, width, HINT_H, BAR);
        let x = window.text(MARGIN, height - HINT_H + 3, "F5", AMBER);
        window.text(x + GLYPH_W, height - HINT_H + 3, tr!("Save" | "Zapisz"), DIM);
        let mut info = Text::<48>::new();
        info.push_str(tr!("line " | "wiersz ")).push_num(row as u64 + 1, 1).push_str(tr!(", column " | ", kolumna ")).push_num(col as u64 + 1, 1);
        info.push_str(tr!("   " | "   bajtów: ")).push_num(self.len as u64, 1).push_str(tr!(" bytes" | ""));
        window.text(width - MARGIN - text_width(info.as_str()) as i32 * GLYPH_W, height - HINT_H + 3, info.as_str(), DIM);
        window.present();
    }
}

#[no_mangle]
fn main() {
    let Some(mut window) = Window::open(W, H, "Notes") else {
        print(tr!("notes needs the desktop.\n" | "notes wymaga pulpitu.\n"));
        return;
    };
    let mut editor = Editor {
        text: unsafe { &mut *(&raw mut BUFFER) },
        rows: unsafe { &mut *(&raw mut ROW_TABLE) },
        row_count: 1,
        len: 0,
        cursor: 0,
        top: 0,
        cols: 1,
        lines: 1,
        loose: false,
        path: Text::new(),
        state: ("new file", "nowy plik"),
        state_color: DIM,
    };
    let mut given = [0u8; 96];
    let given = param(&mut given);
    editor.path.push_str(if given.is_empty() { "/home/notes.txt" } else { given });

    match fs::read(editor.path.as_str(), &mut editor.text[..]) {
        Some(size) if size <= CAPACITY && core::str::from_utf8(&editor.text[..size]).is_ok() => {
            editor.len = size;
            editor.state = ("saved", "zapisany");
            editor.state_color = GREEN;
        }
        Some(_) => {
            editor.state = ("not a text file, or too large", "to nie jest tekst albo plik jest za duży");
            editor.state_color = RED;
        }
        None => {}
    }

    window.allow_resize();
    editor.draw(&mut window);
    // While the scroll bar is held: pointer offset inside its thumb.
    let mut held = None;
    loop {
        let (track, bar_x) = (window.height - HINT_H - STATUS_H - 4, window.width - SCROLL_W - 4);
        match window.wait_event(60_000) {
            Event::Key(key) => editor.key(key),
            Event::MouseDown { x, y, button: LEFT_BUTTON } if x >= bar_x && editor.row_count > editor.lines => {
                let (top, height) = scroll_thumb(track, editor.row_count, editor.lines, editor.top);
                let inside = y - STATUS_H - 2 - top;
                held = Some(if (0..height).contains(&inside) { inside } else { height / 2 });
                editor.loose = true;
                editor.top = scroll_first(track, editor.row_count, editor.lines, y - STATUS_H - 2 - held.unwrap_or(0));
            }
            Event::MouseMove { y, buttons, .. } if held.is_some() && buttons & LEFT_BUTTON != 0 => {
                editor.top = scroll_first(track, editor.row_count, editor.lines, y - STATUS_H - 2 - held.unwrap_or(0));
            }
            Event::MouseUp { .. } => {
                held = None;
                continue;
            }
            Event::MouseDown { x, y, button: LEFT_BUTTON } if y >= TEXT_Y && y < window.height - HINT_H => {
                let row = (editor.top + ((y - TEXT_Y) / GLYPH_H) as usize).min(editor.row_count - 1);
                let col = ((x - MARGIN + GLYPH_W / 2) / GLYPH_W).max(0) as usize;
                editor.cursor = editor.locate(row, col);
            }
            Event::Wheel(clicks) => {
                editor.loose = true;
                editor.top = (editor.top as i32 + clicks * 3).max(0) as usize;
            }
            Event::Resize { width, height } => {
                window.resize(width, height);
            }
            Event::Redraw => {}
            _ => continue,
        }
        editor.draw(&mut window);
    }
}
