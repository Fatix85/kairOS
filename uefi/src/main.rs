//! KairOS boot loader for computers that start through UEFI.
//!
//! The firmware runs this program in 64-bit mode. It reads the kernel and
//! the system's files from the boot volume, asks the firmware for a
//! picture mode and the memory map, takes the computer over from the
//! firmware, switches the processor back to 32-bit protected mode and
//! jumps to the kernel - which receives the same hand-over structure it
//! gets from the BIOS boot loader, with a few more fields.
//!
//! No UEFI library is used: the handful of firmware structures needed are
//! described here, by their offsets in the UEFI specification.
#![no_std]
#![no_main]

use core::arch::global_asm;
use core::ffi::c_void;
use core::ptr::{null_mut, read_unaligned};

type Handle = *mut c_void;
type Status = usize;
const ERROR_BIT: usize = 1 << 63;

/// Where the kernel is linked to run. How far its memory reaches (the
/// file plus its own data) is written near the start of the file, after
/// the mark "KEND"; without the mark, 16 MB are kept clear.
const KERNEL_BASE: u64 = 0x0010_0000;
const KERNEL_END_MARK: u32 = 0x444E_454B;
const KERNEL_END_DEFAULT: u64 = 0x0100_0000;
/// The kernel reaches the first gigabyte directly; what it must read
/// (hand-over data, files) is placed below this.
const KERNEL_REACH: u64 = 0x3FFF_FFFF;
/// Picture modes larger than this do not fit the kernel's screen window.
const MAX_WIDTH: u32 = 3840;
const MAX_HEIGHT: u32 = 2400;

const BOOT_MAGIC: u32 = 0x534F_524B; // "KROS"
const INFO_MAGIC: u32 = 0x3249_424B; // "KBI2"
/// Memory map kind for areas this loader filled: not free, but readable.
const KIND_LOADER: u32 = 0x4B;

#[repr(C)]
struct Guid(u32, u16, u16, [u8; 8]);

const LOADED_IMAGE: Guid = Guid(0x5B1B31A1, 0x9562, 0x11D2, [0x8E, 0x3F, 0x00, 0xA0, 0xC9, 0x69, 0x72, 0x3B]);
const FILE_SYSTEM: Guid = Guid(0x964E5B22, 0x6459, 0x11D2, [0x8E, 0x39, 0x00, 0xA0, 0xC9, 0x69, 0x72, 0x3B]);
const GRAPHICS: Guid = Guid(0x9042A9DE, 0x23DC, 0x4A38, [0x96, 0xFB, 0x7A, 0xDE, 0xD0, 0x80, 0x51, 0x6A]);

/// The hand-over structure; must match kernel/src/boot.rs.
#[repr(C)]
struct BootInfo {
    magic: u32,
    e820_addr: u32,
    e820_count: u32,
    font_addr: u32,
    fb_addr: u32,
    fb_pitch: u32,
    fb_width: u32,
    fb_height: u32,
    fb_bpp: u32,
    fb_rpos: u32,
    fb_gpos: u32,
    fb_bpos: u32,
    boot_drive: u32,
    kernel_size: u32,
    vbe_mode: u32,
    reserved: u32,
    fb_addr_high: u32,
    ramdisk_addr: u32,
    ramdisk_size: u32,
    firmware: u32,
}

#[repr(C, packed)]
struct E820Entry {
    base: u64,
    length: u64,
    kind: u32,
    attributes: u32,
}

/// Read a pointer-sized field of a firmware table.
unsafe fn field(table: *const c_void, offset: usize) -> *mut c_void {
    read_unaligned((table as *const u8).add(offset) as *const *mut c_void)
}

/// A function of a firmware table, by its offset.
macro_rules! call {
    ($table:expr, $offset:expr, fn($($arg:ty),*) $(-> $ret:ty)?, $($value:expr),*) => {{
        let function: extern "efiapi" fn($($arg),*) $(-> $ret)? = core::mem::transmute(field($table as *const c_void, $offset));
        function($($value),*)
    }};
}

struct Firmware {
    image: Handle,
    boot: *mut c_void,
    console: *mut c_void,
}

impl Firmware {
    fn print(&self, text: &str) {
        let mut buffer = [0u16; 128];
        let mut used = 0;
        for byte in text.bytes() {
            if used + 3 >= buffer.len() {
                break;
            }
            if byte == b'\n' {
                buffer[used] = b'\r' as u16;
                used += 1;
            }
            buffer[used] = byte as u16;
            used += 1;
        }
        unsafe { call!(self.console, 8, fn(*mut c_void, *const u16) -> Status, self.console, buffer.as_ptr()) };
    }

    fn number(&self, mut value: u64) {
        let mut digits = [0u8; 20];
        let mut at = digits.len();
        loop {
            at -= 1;
            digits[at] = b'0' + (value % 10) as u8;
            value /= 10;
            if value == 0 {
                break;
            }
        }
        self.print(core::str::from_utf8(&digits[at..]).unwrap_or("?"));
    }

    /// Stop with a message; the firmware stays in charge.
    fn fail(&self, why: &str) -> ! {
        self.print("\nKairOS cannot start: ");
        self.print(why);
        self.print("\n");
        loop {
            unsafe { call!(self.boot, 248, fn(usize) -> Status, 5_000_000) };
        }
    }

    fn protocol(&self, handle: Handle, guid: &Guid) -> Option<*mut c_void> {
        let mut interface = null_mut();
        let status = unsafe {
            call!(self.boot, 152, fn(Handle, *const Guid, *mut *mut c_void) -> Status, handle, guid, &mut interface)
        };
        (status & ERROR_BIT == 0 && !interface.is_null()).then_some(interface)
    }

    fn locate(&self, guid: &Guid) -> Option<*mut c_void> {
        let mut interface = null_mut();
        let status = unsafe {
            call!(self.boot, 320, fn(*const Guid, *mut c_void, *mut *mut c_void) -> Status, guid, null_mut(), &mut interface)
        };
        (status & ERROR_BIT == 0 && !interface.is_null()).then_some(interface)
    }

    /// Whole pages of memory that stay ours after the firmware is gone,
    /// placed below `limit`.
    fn pages(&self, bytes: u64, limit: u64) -> Option<u64> {
        self.pages_for(2, bytes, limit)
    }

    /// The same for a given kind: 1 = code of a loader, 2 = its data (which
    /// strict firmware does not allow to run).
    fn pages_for(&self, kind: u32, bytes: u64, limit: u64) -> Option<u64> {
        let mut address = limit;
        let count = bytes.div_ceil(4096).max(1) as usize;
        // 1 = anywhere below the given address.
        let status = unsafe {
            call!(self.boot, 40, fn(u32, u32, usize, *mut u64) -> Status, 1, kind, count, &mut address)
        };
        (status & ERROR_BIT == 0).then_some(address)
    }

    /// Read a whole file of the boot volume into fresh pages below `limit`.
    fn load(&self, volume: *mut c_void, name: &[u16], limit: u64) -> Option<(u64, u64)> {
        let mut file = null_mut();
        let status = unsafe {
            call!(volume, 8, fn(*mut c_void, *mut *mut c_void, *const u16, u64, u64) -> Status, volume, &mut file, name.as_ptr(), 1, 0)
        };
        if status & ERROR_BIT != 0 {
            return None;
        }
        // Size: move to the end and ask where that is.
        let mut size = 0u64;
        unsafe {
            call!(file, 56, fn(*mut c_void, u64) -> Status, file, u64::MAX);
            call!(file, 48, fn(*mut c_void, *mut u64) -> Status, file, &mut size);
            call!(file, 56, fn(*mut c_void, u64) -> Status, file, 0);
        }
        let address = self.pages(size, limit)?;
        let mut done = 0u64;
        while done < size {
            let mut count = (size - done).min(1 << 20) as usize;
            let status = unsafe {
                call!(file, 32, fn(*mut c_void, *mut usize, *mut u8) -> Status, file, &mut count, (address + done) as *mut u8)
            };
            if status & ERROR_BIT != 0 || count == 0 {
                return None;
            }
            done += count as u64;
        }
        unsafe { call!(file, 16, fn(*mut c_void) -> Status, file) };
        Some((address, size))
    }
}

/// "\KAIROS\NAME" as the firmware wants it: 16-bit characters, zero at the end.
const fn path<const N: usize>(text: &[u8]) -> [u16; N] {
    let mut out = [0u16; N];
    let mut i = 0;
    while i < text.len() {
        out[i] = text[i] as u16;
        i += 1;
    }
    out
}

struct Picture {
    address: u64,
    width: u32,
    height: u32,
    pitch: u32,
    shifts: (u32, u32, u32),
}

/// Choose a picture mode: the largest the kernel can show, or failing
/// that, the one the firmware is already using.
unsafe fn picture(firmware: &Firmware) -> Option<Picture> {
    let graphics = firmware.locate(&GRAPHICS)?;
    let mode = field(graphics, 24);
    let count = read_unaligned(mode as *const u32);
    let current = read_unaligned((mode as *const u32).add(1));
    let (mut best, mut best_area) = (current, 0u64);
    for number in 0..count {
        let (mut size, mut info) = (0usize, null_mut::<u32>());
        let status = call!(graphics, 0, fn(*mut c_void, u32, *mut usize, *mut *mut u32) -> Status, graphics, number, &mut size, &mut info);
        if status & ERROR_BIT != 0 || info.is_null() {
            continue;
        }
        let (width, height, format) = (*info.add(1), *info.add(2), *info.add(3));
        let area = width as u64 * height as u64;
        // The shape of a real screen, 5:4 to 12:5; some firmware also lists
        // square and other odd modes.
        let shaped = width * 4 >= height * 5 && width * 5 <= height * 12;
        if format <= 2 && shaped && width <= MAX_WIDTH && height <= MAX_HEIGHT && area > best_area {
            (best, best_area) = (number, area);
        }
    }
    if best != current {
        call!(graphics, 8, fn(*mut c_void, u32) -> Status, graphics, best);
    }
    let mode = field(graphics, 24);
    let info = field(mode, 8) as *const u32;
    let (width, height, format, per_line) = (*info.add(1), *info.add(2), *info.add(3), *info.add(8));
    let shifts = match format {
        0 => (0, 8, 16),  // red in the lowest byte
        1 => (16, 8, 0),  // blue in the lowest byte
        2 => ((*info.add(4)).trailing_zeros(), (*info.add(5)).trailing_zeros(), (*info.add(6)).trailing_zeros()),
        _ => return None, // no memory to draw into
    };
    let address = read_unaligned((mode as *const u8).add(24) as *const u64);
    // For tests only: pretend the screen's memory lies above 4 GB, which no
    // emulated graphics card offers. The tester reads the picture from there.
    #[cfg(feature = "high-screen")]
    let address = {
        let _ = address;
        // 2 = at exactly this address; 2 = loader data. Needs 6 GB of memory.
        let mut high = 0x1_8000_0000u64;
        let count = (per_line as usize * 4 * height as usize).div_ceil(4096);
        let status = call!(firmware.boot, 40, fn(u32, u32, usize, *mut u64) -> Status, 2, 2, count, &mut high);
        if status & ERROR_BIT != 0 {
            return None;
        }
        firmware.print("  screen moved to page ");
        firmware.number(high >> 12);
        firmware.print("\n");
        high
    };
    Some(Picture { address, width, height, pitch: per_line * 4, shifts })
}

// Leaving 64-bit mode. Runs from a page of its own in low memory:
//   rdi = kernel entry, rsi = address of the hand-over structure.
// The table register below is completed by the Rust code before the jump.
global_asm!(
    r#"
.section .text
.global trampoline_start, trampoline_table_address, trampoline_table, trampoline_end
trampoline_start:
    cli
    mov rax, cr4
    btr rax, 23                 // shadow stacks off: the far return below
    btr rax, 17                 // is not one they would accept; no PCIDs
    mov cr4, rax
    lgdt [rip + trampoline_register]
    lea rax, [rip + 2f]
    push 0x08
    push rax
    .byte 0x48, 0xCB            // far return into the 32-bit code segment
.code32
2:
    mov ax, 0x10
    mov ds, ax
    mov es, ax
    mov ss, ax
    mov fs, ax
    mov gs, ax
    mov eax, cr0
    and eax, 0x7FFFFFFF         // paging off: this ends long mode
    mov cr0, eax
    mov ecx, 0xC0000080
    rdmsr
    and eax, 0xFFFFFEFF         // and it stays off
    wrmsr
    xor eax, eax                // the kernel chooses its own extensions
    mov cr4, eax
    mov eax, 0x534F524B
    mov ebx, esi
    jmp edi
.code64
.balign 8
trampoline_register:
    .word 23
trampoline_table_address:
    .quad 0
.balign 8
trampoline_table:
    .quad 0
    .quad 0x00CF9A000000FFFF    // 32-bit code, all of memory
    .quad 0x00CF92000000FFFF    // data, all of memory
trampoline_end:
"#
);

extern "C" {
    static trampoline_start: u8;
    static trampoline_table_address: u8;
    static trampoline_table: u8;
    static trampoline_end: u8;
}

fn overlaps(area_end: u64, start: u64, bytes: u64) -> bool {
    start < area_end && start + bytes > KERNEL_BASE
}

#[no_mangle]
pub extern "efiapi" fn efi_main(image: Handle, system: *mut c_void) -> Status {
    unsafe { start(image, system) }
}

unsafe fn start(image: Handle, system: *mut c_void) -> ! {
    let firmware = Firmware { image, boot: field(system, 96), console: field(system, 64) };
    firmware.print("KairOS boot loader (UEFI)\n");

    // The volume this program was started from.
    let Some(loaded) = firmware.protocol(firmware.image, &LOADED_IMAGE) else {
        firmware.fail("the firmware does not say where the loader came from.")
    };
    let (image_base, image_size) = (field(loaded, 64) as u64, read_unaligned((loaded as *const u8).add(72) as *const u64));
    let Some(files) = firmware.protocol(field(loaded, 24), &FILE_SYSTEM) else {
        firmware.fail("the boot volume cannot be read.")
    };
    let mut volume = null_mut();
    call!(files, 8, fn(*mut c_void, *mut *mut c_void) -> Status, files, &mut volume);
    if volume.is_null() {
        firmware.fail("the boot volume cannot be opened.")
    }

    const KERNEL: [u16; 20] = path(b"\\KAIROS\\KERNEL.BIN");
    const SYSTEM: [u16; 20] = path(b"\\KAIROS\\SYSTEM.KFS");
    let Some((staged, kernel_size)) = firmware.load(volume, &KERNEL, 0xFFFF_FFFF) else {
        firmware.fail("\\KAIROS\\KERNEL.BIN is missing or unreadable.")
    };
    firmware.print("  kernel: ");
    firmware.number(kernel_size / 1024);
    firmware.print(" KB\n");
    // The files are optional: without them the system starts with its
    // built-in programs only.
    let ramdisk = firmware.load(volume, &SYSTEM, KERNEL_REACH);
    if let Some((_, size)) = ramdisk {
        firmware.print("  files:  ");
        firmware.number(size / 1024);
        firmware.print(" KB, kept in memory\n");
    }

    let screen = picture(&firmware);
    if let Some(screen) = &screen {
        firmware.print("  screen: ");
        firmware.number(screen.width as u64);
        firmware.print(" x ");
        firmware.number(screen.height as u64);
        firmware.print("\n");
    }

    // Memory for what outlives the firmware: hand-over data with the
    // converted memory map, the firmware's own map, and the trampoline.
    const MAP_BYTES: u64 = 64 * 1024;
    let (Some(handover), Some(map), Some(low)) =
        (firmware.pages(MAP_BYTES, KERNEL_REACH), firmware.pages(MAP_BYTES, 0xFFFF_FFFF), firmware.pages_for(1, 4096, 0xFFFF_FFFF))
    else {
        firmware.fail("not enough memory below 4 GB.")
    };

    let words = staged as *const u32;
    let area_end = match (kernel_size >= 12, read_unaligned(words.add(1))) {
        (true, KERNEL_END_MARK) => (read_unaligned(words.add(2)) as u64).next_multiple_of(4096),
        _ => KERNEL_END_DEFAULT,
    };
    if area_end < KERNEL_BASE + kernel_size {
        firmware.fail("the kernel file is damaged.")
    }

    // Nothing of ours may sit where the kernel is about to be copied.
    let ours = [
        (image_base, image_size),
        (staged, kernel_size),
        (handover, MAP_BYTES),
        (map, MAP_BYTES),
        (low, 4096),
        ramdisk.unwrap_or((u64::MAX - 1, 1)),
    ];
    if ours.iter().any(|&(start, bytes)| overlaps(area_end, start, bytes)) {
        firmware.fail("the firmware placed the loader where the kernel must go.")
    }

    // Take over. The map must be the latest one, so asking for it and
    // leaving are tried together until they agree.
    let (mut map_size, mut key, mut step, mut version);
    let mut tries = 0;
    loop {
        (map_size, key, step, version) = (MAP_BYTES as usize, 0usize, 0usize, 0u32);
        let status = call!(firmware.boot, 56, fn(*mut usize, *mut u8, *mut usize, *mut usize, *mut u32) -> Status,
            &mut map_size, map as *mut u8, &mut key, &mut step, &mut version);
        if status & ERROR_BIT != 0 || step < 40 {
            firmware.fail("the firmware's memory map cannot be read.")
        }
        // Is the kernel's area ordinary memory? (Checked while a message is still possible.)
        if tries == 0 {
            let mut at = 0;
            while at + step <= map_size {
                let entry = (map as *const u8).add(at);
                let kind = read_unaligned(entry as *const u32);
                let start = read_unaligned(entry.add(8) as *const u64);
                let bytes = read_unaligned(entry.add(24) as *const u64) * 4096;
                // 1-4: loader and boot-time memory, 7: free memory.
                if !matches!(kind, 1..=4 | 7) && overlaps(area_end, start, bytes) {
                    firmware.fail("the memory the kernel needs, from 1 MB up, is in use by the firmware.")
                }
                at += step;
            }
            firmware.print("Starting the kernel.\n");
        }
        let status = call!(firmware.boot, 232, fn(Handle, usize) -> Status, firmware.image, key);
        if status & ERROR_BIT == 0 {
            break;
        }
        tries += 1;
        if tries > 4 {
            firmware.fail("the firmware would not hand over the computer.")
        }
    }
    // From here on the firmware is gone: no messages, no allocations.

    // The memory map in the form the kernel knows, neighbours merged.
    let info = handover as *mut BootInfo;
    let entries = (handover + 4096) as *mut E820Entry;
    let max_entries = (MAP_BYTES as usize - 4096) / core::mem::size_of::<E820Entry>();
    let mut count = 0usize;
    let mut at = 0;
    while at + step <= map_size {
        let entry = (map as *const u8).add(at);
        at += step;
        let start = read_unaligned(entry.add(8) as *const u64);
        let bytes = read_unaligned(entry.add(24) as *const u64) * 4096;
        let kind = match read_unaligned(entry as *const u32) {
            3 | 4 | 7 => 1,       // free now that the firmware is gone
            1 | 2 => KIND_LOADER, // this loader and what it loaded
            9 => 3,               // ACPI tables
            10 => 4,              // ACPI storage
            _ => 2,
        };
        if count > 0 {
            let previous = &mut *entries.add(count - 1);
            let (base, length, previous_kind) = (previous.base, previous.length, previous.kind);
            if previous_kind == kind && base + length == start {
                previous.length = length + bytes;
                continue;
            }
        }
        if count < max_entries {
            entries.add(count).write(E820Entry { base: start, length: bytes, kind, attributes: 0 });
            count += 1;
        }
    }

    core::ptr::copy_nonoverlapping(staged as *const u8, KERNEL_BASE as *mut u8, kernel_size as usize);

    let (fb, fb_high, width, height, pitch, shifts) = match &screen {
        Some(s) => (s.address as u32, (s.address >> 32) as u32, s.width, s.height, s.pitch, s.shifts),
        None => (0, 0, 0, 0, 0, (0, 0, 0)),
    };
    info.write(BootInfo {
        magic: INFO_MAGIC,
        e820_addr: entries as u32,
        e820_count: count as u32,
        font_addr: 0,
        fb_addr: fb,
        fb_pitch: pitch,
        fb_width: width,
        fb_height: height,
        fb_bpp: if width != 0 { 32 } else { 0 },
        fb_rpos: shifts.0,
        fb_gpos: shifts.1,
        fb_bpos: shifts.2,
        boot_drive: 0,
        kernel_size: kernel_size as u32,
        vbe_mode: 0,
        reserved: 0,
        fb_addr_high: fb_high,
        ramdisk_addr: ramdisk.map_or(0, |(address, _)| address as u32),
        ramdisk_size: ramdisk.map_or(0, |(_, size)| size as u32),
        firmware: 1,
    });

    // Copy the trampoline to its low page, point its table register at
    // the copy of the table, and go.
    let blob = &raw const trampoline_start;
    let length = (&raw const trampoline_end).offset_from(blob) as usize;
    core::ptr::copy_nonoverlapping(blob, low as *mut u8, length);
    let table_offset = (&raw const trampoline_table).offset_from(blob) as u64;
    let register_offset = (&raw const trampoline_table_address).offset_from(blob) as usize;
    ((low as usize + register_offset) as *mut u64).write_unaligned(low + table_offset);
    let leave: extern "sysv64" fn(u64, u64) -> ! = core::mem::transmute(low as *const u8);
    let _ = BOOT_MAGIC;
    leave(KERNEL_BASE, handover)
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {
        core::hint::spin_loop();
    }
}
