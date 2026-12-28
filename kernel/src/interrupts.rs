//! Segmentation (GDT, TSS), the interrupt table (IDT), the interrupt
//! controller (PIC) and processor exception handling.

use crate::port::{inb, io_wait, outb};
use crate::util::{self, Racy};
use crate::{apic, console, input, keyboard, kprintln, mouse, paging, process, sched, serial, syscall, timer};
use core::arch::{asm, global_asm};
use core::sync::atomic::{AtomicBool, Ordering};

// --- interrupt entry points in assembly -------------------------------------
//
// Each vector has a short stub that pushes its number (and a zero in place
// of the error code when the processor supplies none) and jumps to the
// common part. That part saves the registers, calls `interrupt_dispatch` in
// Rust and returns with IRET.

global_asm!(
    r#"
.macro ISR_NOERR num
.global isr\num
isr\num:
    push 0
    push \num
    jmp isr_common
.endm

.macro ISR_ERR num
.global isr\num
isr\num:
    push \num
    jmp isr_common
.endm

.section .text
ISR_NOERR 0
ISR_NOERR 1
ISR_NOERR 2
ISR_NOERR 3
ISR_NOERR 4
ISR_NOERR 5
ISR_NOERR 6
ISR_NOERR 7
ISR_ERR   8
ISR_NOERR 9
ISR_ERR   10
ISR_ERR   11
ISR_ERR   12
ISR_ERR   13
ISR_ERR   14
ISR_NOERR 15
ISR_NOERR 16
ISR_ERR   17
ISR_NOERR 18
ISR_NOERR 19
ISR_NOERR 20
ISR_ERR   21
ISR_NOERR 22
ISR_NOERR 23
ISR_NOERR 24
ISR_NOERR 25
ISR_NOERR 26
ISR_NOERR 27
ISR_NOERR 28
ISR_ERR   29
ISR_ERR   30
ISR_NOERR 31
ISR_NOERR 32
ISR_NOERR 33
ISR_NOERR 34
ISR_NOERR 35
ISR_NOERR 36
ISR_NOERR 37
ISR_NOERR 38
ISR_NOERR 39
ISR_NOERR 40
ISR_NOERR 41
ISR_NOERR 42
ISR_NOERR 43
ISR_NOERR 44
ISR_NOERR 45
ISR_NOERR 46
ISR_NOERR 47
ISR_NOERR 48
ISR_NOERR 75

.global isr_default
isr_default:
    push 0
    push 255
    jmp isr_common

isr_common:
    pushad
    mov eax, ds
    push eax
    mov eax, es
    push eax
    mov eax, fs
    push eax
    mov eax, gs
    push eax
    mov ax, 0x10
    mov ds, ax
    mov es, ax
    mov fs, ax
    mov gs, ax
    mov eax, esp
    push eax
    cld
    call interrupt_dispatch
    add esp, 4
    pop eax
    mov gs, ax
    pop eax
    mov fs, ax
    pop eax
    mov es, ax
    pop eax
    mov ds, ax
    popad
    add esp, 8
    iretd

.section .rodata
.balign 4
.global isr_table
isr_table:
    .long isr0, isr1, isr2, isr3, isr4, isr5, isr6, isr7
    .long isr8, isr9, isr10, isr11, isr12, isr13, isr14, isr15
    .long isr16, isr17, isr18, isr19, isr20, isr21, isr22, isr23
    .long isr24, isr25, isr26, isr27, isr28, isr29, isr30, isr31
    .long isr32, isr33, isr34, isr35, isr36, isr37, isr38, isr39
    .long isr40, isr41, isr42, isr43, isr44, isr45, isr46, isr47
    .long isr48
"#
);

extern "C" {
    static isr_table: [u32; 49];
    fn isr_default();
    fn isr75();
}

/// System call vector (0x4B is the letter K).
pub const SYSCALL_VECTOR: u32 = 75;

/// Processor state saved on the stack when an interrupt arrives.
#[repr(C)]
pub struct Frame {
    pub gs: u32,
    pub fs: u32,
    pub es: u32,
    pub ds: u32,
    pub edi: u32,
    pub esi: u32,
    pub ebp: u32,
    pub esp: u32,
    pub ebx: u32,
    pub edx: u32,
    pub ecx: u32,
    pub eax: u32,
    pub int_no: u32,
    pub err: u32,
    pub eip: u32,
    pub cs: u32,
    pub eflags: u32,
    /// Only present when the interrupt came from ring 3.
    pub user_esp: u32,
    pub user_ss: u32,
}

impl Frame {
    pub fn from_user(&self) -> bool {
        self.cs & 3 == 3
    }
}

// --- GDT and TSS -------------------------------------------------------------

#[repr(C, packed)]
struct TablePtr {
    limit: u16,
    base: u32,
}

const KERNEL_CS: u16 = 0x08;
const KERNEL_DS: u16 = 0x10;
pub const USER_CS: u32 = 0x18 | 3;
pub const USER_DS: u32 = 0x20 | 3;
const TSS_SEL: u16 = 0x28;
const FAULT_TSS_SEL: u16 = 0x30;

/// Flat memory model: every segment spans the whole 4 GB. Slots 5 and 6
/// are the task state segments, filled in at run time.
static GDT: Racy<[u64; 7]> = Racy::new([
    0,
    0x00CF_9A00_0000_FFFF, // kernel code
    0x00CF_9200_0000_FFFF, // kernel data
    0x00CF_FA00_0000_FFFF, // user code
    0x00CF_F200_0000_FFFF, // user data
    0,
    0,
]);

#[repr(C, packed)]
struct Tss {
    link: u32,
    esp0: u32,
    ss0: u32,
    esp1: u32,
    ss1: u32,
    esp2: u32,
    ss2: u32,
    cr3: u32,
    eip: u32,
    eflags: u32,
    eax: u32,
    ecx: u32,
    edx: u32,
    ebx: u32,
    esp: u32,
    ebp: u32,
    esi: u32,
    edi: u32,
    es: u32,
    cs: u32,
    ss: u32,
    ds: u32,
    fs: u32,
    gs: u32,
    ldt: u32,
    trap: u16,
    iomap: u16,
}

const TSS_SIZE: usize = core::mem::size_of::<Tss>();

impl Tss {
    const fn empty() -> Tss {
        Tss {
            link: 0, esp0: 0, ss0: 0, esp1: 0, ss1: 0, esp2: 0, ss2: 0, cr3: 0, eip: 0,
            eflags: 0, eax: 0, ecx: 0, edx: 0, ebx: 0, esp: 0, ebp: 0, esi: 0, edi: 0,
            es: 0, cs: 0, ss: 0, ds: 0, fs: 0, gs: 0, ldt: 0, trap: 0,
            // An I/O map offset past the segment limit denies all port access
            // to ring 3.
            iomap: TSS_SIZE as u16,
        }
    }
}

/// The main TSS: tells the processor which kernel stack to switch to when
/// an interrupt arrives while user code is running.
static TSS: Racy<Tss> = Racy::new(Tss::empty());

/// A second task used only for double faults. A double fault usually means
/// the kernel stack is gone, so its handler needs a stack of its own; a
/// hardware task switch is the one mechanism that provides it.
static FAULT_TSS: Racy<Tss> = Racy::new(Tss::empty());
static FAULT_STACK: Racy<[u8; 8192]> = Racy::new([0; 8192]);

fn tss_descriptor(tss: &Tss) -> u64 {
    let base = tss as *const Tss as u64;
    let limit = (TSS_SIZE - 1) as u64;
    (limit & 0xFFFF)
        | ((base & 0xFF_FFFF) << 16)
        | (0x89 << 40) // present, 32-bit available TSS
        | (((limit >> 16) & 0xF) << 48)
        | ((base >> 24) << 56)
}

fn load_gdt() {
    let tss = TSS.get();
    tss.ss0 = KERNEL_DS as u32;

    let fault = FAULT_TSS.get();
    fault.eip = double_fault_task as *const () as u32;
    fault.esp = FAULT_STACK.get().as_ptr() as u32 + 8192;
    fault.eflags = 0x2;
    fault.cs = KERNEL_CS as u32;
    fault.ss = KERNEL_DS as u32;
    fault.ds = KERNEL_DS as u32;
    fault.es = KERNEL_DS as u32;
    fault.fs = KERNEL_DS as u32;
    fault.gs = KERNEL_DS as u32;

    let gdt = GDT.get();
    gdt[5] = tss_descriptor(tss);
    gdt[6] = tss_descriptor(fault);

    let ptr = TablePtr {
        limit: (core::mem::size_of::<[u64; 7]>() - 1) as u16,
        base: gdt.as_ptr() as u32,
    };
    unsafe {
        asm!(
            "lgdt [{ptr}]",
            "push 0x08",
            "lea {tmp}, [2f]",
            "push {tmp}",
            "retf",
            "2:",
            "mov {tmp:x}, 0x10",
            "mov ds, {tmp:x}",
            "mov es, {tmp:x}",
            "mov fs, {tmp:x}",
            "mov gs, {tmp:x}",
            "mov ss, {tmp:x}",
            ptr = in(reg) &raw const ptr,
            tmp = out(reg) _,
        );
        asm!("ltr {sel:x}", sel = in(reg) TSS_SEL, options(nostack));
    }
}

/// Kernel stack to use for the next interrupt from ring 3.
pub fn set_kernel_stack(top: u32) {
    TSS.get().esp0 = top;
}

/// The double fault task must run with paging set up like the kernel's.
pub fn set_fault_address_space(dir: u32) {
    FAULT_TSS.get().cr3 = dir;
}

// --- IDT ---------------------------------------------------------------------

#[repr(C)]
#[derive(Clone, Copy)]
struct Gate {
    offset_low: u16,
    selector: u16,
    zero: u8,
    flags: u8,
    offset_high: u16,
}

impl Gate {
    const EMPTY: Gate = Gate { offset_low: 0, selector: 0, zero: 0, flags: 0, offset_high: 0 };

    /// 32-bit interrupt gate. `ring` is the lowest privilege allowed to
    /// trigger it with an INT instruction.
    fn interrupt(handler: u32, ring: u8) -> Gate {
        Gate {
            offset_low: handler as u16,
            selector: KERNEL_CS,
            zero: 0,
            flags: 0x8E | (ring << 5),
            offset_high: (handler >> 16) as u16,
        }
    }

    /// Task gate: the processor switches to another TSS instead of calling
    /// a handler.
    fn task(selector: u16) -> Gate {
        Gate { offset_low: 0, selector, zero: 0, flags: 0x85, offset_high: 0 }
    }
}

static IDT: Racy<[Gate; 256]> = Racy::new([Gate::EMPTY; 256]);

fn load_idt() {
    let idt = IDT.get();
    for (vector, gate) in idt.iter_mut().enumerate() {
        let handler = if vector < 49 {
            unsafe { isr_table[vector] }
        } else {
            isr_default as *const () as u32
        };
        *gate = Gate::interrupt(handler, 0);
    }
    idt[8] = Gate::task(FAULT_TSS_SEL);
    // The only gate user code may enter directly.
    idt[SYSCALL_VECTOR as usize] = Gate::interrupt(isr75 as *const () as u32, 3);

    let ptr = TablePtr {
        limit: (core::mem::size_of::<[Gate; 256]>() - 1) as u16,
        base: idt.as_ptr() as u32,
    };
    unsafe {
        asm!("lidt [{ptr}]", ptr = in(reg) &raw const ptr, options(nostack));
    }
}

// --- PIC 8259 ----------------------------------------------------------------

const PIC1_CMD: u16 = 0x20;
const PIC1_DATA: u16 = 0x21;
const PIC2_CMD: u16 = 0xA0;
const PIC2_DATA: u16 = 0xA1;

/// The BIOS leaves hardware interrupts on vectors 8-15, which collide with
/// processor exceptions. Move them to 32-47.
fn remap_pic() {
    outb(PIC1_CMD, 0x11);
    io_wait();
    outb(PIC2_CMD, 0x11);
    io_wait();
    outb(PIC1_DATA, 0x20);
    io_wait();
    outb(PIC2_DATA, 0x28);
    io_wait();
    outb(PIC1_DATA, 0x04);
    io_wait();
    outb(PIC2_DATA, 0x02);
    io_wait();
    outb(PIC1_DATA, 0x01);
    io_wait();
    outb(PIC2_DATA, 0x01);
    io_wait();
    // Listen to the clock (IRQ0), keyboard (IRQ1) and COM1 (IRQ4);
    // IRQ2 is the link to the second controller.
    outb(PIC1_DATA, 0b1110_1000);
    // On the second controller: the PS/2 mouse (IRQ12).
    outb(PIC2_DATA, 0b1110_1111);
}

/// Set once interrupts come from the I/O APIC instead of the 8259.
static WITHOUT_PIC: AtomicBool = AtomicBool::new(false);

fn end_of_interrupt(irq: u32) {
    if WITHOUT_PIC.load(Ordering::Relaxed) {
        apic::end_of_interrupt();
        return;
    }
    if irq >= 8 {
        outb(PIC2_CMD, 0x20);
    }
    outb(PIC1_CMD, 0x20);
}

/// Is there an 8259 at all? Its mask register remembers what is written.
pub fn pic_present() -> bool {
    util::without_interrupts(|| {
        let saved = inb(PIC1_DATA);
        let remembers = [0xAA, 0x55].into_iter().all(|pattern| {
            outb(PIC1_DATA, pattern);
            io_wait();
            inb(PIC1_DATA) == pattern
        });
        outb(PIC1_DATA, saved);
        remembers
    })
}

/// Stop listening to the 8253's line; another timer has taken over.
pub fn stop_old_clock() {
    util::without_interrupts(|| outb(PIC1_DATA, inb(PIC1_DATA) | 1));
}

pub fn leave_pic() {
    WITHOUT_PIC.store(true, Ordering::Relaxed);
}

/// Is this interrupt really in service? (IRQ7 and IRQ15 can be raised
/// spuriously by line noise.)
fn in_service(cmd_port: u16) -> bool {
    outb(cmd_port, 0x0B);
    inb(cmd_port) & 0x80 != 0
}

/// Drivers by line. PCI devices share lines, so each has room for several,
/// and every driver on a line is told.
static IRQ_HANDLERS: Racy<[[Option<fn()>; 4]; 16]> = Racy::new([[None; 4]; 16]);

/// Attach a driver to a hardware interrupt line and start listening to it.
/// Lines with a fixed owner (clock, keyboard, COM1, mouse) are refused.
pub fn set_irq_handler(irq: u8, handler: fn()) -> bool {
    // Through the I/O APIC, the lines of PCI devices are wired in ways only
    // the firmware's tables describe; drivers then work by polling.
    if !matches!(irq, 3 | 5 | 9 | 10 | 11) || WITHOUT_PIC.load(Ordering::Relaxed) {
        return false;
    }
    util::without_interrupts(|| {
        let handlers = &mut IRQ_HANDLERS.get()[irq as usize];
        if handlers.iter().flatten().any(|&known| known as usize == handler as usize) {
            return true;
        }
        let Some(free) = handlers.iter_mut().find(|h| h.is_none()) else {
            return false;
        };
        *free = Some(handler);
        if irq < 8 {
            outb(PIC1_DATA, inb(PIC1_DATA) & !(1 << irq));
        } else {
            outb(PIC2_DATA, inb(PIC2_DATA) & !(1 << (irq - 8)));
        }
        true
    })
}

pub fn init() {
    load_gdt();
    load_idt();
    remap_pic();
}

// --- dispatch ----------------------------------------------------------------

#[no_mangle]
extern "C" fn interrupt_dispatch(frame: &mut Frame) {
    // The exact moment of every hardware interrupt feeds the random
    // number generator.
    if (32..=apic::TIMER_VECTOR).contains(&frame.int_no) {
        crate::crypto::random::event(frame.int_no);
    }
    match frame.int_no {
        0..=31 => exception(frame),
        32 => {
            timer::on_tick();
            end_of_interrupt(0);
            sched::on_tick();
        }
        33 => {
            keyboard::on_irq();
            end_of_interrupt(1);
        }
        36 => {
            input::on_serial_irq();
            end_of_interrupt(4);
        }
        44 => {
            mouse::on_irq();
            end_of_interrupt(12);
        }
        39 => {
            if in_service(PIC1_CMD) {
                end_of_interrupt(7);
            }
        }
        47 => {
            if in_service(PIC2_CMD) {
                end_of_interrupt(15);
            } else {
                outb(PIC1_CMD, 0x20);
            }
        }
        34..=43 | 45 | 46 => {
            let irq = frame.int_no - 32;
            for handler in IRQ_HANDLERS.get()[irq as usize].into_iter().flatten() {
                handler();
            }
            end_of_interrupt(irq);
        }
        apic::TIMER_VECTOR => {
            timer::on_tick();
            apic::end_of_interrupt();
            sched::on_tick();
        }
        SYSCALL_VECTOR => syscall::dispatch(frame),
        _ => {}
    }
}

pub const EXCEPTIONS: [&str; 32] = [
    "#DE divide error",
    "#DB debug trap",
    "NMI non-maskable interrupt",
    "#BP breakpoint",
    "#OF overflow",
    "#BR bound range exceeded",
    "#UD invalid opcode",
    "#NM device not available",
    "#DF double fault",
    "coprocessor segment overrun",
    "#TS invalid TSS",
    "#NP segment not present",
    "#SS stack segment fault",
    "#GP general protection fault",
    "#PF page fault",
    "(reserved)",
    "#MF x87 floating-point error",
    "#AC alignment check",
    "#MC machine check",
    "#XM SIMD floating-point error",
    "#VE virtualization exception",
    "#CP control protection exception",
    "(reserved)",
    "(reserved)",
    "(reserved)",
    "(reserved)",
    "(reserved)",
    "(reserved)",
    "(reserved)",
    "(reserved)",
    "#SX security exception",
    "(reserved)",
];

fn read_cr2() -> u32 {
    let cr2: u32;
    unsafe {
        asm!("mov {r}, cr2", r = out(reg) cr2, options(nomem, nostack, preserves_flags));
    }
    cr2
}

fn exception(frame: &Frame) {
    let cr2 = read_cr2();

    // A fault in user code is the program's problem, not the kernel's.
    if frame.from_user() {
        process::on_fault(frame, cr2);
    }

    util::cli();
    serial::write_str("\n");
    console::panic_screen();
    kprintln!("  KairOS - processor exception in the kernel");
    kprintln!();
    kprintln!("  {}", EXCEPTIONS[frame.int_no as usize]);
    kprintln!("  vector {}, error code {:#010x}", frame.int_no, frame.err);
    if frame.int_no == 14 {
        let action = if frame.err & 2 != 0 { "write to" } else { "read from" };
        let cause = if paging::is_stack_guard(cr2) {
            "kernel stack overflow"
        } else if cr2 < paging::PAGE_SIZE {
            "null pointer"
        } else if frame.err & 1 != 0 {
            "protection violation"
        } else {
            "page not mapped"
        };
        kprintln!("  {} address {:#010x}: {}", action, cr2, cause);
    }
    kprintln!();
    kprintln!("  EIP {:#010x}   CS {:#06x}   EFLAGS {:#010x}", frame.eip, frame.cs & 0xFFFF, frame.eflags);
    kprintln!("  EAX {:#010x}   EBX {:#010x}   ECX {:#010x}   EDX {:#010x}", frame.eax, frame.ebx, frame.ecx, frame.edx);
    kprintln!("  ESI {:#010x}   EDI {:#010x}   EBP {:#010x}   ESP {:#010x}", frame.esi, frame.edi, frame.ebp, frame.esp);
    kprintln!("  CR2 {:#010x}", cr2);
    if let Some((id, name)) = sched::current_summary() {
        kprintln!("  thread {} ({})", id, name.as_str());
    }
    kprintln!();
    kprintln!("  System halted. Power the computer off and on again.");
    util::halt_forever()
}

/// Entry point of the double fault task. Runs on its own stack; the state
/// of the code that faulted was saved by the processor in the main TSS.
extern "C" fn double_fault_task() -> ! {
    let tss = TSS.get();
    let (eip, esp) = (tss.eip, tss.esp);
    serial::write_str("\n");
    console::panic_screen();
    kprintln!("  KairOS - double fault");
    kprintln!();
    if paging::is_stack_guard(read_cr2()) {
        kprintln!("  kernel stack overflow");
    } else {
        kprintln!("  the kernel could not deliver an exception");
    }
    kprintln!();
    kprintln!("  EIP {:#010x}   ESP {:#010x}   CR2 {:#010x}", eip, esp, read_cr2());
    if let Some((id, name)) = sched::current_summary() {
        kprintln!("  thread {} ({})", id, name.as_str());
    }
    kprintln!();
    kprintln!("  System halted. Power the computer off and on again.");
    util::halt_forever()
}
