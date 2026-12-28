//! PS/2 mouse (also USB mice presented as PS/2 by the BIOS).

use crate::port::{inb, outb};
use crate::util::{self, Racy};
use crate::sched;

struct State {
    present: bool,
    /// The fourth byte tells about the wheel, on mice that have one.
    packet: [u8; 4],
    length: usize,
    filled: usize,
    // Movement and buttons collected since the last `take`.
    dx: i32,
    dy: i32,
    buttons: u8,
    /// Wheel clicks, down counts up.
    wheel: i32,
    pending: bool,
}

static STATE: Racy<State> = Racy::new(State {
    present: false,
    packet: [0; 4],
    length: 3,
    filled: 0,
    dx: 0,
    dy: 0,
    buttons: 0,
    wheel: 0,
    pending: false,
});

/// Wait until the controller accepts a byte (bounded).
fn wait_write() {
    for _ in 0..100_000 {
        if inb(0x64) & 0x02 == 0 {
            return;
        }
    }
}

/// Wait for a byte from the controller (bounded).
fn read_reply() -> Option<u8> {
    for _ in 0..100_000 {
        if inb(0x64) & 0x01 != 0 {
            return Some(inb(0x60));
        }
    }
    None
}

/// Send a command byte to the mouse itself; true if it acknowledged.
fn command(byte: u8) -> bool {
    wait_write();
    outb(0x64, 0xD4);
    wait_write();
    outb(0x60, byte);
    read_reply() == Some(0xFA)
}

/// Switch the mouse on. Returns false if none answered.
pub fn init() -> bool {
    let found = util::without_interrupts(|| {
        wait_write();
        outb(0x64, 0xA8); // enable the second PS/2 port
        wait_write();
        outb(0x64, 0x20); // read the controller configuration
        let Some(config) = read_reply() else {
            return false;
        };
        // Interrupt for the second port on, its clock not disabled.
        let config = (config | 0x02) & !0x20;
        wait_write();
        outb(0x64, 0x60);
        wait_write();
        outb(0x60, config);
        // Default settings, then start reporting movement.
        if !command(0xF6) {
            return false;
        }
        // Three sample rates in a row are the agreed knock on the door: a
        // mouse with a wheel then says it is of kind 3.
        let knocked = [200, 100, 80].into_iter().all(|rate| command(0xF3) && command(rate));
        if knocked && command(0xF2) && read_reply() == Some(3) {
            STATE.get().length = 4;
        }
        let _ = command(0xF3) && command(100);
        command(0xF4)
    });
    STATE.get().present |= found;
    found
}

pub fn present() -> bool {
    STATE.get().present
}

/// Called from the IRQ12 handler.
pub fn on_irq() {
    let status = inb(0x64);
    if status & 0x01 != 0 {
        let byte = inb(0x60);
        if status & 0x20 != 0 {
            on_byte(byte);
        }
    }
}

/// Feed one byte of the three-byte movement packet.
pub fn on_byte(byte: u8) {
    let st = STATE.get();
    // Bit 3 of the first byte is always set; use it to stay in step.
    if st.filled == 0 && byte & 0x08 == 0 {
        return;
    }
    st.packet[st.filled] = byte;
    st.filled += 1;
    if st.filled < st.length {
        return;
    }
    st.filled = 0;
    let [flags, x, y, z] = st.packet;
    if st.length == 4 {
        st.wheel += (((z & 0xF) << 4) as i8 >> 4) as i32;
    }
    if flags & 0xC0 != 0 {
        return; // overflow: the deltas are meaningless
    }
    let dx = x as i32 - if flags & 0x10 != 0 { 256 } else { 0 };
    let dy = y as i32 - if flags & 0x20 != 0 { 256 } else { 0 };
    st.dx += dx;
    st.dy -= dy; // the mouse counts up, the screen counts down
    st.buttons = flags & 0x07;
    st.pending = true;
    sched::notify_all();
}

/// Movement reported by a USB mouse: right and down count up. Interrupts
/// must be off.
pub fn on_movement(dx: i32, dy: i32, buttons: u8, wheel: i32) {
    let st = STATE.get();
    st.dx += dx;
    st.dy += dy;
    st.buttons = buttons;
    st.wheel += wheel;
    st.pending = true;
    sched::notify_all();
}

/// A mouse that is not on the PS/2 port has been found.
pub fn set_present() {
    STATE.get().present = true;
}

pub fn pending() -> bool {
    STATE.get().pending
}

/// Movement since the last call, the current button state, wheel clicks.
pub fn take() -> Option<(i32, i32, u8, i32)> {
    util::without_interrupts(|| {
        let st = STATE.get();
        if !st.pending {
            return None;
        }
        st.pending = false;
        let event = (st.dx, st.dy, st.buttons, st.wheel);
        st.wheel = 0;
        st.dx = 0;
        st.dy = 0;
        Some(event)
    })
}
