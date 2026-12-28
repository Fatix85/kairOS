//! Tries to run a privileged instruction.
#![no_std]
#![no_main]

use kairos::*;

#[no_mangle]
fn main() {
    print("Disabling interrupts with CLI...\n");
    unsafe { core::arch::asm!("cli") };
    print("Interrupts are off. This line must never appear.\n");
}
