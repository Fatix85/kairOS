//! COM1 serial port: the diagnostic channel.
//!
//! Everything printed on screen is mirrored to COM1, and characters received
//! on COM1 act as keyboard input. This makes the system testable in an
//! emulator and observable on real hardware through a serial cable.

use crate::port::{inb, outb};
use core::sync::atomic::{AtomicBool, Ordering};

const COM1: u16 = 0x3F8;

static PRESENT: AtomicBool = AtomicBool::new(false);

pub fn init() {
    outb(COM1 + 1, 0x00); // no interrupts yet
    outb(COM1 + 3, 0x80); // divisor access
    outb(COM1, 0x01); // 115200 baud
    outb(COM1 + 1, 0x00);
    outb(COM1 + 3, 0x03); // 8 data bits, no parity, 1 stop bit
    outb(COM1 + 2, 0xC7); // FIFOs
    outb(COM1 + 4, 0x1E); // loopback mode: probe for the chip
    outb(COM1, 0xAE);
    let ok = inb(COM1) == 0xAE;
    outb(COM1 + 4, 0x0F); // normal operation, OUT2 routes the interrupt
    PRESENT.store(ok, Ordering::Relaxed);
}

/// Ask the chip to raise IRQ4 whenever a byte arrives.
pub fn enable_rx_interrupt() {
    if present() {
        outb(COM1 + 1, 0x01);
    }
}

pub fn present() -> bool {
    PRESENT.load(Ordering::Relaxed)
}

pub fn write_byte(byte: u8) {
    if !present() {
        return;
    }
    // Bounded wait: a missing receiver must never hang the kernel.
    for _ in 0..100_000 {
        if inb(COM1 + 5) & 0x20 != 0 {
            outb(COM1, byte);
            return;
        }
    }
}

pub fn write_str(s: &str) {
    for b in s.bytes() {
        if b == b'\n' {
            write_byte(b'\r');
        }
        write_byte(b);
    }
}

pub fn read_byte() -> Option<u8> {
    if present() && inb(COM1 + 5) & 0x01 != 0 {
        Some(inb(COM1))
    } else {
        None
    }
}
