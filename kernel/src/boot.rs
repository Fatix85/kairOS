//! Kernel entry point and the data handed over by the boot loader.

use crate::util::Racy;
use core::arch::global_asm;

// The boot loader jumps here in 32-bit protected mode with
//   EAX = signature "KROS", EBX = address of the BootInfo structure.
// We set up our own stack, clear .bss and call kmain().
global_asm!(
    r#"
.section .text.boot, "ax"
.global _start
_start:
    jmp 2f
    // A note for boot loaders that must know how much memory the kernel
    // occupies once running (the file is shorter): a mark and the end.
    .balign 4
    .long 0x444E454B
    .long __kernel_end
2:
    cli
    cld
    mov edx, eax
    mov esi, ebx
    mov edi, offset __bss_start
    mov ecx, offset __bss_end
    sub ecx, edi
    xor eax, eax
    rep stosb
    mov esp, offset __stack_top
    xor ebp, ebp
    push esi
    push edx
    call kmain
1:
    cli
    hlt
    jmp 1b
"#
);

pub const BOOT_MAGIC: u32 = 0x534F_524B; // "KROS"
pub const INFO_MAGIC: u32 = 0x3149_424B; // "KBI1"
/// The longer form, from the UEFI loader (uefi/src/main.rs).
pub const INFO2_MAGIC: u32 = 0x3249_424B; // "KBI2"
/// Length of the short form, which ends before `fb_addr_high`.
const INFO1_SIZE: usize = 64;

/// Filled in by the boot loader: boot stage 2 (boot/stage2.asm) writes
/// the fields up to `reserved`, the UEFI loader all of them.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct BootInfo {
    pub magic: u32,
    pub e820_addr: u32,
    pub e820_count: u32,
    pub font_addr: u32,
    pub fb_addr: u32,
    pub fb_pitch: u32,
    pub fb_width: u32,
    pub fb_height: u32,
    pub fb_bpp: u32,
    pub fb_rpos: u32,
    pub fb_gpos: u32,
    pub fb_bpos: u32,
    pub boot_drive: u32,
    pub kernel_size: u32,
    pub vbe_mode: u32,
    pub reserved: u32,
    /// Upper half of the framebuffer address (non-zero: above 4 GB).
    pub fb_addr_high: u32,
    /// A file system image the loader placed in memory, if any.
    pub ramdisk_addr: u32,
    pub ramdisk_size: u32,
    /// 0 = started by the BIOS, 1 = by UEFI.
    pub firmware: u32,
}

impl BootInfo {
    const fn empty() -> Self {
        Self {
            magic: 0,
            e820_addr: 0,
            e820_count: 0,
            font_addr: 0,
            fb_addr: 0,
            fb_pitch: 0,
            fb_width: 0,
            fb_height: 0,
            fb_bpp: 0,
            fb_rpos: 0,
            fb_gpos: 0,
            fb_bpos: 0,
            boot_drive: 0,
            kernel_size: 0,
            vbe_mode: 0,
            reserved: 0,
            fb_addr_high: 0,
            ramdisk_addr: 0,
            ramdisk_size: 0,
            firmware: 0,
        }
    }
}

static INFO: Racy<BootInfo> = Racy::new(BootInfo::empty());

/// Copy BootInfo into kernel memory (the original lives in low memory).
pub fn save_info(src: *const BootInfo) {
    let info = INFO.get();
    let length = match unsafe { core::ptr::read_unaligned(src as *const u32) } {
        INFO2_MAGIC => core::mem::size_of::<BootInfo>(),
        _ => INFO1_SIZE,
    };
    unsafe { core::ptr::copy_nonoverlapping(src as *const u8, info as *mut BootInfo as *mut u8, length) };
}

/// Was the computer started through UEFI (no BIOS services, no VGA text)?
pub fn uefi() -> bool {
    info().firmware == 1
}

pub fn info() -> &'static BootInfo {
    INFO.get()
}

extern "C" {
    static __kernel_start: u8;
    static __image_end: u8;
    static __kernel_end: u8;
    static __stack_guard: u8;
    static __stack_top: u8;
}

/// Kernel address range: (start, end of image, end including .bss).
pub fn kernel_range() -> (u32, u32, u32) {
    (
        &raw const __kernel_start as u32,
        &raw const __image_end as u32,
        &raw const __kernel_end as u32,
    )
}

/// Boot stack: (address of the guard page below it, top of the stack).
pub fn boot_stack() -> (u32, u32) {
    (&raw const __stack_guard as u32, &raw const __stack_top as u32)
}
