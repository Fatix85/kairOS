//! Keyboard: PS/2 (also USB keyboards presented as PS/2 by the BIOS), and
//! the meaning of keys for USB keyboards (usb/hid.rs).
//!
//! The base layout is US QWERTY. The right Alt key selects a second layer
//! of national letters; which layer is active is chosen at run time.

use crate::input::{self, Key};
use crate::port::inb;
use crate::util::Racy;

/// National letter layer under the Alt keys.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Layout {
    Us,
    De,
    Pl,
}

impl Layout {
    pub const ALL: [Layout; 3] = [Layout::Us, Layout::De, Layout::Pl];

    pub fn name(self) -> &'static str {
        match self {
            Layout::Us => "us",
            Layout::De => "de",
            Layout::Pl => "pl",
        }
    }

    /// Letter produced by right Alt + `c`, if this layout defines one.
    fn alt(self, c: u8) -> Option<char> {
        let table: &[(u8, char)] = match self {
            Layout::Us => &[],
            Layout::De => &[
                (b'a', 'ä'), (b'o', 'ö'), (b'u', 'ü'), (b's', 'ß'),
                (b'A', 'Ä'), (b'O', 'Ö'), (b'U', 'Ü'),
            ],
            Layout::Pl => &[
                (b'a', 'ą'), (b'c', 'ć'), (b'e', 'ę'), (b'l', 'ł'), (b'n', 'ń'),
                (b'o', 'ó'), (b's', 'ś'), (b'z', 'ż'), (b'x', 'ź'),
                (b'A', 'Ą'), (b'C', 'Ć'), (b'E', 'Ę'), (b'L', 'Ł'), (b'N', 'Ń'),
                (b'O', 'Ó'), (b'S', 'Ś'), (b'Z', 'Ż'), (b'X', 'Ź'),
            ],
        };
        table.iter().find(|&&(key, _)| key == c).map(|&(_, ch)| ch)
    }
}

struct State {
    layout: Layout,
    shift: bool,
    ctrl: bool,
    alt: bool,
    altgr: bool,
    caps: bool,
    extended: bool, // previous byte was the 0xE0 prefix
}

static STATE: Racy<State> = Racy::new(State {
    layout: Layout::Pl,
    shift: false,
    ctrl: false,
    alt: false,
    altgr: false,
    caps: false,
    extended: false,
});

/// Scan code set 1: character without and with Shift. 0 = no character.
const PLAIN: [u8; 0x3A] = *b"\0\x001234567890-=\x08\tqwertyuiop[]\n\0asdfghjkl;'`\0\\zxcvbnm,./\0*\0 ";
const SHIFTED: [u8; 0x3A] = *b"\0\0!@#$%^&*()_+\x08\tQWERTYUIOP{}\n\0ASDFGHJKL:\"~\0|ZXCVBNM<>?\0*\0 ";

pub fn init() {
    // Drain whatever the BIOS left in the controller buffer.
    for _ in 0..16 {
        if inb(0x64) & 0x01 == 0 {
            break;
        }
        inb(0x60);
    }
}

pub fn layout() -> Layout {
    STATE.get().layout
}

pub fn set_layout(layout: Layout) {
    STATE.get().layout = layout;
}

/// Called from the IRQ1 handler.
pub fn on_irq() {
    let status = inb(0x64);
    if status & 0x01 == 0 {
        return;
    }
    let code = inb(0x60);
    if status & 0x20 != 0 {
        // The byte came from the mouse port, not the keyboard.
        crate::mouse::on_byte(code);
        return;
    }
    let st = STATE.get();

    if code == 0xE0 {
        st.extended = true;
        return;
    }
    let extended = core::mem::replace(&mut st.extended, false);
    on_key(extended, code & 0x7F, code & 0x80 != 0);
}

/// One key pressed or released, by its PS/2 scan code. USB keyboards come
/// in here as well. Interrupts must be off.
pub fn on_key(extended: bool, key: u8, released: bool) {
    let st = STATE.get();

    // Modifiers first: they must be tracked in every mode.
    match (extended, key) {
        (false, 0x2A) | (false, 0x36) => {
            st.shift = !released;
            return;
        }
        (_, 0x1D) => {
            st.ctrl = !released;
            return;
        }
        (false, 0x38) => {
            st.alt = !released;
            return;
        }
        (true, 0x38) => {
            st.altgr = !released;
            return;
        }
        _ => {}
    }

    // In keyboard pointer mode the desktop takes arrows and the click keys,
    // presses and releases alike.
    if crate::wm::pointer_key(extended, key, released, st.shift) {
        return;
    }
    if released {
        return;
    }

    if extended {
        let arrow = match key {
            0x48 => Some(0),
            0x50 => Some(1),
            0x4B => Some(2),
            0x4D => Some(3),
            _ => None,
        };
        match (arrow, key) {
            (Some(i), _) if st.alt => input::push(input::ALT_UP + i),
            (Some(i), _) => input::push([input::UP, input::DOWN, input::LEFT, input::RIGHT][i as usize]),
            (None, 0x1C) => input::push(input::ENTER),
            (None, 0x35) => input::push('/' as Key),
            (None, 0x47) => input::push(input::HOME),
            (None, 0x49) => input::push(input::PAGE_UP),
            (None, 0x4F) => input::push(input::END),
            (None, 0x51) => input::push(input::PAGE_DOWN),
            (None, 0x53) => input::push(input::DELETE),
            (None, 0x5B) | (None, 0x5C) => input::push(input::SUPER),
            _ => {}
        }
        return;
    }

    match key {
        0x01 => input::push(input::ESC),
        0x0F if st.alt => input::push(input::ALT_TAB),
        0x3A => st.caps = !st.caps,
        0x3B..=0x44 => input::push(input::F1 + (key - 0x3B) as Key),
        0x57 | 0x58 => input::push(input::F1 + 10 + (key - 0x57) as Key),
        _ if (key as usize) < PLAIN.len() => {
            let mut c = if st.shift { SHIFTED[key as usize] } else { PLAIN[key as usize] };
            if c == 0 {
                return;
            }
            // Windows turns the right Alt key into Ctrl and Alt together, and
            // an emulator passes that on: with it, Ctrl does not count.
            if st.ctrl && !st.altgr && !st.alt && c.eq_ignore_ascii_case(&b'c') {
                input::push(input::CTRL_C);
                return;
            }
            if st.caps && c.is_ascii_alphabetic() {
                c ^= 0x20;
            }
            // Alt on the left does the same: nothing else uses it with letters.
            let out = if st.altgr || st.alt { st.layout.alt(c).unwrap_or(c as char) } else { c as char };
            input::push(out as Key);
        }
        _ => {}
    }
}
