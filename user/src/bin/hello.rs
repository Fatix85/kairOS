//! Prints a greeting and exits.
#![no_std]
#![no_main]

use kairos::*;

#[no_mangle]
fn main() {
    print("Hello from ring 3. I am thread ");
    print_num(id());
    print(".\n");
    sleep_ms(300);
    print("The system has been up for ");
    print_num(uptime_ms());
    print(" ms.\n");
}
