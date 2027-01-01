//! Drawing board: hold the left button and move. The picture can be
//! saved to disk and comes back the next time the program starts.
#![no_std]
#![no_main]

use kairos::gui::*;
use kairos::*;

const W: i32 = 520;
const H: i32 = 384;
const TOOLBAR: i32 = 40;
const PAPER: u32 = 0xF4F1EA;
const BAR: u32 = 0x1B2540;
const TEXT: u32 = 0xD7DCE6;
const AMBER: u32 = 0xF2A33A;

const COLORS: [u32; 8] =
    [0x1B1B1B, 0xE74C3C, 0xF2A33A, 0xF1C40F, 0x2ECC71, 0x3498DB, 0x9B59B6, 0xF4F1EA];
const BRUSHES: [i32; 3] = [1, 3, 7];
const SWATCH: i32 = 26;
const CLEAR_X: i32 = W - 70;
const SAVE_X: i32 = W - 136;
const SAVE: Both = ("Save", "Zapisz");
const PICTURE: &str = "/home/picture.raw";

struct Paint {
    color: usize,
    brush: usize,
    /// Last pen position while the button is held.
    last: Option<(i32, i32)>,
    save_label: Both,
}

fn swatch_x(index: usize) -> i32 {
    8 + index as i32 * (SWATCH + 4)
}

fn brush_x(index: usize) -> i32 {
    swatch_x(COLORS.len()) + 14 + index as i32 * (SWATCH + 4)
}

fn draw_toolbar(window: &mut Window, paint: &Paint) {
    window.fill(0, 0, W, TOOLBAR, BAR);
    for (i, &color) in COLORS.iter().enumerate() {
        let x = swatch_x(i);
        window.fill(x, 7, SWATCH, SWATCH, color);
        if i == paint.color {
            window.frame(x - 2, 5, SWATCH + 4, SWATCH + 4, AMBER);
            window.frame(x - 1, 6, SWATCH + 2, SWATCH + 2, AMBER);
        }
    }
    for (i, &radius) in BRUSHES.iter().enumerate() {
        let x = brush_x(i);
        window.fill(x, 7, SWATCH, SWATCH, 0x0E1428);
        window.disc(x + SWATCH / 2, 7 + SWATCH / 2, radius, TEXT);
        if i == paint.brush {
            window.frame(x - 1, 6, SWATCH + 2, SWATCH + 2, AMBER);
        }
    }
    window.fill(CLEAR_X, 7, 62, SWATCH, 0x26345E);
    window.text_centered(CLEAR_X, 7, 62, SWATCH, tr!("Clear" | "Wyczyść"), TEXT);
    window.fill(SAVE_X, 7, 62, SWATCH, 0x26345E);
    window.text_centered(SAVE_X, 7, 62, SWATCH, pick(paint.save_label), TEXT);
    window.present_rect(0, 0, W, TOOLBAR);
}

/// Write the paper to disk as raw pixels.
fn save(window: &mut Window, paint: &mut Paint) {
    let ok = fs::write(PICTURE, window.rows(TOOLBAR, H - TOOLBAR));
    paint.save_label = if ok { ("Saved", "Gotowe") } else { ("No disk", "Brak") };
    draw_toolbar(window, paint);
}

/// Bring back the picture saved earlier, if there is one.
fn load(window: &mut Window) -> bool {
    let paper = window.rows_mut(TOOLBAR, H - TOOLBAR);
    let expected = paper.len();
    let loaded = fs::read(PICTURE, paper) == Some(expected);
    if loaded {
        window.present_rect(0, TOOLBAR, W, H - TOOLBAR);
    }
    loaded
}

fn clear(window: &mut Window) {
    window.fill(0, TOOLBAR, W, H - TOOLBAR, PAPER);
    window.present_rect(0, TOOLBAR, W, H - TOOLBAR);
}

/// Draw a stroke segment and show just the part of the window it touched.
fn stroke(window: &mut Window, paint: &Paint, from: (i32, i32), to: (i32, i32)) {
    let radius = BRUSHES[paint.brush];
    // Keep the pen on the paper: clamp so the toolbar is never drawn over.
    let clamp = |(x, y): (i32, i32)| (x.clamp(radius, W - 1 - radius), y.clamp(TOOLBAR + radius, H - 1 - radius));
    let (a, b) = (clamp(from), clamp(to));
    window.line(a.0, a.1, b.0, b.1, radius, COLORS[paint.color]);
    let (x0, y0) = (a.0.min(b.0) - radius, a.1.min(b.1) - radius);
    let (x1, y1) = (a.0.max(b.0) + radius, a.1.max(b.1) + radius);
    window.present_rect(x0, y0, x1 - x0 + 1, y1 - y0 + 1);
}

fn toolbar_click(window: &mut Window, paint: &mut Paint, x: i32) {
    if x >= CLEAR_X {
        clear(window);
    } else if x >= SAVE_X {
        save(window, paint);
        return;
    }
    paint.save_label = SAVE;
    for i in 0..COLORS.len() {
        if (swatch_x(i)..swatch_x(i) + SWATCH).contains(&x) {
            paint.color = i;
        }
    }
    for i in 0..BRUSHES.len() {
        if (brush_x(i)..brush_x(i) + SWATCH).contains(&x) {
            paint.brush = i;
        }
    }
    draw_toolbar(window, paint);
}

#[no_mangle]
fn main() {
    let Some(mut window) = Window::open(W, H, "Paint") else {
        print(tr!("paint needs the desktop.\n" | "paint wymaga pulpitu.\n"));
        return;
    };
    let mut paint = Paint { color: 0, brush: 1, last: None, save_label: SAVE };
    draw_toolbar(&mut window, &paint);
    if !load(&mut window) {
        clear(&mut window);
    }
    loop {
        match window.wait_event(60_000) {
            Event::MouseDown { x, y, button: LEFT_BUTTON } => {
                if y < TOOLBAR {
                    toolbar_click(&mut window, &mut paint, x);
                } else {
                    stroke(&mut window, &paint, (x, y), (x, y));
                    paint.last = Some((x, y));
                }
            }
            Event::MouseMove { x, y, buttons } => {
                if buttons & LEFT_BUTTON == 0 {
                    paint.last = None;
                } else if let Some(last) = paint.last {
                    stroke(&mut window, &paint, last, (x, y));
                    paint.last = Some((x, y));
                }
            }
            Event::MouseUp { .. } => paint.last = None,
            Event::Redraw => draw_toolbar(&mut window, &paint),
            Event::Key(key) => {
                match key {
                    k if (b'1' as u32..=b'8' as u32).contains(&k) => paint.color = (k - b'1' as u32) as usize,
                    k if k == b'[' as u32 => paint.brush = paint.brush.saturating_sub(1),
                    k if k == b']' as u32 => paint.brush = (paint.brush + 1).min(BRUSHES.len() - 1),
                    k if k == b'c' as u32 => clear(&mut window),
                    k if k == b's' as u32 => {
                        save(&mut window, &mut paint);
                        continue;
                    }
                    _ => {}
                }
                paint.save_label = SAVE;
                draw_toolbar(&mut window, &paint);
            }
            _ => {}
        }
    }
}
