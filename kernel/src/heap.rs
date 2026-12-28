//! Kernel heap: a first-fit allocator with a free list.
//!
//! It lets the kernel use `alloc` types (String, Vec). Free blocks form a
//! list sorted by address, so neighbours can be merged when memory is freed.

use crate::util::{self, Racy};
use core::alloc::{GlobalAlloc, Layout};
use core::ptr;

pub const HEAP_SIZE: usize = 1024 * 1024;
const HEADER: usize = 8; // [block size][offset from block start]
const MIN_BLOCK: usize = 8;

#[repr(C, align(8))]
struct Arena([u8; HEAP_SIZE]);

static ARENA: Racy<Arena> = Racy::new(Arena([0; HEAP_SIZE]));

#[repr(C)]
struct FreeBlock {
    size: usize,
    next: *mut FreeBlock,
}

struct Heap {
    free_list: *mut FreeBlock,
    used: usize,
    peak: usize,
    allocations: u32,
}

static HEAP: Racy<Heap> = Racy::new(Heap {
    free_list: ptr::null_mut(),
    used: 0,
    peak: 0,
    allocations: 0,
});

pub fn init() {
    let heap = HEAP.get();
    let start = ARENA.get().0.as_mut_ptr() as *mut FreeBlock;
    unsafe {
        (*start).size = HEAP_SIZE;
        (*start).next = ptr::null_mut();
    }
    heap.free_list = start;
}

fn align_up(value: usize, align: usize) -> usize {
    (value + align - 1) & !(align - 1)
}

impl Heap {
    unsafe fn alloc(&mut self, layout: Layout) -> *mut u8 {
        let align = layout.align().max(8);
        let size = align_up(layout.size().max(1), 8);

        let mut prev: *mut FreeBlock = ptr::null_mut();
        let mut block = self.free_list;
        while !block.is_null() {
            let start = block as usize;
            let user = align_up(start + HEADER, align);
            let mut needed = user + size - start;
            let available = (*block).size;
            if available >= needed {
                let next = (*block).next;
                let replacement = if available - needed >= MIN_BLOCK {
                    // Split off the remainder as a new free block.
                    let rest = (start + needed) as *mut FreeBlock;
                    (*rest).size = available - needed;
                    (*rest).next = next;
                    rest
                } else {
                    needed = available;
                    next
                };
                if prev.is_null() {
                    self.free_list = replacement;
                } else {
                    (*prev).next = replacement;
                }
                let header = (user - HEADER) as *mut usize;
                header.write(needed);
                header.add(1).write(user - start);
                self.used += needed;
                self.peak = self.peak.max(self.used);
                self.allocations += 1;
                return user as *mut u8;
            }
            prev = block;
            block = (*block).next;
        }
        ptr::null_mut()
    }

    unsafe fn dealloc(&mut self, user: *mut u8) {
        let header = (user as usize - HEADER) as *const usize;
        let size = header.read();
        let start = user as usize - header.add(1).read();
        self.used -= size;

        // Find the position in the address-sorted list.
        let mut prev: *mut FreeBlock = ptr::null_mut();
        let mut next = self.free_list;
        while !next.is_null() && (next as usize) < start {
            prev = next;
            next = (*next).next;
        }

        let mut block = start as *mut FreeBlock;
        (*block).size = size;
        (*block).next = next;

        // Merge with the next block if they touch.
        if !next.is_null() && start + size == next as usize {
            (*block).size += (*next).size;
            (*block).next = (*next).next;
        }
        // Merge with the previous one.
        if prev.is_null() {
            self.free_list = block;
        } else if prev as usize + (*prev).size == start {
            (*prev).size += (*block).size;
            (*prev).next = (*block).next;
            block = prev;
        } else {
            (*prev).next = block;
        }
        let _ = block;
    }
}

struct KernelAllocator;

unsafe impl GlobalAlloc for KernelAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        util::without_interrupts(|| HEAP.get().alloc(layout))
    }

    unsafe fn dealloc(&self, ptr: *mut u8, _layout: Layout) {
        util::without_interrupts(|| HEAP.get().dealloc(ptr))
    }
}

#[global_allocator]
static ALLOCATOR: KernelAllocator = KernelAllocator;

pub struct Stats {
    pub used: usize,
    pub peak: usize,
    pub allocations: u32,
    pub free_blocks: u32,
}

pub fn stats() -> Stats {
    let heap = HEAP.get();
    let mut free_blocks = 0;
    let mut block = heap.free_list;
    while !block.is_null() {
        free_blocks += 1;
        block = unsafe { (*block).next };
    }
    Stats { used: heap.used, peak: heap.peak, allocations: heap.allocations, free_blocks }
}
