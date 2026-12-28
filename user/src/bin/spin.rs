//! Busy loop that never gives up the processor on its own.
#![no_std]
#![no_main]

use kairos::*;

#[no_mangle]
fn main() {
    print("Spinning forever without yielding. Only preemption can stop me.\n");
    loop {
        core::hint::spin_loop();
    }
}
