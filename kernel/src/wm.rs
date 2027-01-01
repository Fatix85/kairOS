//! The desktop: a window manager driven by the mouse, the keyboard or both.
//!
//! One kernel thread owns all window state. It reacts to the mouse, to
//! keys, to changes in the terminal's text, to programs drawing in their
//! windows and to the clock; it redraws what changed into the back buffer
//! and presents it.
//!
//! Everything can be done without a mouse: function keys open the menu
//! and switch, move and close windows, and F12 turns the arrow keys into a
//! pointer with Space as its button. A bar at the bottom shows the keys
//! that apply at the moment.

use crate::font::{self, GLYPH_H, GLYPH_W};
use crate::gfx::{self, Rect};
use crate::input::{self, Key};
use crate::sched::{self, State};
use crate::util::{self, FmtBuf, Racy};
use crate::uwin::{self, Event};
use crate::{console, cpu, heap, lang, memory, mouse, power, process, status, timer, CODENAME, VERSION};
use alloc::vec::Vec;
use core::fmt::Write;
use core::sync::atomic::{AtomicBool, Ordering};

const BAR_H: i32 = 24;
const HINT_H: i32 = 22;
const TITLE_H: i32 = 22;
const SHADOW: i32 = 6;
/// Strip at the right edge of the terminal for the scroll bar.
const SCROLL_W: i32 = 12;
/// Smallest contents a window can be given with the mouse.
const MIN_W: i32 = 240;
const MIN_H: i32 = 120;
const CELL_W: i32 = GLYPH_W as i32;
const CELL_H: i32 = GLYPH_H as i32;
const MENU_W: i32 = 196;
const MENU_ITEM_H: i32 = 24;
const START_W: i32 = 80;
const LEFT: u8 = 1;
const RIGHT: u8 = 2;

// Colors, 0xRRGGBB.
const DESK_TOP: u32 = 0x0B1020;
const DESK_BOTTOM: u32 = 0x1A2A52;
const BAR: u32 = 0x1B2540;
const BAR_ACTIVE: u32 = 0x2E3E6E;
const WINDOW: u32 = 0x0E1428;
const BORDER: u32 = 0x2A3760;
const BORDER_ACTIVE: u32 = 0x4A5F9E;
const TITLE: u32 = 0x161E38;
const TITLE_ACTIVE: u32 = 0x26345E;
const TEXT: u32 = 0xD7DCE6;
const DIM: u32 = 0x7A8499;
const AMBER: u32 = 0xF2A33A;
const GREEN: u32 = 0x7BD88F;
const RED: u32 = 0xFF6B6B;
const CYAN: u32 = 0x5CC8FF;
const CLOSE_HOT: u32 = 0xC0392B;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Terminal,
    Monitor,
    Wash,
    About,
    /// A window drawn by a user program; the number is its slot in `uwin`.
    User(usize),
}

impl Kind {
    /// The terminal hosts the shell, so it stays open.
    fn closable(self) -> bool {
        self != Kind::Terminal
    }
}

struct Window {
    id: u32,
    kind: Kind,
    title: FmtBuf<24>,
    x: i32,
    y: i32,
    client_w: i32,
    client_h: i32,
    /// Programs with contents of a fixed size are enlarged as a whole.
    zoom: i32,
    /// Place and size to go back to while the window fills the desktop.
    restore: Option<(i32, i32, i32, i32, i32)>,
}

impl Window {
    fn rect(&self) -> Rect {
        Rect::new(self.x, self.y, self.client_w + 2, self.client_h + TITLE_H + 2)
    }

    /// The window together with its shadow.
    fn outer(&self) -> Rect {
        let r = self.rect();
        Rect::new(r.x, r.y, r.w + SHADOW, r.h + SHADOW)
    }

    fn title_rect(&self) -> Rect {
        Rect::new(self.x + 1, self.y + 1, self.client_w, TITLE_H)
    }

    fn close_rect(&self) -> Rect {
        Rect::new(self.x + 1 + self.client_w - TITLE_H - 4, self.y + 1, TITLE_H + 4, TITLE_H)
    }

    /// The button that makes the window fill the desktop.
    fn maximize_rect(&self) -> Rect {
        let close = self.close_rect();
        let shift = if self.kind.closable() { close.w } else { 0 };
        Rect::new(close.x - shift, close.y, close.w, close.h)
    }

    /// Can the window be given another size?
    fn resizable(&self) -> bool {
        match self.kind {
            Kind::Terminal => true,
            Kind::User(slot) => uwin::info(slot).is_some_and(|info| info.resizable),
            _ => false,
        }
    }

    /// Does the button for filling the desktop make sense?
    fn can_maximize(&self) -> bool {
        matches!(self.kind, Kind::Terminal | Kind::User(_))
    }

    /// The part of the frame outside the window that takes hold of its
    /// right and lower edges.
    fn edge_at(&self, x: i32, y: i32) -> Option<(bool, bool)> {
        let r = self.rect();
        if self.restore.is_some() || !self.outer().contains(x, y) || r.contains(x, y) || !self.resizable() {
            return None;
        }
        Some((x >= r.right() - 18, y >= r.bottom() - 18))
    }

    /// Track of the terminal's scroll bar.
    fn scroll_track(&self) -> Rect {
        let client = self.client();
        Rect::new(client.right() - SCROLL_W, client.y, SCROLL_W, client.h)
    }

    fn client(&self) -> Rect {
        Rect::new(self.x + 1, self.y + 1 + TITLE_H, self.client_w, self.client_h)
    }
}

#[derive(Clone, Copy)]
enum Action {
    Open(Kind),
    Run(&'static str),
    Language,
    Reboot,
}

/// (English name, Polish name, what it does). Windows have these names too.
const MENU: [(&str, &str, Action); 13] = [
    ("Terminal", "Terminal", Action::Open(Kind::Terminal)),
    ("Files", "Pliki", Action::Run("files")),
    ("Notes", "Notatki", Action::Run("notes")),
    ("System Monitor", "Monitor systemu", Action::Open(Kind::Monitor)),
    ("Calculator", "Kalkulator", Action::Run("calc")),
    ("Paint", "Paint", Action::Run("paint")),
    ("Mines", "Saper", Action::Run("mines")),
    ("Clock", "Zegar", Action::Run("clock")),
    ("Chat", "Czat", Action::Run("chat")),
    ("Frania", "Frania", Action::Open(Kind::Wash)),
    ("About", "O systemie", Action::Open(Kind::About)),
    // Named in the language it changes to.
    ("Polski", "English", Action::Language),
    ("Reboot", "Uruchom ponownie", Action::Reboot),
];

/// A window's title in the language of the interface.
fn title_text(title: &str) -> &str {
    match MENU.iter().find(|(name, ..)| *name == title) {
        Some((_, polish, _)) if lang::polish() => polish,
        _ => title,
    }
}

/// What the pointer is over, for highlighting.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Hover {
    Nothing,
    Maximize(u32),
    Start,
    Task(u32),
    Close(u32),
    Menu(usize),
}

// --- state shared with interrupt handlers and other threads ------------------

/// Terminal cells changed since the desktop last looked:
/// (first column, first row, end column, end row).
static TERMINAL_DIRTY: Racy<Option<(usize, usize, usize, usize)>> = Racy::new(None);
static RUNNING: AtomicBool = AtomicBool::new(false);

pub fn running() -> bool {
    RUNNING.load(Ordering::Relaxed)
}

/// Called by the console whenever cells of the terminal change.
pub fn terminal_changed(col: usize, row: usize, cols: usize, rows: usize) {
    if !running() {
        return;
    }
    util::without_interrupts(|| {
        let dirty = TERMINAL_DIRTY.get();
        let (c1, r1) = (col + cols, row + rows);
        *dirty = Some(match *dirty {
            Some((a, b, c, d)) => (a.min(col), b.min(row), c.max(c1), d.max(r1)),
            None => (col, row, c1, r1),
        });
    });
    sched::notify_all();
}

/// Keyboard pointer mode: which keys are held right now.
struct PointerKeys {
    active: bool,
    /// Up, down, left, right.
    arrows: [bool; 4],
    left: bool,
    right: bool,
    slow: bool,
    changed: bool,
}

static POINTER_KEYS: Racy<PointerKeys> = Racy::new(PointerKeys {
    active: false,
    arrows: [false; 4],
    left: false,
    right: false,
    slow: false,
    changed: false,
});

/// Called by the keyboard driver for every key press and release. In
/// pointer mode the arrows move the pointer, Space and Enter are the left
/// button, F is the right one. Returns true if the key was taken.
pub fn pointer_key(extended: bool, key: u8, released: bool, shift: bool) -> bool {
    let keys = POINTER_KEYS.get();
    if !running() || !keys.active {
        return false;
    }
    keys.slow = shift;
    let held = !released;
    match (extended, key) {
        (true, 0x48) => keys.arrows[0] = held,
        (true, 0x50) => keys.arrows[1] = held,
        (true, 0x4B) => keys.arrows[2] = held,
        (true, 0x4D) => keys.arrows[3] = held,
        (false, 0x39) | (_, 0x1C) => keys.left = held,
        (false, 0x21) => keys.right = held,
        _ => return false,
    }
    keys.changed = true;
    sched::notify_all();
    true
}

// --- the desktop -------------------------------------------------------------

const LOAD_SAMPLES: usize = 64;

/// What the held left button is doing.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Drag {
    /// Moving the window; pointer offset inside it.
    Move(i32, i32),
    /// Changing its size: right edge, lower edge.
    Size(bool, bool),
    /// Moving the terminal's scroll bar; pointer offset inside its thumb.
    Scroll(i32),
}

struct Desktop {
    screen: Rect,
    /// Back to front: the last window is on top and has the focus.
    windows: Vec<Window>,
    /// Window ids in the order they were opened, for the task bar.
    order: Vec<u32>,
    next_id: u32,
    pointer: (i32, i32),
    pointer_moved: bool,
    /// Buttons held, from the mouse and from the keyboard combined.
    buttons: u8,
    mouse_buttons: u8,
    drag: Option<Drag>,
    /// Last press of the button on a title bar: (window, clock tick).
    last_press: (u32, u32),
    /// User window that receives mouse events until all buttons are up.
    capture: Option<u32>,
    hover: Hover,
    /// Selected item while the menu is open.
    menu: Option<usize>,
    dirty: Vec<Rect>,
    arrow_hold: i32,
    last_second: u32,
    /// The language everything was last drawn in.
    polish: bool,
    last_monitor: u32,
    last_spin: u32,
    spin_phase: usize,
    /// Processor load history in percent, oldest first.
    load: Vec<u8>,
    prev_busy: (u32, u32),
}

/// (cos, sin) scaled by 256 for 32 steps around a circle.
const CIRCLE: [(i32, i32); 32] = [
    (256, 0), (251, 50), (237, 98), (213, 142), (181, 181), (142, 213), (98, 237), (50, 251),
    (0, 256), (-50, 251), (-98, 237), (-142, 213), (-181, 181), (-213, 142), (-237, 98), (-251, 50),
    (-256, 0), (-251, -50), (-237, -98), (-213, -142), (-181, -181), (-142, -213), (-98, -237), (-50, -251),
    (0, -256), (50, -251), (98, -237), (142, -213), (181, -181), (213, -142), (237, -98), (251, -50),
];

impl Desktop {
    fn new() -> Desktop {
        let screen = gfx::screen();
        let (cols, rows) = console::grid();
        let mut desktop = Desktop {
            screen,
            windows: Vec::new(),
            order: Vec::new(),
            next_id: 1,
            pointer: (screen.w / 2, screen.h / 2),
            pointer_moved: true,
            buttons: 0,
            mouse_buttons: 0,
            drag: None,
            last_press: (0, 0),
            capture: None,
            hover: Hover::Nothing,
            menu: None,
            dirty: Vec::new(),
            arrow_hold: 0,
            last_second: u32::MAX,
            polish: lang::polish(),
            last_monitor: 0,
            last_spin: 0,
            spin_phase: 0,
            load: Vec::new(),
            prev_busy: (0, 0),
        };
        let (tw, th) = (cols as i32 * CELL_W + SCROLL_W, rows as i32 * CELL_H);
        desktop.open(Kind::Monitor);
        let y = (screen.h - HINT_H - th - TITLE_H - 18).max(BAR_H + 6);
        desktop.add_window(Kind::Terminal, "Terminal", 18, y, tw, th);
        desktop.invalidate(screen);
        desktop
    }

    // --- bookkeeping ---------------------------------------------------------

    fn invalidate(&mut self, rect: Rect) {
        let rect = rect.intersect(&self.screen);
        if rect.is_empty() || self.dirty.iter().any(|d| d.covers(&rect)) {
            return;
        }
        self.dirty.push(rect);
        if self.dirty.len() > 8 {
            let all = self.dirty.iter().fold(Rect::new(0, 0, 0, 0), |acc, r| acc.union(r));
            self.dirty.clear();
            self.dirty.push(all);
        }
    }

    fn top_bar(&self) -> Rect {
        Rect::new(0, 0, self.screen.w, BAR_H)
    }

    fn hint_bar(&self) -> Rect {
        Rect::new(0, self.screen.h - HINT_H, self.screen.w, HINT_H)
    }

    fn invalidate_bars(&mut self) {
        self.invalidate(self.top_bar());
        self.invalidate(self.hint_bar());
    }

    fn find(&self, kind: Kind) -> Option<usize> {
        self.windows.iter().position(|w| w.kind == kind)
    }

    fn index_of(&self, id: u32) -> Option<usize> {
        self.windows.iter().position(|w| w.id == id)
    }

    fn add_window(&mut self, kind: Kind, title: &str, x: i32, y: i32, client_w: i32, client_h: i32) {
        if let Some(top) = self.windows.last() {
            self.invalidate(top.outer());
        }
        let mut name = FmtBuf::new();
        let _ = name.write_str(title);
        let max_y = self.screen.h - HINT_H - TITLE_H;
        let window = Window {
            id: self.next_id,
            kind,
            title: name,
            x: x.clamp(0, (self.screen.w - 60).max(0)),
            y: y.clamp(BAR_H, max_y.max(BAR_H)),
            client_w,
            client_h,
            zoom: 1,
            restore: None,
        };
        self.next_id += 1;
        self.order.push(window.id);
        self.invalidate(window.outer());
        self.windows.push(window);
        self.invalidate_bars();
    }

    /// Bring a window to the front. Both it and the window that loses the
    /// focus need their title bars redrawn.
    fn raise(&mut self, index: usize) {
        if index + 1 == self.windows.len() {
            return;
        }
        if let Some(top) = self.windows.last() {
            self.invalidate(top.outer());
        }
        let window = self.windows.remove(index);
        self.invalidate(window.outer());
        self.windows.push(window);
        self.invalidate_bars();
    }

    fn open(&mut self, kind: Kind) {
        if let Some(index) = self.find(kind) {
            self.raise(index);
            return;
        }
        let (title, w, h) = match kind {
            Kind::Monitor => ("System Monitor", 376, 416),
            Kind::Wash => ("Frania", 240, 270),
            Kind::About => ("About", 392, 150),
            Kind::Terminal | Kind::User(_) => return,
        };
        let (x, y) = match kind {
            Kind::Monitor => (self.screen.w - w - 24, BAR_H + 12),
            Kind::Wash => (self.screen.w / 2 - 60, BAR_H + 70),
            _ => ((self.screen.w - w) / 2, (self.screen.h - h) / 3),
        };
        self.add_window(kind, title, x, y, w, h);
    }

    fn close(&mut self, index: usize) {
        let window = self.windows.remove(index);
        self.order.retain(|&id| id != window.id);
        if let Kind::User(slot) = window.kind {
            // Closing a program's window ends the program.
            if let Some(info) = uwin::info(slot) {
                let _ = sched::kill(info.owner);
            }
            uwin::remove(slot);
        }
        if self.capture == Some(window.id) {
            self.capture = None;
        }
        self.drag = None;
        self.invalidate(window.outer());
        if let Some(next) = self.windows.last() {
            self.invalidate(next.outer());
        }
        self.invalidate_bars();
    }

    fn activate(&mut self, action: Action) {
        match action {
            Action::Open(Kind::Terminal) => {
                if let Some(index) = self.find(Kind::Terminal) {
                    self.raise(index);
                }
            }
            Action::Open(kind) => self.open(kind),
            Action::Run(name) => {
                // The program opens its own window once it runs.
                let _ = process::launch(name, "");
            }
            Action::Language => {
                lang::choose(!lang::polish());
            }
            Action::Reboot => power::reboot(),
        }
    }

    /// Keep the window list in step with the windows programs have opened
    /// and with programs that have ended.
    fn sync_user_windows(&mut self) {
        for slot in 0..uwin::MAX_WINDOWS {
            let info = uwin::info(slot);
            let index = self.find(Kind::User(slot));
            match (info, index) {
                (Some(info), _) if !sched::alive(info.owner) => {
                    uwin::remove(slot);
                    if let Some(index) = self.find(Kind::User(slot)) {
                        self.close(index);
                    }
                }
                (Some(info), None) => {
                    // Spread new windows over the desktop instead of
                    // stacking them: positions in sixteenths of the free
                    // space, used in turn.
                    const SPOTS: [(i32, i32); 6] = [(1, 1), (9, 2), (5, 8), (14, 9), (12, 0), (0, 10)];
                    let (sx, sy) = SPOTS[self.next_id as usize % SPOTS.len()];
                    let (w, h) = (info.width as i32, info.height as i32);
                    let free_w = (self.screen.w - w - 40).max(0);
                    let free_h = (self.screen.h - BAR_H - HINT_H - h - TITLE_H - 30).max(0);
                    self.add_window(
                        Kind::User(slot),
                        info.title.as_str(),
                        20 + free_w * sx / 16,
                        BAR_H + 10 + free_h * sy / 16,
                        w,
                        h,
                    );
                }
                (Some(_), Some(index)) => {
                    if let Some((x, y, w, h)) = uwin::take_dirty(slot) {
                        let (client, zoom) = (self.windows[index].client(), self.windows[index].zoom);
                        let area = Rect::new(client.x + x as i32 * zoom, client.y + y as i32 * zoom, w as i32 * zoom, h as i32 * zoom);
                        self.invalidate(area.intersect(&client));
                    }
                }
                (None, Some(index)) => self.close(index),
                (None, None) => {}
            }
        }
    }

    // --- geometry of the bars and the menu -----------------------------------

    fn start_rect(&self) -> Rect {
        Rect::new(0, 0, START_W, BAR_H)
    }

    fn clock_width(&self) -> i32 {
        250
    }

    fn task_rect(&self, position: usize) -> Rect {
        let available = self.screen.w - START_W - 8 - self.clock_width();
        let count = self.order.len().max(1) as i32;
        let width = (available / count - 4).clamp(40, 128);
        Rect::new(START_W + 8 + position as i32 * (width + 4), 2, width, BAR_H - 4)
    }

    fn menu_rect(&self) -> Rect {
        Rect::new(2, BAR_H, MENU_W, MENU.len() as i32 * MENU_ITEM_H + 8)
    }

    fn menu_item_rect(&self, index: usize) -> Rect {
        Rect::new(3, BAR_H + 4 + index as i32 * MENU_ITEM_H, MENU_W - 2, MENU_ITEM_H)
    }

    fn set_menu(&mut self, menu: Option<usize>) {
        if self.menu != menu {
            self.menu = menu;
            let rect = self.menu_rect();
            self.invalidate(Rect::new(rect.x, rect.y, rect.w + SHADOW, rect.h + SHADOW));
            self.invalidate_bars();
        }
    }

    // --- pointer -------------------------------------------------------------

    /// Mouse packets waiting in the driver.
    fn handle_mouse(&mut self) {
        while let Some((dx, dy, buttons, wheel)) = mouse::take() {
            self.mouse_buttons = buttons & (LEFT | RIGHT);
            let buttons = self.mouse_buttons | self.key_buttons();
            self.pointer_event(dx, dy, buttons);
            if wheel != 0 {
                self.wheel(wheel);
            }
        }
    }

    /// The wheel acts on the window under the pointer.
    fn wheel(&mut self, clicks: i32) {
        let (px, py) = self.pointer;
        let target = self.windows.iter().rev().find(|w| w.rect().contains(px, py));
        match target.map(|w| w.kind) {
            Some(Kind::Terminal) => scroll_terminal(-clicks * 3),
            Some(Kind::User(slot)) => uwin::push_event(slot, Event { kind: uwin::EVENT_WHEEL, a: 0, b: 0, c: clicks as u32 }),
            _ => {}
        }
    }

    fn key_buttons(&self) -> u8 {
        let keys = POINTER_KEYS.get();
        if !keys.active {
            return 0;
        }
        (if keys.left { LEFT } else { 0 }) | (if keys.right { RIGHT } else { 0 })
    }

    /// Arrow keys held in pointer mode move the pointer, slowly at first
    /// and then faster.
    fn handle_pointer_keys(&mut self) {
        let (active, arrows, slow, changed) = util::without_interrupts(|| {
            let keys = POINTER_KEYS.get();
            (keys.active, keys.arrows, keys.slow, core::mem::replace(&mut keys.changed, false))
        });
        if !active {
            self.arrow_hold = 0;
            return;
        }
        let any = arrows.iter().any(|&held| held);
        self.arrow_hold = if any { self.arrow_hold + 1 } else { 0 };
        let step = if slow { 1 } else { (1 + self.arrow_hold / 4).min(12) };
        let dx = (arrows[3] as i32 - arrows[2] as i32) * step;
        let dy = (arrows[1] as i32 - arrows[0] as i32) * step;
        if any || changed {
            let buttons = self.mouse_buttons | self.key_buttons();
            self.pointer_event(dx, dy, buttons);
        }
    }

    fn arrows_held(&self) -> bool {
        let keys = POINTER_KEYS.get();
        keys.active && keys.arrows.iter().any(|&held| held)
    }

    fn toggle_pointer_keys(&mut self) {
        util::without_interrupts(|| {
            let keys = POINTER_KEYS.get();
            keys.active = !keys.active;
            keys.arrows = [false; 4];
            keys.left = false;
            keys.right = false;
        });
        let buttons = self.mouse_buttons;
        self.pointer_event(0, 0, buttons);
        self.pointer_moved = true;
        self.invalidate_bars();
    }

    /// The pointer moved or a button changed, whatever the source.
    fn pointer_event(&mut self, dx: i32, dy: i32, buttons: u8) {
        let old = self.pointer;
        self.pointer = (
            (old.0 + dx).clamp(0, self.screen.w - 1),
            (old.1 + dy).clamp(0, self.screen.h - 1),
        );
        let moved = self.pointer != old;
        let pressed = buttons & !self.buttons;
        let released = self.buttons & !buttons;
        self.buttons = buttons;

        if pressed & LEFT != 0 {
            self.press();
        }
        if buttons & LEFT == 0 {
            if let Some(Drag::Size(..)) = self.drag {
                self.tell_size();
            }
            self.drag = None;
        }
        match self.drag {
            Some(Drag::Move(ox, oy)) if moved => self.drag_to(self.pointer.0 - ox, self.pointer.1 - oy),
            Some(Drag::Size(right, lower)) if moved => self.size_to(right, lower),
            Some(Drag::Scroll(offset)) if moved => self.scroll_to(offset),
            _ => {}
        }
        self.forward_to_program(pressed, released, moved);

        if moved {
            // Put back what was under the pointer.
            gfx::present(&gfx::pointer_rect(old.0, old.1));
            self.pointer_moved = true;
            self.update_hover();
        }
    }

    /// Pass mouse activity on to the program whose window is under the
    /// pointer (or which holds the buttons).
    fn forward_to_program(&mut self, pressed: u8, released: u8, moved: bool) {
        let (px, py) = self.pointer;
        if pressed != 0 && self.drag.is_none() {
            let target = self.windows.last().filter(|w| w.client().contains(px, py));
            if let Some(Window { id, kind: Kind::User(_), .. }) = target {
                self.capture = Some(*id);
            }
        }
        let target = match self.capture {
            Some(id) => self.index_of(id),
            None => self.windows.len().checked_sub(1).filter(|&i| self.windows[i].client().contains(px, py)),
        };
        let Some(window) = target.map(|i| &self.windows[i]) else {
            self.capture = None;
            return;
        };
        let Kind::User(slot) = window.kind else {
            return;
        };
        let client = window.client();
        // Coordinates are relative to the window's contents and may lie
        // outside them while a button is held.
        let zoom = window.zoom;
        let (x, y) = ((px - client.x).div_euclid(zoom) as u32, (py - client.y).div_euclid(zoom) as u32);
        if pressed != 0 && self.capture.is_some() {
            uwin::push_event(slot, Event { kind: uwin::EVENT_MOUSE_DOWN, a: x, b: y, c: pressed as u32 });
        }
        if moved {
            uwin::push_event(slot, Event { kind: uwin::EVENT_MOUSE_MOVE, a: x, b: y, c: self.buttons as u32 });
        }
        if released != 0 && self.capture.is_some() {
            uwin::push_event(slot, Event { kind: uwin::EVENT_MOUSE_UP, a: x, b: y, c: released as u32 });
        }
        if self.buttons == 0 {
            self.capture = None;
        }
    }

    fn hover_target(&self) -> Hover {
        let (px, py) = self.pointer;
        if self.menu.is_some() && self.menu_rect().contains(px, py) {
            return (0..MENU.len())
                .find(|&i| self.menu_item_rect(i).contains(px, py))
                .map_or(Hover::Nothing, Hover::Menu);
        }
        if py < BAR_H {
            if self.start_rect().contains(px, py) {
                return Hover::Start;
            }
            let task = (0..self.order.len()).find(|&i| self.task_rect(i).contains(px, py));
            return task.map_or(Hover::Nothing, |i| Hover::Task(self.order[i]));
        }
        match self.windows.iter().rev().find(|w| w.rect().contains(px, py)) {
            Some(w) if w.kind.closable() && w.close_rect().contains(px, py) => Hover::Close(w.id),
            Some(w) if w.can_maximize() && w.maximize_rect().contains(px, py) => Hover::Maximize(w.id),
            _ => Hover::Nothing,
        }
    }

    fn update_hover(&mut self) {
        let hover = self.hover_target();
        if hover == self.hover {
            return;
        }
        for target in [self.hover, hover] {
            match target {
                Hover::Start | Hover::Task(_) => self.invalidate(self.top_bar()),
                Hover::Menu(_) => self.invalidate(self.menu_rect()),
                Hover::Close(id) => {
                    if let Some(index) = self.index_of(id) {
                        self.invalidate(self.windows[index].close_rect());
                    }
                }
                Hover::Maximize(id) => {
                    if let Some(index) = self.index_of(id) {
                        self.invalidate(self.windows[index].maximize_rect());
                    }
                }
                Hover::Nothing => {}
            }
        }
        self.hover = hover;
        if let Hover::Menu(i) = hover {
            self.menu = self.menu.map(|_| i);
        }
    }

    /// Left button went down.
    fn press(&mut self) {
        let (px, py) = self.pointer;
        if self.menu.is_some() {
            let item = (0..MENU.len()).find(|&i| self.menu_item_rect(i).contains(px, py));
            let on_start = self.start_rect().contains(px, py);
            self.set_menu(None);
            if let Some(i) = item {
                self.activate(MENU[i].2);
            }
            if item.is_some() || on_start {
                return;
            }
        }
        if py < BAR_H {
            if self.start_rect().contains(px, py) {
                self.set_menu(Some(0));
            } else if let Some(i) = (0..self.order.len()).find(|&i| self.task_rect(i).contains(px, py)) {
                if let Some(index) = self.index_of(self.order[i]) {
                    self.raise(index);
                }
            }
            return;
        }
        // The nearest window here, or one whose edge is within reach.
        let hit = |w: &Window| w.rect().contains(px, py) || w.edge_at(px, py).is_some();
        let Some(index) = self.windows.iter().rposition(hit) else {
            return;
        };
        self.raise(index);
        let Some(top) = self.windows.last() else {
            return;
        };
        if top.kind.closable() && top.close_rect().contains(px, py) {
            self.close(self.windows.len() - 1);
        } else if top.can_maximize() && top.maximize_rect().contains(px, py) {
            self.toggle_maximized();
        } else if top.title_rect().contains(px, py) {
            let (id, now) = (top.id, timer::ticks());
            let double = self.last_press.0 == id && now.wrapping_sub(self.last_press.1) < timer::HZ * 2 / 5;
            self.last_press = if double { (0, 0) } else { (id, now) };
            if double && top.can_maximize() {
                self.toggle_maximized();
            } else if top.restore.is_none() {
                self.drag = Some(Drag::Move(px - top.x, py - top.y));
            }
        } else if let Some((right, lower)) = top.edge_at(px, py) {
            self.drag = Some(Drag::Size(right, lower));
        } else if top.kind == Kind::Terminal && top.scroll_track().contains(px, py) {
            let thumb = scroll_thumb(top.scroll_track());
            if thumb.contains(px, py) {
                self.drag = Some(Drag::Scroll(py - thumb.y));
            } else {
                let page = console::grid().1 as i32 - 1;
                scroll_terminal(if py < thumb.y { page } else { -page });
            }
        }
    }

    fn drag_to(&mut self, x: i32, y: i32) {
        let screen = self.screen;
        let Some(top) = self.windows.last_mut() else {
            return;
        };
        let before = top.outer();
        // Keep part of the title bar reachable.
        top.x = x.clamp(40 - top.client_w, screen.w - 40);
        top.y = y.clamp(BAR_H, screen.h - HINT_H - TITLE_H);
        let after = top.outer();
        if after != before {
            self.invalidate(before.union(&after));
        }
    }

    /// Give the top window contents of another size.
    fn set_size(&mut self, w: i32, h: i32) {
        let Some(top) = self.windows.last_mut() else {
            return;
        };
        let before = top.outer();
        if top.kind == Kind::Terminal && !console::resize_window(((w - SCROLL_W) / CELL_W) as usize, (h / CELL_H) as usize) {
            return;
        }
        (top.client_w, top.client_h) = (w, h);
        let after = top.outer();
        self.invalidate(before.union(&after));
    }

    /// An edge of the top window follows the pointer.
    fn size_to(&mut self, right: bool, lower: bool) {
        let (px, py) = self.pointer;
        let Some(top) = self.windows.last() else {
            return;
        };
        let w = if right { (px - top.x - 2).clamp(MIN_W, (self.screen.w - top.x - 2).max(MIN_W)) } else { top.client_w };
        let room = (self.screen.h - HINT_H - top.y - TITLE_H - 2).max(MIN_H);
        let h = if lower { (py - top.y - TITLE_H - 2).clamp(MIN_H, room) } else { top.client_h };
        if (w, h) != (top.client_w, top.client_h) {
            self.set_size(w, h);
        }
    }

    /// Let the program in the top window know its new size.
    fn tell_size(&mut self) {
        if let Some(&Window { kind: Kind::User(slot), client_w, client_h, .. }) = self.windows.last() {
            uwin::push_event(slot, Event { kind: uwin::EVENT_RESIZE, a: client_w as u32, b: client_h as u32, c: 0 });
        }
    }

    /// Make the top window fill the desktop, or give it its old size back.
    fn toggle_maximized(&mut self) {
        let desk = Rect::new(0, BAR_H, self.screen.w, self.screen.h - BAR_H - HINT_H);
        let (full_w, full_h) = (desk.w - 2, desk.h - TITLE_H - 2);
        let Some(top) = self.windows.last_mut() else {
            return;
        };
        if !top.can_maximize() {
            return;
        }
        let before = top.outer();
        let resizable = top.resizable();
        let (w, h);
        if let Some((x, y, old_w, old_h, zoom)) = top.restore.take() {
            (top.x, top.y, top.zoom) = (x, y, zoom);
            (w, h) = (old_w, old_h);
        } else {
            let old = (top.x, top.y, top.client_w, top.client_h, top.zoom);
            if resizable {
                (w, h) = (full_w, full_h);
                (top.x, top.y) = (desk.x, desk.y);
            } else {
                // Contents of a fixed size: as many times larger as fits.
                let zoom = (full_w / top.client_w).min(full_h / top.client_h).max(1);
                (w, h) = (top.client_w * zoom, top.client_h * zoom);
                top.zoom = zoom;
                (top.x, top.y) = (desk.x + (full_w - w) / 2, desk.y + (full_h - h) / 2);
            }
            top.restore = Some(old);
        }
        self.set_size(w, h);
        self.invalidate(before);
        if let Some(top) = self.windows.last() {
            let after = top.outer();
            self.invalidate(after);
        }
        if resizable {
            self.tell_size();
        }
    }

    /// The thumb of the terminal's scroll bar follows the pointer.
    fn scroll_to(&mut self, offset: i32) {
        let Some(top) = self.windows.last().filter(|w| w.kind == Kind::Terminal) else {
            return;
        };
        let (track, (above, _)) = (top.scroll_track(), console::scroll_state());
        let room = track.h - scroll_thumb(track).h;
        if room > 0 {
            let at = (self.pointer.1 - offset - track.y).clamp(0, room);
            console::set_view(above - (at as usize * above + room as usize / 2) / room as usize);
        }
    }

    // --- keyboard ------------------------------------------------------------

    fn handle_keys(&mut self) {
        while let Some(key) = input::try_pop_raw() {
            match key {
                input::F12 => self.toggle_pointer_keys(),
                input::F11 if self.menu.is_none() => self.toggle_maximized(),
                input::F1 | input::SUPER => {
                    let menu = if self.menu.is_some() { None } else { Some(0) };
                    self.set_menu(menu);
                }
                _ if self.menu.is_some() => self.menu_key(key),
                input::F2 | input::ALT_TAB => {
                    if self.windows.len() > 1 {
                        self.raise(0);
                    }
                }
                input::F4 => {
                    if self.windows.last().is_some_and(|w| w.kind.closable()) {
                        self.close(self.windows.len() - 1);
                    }
                }
                k if (input::ALT_UP..input::ALT_UP + 4).contains(&k) => {
                    let (dx, dy) = [(0, -24), (0, 24), (-24, 0), (24, 0)][(k - input::ALT_UP) as usize];
                    if let Some((x, y)) = self.windows.last().filter(|w| w.restore.is_none()).map(|w| (w.x, w.y)) {
                        self.drag_to(x + dx, y + dy);
                    }
                }
                _ => self.deliver_key(key),
            }
        }
    }

    fn menu_key(&mut self, key: Key) {
        let Some(selected) = self.menu else {
            return;
        };
        match key {
            input::UP => self.menu = Some((selected + MENU.len() - 1) % MENU.len()),
            input::DOWN => self.menu = Some((selected + 1) % MENU.len()),
            input::ENTER => {
                self.set_menu(None);
                self.activate(MENU[selected].2);
                return;
            }
            input::ESC => {
                self.set_menu(None);
                return;
            }
            _ => return,
        }
        self.invalidate(self.menu_rect());
    }

    /// Give a key to the window that has the focus.
    fn deliver_key(&mut self, key: Key) {
        match self.windows.last().map(|w| w.kind) {
            Some(Kind::Terminal) => {
                let page = console::grid().1 as i32 - 1;
                match key {
                    input::PAGE_UP => return scroll_terminal(page),
                    input::PAGE_DOWN => return scroll_terminal(-page),
                    input::HOME => return console::set_view(usize::MAX),
                    _ => console::set_view(0), // typing shows where the text goes
                }
                // The shell understands characters and a few editing keys.
                if key < 0x11_0000 || matches!(key, input::UP | input::DOWN) {
                    input::push_terminal(key);
                }
            }
            Some(Kind::User(slot)) => {
                uwin::push_event(slot, Event { kind: uwin::EVENT_KEY, a: key, b: 0, c: 0 });
            }
            _ => {}
        }
    }

    // --- time ----------------------------------------------------------------

    fn handle_time(&mut self) {
        let now = timer::ticks();
        if self.last_second != now / timer::HZ {
            self.last_second = now / timer::HZ;
            self.invalidate(Rect::new(self.screen.w - self.clock_width(), 0, self.clock_width(), BAR_H));
        }
        if now.wrapping_sub(self.last_monitor) >= timer::HZ / 2 {
            self.last_monitor = now;
            self.sample_load();
            if let Some(i) = self.find(Kind::Monitor) {
                self.invalidate(self.windows[i].client());
            }
        }
        if now.wrapping_sub(self.last_spin) >= 5 {
            self.last_spin = now;
            if let Some(i) = self.find(Kind::Wash) {
                self.spin_phase = (self.spin_phase + 1) % CIRCLE.len();
                self.invalidate(self.windows[i].client());
            }
        }
    }

    /// Processor load since the last sample: the share of clock ticks that
    /// did not go to the idle thread.
    fn sample_load(&mut self) {
        let (mut idle, mut total) = (0, 0);
        sched::list(|t| {
            total += t.cpu_ticks;
            if t.name.as_str() == "idle" {
                idle += t.cpu_ticks;
            }
        });
        let busy = total - idle;
        let (prev_busy, prev_total) = self.prev_busy;
        let (d_busy, d_total) = (busy.saturating_sub(prev_busy), total.saturating_sub(prev_total));
        self.prev_busy = (busy, total);
        if self.load.len() == LOAD_SAMPLES {
            self.load.remove(0);
        }
        self.load.push((d_busy * 100 / d_total.max(1)).min(100) as u8);
    }

    /// After a change of language everything is drawn again.
    fn handle_language(&mut self) {
        if self.polish == lang::polish() {
            return;
        }
        self.polish = !self.polish;
        self.invalidate(self.screen);
        for slot in 0..uwin::MAX_WINDOWS {
            uwin::push_event(slot, uwin::Event { kind: uwin::EVENT_REDRAW, ..Default::default() });
        }
    }

    fn handle_terminal(&mut self) {
        let Some((c0, r0, c1, r1)) = util::without_interrupts(|| TERMINAL_DIRTY.get().take()) else {
            return;
        };
        if let Some(i) = self.find(Kind::Terminal) {
            let client = self.windows[i].client();
            self.invalidate(Rect::new(
                client.x + c0 as i32 * CELL_W,
                client.y + r0 as i32 * CELL_H,
                (c1 - c0) as i32 * CELL_W,
                (r1 - r0) as i32 * CELL_H,
            ).intersect(&client));
        }
    }

    // --- drawing -------------------------------------------------------------

    /// Redraw everything that changed and show it.
    fn flush(&mut self) {
        let dirty = core::mem::take(&mut self.dirty);
        let pointer = gfx::pointer_rect(self.pointer.0, self.pointer.1);
        let mut redraw_pointer = core::mem::replace(&mut self.pointer_moved, false);
        for rect in &dirty {
            self.compose(rect);
            gfx::present(rect);
            redraw_pointer |= !rect.intersect(&pointer).is_empty();
        }
        let visible = mouse::present() || POINTER_KEYS.get().active;
        if redraw_pointer && visible {
            gfx::draw_pointer(self.pointer.0, self.pointer.1);
        } else if redraw_pointer {
            gfx::present(&pointer);
        }
    }

    fn compose(&self, clip: &Rect) {
        // Everything below a window that covers the area is invisible.
        let first = self.windows.iter().rposition(|w| w.rect().covers(clip));
        if first.is_none() {
            self.draw_background(clip);
        }
        let top = self.windows.len().saturating_sub(1);
        for (i, window) in self.windows.iter().enumerate().skip(first.unwrap_or(0)) {
            self.draw_window(clip, window, i == top);
        }
        self.draw_top_bar(clip);
        self.draw_hint_bar(clip);
        if self.menu.is_some() {
            self.draw_menu(clip);
        }
    }

    fn draw_background(&self, clip: &Rect) {
        let area = Rect::new(0, BAR_H, self.screen.w, self.screen.h - BAR_H - HINT_H);
        gfx::gradient(clip, area, DESK_TOP, DESK_BOTTOM);
        let mut mark = FmtBuf::<32>::new();
        let _ = write!(mark, "KairOS {}", VERSION);
        let x = self.screen.w - gfx::text_width(mark.as_str()) - 14;
        gfx::text(clip, x, area.bottom() - CELL_H - 8, mark.as_str(), 0x3A4A7A);
    }

    fn draw_top_bar(&self, clip: &Rect) {
        let bar = self.top_bar();
        let clip = clip.intersect(&bar);
        if clip.is_empty() {
            return;
        }
        gfx::fill(&clip, bar, BAR);

        let start_hot = self.menu.is_some() || self.hover == Hover::Start;
        if start_hot {
            gfx::fill(&clip, self.start_rect(), BAR_ACTIVE);
        }
        gfx::text(&clip, 16, 4, "KairOS", AMBER);

        let focused = self.windows.last().map(|w| w.id);
        for (i, &id) in self.order.iter().enumerate() {
            let Some(window) = self.index_of(id).map(|index| &self.windows[index]) else {
                continue;
            };
            let rect = self.task_rect(i);
            let active = focused == Some(id);
            if active || self.hover == Hover::Task(id) {
                gfx::fill(&clip, rect, BAR_ACTIVE);
            }
            if active {
                gfx::fill(&clip, Rect::new(rect.x, rect.bottom() - 2, rect.w, 2), AMBER);
            }
            let room = ((rect.w - 12) / CELL_W).max(1) as usize;
            let mut label = FmtBuf::<24>::new();
            for c in title_text(window.title.as_str()).chars().take(room) {
                let _ = label.write_char(c);
            }
            let text_clip = clip.intersect(&rect);
            gfx::text(&text_clip, rect.x + 6, 4, label.as_str(), if active { TEXT } else { DIM });
        }

        let up = timer::uptime_secs();
        let (h, m, s) = status::clock();
        let mut text = FmtBuf::<48>::new();
        let _ = twrite!(text, "up {}:{:02}:{:02}   {:02}:{:02}:{:02}" | "praca {}:{:02}:{:02}   {:02}:{:02}:{:02}", up / 3600, up / 60 % 60, up % 60, h, m, s);
        let x = self.screen.w - gfx::text_width(text.as_str()) - 12;
        gfx::text(&clip, x, 4, text.as_str(), TEXT);
        if POINTER_KEYS.get().active {
            gfx::text(&clip, x - gfx::text_width("KEYS") - 16, 4, tr!("KEYS" | "KLAW"), AMBER);
        }
    }

    /// Key legend at the bottom of the screen.
    fn draw_hint_bar(&self, clip: &Rect) {
        let bar = self.hint_bar();
        let clip = clip.intersect(&bar);
        if clip.is_empty() {
            return;
        }
        gfx::fill(&clip, bar, BAR);
        let hints: &[(&str, &str)] = if self.menu.is_some() {
            &[(tr!("Up/Down" | "Góra/Dół"), tr!("Select" | "Wybór")), ("Enter", tr!("Open" | "Otwórz")), ("Esc", tr!("Close menu" | "Zamknij menu"))]
        } else if POINTER_KEYS.get().active {
            &[
                (tr!("Arrows" | "Strzałki"), tr!("Move pointer" | "Ruch wskaźnika")),
                ("Shift", tr!("Slow" | "Wolniej")),
                (tr!("Space" | "Spacja"), tr!("Left button" | "Lewy przycisk")),
                ("F", tr!("Right button" | "Prawy przycisk")),
                ("F12", tr!("Leave pointer mode" | "Koniec trybu wskaźnika")),
            ]
        } else {
            &[
                ("F1", "Menu"),
                ("F2", tr!("Next window" | "Następne okno")),
                ("F4", tr!("Close window" | "Zamknij okno")),
                ("F11", tr!("Full size" | "Pełny rozmiar")),
                (tr!("Alt+Arrows" | "Alt+Strzałki"), tr!("Move window" | "Przesuń okno")),
                ("F12", tr!("Keyboard pointer" | "Mysz z klawiatury")),
            ]
        };
        let mut x = 12;
        for (key, what) in hints {
            x = gfx::text(&clip, x, bar.y + 3, key, AMBER) + CELL_W;
            x = gfx::text(&clip, x, bar.y + 3, what, DIM) + 3 * CELL_W;
        }
    }

    fn draw_menu(&self, clip: &Rect) {
        let menu = self.menu_rect();
        let clip = clip.intersect(&Rect::new(menu.x, menu.y, menu.w + SHADOW, menu.h + SHADOW));
        if clip.is_empty() {
            return;
        }
        gfx::shade(&clip, Rect::new(menu.right(), menu.y + SHADOW, SHADOW, menu.h), 150);
        gfx::shade(&clip, Rect::new(menu.x + SHADOW, menu.bottom(), menu.w - SHADOW, SHADOW), 150);
        gfx::fill(&clip, menu, TITLE);
        gfx::outline(&clip, menu, BORDER_ACTIVE);
        for (i, (english, polish, action)) in MENU.iter().enumerate() {
            let label = if lang::polish() { polish } else { english };
            let rect = self.menu_item_rect(i);
            let selected = self.menu == Some(i);
            if selected {
                gfx::fill(&clip, rect, BAR_ACTIVE);
                gfx::fill(&clip, Rect::new(rect.x, rect.y, 3, rect.h), AMBER);
            }
            let color = match action {
                Action::Reboot => RED,
                _ if selected => TEXT,
                _ => DIM,
            };
            gfx::text(&clip, rect.x + 14, rect.y + 4, label, color);
        }
    }

    fn draw_window(&self, clip: &Rect, window: &Window, focused: bool) {
        let rect = window.rect();
        // Shadow: darken whatever lies to the right of and below the window.
        gfx::shade(clip, Rect::new(rect.right(), rect.y + SHADOW, SHADOW, rect.h), 150);
        gfx::shade(clip, Rect::new(rect.x + SHADOW, rect.bottom(), rect.w - SHADOW, SHADOW), 150);

        let clip = clip.intersect(&rect);
        if clip.is_empty() {
            return;
        }
        gfx::outline(&clip, rect, if focused { BORDER_ACTIVE } else { BORDER });
        let title = window.title_rect();
        gfx::fill(&clip, title, if focused { TITLE_ACTIVE } else { TITLE });
        gfx::text(&clip, title.x + 9, title.y + 3, title_text(window.title.as_str()), if focused { AMBER } else { DIM });
        if window.kind.closable() {
            let close = window.close_rect();
            let hot = self.hover == Hover::Close(window.id);
            if hot {
                gfx::fill(&clip, close, CLOSE_HOT);
            }
            let color = if hot { 0xFFFFFF } else if focused { TEXT } else { DIM };
            gfx::text(&clip, close.x + 9, close.y + 3, "x", color);
        }

        if window.can_maximize() {
            let button = window.maximize_rect();
            if self.hover == Hover::Maximize(window.id) {
                gfx::fill(&clip, button, BAR_ACTIVE);
            }
            let color = if focused { TEXT } else { DIM };
            let (x, y) = (button.x + 8, button.y + 6);
            if window.restore.is_some() {
                gfx::outline(&clip, Rect::new(x + 3, y - 1, 8, 8), color);
                gfx::fill(&clip, Rect::new(x, y + 2, 8, 8), if focused { TITLE_ACTIVE } else { TITLE });
                gfx::outline(&clip, Rect::new(x, y + 2, 8, 8), color);
            } else {
                gfx::outline(&clip, Rect::new(x, y, 10, 10), color);
                gfx::fill(&clip, Rect::new(x, y, 10, 2), color);
            }
        }

        let client = window.client();
        let clip = clip.intersect(&client);
        if clip.is_empty() {
            return;
        }
        match window.kind {
            Kind::Terminal => draw_terminal(&clip, client, focused),
            Kind::Monitor => draw_monitor(&clip, client, &self.load),
            Kind::Wash => draw_wash(&clip, client, self.spin_phase),
            Kind::About => draw_about(&clip, client),
            Kind::User(slot) => match uwin::info(slot) {
                Some(info) => {
                    let (w, h, zoom) = (info.width as i32, info.height as i32, window.zoom);
                    let picture = Rect::new(client.x, client.y, w * zoom, h * zoom);
                    // While the size changes, the program is a step behind.
                    if !picture.covers(&clip) {
                        gfx::fill(&clip, client, WINDOW);
                    }
                    if zoom == 1 {
                        gfx::blit(&clip, picture, info.surface as *const u32, info.width as usize);
                    } else {
                        gfx::blit_zoomed(&clip, picture, info.surface as *const u32, info.width as usize, zoom);
                    }
                }
                None => gfx::fill(&clip, client, WINDOW),
            },
        }
    }
}

/// Scroll the terminal: positive numbers go back in time.
fn scroll_terminal(rows: i32) {
    let (_, view) = console::scroll_state();
    console::set_view((view as i32 + rows).max(0) as usize);
}

/// Where the thumb of the terminal's scroll bar is on its track.
fn scroll_thumb(track: Rect) -> Rect {
    let (above, view) = console::scroll_state();
    let rows = console::grid().1;
    let height = (track.h * rows as i32 / (above + rows) as i32).max(24).min(track.h);
    let y = if above == 0 { 0 } else { ((track.h - height) as usize * (above - view) / above) as i32 };
    Rect::new(track.x, track.y + y, track.w, height)
}

fn draw_terminal(clip: &Rect, client: Rect, focused: bool) {
    let (cols, rows) = console::grid();
    let text = Rect::new(client.x, client.y, cols as i32 * CELL_W, rows as i32 * CELL_H);
    let track = Rect::new(client.right() - SCROLL_W, client.y, SCROLL_W, client.h);
    if !text.covers(clip) {
        gfx::fill(clip, Rect::new(text.right(), client.y, client.right() - text.right(), client.h), DESK_TOP);
        gfx::fill(clip, Rect::new(client.x, text.bottom(), client.w, client.bottom() - text.bottom()), DESK_TOP);
        gfx::fill(clip, track, WINDOW);
        if console::scroll_state().0 > 0 {
            let thumb = scroll_thumb(track);
            gfx::fill(clip, Rect::new(thumb.x + 3, thumb.y + 1, thumb.w - 5, thumb.h - 2), BORDER_ACTIVE);
        }
    }
    let first_col = ((clip.x - client.x) / CELL_W).max(0) as usize;
    let first_row = ((clip.y - client.y) / CELL_H).max(0) as usize;
    let end_col = (((clip.right() - client.x) + CELL_W - 1) / CELL_W).min(cols as i32) as usize;
    let end_row = (((clip.bottom() - client.y) + CELL_H - 1) / CELL_H).min(rows as i32) as usize;
    let cursor = console::cursor_cell();
    for row in first_row..end_row {
        for col in first_col..end_col {
            let (glyph, fg, bg) = console::cell(col, row);
            let (x, y) = (client.x + col as i32 * CELL_W, client.y + row as i32 * CELL_H);
            gfx::glyph(clip, x, y, glyph, font::tint(glyph).unwrap_or(fg), Some(bg));
            if cursor == Some((col, row)) {
                gfx::fill(clip, Rect::new(x, y + 13, CELL_W, 2), if focused { AMBER } else { DIM });
            }
        }
    }
}

/// A horizontal meter: `part` of `whole` filled.
fn meter(clip: &Rect, x: i32, y: i32, w: i32, part: u32, whole: u32, color: u32) {
    gfx::fill(clip, Rect::new(x, y, w, 8), BAR);
    let filled = (w as u64 * part as u64 / whole.max(1) as u64) as i32;
    gfx::fill(clip, Rect::new(x, y, filled.clamp(0, w), 8), color);
}

/// "Label ........ value" on one line.
fn stat_line(clip: &Rect, client: Rect, y: i32, label: &str, value: &str) {
    gfx::text(clip, client.x + 12, y, label, CYAN);
    gfx::text(clip, client.right() - 12 - gfx::text_width(value), y, value, TEXT);
}

fn draw_monitor(clip: &Rect, client: Rect, load: &[u8]) {
    gfx::fill(clip, client, WINDOW);
    let x = client.x + 12;
    let width = client.w - 24;
    let mut y = client.y + 10;
    let mut value = FmtBuf::<32>::new();

    // Processor load as a bar chart, newest sample on the right.
    let _ = write!(value, "{} %", load.last().copied().unwrap_or(0));
    stat_line(clip, client, y, tr!("Processor" | "Procesor"), value.as_str());
    y += 20;
    let chart = Rect::new(x, y, width, 44);
    gfx::fill(clip, chart, BAR);
    let bar_w = (width / LOAD_SAMPLES as i32).max(1);
    let offset = LOAD_SAMPLES - load.len();
    for (i, &percent) in load.iter().enumerate() {
        let h = (percent as i32 * chart.h / 100).max(1);
        let bx = chart.x + (offset + i) as i32 * bar_w;
        let color = if percent > 80 { RED } else if percent > 40 { AMBER } else { GREEN };
        gfx::fill(clip, Rect::new(bx, chart.bottom() - h, bar_w - 1, h), color);
    }
    y += chart.h + 12;

    let mem = memory::stats();
    let used = mem.total_frames - mem.free_frames;
    value = FmtBuf::new();
    let _ = twrite!(value, "{} of {} MB" | "{} z {} MB", used / 256, mem.total_frames / 256);
    stat_line(clip, client, y, tr!("Memory" | "Pamięć"), value.as_str());
    y += 20;
    meter(clip, x, y, width, used, mem.total_frames, AMBER);
    y += 18;

    let h = heap::stats();
    value = FmtBuf::new();
    let _ = twrite!(value, "{} of {} KB" | "{} z {} KB", h.used / 1024, heap::HEAP_SIZE / 1024);
    stat_line(clip, client, y, tr!("Kernel heap" | "Sterta jądra"), value.as_str());
    y += 20;
    meter(clip, x, y, width, h.used as u32, heap::HEAP_SIZE as u32, GREEN);
    y += 18;

    value = FmtBuf::new();
    match crate::net::status() {
        Some(status) => match status.config {
            Some(config) if status.link => {
                let _ = write!(value, "{}", config.ip);
            }
            _ if !status.link => {
                let _ = twrite!(value, "cable unplugged" | "kabel odłączony");
            }
            _ => {
                let _ = twrite!(value, "waiting for an address" | "oczekiwanie na adres");
            }
        },
        None => {
            let _ = twrite!(value, "no card" | "brak karty");
        }
    }
    stat_line(clip, client, y, tr!("Network" | "Sieć"), value.as_str());
    y += 24;

    gfx::text(clip, x, y, tr!(" ID  NAME        RING    STATE       CPU" | " ID  NAZWA       TRYB    STAN        CPU"), CYAN);
    y += CELL_H + 2;
    sched::list(|t| {
        let mut row = FmtBuf::<64>::new();
        let ms = t.cpu_ticks * (1000 / timer::HZ);
        let _ = write!(
            row,
            "{:>3}  {:<11} {:<7} {:<9} {:>3}.{} s",
            t.id,
            t.name.as_str(),
            if t.user { tr!("user" | "użytk.") } else { tr!("kernel" | "jądro") },
            t.state.name(),
            ms / 1000,
            ms % 1000 / 100
        );
        let color = match t.state {
            State::Running => GREEN,
            _ if t.user => AMBER,
            _ => TEXT,
        };
        gfx::text(clip, x, y, row.as_str(), color);
        y += CELL_H;
    });
}

fn draw_wash(clip: &Rect, client: Rect, phase: usize) {
    gfx::fill(clip, client, WINDOW);
    let (cx, cy) = (client.x + client.w / 2, client.y + 112);
    // Door ring, rim, and the glass.
    gfx::disc(clip, cx, cy, 92, 0x3A4A7A);
    gfx::disc(clip, cx, cy, 84, 0x0B1020);
    gfx::disc(clip, cx, cy, 72, 0x16213E);
    // Laundry going round.
    for (i, color) in [AMBER, CYAN, RED, GREEN].into_iter().enumerate() {
        let (cos, sin) = CIRCLE[(phase + i * 8) % CIRCLE.len()];
        let radius = 40 + (i as i32 % 2) * 8;
        gfx::disc(clip, cx + cos * radius / 256, cy + sin * radius / 256, 13, color);
    }
    gfx::disc(clip, cx, cy, 5, 0x3A4A7A);
    let label = tr!("Spin cycle" | "Wirowanie");
    gfx::text(clip, cx - gfx::text_width(label) / 2, client.y + 222, label, TEXT);
    let note = tr!("no water involved" | "bez użycia wody");
    gfx::text(clip, cx - gfx::text_width(note) / 2, client.y + 242, note, DIM);
}

fn draw_about(clip: &Rect, client: Rect) {
    gfx::fill(clip, client, WINDOW);
    let x = client.x + 16;
    let mut y = client.y + 14;
    let mut line = FmtBuf::<64>::new();
    let _ = write!(line, "KairOS {} \"{}\"", VERSION, CODENAME);
    gfx::text(clip, x, y, line.as_str(), AMBER);
    y += 26;
    gfx::text(clip, x, y, tr!("An operating system written from scratch." | "System operacyjny napisany od zera."), TEXT);
    y += 20;
    gfx::text(clip, x, y, tr!("x86, 32-bit, protected memory, preemptive." | "x86, 32 bity, ochrona pamięci, wywłaszczanie."), TEXT);
    y += 26;
    let info = cpu::info();
    let name = if info.brand().is_empty() { info.vendor() } else { info.brand() };
    let mut chip = FmtBuf::<44>::new();
    let _ = chip.write_str(name);
    gfx::text(clip, x, y, chip.as_str(), DIM);
    y += 20;
    line = FmtBuf::new();
    let _ = twrite!(line, "{} MB of memory" | "{} MB pamięci", memory::stats().usable_kb / 1024);
    gfx::text(clip, x, y, line.as_str(), DIM);
}

fn desktop_thread(_: usize) {
    let mut desktop = Desktop::new();
    loop {
        desktop.handle_mouse();
        desktop.handle_pointer_keys();
        desktop.handle_keys();
        desktop.sync_user_windows();
        desktop.handle_time();
        desktop.handle_language();
        desktop.handle_terminal();
        desktop.flush();

        let work = || {
            let pending = mouse::pending()
                || input::raw_pending()
                || TERMINAL_DIRTY.get().is_some()
                || uwin::any_dirty()
                || POINTER_KEYS.get().changed
                || desktop.polish != lang::polish();
            pending.then_some(())
        };
        // While an arrow key is held the pointer keeps moving, so come
        // back on the very next clock tick.
        if desktop.arrows_held() {
            sched::sleep_ticks(1);
        } else {
            sched::wait_until_timeout(work, 5);
        }
    }
}

/// Start the desktop. Returns false (and changes nothing) when there is no
/// graphics mode or not enough memory for the back buffer.
pub fn start() -> bool {
    if !gfx::init() {
        return false;
    }
    mouse::init();
    let screen = gfx::screen();
    let cols = ((screen.w - 60) / CELL_W).clamp(40, 96) as usize;
    let rows = ((screen.h - BAR_H - HINT_H - TITLE_H - 56) / CELL_H).clamp(12, 30) as usize;
    console::enter_window(cols, rows);
    RUNNING.store(true, Ordering::Relaxed);
    sched::spawn_kernel("desktop", desktop_thread, 0).is_some()
}
