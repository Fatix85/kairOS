//! Runtime library for KairOS user programs.
//!
//! A program is a `no_std`, `no_main` binary that defines
//! `#[no_mangle] fn main()`. This library supplies the program header, the
//! entry point and thin wrappers around the system calls.

#![no_std]

pub mod fs;
pub mod gui;
pub mod json;
pub mod net;

use core::arch::{asm, global_asm};

// Program header, placed first in the image by the linker script:
// magic "KXP1", entry point, end of the image, end of memory.
global_asm!(
    r#"
.section .header, "a"
.long 0x3150584B
.long _start
.long __image_end
.long __bss_end
"#
);

extern "Rust" {
    fn main();
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    unsafe { main() };
    exit(0)
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    exit(101)
}

pub(crate) fn syscall(number: u32, a: u32, b: u32, c: u32) -> u32 {
    let result: u32;
    unsafe {
        asm!(
            "int 0x4B",
            inout("eax") number => result,
            in("ebx") a,
            in("ecx") b,
            in("edx") c,
            options(nostack),
        );
    }
    result
}

/// End the program.
pub fn exit(code: u32) -> ! {
    syscall(1, code, 0, 0);
    loop {}
}

/// Print text on the console.
pub fn print(text: &str) {
    syscall(2, text.as_ptr() as u32, text.len() as u32, 0);
}

/// Sleep for the given number of milliseconds.
pub fn sleep_ms(ms: u32) {
    syscall(3, ms, 0, 0);
}

/// Milliseconds since the system started.
pub fn uptime_ms() -> u32 {
    syscall(4, 0, 0, 0)
}

/// Thread id of this program.
pub fn id() -> u32 {
    syscall(5, 0, 0, 0)
}

/// Let other threads run.
pub fn yield_now() {
    syscall(6, 0, 0, 0);
}

/// Time of day as seconds since midnight.
pub fn clock() -> u32 {
    syscall(7, 0, 0, 0)
}

/// Today's date: (year, month, day).
pub fn date() -> (u32, u32, u32) {
    let packed = syscall(8, 0, 0, 0);
    (packed >> 16, packed >> 8 & 0xFF, packed & 0xFF)
}

/// Whether the interface is in Polish (otherwise: in English).
pub fn polish() -> bool {
    syscall(9, 0, 0, 0) == 1
}

/// A text in both languages: (English, Polish).
pub type Both = (&'static str, &'static str);

/// The one for the language in use.
pub fn pick(text: Both) -> &'static str {
    if polish() { text.1 } else { text.0 }
}

/// `tr!("File" | "Plik")`: the text in the language in use.
#[macro_export]
macro_rules! tr {
    ($en:literal | $pl:literal) => {
        $crate::pick(($en, $pl))
    };
}

/// Start another program. `name` is a program name or the path of a
/// program file; `param` is handed to it as its start-up text.
pub fn spawn(name: &str, param: &str) -> Option<u32> {
    let request = [name.as_ptr() as u32, name.len() as u32, param.as_ptr() as u32, param.len() as u32];
    let id = syscall(37, request.as_ptr() as u32, 0, 0);
    (id != u32::MAX).then_some(id)
}

/// The text this program was started with, copied into `buffer`.
pub fn param(buffer: &mut [u8]) -> &str {
    let length = syscall(38, buffer.as_mut_ptr() as u32, buffer.len() as u32, 0);
    if length == u32::MAX {
        return "";
    }
    core::str::from_utf8(&buffer[..length as usize]).unwrap_or("")
}

/// Small text buffer on the stack, for building strings without a heap.
#[derive(Clone, Copy)]
pub struct Text<const N: usize> {
    bytes: [u8; N],
    len: usize,
}

impl<const N: usize> Text<N> {
    pub const fn new() -> Self {
        Self { bytes: [0; N], len: 0 }
    }

    pub fn as_str(&self) -> &str {
        core::str::from_utf8(&self.bytes[..self.len]).unwrap_or("")
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn clear(&mut self) {
        self.len = 0;
    }

    pub fn push(&mut self, byte: u8) -> &mut Self {
        if self.len < N {
            self.bytes[self.len] = byte;
            self.len += 1;
        }
        self
    }

    pub fn pop(&mut self) {
        self.len = self.len.saturating_sub(1);
    }

    /// Cut the text down to at most `len` bytes.
    pub fn truncate(&mut self, len: usize) {
        self.len = self.len.min(len);
    }

    pub fn push_str(&mut self, text: &str) -> &mut Self {
        for &byte in text.as_bytes() {
            self.push(byte);
        }
        self
    }

    /// Append an unsigned number, padded with zeros to at least `width`.
    pub fn push_num(&mut self, mut value: u64, width: usize) -> &mut Self {
        let mut digits = [0u8; 20];
        let mut count = 0;
        loop {
            digits[count] = b'0' + (value % 10) as u8;
            count += 1;
            value /= 10;
            if value == 0 {
                break;
            }
        }
        for _ in count..width {
            self.push(b'0');
        }
        for i in (0..count).rev() {
            self.push(digits[i]);
        }
        self
    }
}

/// Print an unsigned number in decimal.
pub fn print_num(mut value: u32) {
    let mut buffer = [0u8; 10];
    let mut at = buffer.len();
    loop {
        at -= 1;
        buffer[at] = b'0' + (value % 10) as u8;
        value /= 10;
        if value == 0 {
            break;
        }
    }
    print(core::str::from_utf8(&buffer[at..]).unwrap_or("?"));
}

/// Print a number as eight hexadecimal digits.
pub fn print_hex(value: u32) {
    let mut buffer = [0u8; 10];
    buffer[0] = b'0';
    buffer[1] = b'x';
    for i in 0..8 {
        let digit = (value >> (28 - i * 4)) & 0xF;
        buffer[2 + i] = b"0123456789abcdef"[digit as usize];
    }
    print(core::str::from_utf8(&buffer).unwrap_or("?"));
}
