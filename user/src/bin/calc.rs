//! Calculator with six decimal places of fixed-point arithmetic.
#![no_std]
#![no_main]

use kairos::gui::*;
use kairos::*;

const SCALE: i64 = 1_000_000;
const LIMIT: i64 = 999_999_999_999 * SCALE;

const BG: u32 = 0x0E1428;
const DISPLAY: u32 = 0x0B1020;
const KEY: u32 = 0x1B2540;
const KEY_OP: u32 = 0x26345E;
const KEY_DOWN_COLOR: u32 = 0xF2A33A;
const TEXT: u32 = 0xD7DCE6;
const AMBER: u32 = 0xF2A33A;

const W: i32 = 232;
const H: i32 = 306;
const PAD: i32 = 8;
const KEY_W: i32 = 50;
const KEY_H: i32 = 42;
const GAP: i32 = 5;
const KEYS_Y: i32 = 72;

/// Label and action character of each key, row by row. A zero is a gap.
const KEYS: [[(&str, u8); 4]; 5] = [
    [("C", b'c'), ("<-", 8), ("+/-", b'n'), ("/", b'/')],
    [("7", b'7'), ("8", b'8'), ("9", b'9'), ("*", b'*')],
    [("4", b'4'), ("5", b'5'), ("6", b'6'), ("-", b'-')],
    [("1", b'1'), ("2", b'2'), ("3", b'3'), ("+", b'+')],
    [("0", b'0'), (".", b'.'), ("=", b'='), ("", 0)],
];

struct Calc {
    /// Digits being typed; empty when showing a result.
    entry: Text<16>,
    value: i64,
    pending: Option<u8>,
    shown: i64,
    error: bool,
}

fn parse(text: &str) -> i64 {
    let mut whole: i64 = 0;
    let mut fraction: i64 = 0;
    let mut digits = 0;
    let mut after_point = false;
    for byte in text.bytes() {
        match byte {
            b'.' => after_point = true,
            b'0'..=b'9' if after_point => {
                if digits < 6 {
                    fraction = fraction * 10 + (byte - b'0') as i64;
                    digits += 1;
                }
            }
            b'0'..=b'9' => whole = whole * 10 + (byte - b'0') as i64,
            _ => {}
        }
    }
    for _ in digits..6 {
        fraction *= 10;
    }
    whole * SCALE + fraction
}

fn format(value: i64, out: &mut Text<24>) {
    out.clear();
    if value < 0 {
        out.push(b'-');
    }
    let magnitude = value.unsigned_abs();
    out.push_num(magnitude / SCALE as u64, 1);
    let mut fraction = magnitude % SCALE as u64;
    if fraction != 0 {
        out.push(b'.');
        let mut width = 6;
        while fraction % 10 == 0 {
            fraction /= 10;
            width -= 1;
        }
        out.push_num(fraction, width);
    }
}

impl Calc {
    fn current(&self) -> i64 {
        if self.entry.len() > 0 {
            parse(self.entry.as_str())
        } else {
            self.shown
        }
    }

    fn apply(&mut self) {
        let right = self.current();
        let result = match self.pending {
            Some(b'+') => self.value.checked_add(right),
            Some(b'-') => self.value.checked_sub(right),
            Some(b'*') => i64::try_from(self.value as i128 * right as i128 / SCALE as i128).ok(),
            Some(b'/') if right == 0 => None,
            Some(b'/') => i64::try_from(self.value as i128 * SCALE as i128 / right as i128).ok(),
            _ => Some(right),
        };
        match result {
            Some(value) if value.abs() <= LIMIT => {
                self.value = value;
                self.shown = value;
            }
            _ => self.error = true,
        }
        self.entry.clear();
    }

    fn key(&mut self, key: u8) {
        if self.error && key != b'c' {
            return;
        }
        match key {
            b'0'..=b'9' => {
                if self.entry.len() < 12 {
                    self.entry.push(key);
                }
            }
            b'.' => {
                if !self.entry.as_str().contains('.') {
                    if self.entry.len() == 0 {
                        self.entry.push(b'0');
                    }
                    self.entry.push(b'.');
                }
            }
            8 => self.entry.pop(),
            b'n' => {
                let negated = -self.current();
                self.shown = negated;
                self.entry.clear();
            }
            b'+' | b'-' | b'*' | b'/' => {
                self.apply();
                self.pending = Some(key);
            }
            b'=' => {
                self.apply();
                self.pending = None;
            }
            b'c' => {
                self.entry.clear();
                self.value = 0;
                self.shown = 0;
                self.pending = None;
                self.error = false;
            }
            _ => {}
        }
    }
}

fn key_rect(row: usize, col: usize) -> (i32, i32, i32, i32) {
    let x = PAD + col as i32 * (KEY_W + GAP);
    let y = KEYS_Y + row as i32 * (KEY_H + GAP);
    // The equals key is twice as wide.
    let w = if KEYS[row][col].1 == b'=' { 2 * KEY_W + GAP } else { KEY_W };
    (x, y, w, KEY_H)
}

fn key_at(x: i32, y: i32) -> Option<u8> {
    for row in 0..5 {
        for col in 0..4 {
            let (kx, ky, kw, kh) = key_rect(row, col);
            let action = KEYS[row][col].1;
            if action != 0 && x >= kx && x < kx + kw && y >= ky && y < ky + kh {
                return Some(action);
            }
        }
    }
    None
}

fn draw(window: &mut Window, calc: &Calc, held: Option<u8>) {
    window.fill(0, 0, W, H, BG);
    window.fill(PAD, PAD, W - 2 * PAD, 54, DISPLAY);

    let mut text = Text::<24>::new();
    if calc.error {
        text.push_str(tr!("Error" | "Błąd"));
    } else if calc.entry.len() > 0 {
        text.push_str(calc.entry.as_str());
    } else {
        format(calc.shown, &mut text);
    }
    // Large digits while they fit, small ones for long numbers.
    let scale = if text.len() <= 12 { 2 } else { 1 };
    let width = text.len() as i32 * GLYPH_W * scale;
    let y = PAD + (54 - GLYPH_H * scale) / 2;
    window.text_scaled(W - PAD - 8 - width, y, text.as_str(), scale, TEXT);
    if let Some(op) = calc.pending {
        let label = [op];
        window.text(PAD + 6, PAD + 4, core::str::from_utf8(&label).unwrap_or(""), AMBER);
    }

    for row in 0..5 {
        for col in 0..4 {
            let (label, action) = KEYS[row][col];
            if action == 0 {
                continue;
            }
            let (x, y, w, h) = key_rect(row, col);
            let operator = !action.is_ascii_digit() && action != b'.';
            let down = held == Some(action);
            let color = if down { KEY_DOWN_COLOR } else if operator { KEY_OP } else { KEY };
            window.fill(x, y, w, h, color);
            window.text_centered(x, y, w, h, label, if down { DISPLAY } else { TEXT });
        }
    }
    window.present();
}

#[no_mangle]
fn main() {
    let Some(mut window) = Window::open(W, H, "Calculator") else {
        print(tr!("calc needs the desktop.\n" | "calc wymaga pulpitu.\n"));
        return;
    };
    let mut calc = Calc { entry: Text::new(), value: 0, pending: None, shown: 0, error: false };
    let mut held = None;
    draw(&mut window, &calc, held);
    loop {
        match window.wait_event(60_000) {
            Event::Key(key) => {
                let action = match key {
                    KEY_ENTER => b'=',
                    KEY_BACKSPACE => 8,
                    KEY_ESC => b'c',
                    k if k < 128 => (k as u8).to_ascii_lowercase(),
                    _ => 0,
                };
                calc.key(action);
            }
            Event::MouseDown { x, y, button: LEFT_BUTTON } => {
                held = key_at(x, y);
                if let Some(action) = held {
                    calc.key(action);
                }
            }
            Event::MouseUp { .. } => held = None,
            Event::Redraw => {}
            _ => continue,
        }
        draw(&mut window, &calc, held);
    }
}
