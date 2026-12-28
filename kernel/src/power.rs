//! Restarting the machine.

use crate::port::{inb, outb};
use crate::util;
use core::arch::asm;

pub fn reboot() -> ! {
    util::cli();
    // The keyboard controller can pulse the processor's reset line.
    for _ in 0..100_000 {
        if inb(0x64) & 0x02 == 0 {
            break;
        }
    }
    outb(0x64, 0xFE);
    for _ in 0..1_000_000 {
        core::hint::spin_loop();
    }
    // Fallback: an empty interrupt table plus an interrupt is a triple
    // fault, after which the processor resets itself.
    #[repr(C, packed)]
    struct NullIdt {
        limit: u16,
        base: u32,
    }
    let null = NullIdt { limit: 0, base: 0 };
    unsafe {
        asm!("lidt [{p}]", "int3", p = in(reg) &raw const null, options(noreturn));
    }
}
