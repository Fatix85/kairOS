//! KairOS kernel.
//!
//! Boots from its own loader, sets up memory protection and preemptive
//! multitasking, and runs user programs in ring 3.

#![no_std]
#![no_main]

extern crate alloc;

#[macro_use]
mod lang;

mod apic;
mod ata;
mod audio;
mod bochs;
mod boot;
mod console;
mod cpu;
mod crypto;
mod font;
mod font_extra;
mod fs;
mod gfx;
mod heap;
mod input;
mod interrupts;
mod keyboard;
mod memory;
mod mouse;
mod net;
mod netcmd;
mod paging;
mod pci;
mod port;
mod power;
mod process;
mod programs;
mod rtc;
mod sched;
mod serial;
mod shell;
mod status;
mod syscall;
mod timer;
mod tls;
mod tools;
mod usb;
mod util;
mod uwin;
mod wm;

use boot::BootInfo;
use console::{AMBER, DIM, GREEN, RED};
use core::panic::PanicInfo;

pub const VERSION: &str = "0.13";
pub const CODENAME: &str = "Frania";

/// Boot log line: "[ ok ] description".
macro_rules! boot_ok {
    ($($arg:tt)*) => {{
        kprint!("  [ ");
        kcolor!(GREEN, "ok");
        kprint!(" ]  ");
        kprintln!($($arg)*);
    }};
}

macro_rules! boot_warn {
    ($($arg:tt)*) => {{
        kprint!("  [ ");
        kcolor!(RED, "!!");
        kprint!(" ]  ");
        kprintln!($($arg)*);
    }};
}

fn plural(count: usize) -> &'static str {
    if count == 1 { "" } else { "s" }
}

/// The name in letters eight times the font size: every font pixel becomes
/// half a character cell (half-block glyphs).
fn banner() {
    const TEXT: &[u8] = b"KairOS";
    console::set_fg(AMBER);
    for pair in 0..6 {
        kprint!("\n   ");
        for &ch in TEXT {
            let bitmap = font::glyph(ch as u16);
            let (top, bottom) = (bitmap[2 + pair * 2], bitmap[3 + pair * 2]);
            for bit in 0..8 {
                let mask = 0x80 >> bit;
                let glyph = match (top & mask != 0, bottom & mask != 0) {
                    (true, true) => 0xDB,
                    (true, false) => 0xDF,
                    (false, true) => 0xDC,
                    (false, false) => b' ' as u16,
                };
                console::put_glyph(glyph);
            }
        }
    }
    console::set_fg(console::FG);
    kprintln!();
    kprintln!();
    kcolor!(AMBER, "   KairOS {} \"{}\"", VERSION, CODENAME);
    kcolor!(DIM, "  -  x86, 32-bit\n\n");
}

#[no_mangle]
pub extern "C" fn kmain(magic: u32, info_ptr: *const BootInfo) -> ! {
    serial::init();

    let valid = magic == boot::BOOT_MAGIC
        && !info_ptr.is_null()
        && matches!(unsafe { core::ptr::read_unaligned(info_ptr as *const u32) }, boot::INFO_MAGIC | boot::INFO2_MAGIC);
    if !valid {
        serial::write_str("KairOS: kernel started by an unknown boot loader - halted.\n");
        util::halt_forever();
    }
    boot::save_info(info_ptr);
    let info = boot::info();

    font::init(info.font_addr as *const u8);
    console::init(info);
    status::init();
    banner();

    if boot::uefi() {
        boot_ok!("Boot loader: UEFI, kernel image {} KB", info.kernel_size / 1024);
    } else {
        boot_ok!("Boot loader: drive {:#04x}, kernel image {} KB", info.boot_drive, info.kernel_size / 1024);
    }

    interrupts::init();
    timer::init();
    keyboard::init();
    util::sti();
    boot_ok!("Interrupts: GDT, IDT, PIC; clock at {} Hz", timer::HZ);

    cpu::init();
    let cpu = cpu::info();
    if !cpu.has_cpuid {
        boot_warn!("Processor: no CPUID (older than a Pentium?)");
    } else if cpu.brand().is_empty() {
        boot_ok!("Processor: {} (family {}, model {})", cpu.vendor(), cpu.family, cpu.model);
    } else {
        boot_ok!("Processor: {}", cpu.brand());
    }

    memory::init();
    let mem = memory::stats();
    boot_ok!("Memory: {} MB, {} free 4 KB frames", mem.usable_kb / 1024, mem.free_frames);
    if !mem.kernel_in_ram {
        boot_warn!("The kernel lies outside the memory the BIOS reports as usable");
    }

    heap::init();
    paging::init();
    interrupts::set_fault_address_space(paging::kernel_dir());
    boot_ok!(
        "Paging: on, {} pages, kernel heap {} KB",
        if paging::pae() { "extended (PAE), 2 MB kernel" } else if cpu.has_pse() { "4 MB kernel" } else { "4 KB" },
        heap::HEAP_SIZE / 1024
    );
    match apic::secure_clock() {
        apic::Clock::Pit => {}
        apic::Clock::PitThroughApic => boot_ok!("Clock: old timer, connected through the local APIC"),
        apic::Clock::Local(_) => boot_ok!("Clock: the old timer is off; using the processor's own"),
        apic::Clock::Dead => boot_warn!("Clock: nothing ticks - the system will hang when it has to wait"),
    }

    sched::init("shell");
    sched::spawn_kernel("statusbar", status::thread, 0);
    boot_ok!("Scheduler: preemptive, {} ms time slice", 2 * 1000 / timer::HZ);

    let mut video = util::FmtBuf::<96>::new();
    let _ = console::describe(&mut video);
    boot_ok!("Video: {}", video.as_str());
    boot_ok!("Keyboard: PS/2");
    if serial::present() {
        serial::enable_rx_interrupt();
        boot_ok!("Serial port COM1: 115200 baud");
    }
    match net::init() {
        Some(card) => {
            let m = net::mac();
            boot_ok!("Network: {}, {:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}", card, m[0], m[1], m[2], m[3], m[4], m[5]);
        }
        None => {}
    }
    let found = usb::init();
    if found.controllers > 0 {
        boot_ok!("USB: {} controller{}, {} ports, {} device{}", found.controllers, plural(found.controllers), found.ports, found.devices, plural(found.devices));
    }
    if found.failed > 0 {
        boot_warn!("USB: {} controller{} did not start", found.failed, plural(found.failed));
    }
    match net::status() {
        Some(status) if found.devices > 0 && status.card.starts_with("USB") => boot_ok!("Network: {}", status.card),
        Some(_) => {}
        None => boot_warn!("Network: no supported card found (a telephone sharing its connection over USB works too)"),
    }
    match fs::mount().and_then(|()| fs::usage()) {
        Ok(usage) => {
            if fs::in_memory() {
                boot_ok!("Disk: KFS in memory, {} MB free of {} MB; changes are lost at power-off", usage.free_kb / 1024, usage.total_kb / 1024);
            } else {
                boot_ok!("Disk: KFS {}, {} MB free of {} MB", fs::place(), usage.free_kb / 1024, usage.total_kb / 1024);
            }
            // Saved keyboard layer, if any.
            if let Ok(saved) = fs::read("/etc/keys") {
                let name = core::str::from_utf8(&saved).unwrap_or("").trim();
                if let Some(layout) = keyboard::Layout::ALL.into_iter().find(|l| l.name() == name) {
                    keyboard::set_layout(layout);
                }
            }
        }
        Err(fs::Error::NoDisk) => boot_warn!("Disk: none found; files are unavailable, built-in programs work"),
        Err(error) => boot_warn!("Disk: {}", error.text()),
    }
    crypto::random::init();
    match audio::init() {
        Ok(card) => {
            let outputs = audio::status().map_or(0, |s| s.outputs.len());
            boot_ok!("Sound: {}, {} output{}", card, outputs, if outputs == 1 { "" } else { "s" });
        }
        Err(reason) => boot_warn!("Sound: {}", reason.text()),
    }
    boot_ok!("Programs: {} built in, running in ring 3", programs::PROGRAMS.len());

    // With a graphics mode and enough memory, move on to the desktop; the
    // console continues inside its terminal window.
    bochs::choose_size();
    programs::refresh();
    lang::load();
    if wm::start() {
        banner();
        if !mouse::present() {
            boot_warn!("{}", tr!("No mouse found. F12 turns the arrow keys into a pointer." | "Nie znaleziono myszy. F12 zamienia strzałki we wskaźnik."));
        }
    } else {
        kprintln!();
    }
    kprintln!("  Type \"help\" for a list of commands." | "  Lista poleceń: \"help\".");
    kprintln!();

    shell::run()
}

#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    util::cli();
    serial::write_str("\n");
    console::panic_screen();
    kprintln!("  KairOS - kernel panic");
    kprintln!();
    kprintln!("  reason: {}", info.message());
    if let Some(location) = info.location() {
        if !location.file().is_empty() && location.line() != 0 {
            kprintln!("  location: {}:{}", location.file(), location.line());
        }
    }
    kprintln!();
    kprintln!("  System halted. Power the computer off and on again.");
    util::halt_forever()
}
