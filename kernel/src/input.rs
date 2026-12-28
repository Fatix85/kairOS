//! Input queues.
//!
//! Keys from the keyboard go to the raw queue, which the desktop reads and
//! hands on to whichever window has the focus. The terminal queue is what
//! the shell reads. Without a desktop, keys go straight to the terminal.
//! Serial input always goes to the terminal, so the system can be driven
//! over a cable no matter what the screen shows.

use crate::util::{self, Racy};
use crate::{sched, serial, wm};

/// Key code: a Unicode character or one of the constants below.
pub type Key = u32;

pub const ENTER: Key = '\n' as u32;
pub const BACKSPACE: Key = 0x08;
pub const CTRL_C: Key = 0x03;
pub const ESC: Key = 0x1B;
pub const UP: Key = 0x11_0001;
pub const DOWN: Key = 0x11_0002;
pub const LEFT: Key = 0x11_0003;
pub const RIGHT: Key = 0x11_0004;
/// Function keys F1..F12 are F1 + (n - 1).
pub const F1: Key = 0x11_0101;
pub const F2: Key = F1 + 1;
pub const F4: Key = F1 + 3;
pub const F12: Key = F1 + 11;
/// Arrow keys pressed together with Alt: ALT_UP + (0..4) in the order
/// up, down, left, right.
pub const ALT_UP: Key = 0x11_0201;
pub const ALT_TAB: Key = 0x11_0210;
pub const SUPER: Key = 0x11_0211;

const SIZE: usize = 128;

struct Queue {
    buf: [Key; SIZE],
    head: usize,
    tail: usize,
}

impl Queue {
    const fn new() -> Queue {
        Queue { buf: [0; SIZE], head: 0, tail: 0 }
    }

    fn push(&mut self, key: Key) {
        let next = (self.head + 1) % SIZE;
        if next != self.tail {
            self.buf[self.head] = key;
            self.head = next;
        }
    }

    fn pop(&mut self) -> Option<Key> {
        if self.head == self.tail {
            return None;
        }
        let key = self.buf[self.tail];
        self.tail = (self.tail + 1) % SIZE;
        Some(key)
    }
}

static RAW: Racy<Queue> = Racy::new(Queue::new());
static TERMINAL: Racy<Queue> = Racy::new(Queue::new());

/// A key from the keyboard (called from its interrupt handler).
pub fn push(key: Key) {
    util::without_interrupts(|| {
        if wm::running() {
            RAW.get().push(key);
        } else {
            TERMINAL.get().push(key);
        }
        sched::notify_all();
    });
}

/// A key for the shell, bypassing the desktop.
pub fn push_terminal(key: Key) {
    util::without_interrupts(|| {
        TERMINAL.get().push(key);
        sched::notify_all();
    });
}

/// Next key for the shell, if any.
pub fn try_pop() -> Option<Key> {
    util::without_interrupts(|| TERMINAL.get().pop())
}

/// Next key for the desktop, if any.
pub fn try_pop_raw() -> Option<Key> {
    util::without_interrupts(|| RAW.get().pop())
}

pub fn raw_pending() -> bool {
    let q = RAW.get();
    q.head != q.tail
}

/// UTF-8 decoder state for the serial port: (code so far, bytes missing).
static UTF8: Racy<(u32, u8)> = Racy::new((0, 0));

/// Called from the IRQ4 handler: move received bytes into the queue.
pub fn on_serial_irq() {
    let utf8 = UTF8.get();
    while let Some(byte) = serial::read_byte() {
        match byte {
            // Continuation byte of a multi-byte character.
            0x80..=0xBF if utf8.1 > 0 => {
                utf8.0 = (utf8.0 << 6) | (byte & 0x3F) as u32;
                utf8.1 -= 1;
                if utf8.1 == 0 {
                    push_terminal(utf8.0);
                }
            }
            0xC0..=0xDF => *utf8 = ((byte & 0x1F) as u32, 1),
            0xE0..=0xEF => *utf8 = ((byte & 0x0F) as u32, 2),
            0xF0..=0xF7 => *utf8 = ((byte & 0x07) as u32, 3),
            b'\r' | b'\n' => push_terminal(ENTER),
            0x08 | 0x7F => push_terminal(BACKSPACE),
            0x03 => push_terminal(CTRL_C),
            0x20..=0x7E => push_terminal(byte as Key),
            _ => utf8.1 = 0,
        }
    }
}

/// Wait for a key. The calling thread sleeps until one arrives.
pub fn read_key() -> Key {
    sched::wait_until(try_pop)
}
