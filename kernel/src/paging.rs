//! Virtual memory: 32-bit paging with 4 KB pages.
//!
//! Address space layout (identical kernel part in every address space):
//!
//!   0x0000_0000 .. DIRECT_LIMIT   physical memory mapped one-to-one,
//!                                 kernel only; page 0 is left unmapped
//!   0x4000_0000 .. 0xC000_0000    user programs
//!   0xF000_0000 .. 0xF100_0000    device window: framebuffer
//!   0xF400_0000 .. 0xF440_0000    device window: registers of PCI devices
//!   0xF800_0000 .. 0xF840_0000    kernel thread stacks, each with an
//!                                 unmapped guard page below it
//!
//! Page tables are reached through the one-to-one mapping, so a physical
//! frame address can be used directly as a pointer.

use crate::memory::{self, DIRECT_LIMIT, FRAME_SIZE};
use crate::util::{self, Racy};
use crate::{boot, console, cpu};
use core::arch::asm;
use core::sync::atomic::{AtomicU32, Ordering};

pub const PAGE_SIZE: u32 = FRAME_SIZE;

pub const PRESENT: u32 = 1 << 0;
pub const WRITABLE: u32 = 1 << 1;
pub const USER: u32 = 1 << 2;
const LARGE: u32 = 1 << 7;
const ADDR_MASK: u32 = 0xFFFF_F000;

pub const USER_BASE: u32 = 0x4000_0000;
pub const USER_END: u32 = 0xC000_0000;

const FB_WINDOW: u32 = 0xF000_0000;
const FB_WINDOW_SIZE: u32 = 0x0100_0000; // 16 MB
const DEVICE_WINDOW: u32 = 0xF400_0000;
const DEVICE_WINDOW_SIZE: u32 = 0x0040_0000; // 4 MB
const STACK_WINDOW: u32 = 0xF800_0000;

/// Kernel stack slot: one guard page plus seven mapped pages (28 KB).
const STACK_SLOT_PAGES: u32 = 8;
const STACK_SLOTS: usize = 128;

static KERNEL_DIR: AtomicU32 = AtomicU32::new(0);
static DEVICE_NEXT: AtomicU32 = AtomicU32::new(DEVICE_WINDOW);
static STACK_SLOT_USED: Racy<[bool; STACK_SLOTS]> = Racy::new([false; STACK_SLOTS]);

fn table(frame: u32) -> &'static mut [u32; 1024] {
    unsafe { &mut *(frame as *mut [u32; 1024]) }
}

fn dir_index(virt: u32) -> usize {
    (virt >> 22) as usize
}

fn table_index(virt: u32) -> usize {
    ((virt >> 12) & 0x3FF) as usize
}

fn invalidate(virt: u32) {
    unsafe { asm!("invlpg [{a}]", a = in(reg) virt, options(nostack, preserves_flags)) }
}

pub fn kernel_dir() -> u32 {
    KERNEL_DIR.load(Ordering::Relaxed)
}

pub fn current_dir() -> u32 {
    let cr3: u32;
    unsafe { asm!("mov {r}, cr3", r = out(reg) cr3, options(nomem, nostack, preserves_flags)) }
    cr3 & ADDR_MASK
}

pub fn switch_to(dir: u32) {
    if current_dir() != dir {
        unsafe { asm!("mov cr3, {r}", r = in(reg) dir, options(nostack, preserves_flags)) }
    }
}

/// Map one page. Allocates the page table if needed. Fails when memory runs
/// out or when the address is covered by a 4 MB kernel page.
pub fn map(dir: u32, virt: u32, phys: u32, flags: u32) -> bool {
    let pde = &mut table(dir)[dir_index(virt)];
    if *pde & PRESENT == 0 {
        let Some(frame) = memory::alloc_zeroed_frame() else {
            return false;
        };
        *pde = frame | PRESENT | WRITABLE | (flags & USER);
    } else if *pde & LARGE != 0 {
        return false;
    }
    table(*pde & ADDR_MASK)[table_index(virt)] = (phys & ADDR_MASK) | flags | PRESENT;
    invalidate(virt);
    true
}

/// Remove a mapping; returns the physical frame that was mapped there.
pub fn unmap(dir: u32, virt: u32) -> Option<u32> {
    let pde = table(dir)[dir_index(virt)];
    if pde & PRESENT == 0 || pde & LARGE != 0 {
        return None;
    }
    let pte = &mut table(pde & ADDR_MASK)[table_index(virt)];
    if *pte & PRESENT == 0 {
        return None;
    }
    let frame = *pte & ADDR_MASK;
    *pte = 0;
    invalidate(virt);
    Some(frame)
}

/// Look up a virtual address: (physical address, combined flags).
pub fn translate(dir: u32, virt: u32) -> Option<(u32, u32)> {
    let pde = table(dir)[dir_index(virt)];
    if pde & PRESENT == 0 {
        return None;
    }
    if pde & LARGE != 0 {
        return Some(((pde & 0xFFC0_0000) | (virt & 0x003F_FFFF), pde & 0x7));
    }
    let pte = table(pde & ADDR_MASK)[table_index(virt)];
    if pte & PRESENT == 0 {
        return None;
    }
    // A page is user-accessible or writable only if both levels allow it.
    Some(((pte & ADDR_MASK) | (virt & 0xFFF), pte & pde & 0x7))
}

/// Can ring 3 code in this address space access the whole range?
pub fn user_range_ok(dir: u32, addr: u32, len: u32, write: bool) -> bool {
    let Some(end) = addr.checked_add(len) else {
        return false;
    };
    if addr < USER_BASE || end > USER_END {
        return false;
    }
    let need = PRESENT | USER | if write { WRITABLE } else { 0 };
    let mut page = addr & ADDR_MASK;
    while page < end {
        match translate(dir, page) {
            Some((_, flags)) if flags & need == need => {}
            _ => return false,
        }
        page += PAGE_SIZE;
    }
    true
}

pub fn init() {
    let dir = memory::alloc_zeroed_frame().expect("no memory for the page directory");
    let pd = table(dir);

    // First 4 MB through a page table, so single pages can be left out:
    // page 0 (catches null pointers) and the guard below the boot stack.
    let low = memory::alloc_zeroed_frame().expect("no memory for page tables");
    for (i, entry) in table(low).iter_mut().enumerate().skip(1) {
        *entry = ((i as u32) << 12) | PRESENT | WRITABLE;
    }
    let (guard, _) = boot::boot_stack();
    table(low)[table_index(guard)] = 0;
    pd[0] = low | PRESENT | WRITABLE;

    // The rest of physical memory, one-to-one, up to the end of RAM.
    let top = memory::stats().top.max(0x0040_0000).min(DIRECT_LIMIT);
    let last = top.div_ceil(0x0040_0000) as usize;
    let large_pages = cpu::info().has_pse();
    for (i, entry) in pd.iter_mut().enumerate().take(last).skip(1) {
        if large_pages {
            *entry = ((i as u32) << 22) | PRESENT | WRITABLE | LARGE;
        } else {
            let frame = memory::alloc_zeroed_frame().expect("no memory for page tables");
            for (j, pte) in table(frame).iter_mut().enumerate() {
                *pte = ((i as u32) << 22) | ((j as u32) << 12) | PRESENT | WRITABLE;
            }
            *entry = frame | PRESENT | WRITABLE;
        }
    }

    // Kernel windows get their page tables now. Every address space copies
    // these directory entries, so the windows are shared by all of them.
    for i in 0..(FB_WINDOW_SIZE >> 22) as usize {
        let frame = memory::alloc_zeroed_frame().expect("no memory for page tables");
        pd[dir_index(FB_WINDOW) + i] = frame | PRESENT | WRITABLE;
    }
    let frame = memory::alloc_zeroed_frame().expect("no memory for page tables");
    pd[dir_index(STACK_WINDOW)] = frame | PRESENT | WRITABLE;
    let frame = memory::alloc_zeroed_frame().expect("no memory for page tables");
    pd[dir_index(DEVICE_WINDOW)] = frame | PRESENT | WRITABLE;

    // Framebuffer: usually far above RAM, so it moves into its window.
    let framebuffer = console::framebuffer().filter(|&(_, size)| size <= FB_WINDOW_SIZE);
    if let Some((phys, size)) = framebuffer {
        let first = phys & ADDR_MASK;
        let pages = (phys + size - first).div_ceil(PAGE_SIZE);
        for i in 0..pages {
            let entry = &mut table(pd[dir_index(FB_WINDOW + i * PAGE_SIZE)] & ADDR_MASK)
                [table_index(FB_WINDOW + i * PAGE_SIZE)];
            *entry = (first + i * PAGE_SIZE) | PRESENT | WRITABLE;
        }
    }

    KERNEL_DIR.store(dir, Ordering::Relaxed);
    util::without_interrupts(|| unsafe {
        if large_pages {
            asm!("mov {t}, cr4", "or {t}, 0x10", "mov cr4, {t}", t = out(reg) _, options(nostack));
        }
        asm!("mov cr3, {d}", d = in(reg) dir, options(nostack));
        // PG: paging on. WP: the kernel honors read-only pages too.
        // EM: no floating point unit state is kept, so FPU use must trap.
        asm!("mov {t}, cr0", "or {t}, 0x80010004", "mov cr0, {t}", t = out(reg) _, options(nostack));
        if let Some((phys, _)) = framebuffer {
            console::relocate_framebuffer(FB_WINDOW + (phys & 0xFFF));
        }
    });
}

// --- device registers --------------------------------------------------------

/// Map the registers of a device (memory-mapped I/O) into the kernel and
/// return their virtual address. The mapping stays for good.
pub fn map_device(phys: u32, size: u32) -> Option<u32> {
    let first = phys & ADDR_MASK;
    let pages = (phys.checked_add(size)? - first).div_ceil(PAGE_SIZE);
    util::without_interrupts(|| {
        let base = DEVICE_NEXT.load(Ordering::Relaxed);
        if base + pages * PAGE_SIZE > DEVICE_WINDOW + DEVICE_WINDOW_SIZE {
            return None;
        }
        for i in 0..pages {
            // Bit 4: cache disabled, as registers must not be cached.
            if !map(kernel_dir(), base + i * PAGE_SIZE, first + i * PAGE_SIZE, WRITABLE | (1 << 4)) {
                return None;
            }
        }
        DEVICE_NEXT.store(base + pages * PAGE_SIZE, Ordering::Relaxed);
        Some(base + (phys & 0xFFF))
    })
}

// --- kernel thread stacks ----------------------------------------------------

/// Allocate a kernel stack; returns (slot number, top address).
pub fn alloc_stack() -> Option<(usize, u32)> {
    util::without_interrupts(|| {
        let used = STACK_SLOT_USED.get();
        let slot = used.iter().position(|&u| !u)?;
        let base = STACK_WINDOW + slot as u32 * STACK_SLOT_PAGES * PAGE_SIZE;
        // Page 0 of the slot stays unmapped as the guard.
        for page in 1..STACK_SLOT_PAGES {
            let mapped = memory::alloc_frame()
                .is_some_and(|frame| map(kernel_dir(), base + page * PAGE_SIZE, frame, WRITABLE));
            if !mapped {
                release_stack_pages(base, page);
                return None;
            }
        }
        used[slot] = true;
        Some((slot, base + STACK_SLOT_PAGES * PAGE_SIZE))
    })
}

fn release_stack_pages(base: u32, up_to: u32) {
    for page in 1..up_to {
        if let Some(frame) = unmap(kernel_dir(), base + page * PAGE_SIZE) {
            memory::free_frame(frame);
        }
    }
}

pub fn free_stack(slot: usize) {
    util::without_interrupts(|| {
        let base = STACK_WINDOW + slot as u32 * STACK_SLOT_PAGES * PAGE_SIZE;
        release_stack_pages(base, STACK_SLOT_PAGES);
        STACK_SLOT_USED.get()[slot] = false;
    });
}

/// Is this address inside a kernel stack guard page?
pub fn is_stack_guard(addr: u32) -> bool {
    let (boot_guard, _) = boot::boot_stack();
    if addr & ADDR_MASK == boot_guard {
        return true;
    }
    let window_end = STACK_WINDOW + STACK_SLOTS as u32 * STACK_SLOT_PAGES * PAGE_SIZE;
    (STACK_WINDOW..window_end).contains(&addr)
        && (addr - STACK_WINDOW) / PAGE_SIZE % STACK_SLOT_PAGES == 0
}

// --- user address spaces -----------------------------------------------------

/// Create an address space that shares the kernel part and has an empty
/// user part. Returns the page directory frame.
pub fn new_address_space() -> Option<u32> {
    let dir = memory::alloc_zeroed_frame()?;
    let kernel = table(kernel_dir());
    let pd = table(dir);
    for i in 0..1024 {
        if !(dir_index(USER_BASE)..dir_index(USER_END)).contains(&i) {
            pd[i] = kernel[i];
        }
    }
    Some(dir)
}

/// Map `pages` fresh zeroed pages for ring 3 starting at `virt`.
pub fn map_user_pages(dir: u32, virt: u32, pages: u32) -> bool {
    for i in 0..pages {
        let Some(frame) = memory::alloc_zeroed_frame() else {
            return false;
        };
        if !map(dir, virt + i * PAGE_SIZE, frame, WRITABLE | USER) {
            memory::free_frame(frame);
            return false;
        }
    }
    true
}

/// Free every user page, the user page tables and the directory itself.
/// Must not be called on the address space that is currently active.
pub fn destroy_address_space(dir: u32) {
    let pd = table(dir);
    for entry in &mut pd[dir_index(USER_BASE)..dir_index(USER_END)] {
        if *entry & PRESENT == 0 {
            continue;
        }
        let pt = *entry & ADDR_MASK;
        for pte in table(pt).iter() {
            if pte & PRESENT != 0 {
                memory::free_frame(pte & ADDR_MASK);
            }
        }
        memory::free_frame(pt);
        *entry = 0;
    }
    memory::free_frame(dir);
}
