//! Real-time clock (battery-backed CMOS chip).

use crate::port::{inb, outb};

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct DateTime {
    pub year: u32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
}

fn read(reg: u8) -> u8 {
    outb(0x70, reg);
    inb(0x71)
}

/// The seconds counter as stored, for watching it change.
pub fn second() -> u8 {
    for _ in 0..100_000 {
        if read(0x0A) & 0x80 == 0 {
            break;
        }
    }
    read(0x00)
}

fn raw() -> [u8; 6] {
    // Wait until the chip is done updating its counters (bounded).
    for _ in 0..100_000 {
        if read(0x0A) & 0x80 == 0 {
            break;
        }
    }
    [read(0x00), read(0x02), read(0x04), read(0x07), read(0x08), read(0x09)]
}

pub fn now() -> DateTime {
    // Two identical reads in a row guard against catching a rollover.
    let mut r = raw();
    for _ in 0..4 {
        let again = raw();
        if again == r {
            break;
        }
        r = again;
    }

    let status_b = read(0x0B);
    let binary = status_b & 0x04 != 0;
    let hour_24 = status_b & 0x02 != 0;
    let conv = |v: u8| -> u32 {
        if binary {
            v as u32
        } else {
            ((v >> 4) * 10 + (v & 0x0F)) as u32
        }
    };

    let pm = r[2] & 0x80 != 0;
    let mut hour = conv(r[2] & 0x7F);
    if !hour_24 {
        hour %= 12;
        if pm {
            hour += 12;
        }
    }

    DateTime {
        second: conv(r[0]),
        minute: conv(r[1]),
        hour,
        day: conv(r[3]),
        month: conv(r[4]),
        year: 2000 + conv(r[5]),
    }
}
