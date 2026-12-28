//! User programs: loading, entering ring 3, and ending them.
//!
//! Program file format (KairOS's own), a flat image meant to be loaded at
//! USER_BASE:
//!
//!   offset 0   magic "KXP1"
//!   offset 4   entry point
//!   offset 8   end of the image stored in the file
//!   offset 12  end of the program's memory (image plus zero-filled data)
//!   offset 16  code and data
//!
//! The three addresses are virtual addresses inside the program.

use crate::console::{AMBER, DIM};
use crate::interrupts::{Frame, EXCEPTIONS, USER_CS, USER_DS};
use crate::paging::{self, PAGE_SIZE, USER_BASE, USER_END};
use crate::util::{self, FmtBuf};
use crate::{fs, kcolor, kprintln, programs, sched};
use core::arch::asm;
use core::fmt::Write;

const MAGIC: u32 = 0x3150_584B; // "KXP1"
const HEADER_SIZE: usize = 16;
const MAX_IMAGE: u32 = 16 * 1024 * 1024;

const STACK_PAGES: u32 = 16; // 64 KB
const STACK_TOP: u32 = USER_END - PAGE_SIZE;

fn header_word(image: &[u8], index: usize) -> u32 {
    let at = index * 4;
    u32::from_le_bytes([image[at], image[at + 1], image[at + 2], image[at + 3]])
}

/// Start a program by name. `/bin/<name>.kxp` on disk is preferred; the
/// copy built into the kernel is the fallback. A name containing a slash
/// is taken as the path of a program file. `param` is handed to the
/// program as its start-up text.
pub fn launch(name: &str, param: &str) -> Result<u32, &'static str> {
    let mut path = FmtBuf::<96>::new();
    let short = if name.contains('/') {
        let _ = path.write_str(name);
        let file = name.rsplit('/').next().unwrap_or(name);
        file.strip_suffix(".kxp").unwrap_or(file)
    } else {
        let _ = write!(path, "/bin/{}.kxp", name);
        name
    };
    let builtin = programs::find(short).filter(|_| !name.contains('/'));
    match fs::read(path.as_str()) {
        Ok(image) => match builtin {
            // A program that ships with the system must be exactly the
            // program the kernel was built with; a changed copy on disk is
            // set aside in favour of the copy inside the kernel.
            Some(program) if !same_contents(&image, program.image) => {
                kcolor!(AMBER, "{} on disk differs from the system's own copy; running the system's copy.\n", path.as_str());
                spawn(program.name, program.image, param)
            }
            Some(_) => spawn(short, &image, param),
            // Anything else runs only once the user has approved it.
            None if crate::tools::is_approved(&image) => spawn(short, &image, param),
            None => Err("this program has not been approved (\"approve <file>\" allows it)"),
        },
        Err(_) if !name.contains('/') => match builtin {
            Some(program) => spawn(program.name, program.image, param),
            None => Err("no such program"),
        },
        Err(error) => Err(error.text()),
    }
}

fn same_contents(a: &[u8], b: &[u8]) -> bool {
    use crate::crypto::sha2::{Hash, Sha256};
    a.len() == b.len() && Sha256::digest(a).as_bytes() == Sha256::digest(b).as_bytes()
}

/// Load a program into a fresh address space and make it runnable.
/// Returns the thread id.
pub fn spawn(name: &str, image: &[u8], param: &str) -> Result<u32, &'static str> {
    if image.len() < HEADER_SIZE || header_word(image, 0) != MAGIC {
        return Err("not a KairOS program");
    }
    let entry = header_word(image, 1);
    let sizes = (
        header_word(image, 2).checked_sub(USER_BASE),
        header_word(image, 3).checked_sub(USER_BASE),
    );
    let (Some(file_size), Some(mem_size)) = sizes else {
        return Err("damaged program header");
    };
    if file_size as usize > image.len() || mem_size < file_size || mem_size > MAX_IMAGE {
        return Err("damaged program header");
    }
    if !(USER_BASE..USER_BASE + file_size).contains(&entry) {
        return Err("entry point outside the program");
    }

    let dir = paging::new_address_space().ok_or("out of memory")?;
    let pages = mem_size.div_ceil(PAGE_SIZE);
    let loaded = paging::map_user_pages(dir, USER_BASE, pages)
        && paging::map_user_pages(dir, STACK_TOP - STACK_PAGES * PAGE_SIZE, STACK_PAGES);
    if !loaded {
        paging::destroy_address_space(dir);
        return Err("out of memory");
    }

    // Copy the image page by page through the kernel's one-to-one view of
    // physical memory; the new address space is not active yet.
    for (i, chunk) in image[..file_size as usize].chunks(PAGE_SIZE as usize).enumerate() {
        let (phys, _) = paging::translate(dir, USER_BASE + i as u32 * PAGE_SIZE).ok_or("mapping lost")?;
        unsafe { core::ptr::copy_nonoverlapping(chunk.as_ptr(), phys as *mut u8, chunk.len()) };
    }

    // Interrupts stay off until the start-up text is in place, so the
    // program cannot run before it.
    let id = util::without_interrupts(|| {
        let id = sched::spawn(name, dir, true, enter_user, entry as usize)?;
        sched::set_param(id, param);
        Some(id)
    });
    match id {
        Some(id) => Ok(id),
        None => {
            paging::destroy_address_space(dir);
            Err("too many threads")
        }
    }
}

/// First kernel code of a program's thread: drop to ring 3 at the entry
/// point. All general registers are cleared so nothing from the kernel
/// leaks into the program.
fn enter_user(entry: usize) {
    unsafe {
        asm!(
            "mov ds, {sel:x}",
            "mov es, {sel:x}",
            "mov fs, {sel:x}",
            "mov gs, {sel:x}",
            "push {sel}",       // SS
            "push {stack}",     // ESP
            "push 0x202",       // EFLAGS: interrupts on, I/O privilege 0
            "push {code}",      // CS
            "push {entry}",     // EIP
            "xor eax, eax",
            "xor ebx, ebx",
            "xor ecx, ecx",
            "xor edx, edx",
            "xor esi, esi",
            "xor edi, edi",
            "xor ebp, ebp",
            "iretd",
            sel = in(reg) USER_DS,
            stack = in(reg) STACK_TOP,
            code = in(reg) USER_CS,
            entry = in(reg) entry,
            options(noreturn),
        );
    }
}

fn notice(text: core::fmt::Arguments) {
    kcolor!(DIM, "[kernel] ");
    kprintln!("{}", text);
}

/// SYS_EXIT: the program is done.
pub fn exit(code: u32) -> ! {
    if code != 0 {
        if let Some((id, name)) = sched::current_summary() {
            notice(format_args!("program {} (thread {}) exited with code {}", name.as_str(), id, code));
        }
    }
    sched::exit_current()
}

/// A processor exception happened in ring 3: end the program, keep the
/// system running.
pub fn on_fault(frame: &Frame, fault_addr: u32) -> ! {
    let (id, name) = sched::current_summary().expect("user fault without a thread");
    kcolor!(DIM, "[kernel] ");
    kcolor!(AMBER, "{}", name.as_str());
    kprintln!(" (thread {}) stopped at {:#010x}:", id, frame.eip);
    match frame.int_no {
        14 => {
            let action = if frame.err & 2 != 0 { "write to" } else { "read from" };
            let stack_bottom = STACK_TOP - STACK_PAGES * PAGE_SIZE;
            let reason = if !(USER_BASE..USER_END).contains(&fault_addr) {
                "kernel memory is off limits"
            } else if (stack_bottom - 0x10_0000..stack_bottom).contains(&fault_addr) {
                "stack overflow"
            } else {
                "address not mapped"
            };
            kprintln!("         tried to {} {:#010x} - {}", action, fault_addr, reason);
        }
        13 => kprintln!("         privileged instruction or protection violation"),
        n => kprintln!("         {}", EXCEPTIONS[n as usize]),
    }
    sched::exit_current()
}
