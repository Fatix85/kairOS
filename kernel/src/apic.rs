//! Local APIC: the interrupt controller inside the processor. A second way
//! to get a clock, and interrupts at all, on computers where the parts the
//! IBM PC had for that are switched off or missing.
//!
//! The kernel starts with the old parts (timer 8253, controller 8259). On
//! newer computers the firmware may have stopped the timer to save power,
//! or left the path from the 8259 to the processor closed. `secure_clock`
//! watches whether the clock really ticks and, if not, tries in this order:
//!
//!   1. open the path from the 8259 through the local APIC ("virtual wire");
//!   2. use the timer of the local APIC instead of the 8253;
//!   3. with no 8259 either: take the keyboard, mouse and serial port
//!      interrupts from the I/O APIC.

use crate::port::io_wait;
use crate::util::Racy;
use crate::{cpu, interrupts, paging, rtc, timer};
use core::ptr::{read_volatile, write_volatile};

/// Vector of the local APIC timer; the 48 below belong to exceptions and
/// the 8259's lines.
pub const TIMER_VECTOR: u32 = 48;
const SPURIOUS_VECTOR: u32 = 0xFF;

const APIC_BASE_MSR: u32 = 0x1B;
const ENABLED: u32 = 1 << 11;
const X2APIC: u32 = 1 << 10;

// Registers, by their offset in the memory-mapped form.
const ID: u32 = 0x020;
const TASK_PRIORITY: u32 = 0x080;
const EOI: u32 = 0x0B0;
const SPURIOUS: u32 = 0x0F0;
const IN_SERVICE: u32 = 0x100;
const LVT_TIMER: u32 = 0x320;
const LVT_THERMAL: u32 = 0x330;
const LVT_PERFORMANCE: u32 = 0x340;
const LVT_LINT0: u32 = 0x350;
const LVT_LINT1: u32 = 0x360;
const TIMER_INITIAL: u32 = 0x380;
const TIMER_CURRENT: u32 = 0x390;
const TIMER_DIVIDE: u32 = 0x3E0;

const MASKED: u32 = 1 << 16;
const PERIODIC: u32 = 1 << 17;
const DELIVER_NMI: u32 = 0x400;
const DELIVER_EXTINT: u32 = 0x700;

const IO_APIC: u64 = 0xFEC0_0000;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Clock {
    /// The 8253, as in every PC since 1981.
    Pit,
    /// The 8253 again, but only after the path to the processor was opened.
    PitThroughApic,
    /// The local APIC's own timer, with its counting rate in Hz.
    Local(u32),
    /// Nothing ticks.
    Dead,
}

struct Apic {
    /// Address of the registers; unused in x2APIC mode, where they are
    /// reached as processor registers (MSRs).
    registers: u32,
    x2: bool,
    clock: Clock,
}

static APIC: Racy<Apic> = Racy::new(Apic { registers: 0, x2: false, clock: Clock::Pit });

pub fn clock() -> Clock {
    APIC.get().clock
}

fn read(register: u32) -> u32 {
    let apic = APIC.get();
    unsafe {
        if apic.x2 {
            cpu::read_msr(0x800 + (register >> 4)).0
        } else {
            read_volatile((apic.registers + register) as *const u32)
        }
    }
}

fn write(register: u32, value: u32) {
    let apic = APIC.get();
    unsafe {
        if apic.x2 {
            cpu::write_msr(0x800 + (register >> 4), value, 0)
        } else {
            write_volatile((apic.registers + register) as *mut u32, value)
        }
    }
}

/// Tell the local APIC that the current interrupt has been dealt with.
pub fn end_of_interrupt() {
    write(EOI, 0);
}

/// Does the clock advance? Gives up after a time that is long compared
/// with one tick (10 ms), measured without any clock.
fn ticking() -> bool {
    let start = timer::ticks();
    let advanced = || timer::ticks().wrapping_sub(start) >= 2;
    if cpu::info().has_tsc() {
        // 60 ms at 5 GHz, longer on slower processors - but there the loop
        // ends early if the clock works.
        let from = cpu::cycles();
        while cpu::cycles().wrapping_sub(from) < 300_000_000 {
            if advanced() {
                return true;
            }
            core::hint::spin_loop();
        }
    } else {
        // An access to an unused port takes about a microsecond (much less
        // in emulators).
        for _ in 0..3_000_000 {
            if advanced() {
                return true;
            }
            io_wait();
        }
    }
    advanced()
}

/// Switch the local APIC on and connect the 8259 to the processor.
fn enable() -> bool {
    if !cpu::info().has_apic() || !cpu::info().has_pae() {
        return false;
    }
    let (low, high) = unsafe { cpu::read_msr(APIC_BASE_MSR) };
    let apic = APIC.get();
    apic.x2 = low & ENABLED != 0 && low & X2APIC != 0;
    if !apic.x2 {
        let base = (high as u64 & 0xF_FFFF) << 32 | (low & 0xFFFF_F000) as u64;
        let Some(registers) = paging::map_device(base, 4096) else {
            return false;
        };
        apic.registers = registers;
        unsafe { cpu::write_msr(APIC_BASE_MSR, low | ENABLED, high) };
    }
    crate::util::without_interrupts(|| {
        for source in [LVT_TIMER, LVT_THERMAL, LVT_PERFORMANCE] {
            write(source, MASKED | SPURIOUS_VECTOR);
        }
        write(TASK_PRIORITY, 0);
        write(SPURIOUS, 0x100 | SPURIOUS_VECTOR);
        write(LVT_LINT0, DELIVER_EXTINT);
        write(LVT_LINT1, DELIVER_NMI);
        // Interrupts the firmware left unfinished would hold back ours.
        for _ in 0..32 {
            if (0..8).all(|i| read(IN_SERVICE + i * 0x10) == 0) {
                break;
            }
            end_of_interrupt();
        }
    });
    true
}

/// How fast the local APIC's timer counts, in Hz after division by 16.
fn timer_rate() -> Option<u32> {
    write(TIMER_DIVIDE, 0x3);
    if let Some(hz) = cpu::crystal_hz() {
        return Some(hz / 16);
    }
    // Otherwise count through one second of the battery-backed clock.
    let next_second = || {
        let now = rtc::second();
        (0..20_000_000).any(|_| rtc::second() != now)
    };
    if !next_second() {
        return None;
    }
    write(TIMER_INITIAL, u32::MAX);
    let passed = next_second();
    let counted = u32::MAX - read(TIMER_CURRENT);
    write(TIMER_INITIAL, 0);
    (passed && counted > 10_000).then_some(counted)
}

/// Take the lines of the keyboard, serial port and mouse from the I/O
/// APIC. They keep the vectors they have with the 8259.
fn use_io_apic() -> bool {
    let Some(base) = paging::map_device(IO_APIC, 4096) else {
        return false;
    };
    let select = |register: u32| unsafe { write_volatile(base as *mut u32, register) };
    let get = |register: u32| {
        select(register);
        unsafe { read_volatile((base + 0x10) as *const u32) }
    };
    let put = |register: u32, value: u32| {
        select(register);
        unsafe { write_volatile((base + 0x10) as *mut u32, value) };
    };
    let lines = (get(1) >> 16 & 0xFF) + 1;
    if !(16..=240).contains(&lines) {
        return false;
    }
    let this_processor = if APIC.get().x2 { read(ID) << 24 } else { read(ID) & 0xFF00_0000 };
    for line in 0..lines {
        let wanted = matches!(line, 1 | 4 | 12);
        put(0x10 + line * 2, MASKED);
        put(0x11 + line * 2, this_processor);
        if wanted {
            put(0x10 + line * 2, 32 + line);
        }
    }
    true
}

/// Make sure something ticks; see the top of this file. Needs interrupts
/// on and paging set up.
pub fn secure_clock() -> Clock {
    let clock = find_clock();
    APIC.get().clock = clock;
    clock
}

fn find_clock() -> Clock {
    if ticking() {
        return Clock::Pit;
    }
    if !enable() {
        return Clock::Dead;
    }
    let old_controller = interrupts::pic_present();
    if old_controller && ticking() {
        return Clock::PitThroughApic;
    }
    let Some(rate) = timer_rate() else {
        return Clock::Dead;
    };
    interrupts::stop_old_clock();
    if !old_controller && use_io_apic() {
        interrupts::leave_pic();
    }
    write(LVT_TIMER, PERIODIC | TIMER_VECTOR);
    write(TIMER_INITIAL, (rate / timer::HZ).max(1));
    if ticking() {
        Clock::Local(rate)
    } else {
        Clock::Dead
    }
}
