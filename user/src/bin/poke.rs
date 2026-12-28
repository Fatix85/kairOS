//! Tries to overwrite kernel memory.
#![no_std]
#![no_main]

use kairos::*;

#[no_mangle]
fn main() {
    print("Overwriting kernel code at 0x00100000...\n");
    unsafe { (0x0010_0000 as *mut u32).write_volatile(0xDEAD_BEEF) };
    print("The write went through. This line must never appear.\n");
}
