//! Windows that belong to user programs.
//!
//! A program asks for a window with a system call. The kernel allocates
//! the window's pixels (32 bits each, 0x00RRGGBB) and maps them into the
//! program's address space, so the program draws by writing memory and
//! then tells the desktop which part changed. Input comes back through a
//! per-window event queue.
//!
//! This table is the meeting point: programs reach it through system
//! calls, the desktop thread polls it.

use crate::memory::{self, FRAME_SIZE};
use crate::paging::{self, PAGE_SIZE};
use crate::util::{self, FmtBuf, Racy};
use crate::sched;
use core::fmt::Write;

pub const MAX_WINDOWS: usize = 8;

/// Where a program sees its window pixels.
pub const SURFACE_BASE: u32 = 0x8000_0000;

const MIN_SIZE: u32 = 32;
const MAX_WIDTH: u32 = 3840;
const MAX_HEIGHT: u32 = 2400;
const QUEUE: usize = 256;

pub const EVENT_KEY: u32 = 1;
pub const EVENT_MOUSE_DOWN: u32 = 2;
pub const EVENT_MOUSE_UP: u32 = 3;
pub const EVENT_MOUSE_MOVE: u32 = 4;
/// The wheel turned: c = clicks, down counts up.
pub const EVENT_WHEEL: u32 = 5;
/// The window has another size now, a x b; the program should ask for a
/// surface to match (only sent to programs that said they can).
pub const EVENT_RESIZE: u32 = 6;
/// Everything should be drawn again (the language has changed).
pub const EVENT_REDRAW: u32 = 7;

#[derive(Clone, Copy, Default)]
pub struct Event {
    pub kind: u32,
    pub a: u32,
    pub b: u32,
    pub c: u32,
}

pub struct UserWindow {
    pub owner: u32,
    /// Kernel address of the pixels (physical memory, mapped one-to-one).
    pub surface: u32,
    pub width: u32,
    pub height: u32,
    pub title: FmtBuf<24>,
    pub resizable: bool,
    events: [Event; QUEUE],
    head: usize,
    tail: usize,
    /// Area the program redrew: (x, y, right, bottom).
    dirty: Option<(u32, u32, u32, u32)>,
}

static WINDOWS: Racy<[Option<UserWindow>; MAX_WINDOWS]> = Racy::new([const { None }; MAX_WINDOWS]);

fn slot_of(owner: u32) -> Option<usize> {
    WINDOWS.get().iter().position(|w| w.as_ref().is_some_and(|w| w.owner == owner))
}

/// Create the calling program's window. Returns the address of its pixels
/// in the program's address space.
pub fn create(owner: u32, dir: u32, width: u32, height: u32, title: &str) -> Option<u32> {
    if !(MIN_SIZE..=MAX_WIDTH).contains(&width) || !(MIN_SIZE..=MAX_HEIGHT).contains(&height) {
        return None;
    }
    util::without_interrupts(|| {
        if slot_of(owner).is_some() {
            return None; // one window per program
        }
        let slot = WINDOWS.get().iter().position(Option::is_none)?;
        let pages = (width * height * 4).div_ceil(PAGE_SIZE);
        let surface = memory::alloc_contiguous(pages as usize)?;
        unsafe { core::ptr::write_bytes(surface as *mut u8, 0, (pages * FRAME_SIZE) as usize) };
        for i in 0..pages {
            let mapped = paging::map(
                dir,
                SURFACE_BASE + i * PAGE_SIZE,
                surface + i * FRAME_SIZE,
                paging::WRITABLE | paging::USER,
            );
            if !mapped {
                // Pages mapped so far stay with the program and are freed
                // when it ends; return the rest now.
                for j in i..pages {
                    memory::free_frame(surface + j * FRAME_SIZE);
                }
                return None;
            }
        }
        let mut name = FmtBuf::new();
        let _ = name.write_str(title);
        WINDOWS.get()[slot] = Some(UserWindow {
            owner,
            surface,
            width,
            height,
            title: name,
            resizable: false,
            events: [Event::default(); QUEUE],
            head: 0,
            tail: 0,
            dirty: Some((0, 0, width, height)),
        });
        sched::notify_all();
        Some(SURFACE_BASE)
    })
}

/// The calling program can deal with windows of other sizes.
pub fn allow_resize(owner: u32) -> bool {
    util::without_interrupts(|| {
        let window = slot_of(owner).and_then(|s| WINDOWS.get()[s].as_mut());
        window.map(|w| w.resizable = true).is_some()
    })
}

/// Replace the calling program's surface by one of another size, all black.
/// On failure the old one stays.
pub fn resize(owner: u32, dir: u32, width: u32, height: u32) -> bool {
    if !(MIN_SIZE..=MAX_WIDTH).contains(&width) || !(MIN_SIZE..=MAX_HEIGHT).contains(&height) {
        return false;
    }
    util::without_interrupts(|| {
        let Some(window) = slot_of(owner).and_then(|s| WINDOWS.get()[s].as_mut()) else {
            return false;
        };
        let count = |w: u32, h: u32| (w * h * 4).div_ceil(PAGE_SIZE);
        let (old, new) = (count(window.width, window.height), count(width, height));
        let Some(surface) = memory::alloc_contiguous(new as usize) else {
            return false;
        };
        unsafe { core::ptr::write_bytes(surface as *mut u8, 0, (new * FRAME_SIZE) as usize) };
        for i in 0..old {
            if let Some(frame) = paging::unmap(dir, SURFACE_BASE + i * PAGE_SIZE) {
                memory::free_frame(frame);
            }
        }
        for i in 0..new {
            // Page tables may be needed, and memory may just have run out;
            // the program then faults on the missing part and is ended.
            if !paging::map(dir, SURFACE_BASE + i * PAGE_SIZE, surface + i * FRAME_SIZE, paging::WRITABLE | paging::USER) {
                memory::free_frame(surface + i * FRAME_SIZE);
            }
        }
        (window.surface, window.width, window.height) = (surface, width, height);
        window.dirty = None;
        true
    })
}

/// The program redrew part of its window.
pub fn present(owner: u32, x: u32, y: u32, w: u32, h: u32) -> bool {
    util::without_interrupts(|| {
        let Some(window) = slot_of(owner).and_then(|s| WINDOWS.get()[s].as_mut()) else {
            return false;
        };
        let (x, y) = (x.min(window.width), y.min(window.height));
        let (r, b) = (x.saturating_add(w).min(window.width), y.saturating_add(h).min(window.height));
        window.dirty = Some(match window.dirty {
            Some((dx, dy, dr, db)) => (dx.min(x), dy.min(y), dr.max(r), db.max(b)),
            None => (x, y, r, b),
        });
        sched::notify_all();
        true
    })
}

/// Next event for the program's window, if any.
pub fn pop_event(owner: u32) -> Option<Event> {
    util::without_interrupts(|| {
        let window = slot_of(owner).and_then(|s| WINDOWS.get()[s].as_mut())?;
        if window.head == window.tail {
            return None;
        }
        let event = window.events[window.tail];
        window.tail = (window.tail + 1) % QUEUE;
        Some(event)
    })
}

/// Queue an event for a window (called by the desktop).
pub fn push_event(slot: usize, event: Event) {
    util::without_interrupts(|| {
        let Some(window) = WINDOWS.get()[slot].as_mut() else {
            return;
        };
        // A new pointer position replaces an unread one.
        let last = (window.head + QUEUE - 1) % QUEUE;
        if event.kind == EVENT_MOUSE_MOVE && window.head != window.tail && window.events[last].kind == EVENT_MOUSE_MOVE {
            window.events[last] = event;
        } else {
            let next = (window.head + 1) % QUEUE;
            if next != window.tail {
                window.events[window.head] = event;
                window.head = next;
            }
        }
        sched::notify_all();
    });
}

pub struct Info {
    pub owner: u32,
    pub surface: u32,
    pub width: u32,
    pub height: u32,
    pub title: FmtBuf<24>,
    pub resizable: bool,
}

pub fn info(slot: usize) -> Option<Info> {
    util::without_interrupts(|| {
        WINDOWS.get()[slot].as_ref().map(|w| {
            let mut title = FmtBuf::new();
            let _ = title.write_str(w.title.as_str());
            Info { owner: w.owner, surface: w.surface, width: w.width, height: w.height, title, resizable: w.resizable }
        })
    })
}

/// Take the area redrawn since the last call: (x, y, width, height).
pub fn take_dirty(slot: usize) -> Option<(u32, u32, u32, u32)> {
    util::without_interrupts(|| {
        let (x, y, r, b) = WINDOWS.get()[slot].as_mut()?.dirty.take()?;
        Some((x, y, r - x, b - y))
    })
}

pub fn any_dirty() -> bool {
    WINDOWS.get().iter().flatten().any(|w| w.dirty.is_some())
}

/// Forget a window. Its pixels belong to the program's address space and
/// are freed together with it.
pub fn remove(slot: usize) {
    util::without_interrupts(|| WINDOWS.get()[slot] = None);
}
