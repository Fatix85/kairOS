//! Prints a greeting and exits.
#![no_std]
#![no_main]

use kairos::*;

#[no_mangle]
fn main() {
    print(tr!("Hello from ring 3. I am thread " | "Dzień dobry z pierścienia 3. Jestem wątkiem "));
    print_num(id());
    print(".\n");
    sleep_ms(300);
    print(tr!("The system has been up for " | "System działa od "));
    print_num(uptime_ms());
    print(" ms.\n");
}
