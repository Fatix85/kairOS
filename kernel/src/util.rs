//! Small helpers shared across the kernel.

use core::arch::asm;
use core::cell::UnsafeCell;

/// Global kernel state without locks.
///
/// KairOS runs on a single processor. Shared state is protected by
/// disabling interrupts around every access that could race with an
/// interrupt handler or with a preempting thread.
pub struct Racy<T>(UnsafeCell<T>);

unsafe impl<T> Sync for Racy<T> {}

impl<T> Racy<T> {
    pub const fn new(value: T) -> Self {
        Self(UnsafeCell::new(value))
    }

    #[allow(clippy::mut_from_ref)]
    pub fn get(&self) -> &mut T {
        unsafe { &mut *self.0.get() }
    }
}

/// Are interrupts enabled (IF flag in EFLAGS)?
pub fn interrupts_enabled() -> bool {
    let flags: u32;
    unsafe {
        asm!("pushfd", "pop {f}", f = out(reg) flags, options(nomem, preserves_flags));
    }
    flags & 0x200 != 0
}

pub fn cli() {
    unsafe { asm!("cli", options(nomem, nostack)) }
}

pub fn sti() {
    unsafe { asm!("sti", options(nomem, nostack)) }
}

/// Put the processor to sleep until the next interrupt.
pub fn hlt() {
    unsafe { asm!("hlt", options(nomem, nostack)) }
}

/// Run `f` with interrupts disabled, then restore the previous state.
pub fn without_interrupts<R>(f: impl FnOnce() -> R) -> R {
    let were_on = interrupts_enabled();
    cli();
    let result = f();
    if were_on {
        sti();
    }
    result
}

/// Stop the machine for good.
pub fn halt_forever() -> ! {
    loop {
        cli();
        hlt();
    }
}

/// Small text buffer on the stack: formatting without the heap.
pub struct FmtBuf<const N: usize> {
    buf: [u8; N],
    len: usize,
}

impl<const N: usize> FmtBuf<N> {
    pub const fn new() -> Self {
        Self { buf: [0; N], len: 0 }
    }

    pub fn as_str(&self) -> &str {
        core::str::from_utf8(&self.buf[..self.len]).unwrap_or("")
    }
}

impl<const N: usize> core::fmt::Write for FmtBuf<N> {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        for c in s.chars() {
            let width = c.len_utf8();
            if self.len + width > N {
                break; // overflow is cut at a character boundary
            }
            c.encode_utf8(&mut self.buf[self.len..self.len + width]);
            self.len += width;
        }
        Ok(())
    }
}
