//! System clock: the PIT 8253 raises an interrupt 100 times per second.

use crate::port::outb;
use crate::{sched, util};
use core::sync::atomic::{AtomicU32, Ordering};

pub const HZ: u32 = 100;
const PIT_FREQUENCY: u32 = 1_193_182;

static TICKS: AtomicU32 = AtomicU32::new(0);

pub fn init() {
    let divisor = PIT_FREQUENCY / HZ;
    outb(0x43, 0x36); // channel 0, mode 3 (square wave)
    outb(0x40, divisor as u8);
    outb(0x40, (divisor >> 8) as u8);
}

/// Called from the IRQ0 handler.
pub fn on_tick() {
    TICKS.fetch_add(1, Ordering::Relaxed);
}

pub fn ticks() -> u32 {
    TICKS.load(Ordering::Relaxed)
}

/// Seconds since the kernel started.
pub fn uptime_secs() -> u32 {
    ticks() / HZ
}

/// Milliseconds since the kernel started.
pub fn uptime_ms() -> u32 {
    ticks().wrapping_mul(1000 / HZ)
}

pub fn ms_to_ticks(ms: u32) -> u32 {
    ms.div_ceil(1000 / HZ)
}

/// Sleep for the given time. Other threads run in the meantime.
pub fn sleep_ms(ms: u32) {
    if sched::active() {
        sched::sleep_ticks(ms_to_ticks(ms));
        return;
    }
    let until = ticks().wrapping_add(ms_to_ticks(ms));
    while ticks().wrapping_sub(until) > u32::MAX / 2 {
        util::hlt();
    }
}
