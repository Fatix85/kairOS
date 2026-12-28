//! Tries to read kernel memory.
#![no_std]
#![no_main]

use kairos::*;

#[no_mangle]
fn main() {
    print("Reading kernel memory at 0x00100000...\n");
    let value = unsafe { (0x0010_0000 as *const u32).read_volatile() };
    print("Read ");
    print_hex(value);
    print(". This line must never appear.\n");
}
