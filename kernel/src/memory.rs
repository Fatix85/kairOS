//! Physical memory: the BIOS map (E820) and a 4 KB frame allocator.

use crate::boot;
use crate::util::{self, Racy};

pub const FRAME_SIZE: u32 = 4096;

/// The kernel maps physical memory one-to-one up to this address and only
/// hands out frames below it. Memory above is left unused for now.
pub const DIRECT_LIMIT: u32 = 0x4000_0000; // 1 GB

const MAX_FRAMES: usize = (DIRECT_LIMIT / FRAME_SIZE) as usize;

/// Map kind of areas the boot loader filled (its data, a file system image).
pub const KIND_LOADER: u32 = 0x4B;

/// Memory map entry in BIOS format.
#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct E820Entry {
    pub base: u64,
    pub length: u64,
    pub kind: u32,
    pub attributes: u32,
}

impl E820Entry {
    pub fn kind_name(&self) -> &'static str {
        match self.kind {
            1 => tr!("usable" | "do użycia"),
            2 => tr!("reserved" | "zastrzeżona"),
            3 => tr!("ACPI reclaimable" | "ACPI do odzyskania"),
            4 => "ACPI NVS",
            5 => tr!("bad" | "wadliwa"),
            KIND_LOADER => tr!("boot loader data" | "dane programu startowego"),
            _ => tr!("unknown" | "nieznana"),
        }
    }
}

struct Pmm {
    /// Set bit = free frame. An all-zero bitmap means everything is taken.
    bitmap: [u32; MAX_FRAMES / 32],
    total_frames: u32,
    free_frames: u32,
    usable_bytes: u64,
    top: u32,
    next_hint: usize,
    kernel_in_ram: bool,
}

static PMM: Racy<Pmm> = Racy::new(Pmm {
    bitmap: [0; MAX_FRAMES / 32],
    total_frames: 0,
    free_frames: 0,
    usable_bytes: 0,
    top: 0,
    next_hint: 0,
    kernel_in_ram: false,
});

pub fn map() -> &'static [E820Entry] {
    let info = boot::info();
    unsafe { core::slice::from_raw_parts(info.e820_addr as *const E820Entry, info.e820_count as usize) }
}

impl Pmm {
    fn set_free(&mut self, frame: usize, free: bool) {
        if frame >= MAX_FRAMES {
            return;
        }
        let (word, bit) = (frame / 32, 1u32 << (frame % 32));
        let was_free = self.bitmap[word] & bit != 0;
        if free && !was_free {
            self.bitmap[word] |= bit;
            self.free_frames += 1;
        } else if !free && was_free {
            self.bitmap[word] &= !bit;
            self.free_frames -= 1;
        }
    }
}

pub fn init() {
    let pmm = PMM.get();
    let (kernel_start, _, kernel_end) = boot::kernel_range();

    for entry in map() {
        let (base, length) = (entry.base, entry.length);
        // What the boot loader filled is not free, but must stay readable,
        // so it counts when working out how much memory to map.
        if entry.kind == KIND_LOADER && base < DIRECT_LIMIT as u64 {
            pmm.top = pmm.top.max((base + length).min(DIRECT_LIMIT as u64) as u32);
        }
        if entry.kind != 1 {
            continue;
        }
        pmm.usable_bytes += length;
        if base >= DIRECT_LIMIT as u64 {
            continue;
        }
        let end = (base + length).min(DIRECT_LIMIT as u64);
        if base <= kernel_start as u64 && end >= kernel_end as u64 {
            pmm.kernel_in_ram = true;
        }
        pmm.top = pmm.top.max(end as u32);
        let first = base.div_ceil(FRAME_SIZE as u64);
        let last = end / FRAME_SIZE as u64;
        for frame in first..last {
            pmm.set_free(frame as usize, true);
        }
    }
    pmm.total_frames = pmm.free_frames;

    // The first megabyte (BIOS, video memory, boot loader data) and the
    // kernel itself are never handed out.
    for frame in 0..256 {
        pmm.set_free(frame, false);
    }
    let first = (kernel_start / FRAME_SIZE) as usize;
    let last = kernel_end.div_ceil(FRAME_SIZE) as usize;
    for frame in first..last {
        pmm.set_free(frame, false);
    }
    pmm.next_hint = last;
}

/// Allocate one 4 KB frame; returns its physical address.
pub fn alloc_frame() -> Option<u32> {
    util::without_interrupts(|| {
        let pmm = PMM.get();
        let words = pmm.bitmap.len();
        let start = pmm.next_hint / 32;
        for i in 0..words {
            let word = (start + i) % words;
            let bits = pmm.bitmap[word];
            if bits != 0 {
                let frame = word * 32 + bits.trailing_zeros() as usize;
                pmm.set_free(frame, false);
                pmm.next_hint = frame + 1;
                return Some(frame as u32 * FRAME_SIZE);
            }
        }
        None
    })
}

/// Allocate `count` neighbouring frames; returns the address of the first.
pub fn alloc_contiguous(count: usize) -> Option<u32> {
    alloc_aligned(count, 1)
}

/// The same, starting at a multiple of `align` frames.
pub fn alloc_aligned(count: usize, align: usize) -> Option<u32> {
    util::without_interrupts(|| {
        let pmm = PMM.get();
        let is_free = |pmm: &Pmm, frame: usize| pmm.bitmap[frame / 32] & (1 << (frame % 32)) != 0;
        let mut run = 0;
        for frame in 256..MAX_FRAMES {
            if is_free(pmm, frame) && (run > 0 || frame % align == 0) {
                run += 1;
                if run == count {
                    let first = frame + 1 - count;
                    for f in first..=frame {
                        pmm.set_free(f, false);
                    }
                    return Some(first as u32 * FRAME_SIZE);
                }
            } else {
                run = 0;
            }
        }
        None
    })
}

/// Allocate a frame and fill it with zeros.
pub fn alloc_zeroed_frame() -> Option<u32> {
    let addr = alloc_frame()?;
    unsafe { core::ptr::write_bytes(addr as *mut u8, 0, FRAME_SIZE as usize) };
    Some(addr)
}

pub fn free_frame(addr: u32) {
    util::without_interrupts(|| PMM.get().set_free((addr / FRAME_SIZE) as usize, true));
}

pub struct Stats {
    /// All memory the BIOS reports as usable.
    pub usable_kb: u32,
    /// The part below DIRECT_LIMIT, which is all this kernel manages.
    pub managed_kb: u32,
    pub total_frames: u32,
    pub free_frames: u32,
    /// End of the highest managed usable region.
    pub top: u32,
    pub kernel_in_ram: bool,
}

pub fn stats() -> Stats {
    let pmm = PMM.get();
    Stats {
        usable_kb: (pmm.usable_bytes / 1024) as u32,
        managed_kb: pmm.total_frames * (FRAME_SIZE / 1024),
        total_frames: pmm.total_frames,
        free_frames: pmm.free_frames,
        top: pmm.top,
        kernel_in_ram: pmm.kernel_in_ram,
    }
}
