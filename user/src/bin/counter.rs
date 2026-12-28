//! Counts to five, one step every half second.
#![no_std]
#![no_main]

use kairos::*;

#[no_mangle]
fn main() {
    for step in 1..=5 {
        print("counter: ");
        print_num(step);
        print("\n");
        sleep_ms(500);
    }
}
