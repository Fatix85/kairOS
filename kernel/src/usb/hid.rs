//! USB keyboards and mice, in the simple report format every one of them
//! must be able to use for the sake of firmware ("boot protocol").

use super::xhci::{Controller, Event, Pipe, Result};
use super::Interface;
use crate::util::{self, Racy};
use crate::{keyboard, memory, mouse, timer};
use alloc::vec::Vec;

const REPORT: usize = 64;
const BUFFERS: u32 = 4;

struct Unit {
    pipe: Pipe,
    buffers: u32,
    is_keyboard: bool,
    /// Last keyboard report: modifier bits and up to six keys.
    held: [u8; 8],
    /// Key to repeat: (scan code, extended, tick of the next press).
    repeat: Option<(u8, bool, u32)>,
    stalled: bool,
}

static UNITS: Racy<Vec<Unit>> = Racy::new(Vec::new());

/// A keyboard (protocol 1) or mouse (2) with the simple report format.
pub fn supports(interface: &Interface) -> bool {
    interface.class == 3
        && interface.subclass == 1
        && matches!(interface.protocol, 1 | 2)
        && interface.alternate == 0
        && interface.endpoint(3, true).is_some()
}

pub fn attach(controller: &mut Controller, interface: &Interface, pipe: Pipe) -> Result<()> {
    let (slot, number) = (pipe.slot, interface.number as u16);
    // SET_PROTOCOL(boot); SET_IDLE(only report changes). Devices that know
    // just one format may refuse either.
    let _ = controller.control(slot, 0x21, 0x0B, 0, number, &mut []);
    let _ = controller.control(slot, 0x21, 0x0A, 0, number, &mut []);
    let buffers = memory::alloc_zeroed_frame().ok_or(super::Error::NoMemory)?;
    let is_keyboard = interface.protocol == 1;
    let mut unit = Unit { pipe, buffers, is_keyboard, held: [0; 8], repeat: None, stalled: false };
    unit.fill();
    util::without_interrupts(|| UNITS.get().push(unit));
    if !is_keyboard {
        mouse::set_present();
    }
    Ok(())
}

pub fn detach(controller: usize, slot: u8) {
    util::without_interrupts(|| {
        UNITS.get().retain_mut(|unit| {
            let gone = unit.pipe.controller == controller && unit.pipe.slot == slot;
            if gone {
                // Nothing may stay pressed after the plug is out.
                unit.keys(&[0; 8]);
                memory::free_frame(unit.buffers);
            }
            !gone
        })
    });
}

pub fn on_event(event: &Event) -> bool {
    let Some(unit) = UNITS.get().iter_mut().find(|unit| unit.pipe.owns(event)) else {
        return false;
    };
    if !event.ok() {
        unit.stalled = true;
        return true;
    }
    let length = (unit.size() - (event.left as usize).min(unit.size())).min(8);
    let mut report = [0u8; 8];
    unsafe { core::ptr::copy_nonoverlapping(event.buffer as *const u8, report.as_mut_ptr(), length) };
    if unit.is_keyboard {
        if length == 8 {
            unit.keys(&report);
        }
    } else if length >= 3 {
        // Many mice add the wheel to the simple format; up counts up.
        let wheel = if length >= 4 { -(report[3] as i8 as i32).clamp(-8, 8) } else { 0 };
        mouse::on_movement(report[1] as i8 as i32, report[2] as i8 as i32, report[0] & 7, wheel);
    }
    let size = unit.size();
    unit.pipe.submit(event.buffer, size);
    true
}

/// Restart units whose endpoint reported an error. A unit that was pulled
/// out fails here as well and is removed when its port is looked at.
pub fn recover(revive: impl Fn(&Pipe) -> bool) {
    for unit in UNITS.get().iter_mut().filter(|unit| unit.stalled) {
        unit.stalled = false;
        if revive(&unit.pipe) {
            unit.fill();
        }
    }
}

/// Holding a key down repeats it: after half a second, 25 times a second.
/// PS/2 keyboards do that themselves, USB ones do not.
pub fn repeat_keys() {
    let now = timer::ticks();
    for unit in UNITS.get().iter_mut() {
        if let Some((code, extended, at)) = unit.repeat {
            if now.wrapping_sub(at) < u32::MAX / 2 {
                unit.repeat = Some((code, extended, now + timer::ms_to_ticks(40)));
                util::without_interrupts(|| keyboard::on_key(extended, code, false));
            }
        }
    }
}

impl Unit {
    fn size(&self) -> usize {
        (self.pipe.packet as usize).clamp(3, REPORT)
    }

    fn fill(&mut self) {
        let size = self.size();
        for i in 0..BUFFERS {
            self.pipe.submit(self.buffers + i * REPORT as u32, size);
        }
    }

    /// Turn the difference between two reports into presses and releases.
    fn keys(&mut self, report: &[u8; 8]) {
        // All ones: more keys down than the format can tell.
        if report[2..].iter().all(|&key| key == 1) {
            return;
        }
        // Modifiers, in the order of their bits, as (scan code, extended).
        const MODIFIERS: [(u8, bool); 8] =
            [(0x1D, false), (0x2A, false), (0x38, false), (0x5B, true), (0x1D, true), (0x36, false), (0x38, true), (0x5C, true)];
        let before = self.held;
        self.held = *report;
        for (bit, (code, extended)) in MODIFIERS.into_iter().enumerate() {
            let (was, is) = (before[0] >> bit & 1, report[0] >> bit & 1);
            if was != is {
                keyboard::on_key(extended, code, is == 0);
            }
        }
        for &usage in before[2..].iter().filter(|usage| !report[2..].contains(usage)) {
            if let Some((code, extended)) = scan_code(usage) {
                keyboard::on_key(extended, code, true);
                if self.repeat.is_some_and(|(c, e, _)| (c, e) == (code, extended)) {
                    self.repeat = None;
                }
            }
        }
        for &usage in report[2..].iter().filter(|usage| !before[2..].contains(usage)) {
            if let Some((code, extended)) = scan_code(usage) {
                keyboard::on_key(extended, code, false);
                self.repeat = Some((code, extended, timer::ticks() + timer::ms_to_ticks(500)));
            }
        }
    }
}

/// USB key number to the scan code a PS/2 keyboard would send for it.
fn scan_code(usage: u8) -> Option<(u8, bool)> {
    #[rustfmt::skip]
    const CODES: [u8; 0x54] = [
        0, 0, 0, 0,
        // A to Z
        0x1E, 0x30, 0x2E, 0x20, 0x12, 0x21, 0x22, 0x23, 0x17, 0x24, 0x25, 0x26, 0x32,
        0x31, 0x18, 0x19, 0x10, 0x13, 0x1F, 0x14, 0x16, 0x2F, 0x11, 0x2D, 0x15, 0x2C,
        // 1 to 0
        0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0A, 0x0B,
        // Enter, Esc, Backspace, Tab, Space, - = [ ] \ (non-US #) ; ' ` , . /
        0x1C, 0x01, 0x0E, 0x0F, 0x39, 0x0C, 0x0D, 0x1A, 0x1B, 0x2B, 0x2B, 0x27, 0x28, 0x29, 0x33, 0x34, 0x35,
        // Caps Lock, F1 to F12
        0x3A, 0x3B, 0x3C, 0x3D, 0x3E, 0x3F, 0x40, 0x41, 0x42, 0x43, 0x44, 0x57, 0x58,
        // Print Screen, Scroll Lock, Pause
        0, 0x46, 0,
        // Insert, Home, Page Up, Delete, End, Page Down (marked below)
        0x52, 0x47, 0x49, 0x53, 0x4F, 0x51,
        // Right, Left, Down, Up
        0x4D, 0x4B, 0x50, 0x48,
        // Num Lock
        0x45,
    ];
    match usage {
        0x49..=0x52 => Some((CODES[usage as usize], true)),
        0x54 => Some((0x35, true)),  // keypad /
        0x55 => Some((0x37, false)), // keypad *
        0x58 => Some((0x1C, true)),  // keypad Enter
        _ => CODES.get(usage as usize).copied().filter(|&code| code != 0).map(|code| (code, false)),
    }
}
