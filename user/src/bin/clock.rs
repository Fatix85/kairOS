//! Analog clock.
#![no_std]
#![no_main]

use kairos::gui::*;
use kairos::*;

const W: i32 = 220;
const H: i32 = 256;
const CX: i32 = W / 2;
const CY: i32 = 108;
const RADIUS: i32 = 92;

const BG: u32 = 0x0E1428;
const RIM: u32 = 0x3A4A7A;
const FACE: u32 = 0x0B1020;
const TEXT: u32 = 0xD7DCE6;
const DIM: u32 = 0x7A8499;
const AMBER: u32 = 0xF2A33A;
const RED: u32 = 0xFF6B6B;

/// sin(i * 6 degrees) * 1024 for the sixty positions around the dial.
const SINE: [i32; 60] = [
    0, 107, 213, 316, 416, 512, 602, 685, 761, 828, 887, 935, 974, 1002, 1018, 1024, 1018, 1002, 974,
    935, 887, 828, 761, 685, 602, 512, 416, 316, 213, 107, 0, -107, -213, -316, -416, -512, -602, -685,
    -761, -828, -887, -935, -974, -1002, -1018, -1024, -1018, -1002, -974, -935, -887, -828, -761, -685,
    -602, -512, -416, -316, -213, -107,
];

/// Point on the dial: position 0 is twelve o'clock, going clockwise.
fn point(position: u32, length: i32) -> (i32, i32) {
    let i = (position % 60) as usize;
    (CX + SINE[i] * length / 1024, CY - SINE[(i + 15) % 60] * length / 1024)
}

fn draw(window: &mut Window, seconds: u32) {
    let (h, m, s) = (seconds / 3600 % 24, seconds / 60 % 60, seconds % 60);
    window.fill(0, 0, W, H, BG);
    window.disc(CX, CY, RADIUS, RIM);
    window.disc(CX, CY, RADIUS - 5, FACE);
    for mark in 0..60 {
        let (x, y) = point(mark, RADIUS - 12);
        if mark % 5 == 0 {
            window.disc(x, y, if mark % 15 == 0 { 3 } else { 2 }, TEXT);
        } else {
            window.pixel(x, y, DIM);
        }
    }
    let (hx, hy) = point(h % 12 * 5 + m / 12, RADIUS - 44);
    window.line(CX, CY, hx, hy, 3, TEXT);
    let (mx, my) = point(m, RADIUS - 22);
    window.line(CX, CY, mx, my, 2, TEXT);
    let (sx, sy) = point(s, RADIUS - 16);
    window.line(CX, CY, sx, sy, 0, RED);
    window.disc(CX, CY, 4, AMBER);

    let mut text = Text::<16>::new();
    text.push_num(h as u64, 2).push(b':').push_num(m as u64, 2).push(b':').push_num(s as u64, 2);
    window.text_scaled(CX - 8 * GLYPH_W, 214, text.as_str(), 2, TEXT);
    window.present();
}

#[no_mangle]
fn main() {
    let Some(mut window) = Window::open(W, H, "Clock") else {
        print(tr!("clock needs the desktop.\n" | "clock wymaga pulpitu.\n"));
        return;
    };
    let mut shown = u32::MAX;
    loop {
        let now = clock();
        if now != shown {
            shown = now;
            draw(&mut window, now);
        }
        window.wait_event(200);
    }
}
