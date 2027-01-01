//! Minesweeper. Mouse: left button opens, right button flags. Keyboard:
//! arrows move the cursor, Space opens, F flags, N starts a new game.
#![no_std]
#![no_main]

use kairos::gui::*;
use kairos::*;

const SIZE: usize = 10;
const MINES: usize = 12;
const CELL: i32 = 26;
const HEADER: i32 = 40;
const W: i32 = SIZE as i32 * CELL;
const H: i32 = HEADER + SIZE as i32 * CELL;

const BG: u32 = 0x0E1428;
const HIDDEN: u32 = 0x26345E;
const HIDDEN_EDGE: u32 = 0x3A4A7A;
const OPEN: u32 = 0x131B33;
const GRID: u32 = 0x0B1020;
const TEXT: u32 = 0xD7DCE6;
const AMBER: u32 = 0xF2A33A;
const RED: u32 = 0xFF6B6B;
const GREEN: u32 = 0x7BD88F;
const NUMBER: [u32; 9] =
    [0, 0x5CC8FF, 0x7BD88F, 0xFF6B6B, 0xC39BD3, 0xF2A33A, 0x48C9B0, 0xD7DCE6, 0x7A8499];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// Mines are placed on the first move, away from where it lands.
    Fresh,
    Playing,
    Won,
    Lost,
}

struct Game {
    mine: [bool; SIZE * SIZE],
    open: [bool; SIZE * SIZE],
    flag: [bool; SIZE * SIZE],
    phase: Phase,
    cursor: usize,
    seed: u32,
}

impl Game {
    fn new(seed: u32) -> Game {
        Game {
            mine: [false; SIZE * SIZE],
            open: [false; SIZE * SIZE],
            flag: [false; SIZE * SIZE],
            phase: Phase::Fresh,
            cursor: SIZE * SIZE / 2 + SIZE / 2,
            seed: seed | 1,
        }
    }

    fn random(&mut self) -> u32 {
        // Xorshift: small, fast, and plenty for placing mines.
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 17;
        self.seed ^= self.seed << 5;
        self.seed
    }

    fn neighbours(cell: usize) -> impl Iterator<Item = usize> {
        let (cx, cy) = ((cell % SIZE) as i32, (cell / SIZE) as i32);
        (-1..=1).flat_map(move |dy| (-1..=1).map(move |dx| (cx + dx, cy + dy))).filter_map(move |(x, y)| {
            let inside = x >= 0 && y >= 0 && x < SIZE as i32 && y < SIZE as i32;
            (inside && (x, y) != (cx, cy)).then_some(y as usize * SIZE + x as usize)
        })
    }

    fn count(&self, cell: usize) -> usize {
        Self::neighbours(cell).filter(|&n| self.mine[n]).count()
    }

    fn place_mines(&mut self, safe: usize) {
        let mut placed = 0;
        while placed < MINES {
            let cell = self.random() as usize % (SIZE * SIZE);
            let near = cell == safe || Self::neighbours(safe).any(|n| n == cell);
            if !self.mine[cell] && !near {
                self.mine[cell] = true;
                placed += 1;
            }
        }
        self.phase = Phase::Playing;
    }

    fn reveal(&mut self, start: usize) {
        if matches!(self.phase, Phase::Won | Phase::Lost) || self.flag[start] || self.open[start] {
            return;
        }
        if self.phase == Phase::Fresh {
            self.place_mines(start);
        }
        if self.mine[start] {
            self.phase = Phase::Lost;
            return;
        }
        // Open the cell; empty cells open their neighbours in turn.
        let mut stack = [0usize; SIZE * SIZE];
        let mut top = 0;
        stack[top] = start;
        top += 1;
        self.open[start] = true;
        while top > 0 {
            top -= 1;
            let cell = stack[top];
            if self.count(cell) != 0 {
                continue;
            }
            for n in Self::neighbours(cell) {
                if !self.open[n] && !self.flag[n] {
                    self.open[n] = true;
                    stack[top] = n;
                    top += 1;
                }
            }
        }
        let opened = self.open.iter().filter(|&&o| o).count();
        if opened == SIZE * SIZE - MINES {
            self.phase = Phase::Won;
        }
    }

    fn toggle_flag(&mut self, cell: usize) {
        if matches!(self.phase, Phase::Fresh | Phase::Playing) && !self.open[cell] {
            self.flag[cell] = !self.flag[cell];
        }
    }
}

fn draw(window: &mut Window, game: &Game) {
    window.fill(0, 0, W, HEADER, BG);
    let flags = game.flag.iter().filter(|&&f| f).count();
    let mut left = Text::<24>::new();
    left.push_str(tr!("Mines " | "Miny ")).push_num(MINES.saturating_sub(flags) as u64, 2);
    window.text(10, 12, left.as_str(), TEXT);
    let (status, color) = match game.phase {
        Phase::Won => (tr!("Cleared!" | "Wygrana!"), GREEN),
        Phase::Lost => (tr!("Boom." | "Bum."), RED),
        _ => (tr!("N: new game" | "N: nowa gra"), 0x7A8499),
    };
    window.text(W - 10 - text_width(status) as i32 * GLYPH_W, 12, status, color);

    for cell in 0..SIZE * SIZE {
        let (x, y) = ((cell % SIZE) as i32 * CELL, HEADER + (cell / SIZE) as i32 * CELL);
        let show_mine = game.mine[cell] && game.phase == Phase::Lost;
        if game.open[cell] || show_mine {
            window.fill(x, y, CELL, CELL, OPEN);
            if show_mine {
                window.disc(x + CELL / 2, y + CELL / 2, 7, RED);
            } else {
                let count = game.count(cell);
                if count > 0 {
                    let digit = [b'0' + count as u8];
                    let text = core::str::from_utf8(&digit).unwrap_or("");
                    window.text_centered(x, y, CELL, CELL, text, NUMBER[count]);
                }
            }
        } else {
            window.fill(x, y, CELL, CELL, HIDDEN);
            window.fill(x, y, CELL, 2, HIDDEN_EDGE);
            window.fill(x, y, 2, CELL, HIDDEN_EDGE);
            if game.flag[cell] {
                window.text_centered(x, y, CELL, CELL, "F", AMBER);
            }
        }
        window.frame(x, y, CELL + 1, CELL + 1, GRID);
        if cell == game.cursor {
            window.frame(x + 1, y + 1, CELL - 1, CELL - 1, AMBER);
            window.frame(x + 2, y + 2, CELL - 3, CELL - 3, AMBER);
        }
    }
    window.present();
}

fn cell_at(x: i32, y: i32) -> Option<usize> {
    let inside = x >= 0 && x < W && y >= HEADER && y < H;
    inside.then(|| ((y - HEADER) / CELL) as usize * SIZE + (x / CELL) as usize)
}

#[no_mangle]
fn main() {
    let Some(mut window) = Window::open(W, H, "Mines") else {
        print(tr!("mines needs the desktop.\n" | "mines wymaga pulpitu.\n"));
        return;
    };
    let mut game = Game::new(uptime_ms());
    draw(&mut window, &game);
    loop {
        match window.wait_event(60_000) {
            Event::MouseDown { x, y, button } => match cell_at(x, y) {
                Some(cell) => {
                    game.cursor = cell;
                    if button & LEFT_BUTTON != 0 {
                        game.reveal(cell);
                    } else if button & RIGHT_BUTTON != 0 {
                        game.toggle_flag(cell);
                    }
                }
                None => game = Game::new(uptime_ms()),
            },
            Event::Key(key) => {
                let (col, row) = (game.cursor % SIZE, game.cursor / SIZE);
                match key {
                    KEY_UP if row > 0 => game.cursor -= SIZE,
                    KEY_DOWN if row < SIZE - 1 => game.cursor += SIZE,
                    KEY_LEFT if col > 0 => game.cursor -= 1,
                    KEY_RIGHT if col < SIZE - 1 => game.cursor += 1,
                    KEY_ENTER => game.reveal(game.cursor),
                    k if k == b' ' as u32 => game.reveal(game.cursor),
                    k if k == b'f' as u32 => game.toggle_flag(game.cursor),
                    k if k == b'n' as u32 => game = Game::new(uptime_ms()),
                    _ => continue,
                }
            }
            Event::Redraw => {}
            _ => continue,
        }
        draw(&mut window, &game);
    }
}
