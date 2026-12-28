//! Virtual memory: paging with 4 KB pages, in either of the processor's
//! two table formats.
//!
//! Address space layout (identical kernel part in every address space):
//!
//!   0x0000_0000 .. DIRECT_LIMIT   physical memory mapped one-to-one,
//!                                 kernel only; page 0 is left unmapped
//!   0x4000_0000 .. 0xC000_0000    user programs
//!   0xF000_0000 .. 0xF400_0000    device window: framebuffer
//!   0xF400_0000 .. 0xF440_0000    device window: registers of PCI devices
//!   0xF800_0000 .. 0xF840_0000    kernel thread stacks, each with an
//!                                 unmapped guard page below it
//!
//! Page tables are reached through the one-to-one mapping, so a physical
//! frame address can be used directly as a pointer.
//!
//! The formats:
//!
//!   classic   two levels, 1024 entries of 32 bits each. Every processor
//!             has it; physical addresses end at 4 GB.
//!   PAE       a top table of four entries (1 GB each), then two levels of
//!             512 entries of 64 bits. Since the Pentium Pro; reaches
//!             devices above 4 GB, where newer computers put them.
//!
//! PAE is used whenever the processor has it. An address space is named by
//! the frame of its topmost table in both cases. In PAE the four middle
//! tables always exist, and the two for the kernel's part (the first and
//! the last gigabyte) are the same tables in every address space.

use crate::memory::{self, DIRECT_LIMIT, FRAME_SIZE};
use crate::util::{self, Racy};
use crate::{boot, console, cpu};
use core::arch::asm;
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};

pub const PAGE_SIZE: u32 = FRAME_SIZE;

pub const PRESENT: u32 = 1 << 0;
pub const WRITABLE: u32 = 1 << 1;
pub const USER: u32 = 1 << 2;
/// Write-through; for the framebuffer redefined as write-combining (init).
const WRITE_COMBINING: u32 = 1 << 3;
const CACHE_DISABLED: u32 = 1 << 4;
const LARGE: u32 = 1 << 7;
const ADDR_MASK: u32 = 0xFFFF_F000;
const ADDR_MASK_64: u64 = 0x000F_FFFF_FFFF_F000;

pub const USER_BASE: u32 = 0x4000_0000;
pub const USER_END: u32 = 0xC000_0000;

const FB_WINDOW: u32 = 0xF000_0000;
const FB_WINDOW_SIZE: u32 = 0x0400_0000; // 64 MB: 3840x2400 and more
const DEVICE_WINDOW: u32 = 0xF400_0000;
const DEVICE_WINDOW_SIZE: u32 = 0x0040_0000; // 4 MB
const STACK_WINDOW: u32 = 0xF800_0000;
const STACK_WINDOW_SIZE: u32 = 0x0040_0000;

/// Kernel stack slot: one guard page plus seven mapped pages (28 KB).
const STACK_SLOT_PAGES: u32 = 8;
const STACK_SLOTS: usize = 128;

static PAE: AtomicBool = AtomicBool::new(false);
static KERNEL_DIR: AtomicU32 = AtomicU32::new(0);
static DEVICE_NEXT: AtomicU32 = AtomicU32::new(DEVICE_WINDOW);
static STACK_SLOT_USED: Racy<[bool; STACK_SLOTS]> = Racy::new([false; STACK_SLOTS]);

/// Is the PAE format in use (devices above 4 GB can be reached)?
pub fn pae() -> bool {
    PAE.load(Ordering::Relaxed)
}

// --- table entries -----------------------------------------------------------

/// Place of one entry in a page table or directory, in either format.
#[derive(Clone, Copy)]
struct Entry {
    table: u32,
    index: u32,
}

impl Entry {
    fn get(self) -> u64 {
        unsafe {
            if pae() {
                ((self.table + self.index * 8) as *const u64).read_volatile()
            } else {
                ((self.table + self.index * 4) as *const u32).read_volatile() as u64
            }
        }
    }

    fn set(self, value: u64) {
        unsafe {
            if pae() {
                // The processor may look at any moment, so the half with
                // the "present" bit is cleared first and written last.
                let low = (self.table + self.index * 8) as *mut u32;
                low.write_volatile(0);
                low.add(1).write_volatile((value >> 32) as u32);
                low.write_volatile(value as u32);
            } else {
                ((self.table + self.index * 4) as *mut u32).write_volatile(value as u32);
            }
        }
    }
}

/// Entries per table.
fn fanout() -> u32 {
    if pae() { 512 } else { 1024 }
}

/// How much one directory entry covers: 2 MB or 4 MB.
fn span() -> u32 {
    fanout() * PAGE_SIZE
}

/// The directory entry for an address.
fn dir_entry(dir: u32, virt: u32) -> Entry {
    if pae() {
        let table = Entry { table: dir, index: virt >> 30 }.get() & ADDR_MASK_64;
        Entry { table: table as u32, index: (virt >> 21) & 0x1FF }
    } else {
        Entry { table: dir, index: virt >> 22 }
    }
}

/// The page table entry for an address, given its directory entry.
fn page_entry(pde: u64, virt: u32) -> Entry {
    Entry { table: (pde & ADDR_MASK_64) as u32, index: (virt >> 12) % fanout() }
}

const fn has(entry: u64, flag: u32) -> bool {
    entry & flag as u64 != 0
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
/// out or when the address is covered by a large kernel page.
pub fn map(dir: u32, virt: u32, phys: u32, flags: u32) -> bool {
    map_far(dir, virt, phys as u64, flags)
}

/// The same for a physical address that may lie above 4 GB.
fn map_far(dir: u32, virt: u32, phys: u64, flags: u32) -> bool {
    if phys >> 32 != 0 && !pae() {
        return false;
    }
    let slot = dir_entry(dir, virt);
    let mut pde = slot.get();
    if !has(pde, PRESENT) {
        let Some(frame) = memory::alloc_zeroed_frame() else {
            return false;
        };
        pde = (frame | PRESENT | WRITABLE | (flags & USER)) as u64;
        slot.set(pde);
    } else if has(pde, LARGE) {
        return false;
    }
    page_entry(pde, virt).set((phys & ADDR_MASK_64) | (flags | PRESENT) as u64);
    invalidate(virt);
    true
}

/// Remove a mapping; returns the physical frame that was mapped there.
pub fn unmap(dir: u32, virt: u32) -> Option<u32> {
    let pde = dir_entry(dir, virt).get();
    if !has(pde, PRESENT) || has(pde, LARGE) {
        return None;
    }
    let slot = page_entry(pde, virt);
    let pte = slot.get();
    if !has(pte, PRESENT) {
        return None;
    }
    slot.set(0);
    invalidate(virt);
    Some((pte & ADDR_MASK_64) as u32)
}

/// Look up a virtual address: (physical address, combined flags). Meant
/// for memory; of a device above 4 GB only the lower half is returned.
pub fn translate(dir: u32, virt: u32) -> Option<(u32, u32)> {
    let pde = dir_entry(dir, virt).get();
    if !has(pde, PRESENT) {
        return None;
    }
    if has(pde, LARGE) {
        let inside = span() - 1;
        return Some(((pde as u32 & !inside) | (virt & inside), pde as u32 & 0x7));
    }
    let pte = page_entry(pde, virt).get();
    if !has(pte, PRESENT) {
        return None;
    }
    // A page is user-accessible or writable only if both levels allow it.
    Some(((pte & ADDR_MASK_64) as u32 | (virt & 0xFFF), (pte & pde) as u32 & 0x7))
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

/// An empty address space: the topmost table and, in PAE, the middle
/// tables for the gigabytes listed.
fn new_top(gigabytes: core::ops::Range<u32>) -> Option<u32> {
    let dir = memory::alloc_zeroed_frame()?;
    if pae() {
        for index in gigabytes.clone() {
            let Some(middle) = memory::alloc_zeroed_frame() else {
                for index in gigabytes.start..index {
                    memory::free_frame((Entry { table: dir, index }.get() & ADDR_MASK_64) as u32);
                }
                memory::free_frame(dir);
                return None;
            };
            // Entries of the topmost table carry no access rights.
            Entry { table: dir, index }.set((middle | PRESENT) as u64);
        }
    }
    Some(dir)
}

pub fn init() {
    let cpu = cpu::info();
    PAE.store(cpu.has_pae(), Ordering::Relaxed);
    let large_pages = cpu.has_pse() || pae();
    let dir = new_top(0..4).expect("no memory for the page directory");

    // First 4 MB page by page, so single pages can be left out: page 0
    // (catches null pointers) and the guard below the boot stack.
    const FIRST: u32 = 0x0040_0000;
    let (guard, _) = boot::boot_stack();
    for page in (PAGE_SIZE..FIRST).step_by(PAGE_SIZE as usize) {
        if page != guard {
            assert!(map(dir, page, page, WRITABLE), "no memory for page tables");
        }
    }

    // The rest of physical memory, one-to-one, up to the end of RAM.
    let top = memory::stats().top.max(FIRST).min(DIRECT_LIMIT).next_multiple_of(span());
    let step = if large_pages { span() } else { PAGE_SIZE };
    for address in (FIRST..top).step_by(step as usize) {
        if large_pages {
            dir_entry(dir, address).set((address | PRESENT | WRITABLE | LARGE) as u64);
        } else {
            assert!(map(dir, address, address, WRITABLE), "no memory for page tables");
        }
    }

    // Kernel windows get their page tables now. In the classic format every
    // address space copies these directory entries, so they must exist
    // before the first one is made; that way all of them share the windows.
    for (window, size) in [(DEVICE_WINDOW, DEVICE_WINDOW_SIZE), (STACK_WINDOW, STACK_WINDOW_SIZE)] {
        for address in (window..window + size).step_by(span() as usize) {
            let frame = memory::alloc_zeroed_frame().expect("no memory for page tables");
            dir_entry(dir, address).set((frame | PRESENT | WRITABLE) as u64);
        }
    }

    // Framebuffer: usually far above RAM, so it moves into its window.
    let combining = cpu.has_pat();
    let framebuffer = console::framebuffer().filter(|&(phys, size)| size <= FB_WINDOW_SIZE - PAGE_SIZE && (pae() || phys >> 32 == 0));
    if let Some((phys, size)) = framebuffer {
        let first = phys & ADDR_MASK_64;
        let pages = ((phys - first) as u32 + size).div_ceil(PAGE_SIZE);
        let flags = WRITABLE | if combining { WRITE_COMBINING } else { 0 };
        for i in 0..pages {
            assert!(map_far(dir, FB_WINDOW + i * PAGE_SIZE, first + (i * PAGE_SIZE) as u64, flags), "no memory for page tables");
        }
    }

    KERNEL_DIR.store(dir, Ordering::Relaxed);
    util::without_interrupts(|| unsafe {
        if combining {
            // Page attribute table: entry 1 (chosen by bit 3 of a page's
            // flags) becomes write-combining, which gathers writes to the
            // screen into bursts instead of sending each pixel on its own.
            const PAT: u32 = 0x277;
            let (low, high) = cpu::read_msr(PAT);
            cpu::write_msr(PAT, (low & 0xFFFF_00FF) | 0x0100, high);
        }
        if large_pages {
            asm!("mov {t}, cr4", "or {t}, 0x10", "mov cr4, {t}", t = out(reg) _, options(nostack));
        }
        if pae() {
            asm!("mov {t}, cr4", "or {t}, 0x20", "mov cr4, {t}", t = out(reg) _, options(nostack));
        }
        asm!("mov cr3, {d}", d = in(reg) dir, options(nostack));
        // PG: paging on. WP: the kernel honors read-only pages too.
        // EM: no floating point unit state is kept, so FPU use must trap.
        asm!("mov {t}, cr0", "or {t}, 0x80010004", "mov cr0, {t}", t = out(reg) _, options(nostack));
        match framebuffer {
            Some((phys, _)) => console::relocate_framebuffer(Some(FB_WINDOW + (phys as u32 & 0xFFF))),
            None => console::relocate_framebuffer(None),
        }
    });
}

/// Map more of the screen's memory, for a larger picture. Must come before
/// the first address space is made.
pub fn extend_framebuffer(size: u32) -> bool {
    let Some((phys, _)) = console::framebuffer() else {
        return false;
    };
    let first = phys & ADDR_MASK_64;
    let pages = ((phys - first) as u32 + size).div_ceil(PAGE_SIZE);
    let flags = WRITABLE | if cpu::info().has_pat() { WRITE_COMBINING } else { 0 };
    pages * PAGE_SIZE <= FB_WINDOW_SIZE
        && (0..pages).all(|i| map_far(kernel_dir(), FB_WINDOW + i * PAGE_SIZE, first + (i * PAGE_SIZE) as u64, flags))
}

// --- device registers --------------------------------------------------------

/// Map the registers of a device (memory-mapped I/O) into the kernel and
/// return their virtual address. The mapping stays for good.
pub fn map_device(phys: u64, size: u32) -> Option<u32> {
    let first = phys & ADDR_MASK_64;
    let inside = (phys - first) as u32;
    let pages = inside.checked_add(size)?.div_ceil(PAGE_SIZE);
    util::without_interrupts(|| {
        let base = DEVICE_NEXT.load(Ordering::Relaxed);
        if pages > DEVICE_WINDOW_SIZE / PAGE_SIZE || base + pages * PAGE_SIZE > DEVICE_WINDOW + DEVICE_WINDOW_SIZE {
            return None;
        }
        for i in 0..pages {
            // Registers must not be cached.
            if !map_far(kernel_dir(), base + i * PAGE_SIZE, first + (i * PAGE_SIZE) as u64, WRITABLE | CACHE_DISABLED) {
                return None;
            }
        }
        DEVICE_NEXT.store(base + pages * PAGE_SIZE, Ordering::Relaxed);
        Some(base + inside)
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
/// user part. Returns the frame of its topmost table.
pub fn new_address_space() -> Option<u32> {
    let dir = new_top(USER_BASE >> 30..USER_END >> 30)?;
    let kernel = kernel_dir();
    if pae() {
        for index in [0, 3] {
            Entry { table: dir, index }.set(Entry { table: kernel, index }.get());
        }
    } else {
        for index in (0..USER_BASE >> 22).chain(USER_END >> 22..1024) {
            Entry { table: dir, index }.set(Entry { table: kernel, index }.get());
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

/// Free every user page, the user page tables and the topmost tables.
/// Must not be called on the address space that is currently active.
pub fn destroy_address_space(dir: u32) {
    for address in (USER_BASE..USER_END).step_by(span() as usize) {
        let pde = dir_entry(dir, address).get();
        if !has(pde, PRESENT) {
            continue;
        }
        for page in (address..address + span()).step_by(PAGE_SIZE as usize) {
            let pte = page_entry(pde, page).get();
            if has(pte, PRESENT) {
                memory::free_frame((pte & ADDR_MASK_64) as u32);
            }
        }
        memory::free_frame((pde & ADDR_MASK_64) as u32);
    }
    if pae() {
        for index in USER_BASE >> 30..USER_END >> 30 {
            memory::free_frame((Entry { table: dir, index }.get() & ADDR_MASK_64) as u32);
        }
    }
    memory::free_frame(dir);
}
