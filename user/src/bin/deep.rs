//! Recurses until its stack runs out.
#![no_std]
#![no_main]

use kairos::*;

#[inline(never)]
#[allow(unconditional_recursion)]
fn recurse(depth: u32) -> u32 {
    let filler = [depth; 64];
    core::hint::black_box(&filler);
    recurse(depth + 1) + filler[0]
}

#[no_mangle]
fn main() {
    print("Recursing without end...\n");
    recurse(0);
}
