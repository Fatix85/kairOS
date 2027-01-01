//! Threads and the scheduler.
//!
//! Every thread has its own kernel stack. Kernel threads run entirely in
//! ring 0; a user program is a thread with its own address space that
//! spends most of its time in ring 3. Threads are switched round-robin,
//! preemptively, from the clock interrupt.

use crate::util::{self, FmtBuf, Racy};
use crate::{boot, interrupts, paging, timer};
use core::arch::global_asm;
use core::fmt::Write;
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};

pub const MAX_THREADS: usize = 32;

/// Clock ticks a thread may run before another one gets its turn.
const TIME_SLICE: u32 = 2;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum State {
    Ready,
    Running,
    /// Waiting for the clock to reach `wake_at`.
    Sleeping,
    /// Waiting for any event (a key, a thread ending).
    Waiting,
    /// Finished; resources are released by the next thread that runs.
    Dead,
}

impl State {
    pub fn name(self) -> &'static str {
        match self {
            State::Ready => tr!("ready" | "gotowy"),
            State::Running => tr!("running" | "działa"),
            State::Sleeping => tr!("sleeping" | "śpi"),
            State::Waiting => tr!("waiting" | "czeka"),
            State::Dead => tr!("dead" | "martwy"),
        }
    }
}

struct Thread {
    id: u32,
    name: FmtBuf<24>,
    state: State,
    /// Saved stack pointer while the thread is not running.
    esp: u32,
    stack_top: u32,
    /// Slot in the kernel stack window; None for the boot stack.
    stack_slot: Option<usize>,
    page_dir: u32,
    user: bool,
    idle: bool,
    wake_at: u32,
    /// A waiting thread with a deadline is also woken by the clock.
    timed: bool,
    cpu_ticks: u32,
    entry: fn(usize),
    arg: usize,
    /// Text handed to a program when it was started.
    param: FmtBuf<96>,
}

static THREADS: Racy<[Option<Thread>; MAX_THREADS]> = Racy::new([const { None }; MAX_THREADS]);
static CURRENT: Racy<usize> = Racy::new(0);
static SLICE_LEFT: Racy<u32> = Racy::new(TIME_SLICE);
static ACTIVE: AtomicBool = AtomicBool::new(false);
static NEXT_ID: AtomicU32 = AtomicU32::new(1);

// Switch kernel stacks: save callee-saved registers and flags of the
// outgoing thread, store its stack pointer, load the incoming one's and
// restore its registers. Returns into whatever the incoming thread was
// doing when it was switched out.
global_asm!(
    r#"
.section .text
.global context_switch
context_switch:
    mov eax, [esp + 4]
    mov edx, [esp + 8]
    pushfd
    push ebp
    push ebx
    push esi
    push edi
    mov [eax], esp
    mov esp, edx
    pop edi
    pop esi
    pop ebx
    pop ebp
    popfd
    ret
"#
);

extern "C" {
    fn context_switch(save_esp: *mut u32, load_esp: u32);
}

pub fn active() -> bool {
    ACTIVE.load(Ordering::Relaxed)
}

fn current() -> &'static mut Thread {
    THREADS.get()[*CURRENT.get()].as_mut().expect("no current thread")
}

fn idle_thread(_: usize) {
    loop {
        util::hlt();
    }
}

/// Turn the code that is running now into the first thread and start
/// scheduling.
pub fn init(name: &str) {
    let (_, stack_top) = boot::boot_stack();
    let mut thread_name = FmtBuf::new();
    let _ = thread_name.write_str(name);
    THREADS.get()[0] = Some(Thread {
        id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
        name: thread_name,
        state: State::Running,
        esp: 0,
        stack_top,
        stack_slot: None,
        page_dir: paging::kernel_dir(),
        user: false,
        idle: false,
        wake_at: 0,
        timed: false,
        cpu_ticks: 0,
        entry: idle_thread,
        arg: 0,
        param: FmtBuf::new(),
    });
    *CURRENT.get() = 0;
    interrupts::set_kernel_stack(stack_top);
    let idle = spawn("idle", paging::kernel_dir(), false, idle_thread, 0).expect("cannot create idle thread");
    util::without_interrupts(|| {
        if let Some(thread) = find(idle) {
            thread.idle = true;
        }
    });
    ACTIVE.store(true, Ordering::Relaxed);
}

fn find(id: u32) -> Option<&'static mut Thread> {
    THREADS.get().iter_mut().flatten().find(|t| t.id == id)
}

/// First code a new thread runs.
extern "C" fn thread_trampoline() -> ! {
    util::sti();
    let (entry, arg) = {
        let thread = current();
        (thread.entry, thread.arg)
    };
    entry(arg);
    exit_current()
}

/// Create a thread. `page_dir` is its address space; for kernel threads
/// that is the kernel's own. Returns the thread id.
pub fn spawn(name: &str, page_dir: u32, user: bool, entry: fn(usize), arg: usize) -> Option<u32> {
    let (slot, stack_top) = paging::alloc_stack()?;

    // Build the stack so that the first switch to this thread "returns"
    // into the trampoline: edi, esi, ebx, ebp, eflags, return address, and
    // a dummy return address for the trampoline itself.
    let initial: [u32; 7] = [0, 0, 0, 0, 0x2, thread_trampoline as *const () as u32, 0];
    let esp = stack_top - core::mem::size_of_val(&initial) as u32;
    unsafe { (esp as *mut [u32; 7]).write(initial) };

    let mut thread_name = FmtBuf::new();
    let _ = thread_name.write_str(name);
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let thread = Thread {
        id,
        name: thread_name,
        state: State::Ready,
        esp,
        stack_top,
        stack_slot: Some(slot),
        page_dir,
        user,
        idle: false,
        wake_at: 0,
        timed: false,
        cpu_ticks: 0,
        entry,
        arg,
        param: FmtBuf::new(),
    };

    let placed = util::without_interrupts(|| {
        let free = THREADS.get().iter_mut().find(|t| t.is_none())?;
        *free = Some(thread);
        Some(())
    });
    if placed.is_none() {
        paging::free_stack(slot);
        return None;
    }
    Some(id)
}

pub fn spawn_kernel(name: &str, entry: fn(usize), arg: usize) -> Option<u32> {
    spawn(name, paging::kernel_dir(), false, entry, arg)
}

/// Pick the next thread to run and switch to it. Interrupts must be off.
fn schedule() {
    let threads = THREADS.get();
    let cur = *CURRENT.get();

    let mut next = None;
    let mut idle = None;
    for offset in 1..=MAX_THREADS {
        let i = (cur + offset) % MAX_THREADS;
        match &threads[i] {
            Some(t) if t.state == State::Ready && t.idle => idle = Some(i),
            Some(t) if t.state == State::Ready => {
                next = Some(i);
                break;
            }
            _ => {}
        }
    }
    let cur_runnable = threads[cur].as_ref().is_some_and(|t| t.state == State::Running);
    let next = match next {
        Some(i) => i,
        // Nothing else wants the processor: keep going, or fall back to
        // the idle thread if the current one cannot continue.
        None if cur_runnable => cur,
        None => idle.expect("no runnable thread"),
    };
    *SLICE_LEFT.get() = TIME_SLICE;
    if next == cur {
        return;
    }

    let save_esp: *mut u32 = {
        let prev = threads[cur].as_mut().expect("no current thread");
        if prev.state == State::Running {
            prev.state = State::Ready;
        }
        &raw mut prev.esp
    };
    let (load_esp, stack_top, page_dir) = {
        let thread = threads[next].as_mut().expect("scheduled an empty slot");
        thread.state = State::Running;
        (thread.esp, thread.stack_top, thread.page_dir)
    };
    *CURRENT.get() = next;
    interrupts::set_kernel_stack(stack_top);
    paging::switch_to(page_dir);
    unsafe { context_switch(save_esp, load_esp) };

    // Running again, possibly much later. Clean up after finished threads.
    reap();
}

/// Release the resources of dead threads. Runs in the context of a live
/// thread, never on the stack or in the address space being freed.
fn reap() {
    let cur = *CURRENT.get();
    for (i, slot) in THREADS.get().iter_mut().enumerate() {
        if i == cur || !slot.as_ref().is_some_and(|t| t.state == State::Dead) {
            continue;
        }
        if let Some(thread) = slot.take() {
            if let Some(stack) = thread.stack_slot {
                paging::free_stack(stack);
            }
            if thread.user {
                paging::destroy_address_space(thread.page_dir);
            }
        }
    }
}

/// Called from the clock interrupt, after it was acknowledged.
pub fn on_tick() {
    if !active() {
        return;
    }
    let now = timer::ticks();
    for thread in THREADS.get().iter_mut().flatten() {
        let on_clock = thread.state == State::Sleeping || (thread.state == State::Waiting && thread.timed);
        if on_clock && now.wrapping_sub(thread.wake_at) < u32::MAX / 2 {
            thread.state = State::Ready;
        }
    }
    let thread = current();
    thread.cpu_ticks += 1;
    let slice = SLICE_LEFT.get();
    *slice = slice.saturating_sub(1);
    // The idle thread gives way on every tick; others when their slice ends.
    if *slice == 0 || thread.idle {
        schedule();
    }
}

/// Give up the processor voluntarily.
pub fn yield_now() {
    util::without_interrupts(schedule);
}

pub fn sleep_ticks(ticks: u32) {
    util::without_interrupts(|| {
        let thread = current();
        thread.wake_at = timer::ticks().wrapping_add(ticks.max(1));
        thread.state = State::Sleeping;
        schedule();
    });
}

/// Sleep until `condition` yields a value. The condition is re-checked
/// after every event; checking and going to sleep happen with interrupts
/// off, so no wake-up can be lost in between.
pub fn wait_until<T>(mut condition: impl FnMut() -> Option<T>) -> T {
    loop {
        let result = util::without_interrupts(|| {
            if let Some(value) = condition() {
                return Some(value);
            }
            if active() {
                current().state = State::Waiting;
                schedule();
            }
            None
        });
        match result {
            Some(value) => return value,
            None if !active() => util::hlt(),
            None => {}
        }
    }
}

/// Like `wait_until`, but gives up after `ticks` clock ticks.
pub fn wait_until_timeout<T>(mut condition: impl FnMut() -> Option<T>, ticks: u32) -> Option<T> {
    let deadline = timer::ticks().wrapping_add(ticks.max(1));
    loop {
        let result = util::without_interrupts(|| {
            if let Some(value) = condition() {
                return Some(value);
            }
            let thread = current();
            thread.wake_at = deadline;
            thread.timed = true;
            thread.state = State::Waiting;
            schedule();
            current().timed = false;
            None
        });
        if result.is_some() {
            return result;
        }
        if timer::ticks().wrapping_sub(deadline) < u32::MAX / 2 {
            return condition();
        }
    }
}

/// A lock that puts waiting threads to sleep. For things that take time,
/// like disk access, where keeping interrupts off is not an option.
pub struct Mutex {
    locked: AtomicBool,
}

impl Mutex {
    pub const fn new() -> Mutex {
        Mutex { locked: AtomicBool::new(false) }
    }

    /// Run `f` if the lock is free right now.
    pub fn try_with<R>(&self, f: impl FnOnce() -> R) -> Option<R> {
        if self.locked.swap(true, Ordering::Acquire) {
            return None;
        }
        let result = f();
        self.locked.store(false, Ordering::Release);
        notify_all();
        Some(result)
    }

    /// Run `f` while holding the lock.
    pub fn with<R>(&self, f: impl FnOnce() -> R) -> R {
        wait_until(|| (!self.locked.swap(true, Ordering::Acquire)).then_some(()));
        let result = f();
        self.locked.store(false, Ordering::Release);
        notify_all();
        result
    }
}

/// Wake every waiting thread so it can re-check its condition.
pub fn notify_all() {
    if !active() {
        return;
    }
    util::without_interrupts(|| {
        for thread in THREADS.get().iter_mut().flatten() {
            if thread.state == State::Waiting {
                thread.state = State::Ready;
            }
        }
    });
}

/// End the calling thread.
pub fn exit_current() -> ! {
    util::cli();
    current().state = State::Dead;
    notify_all();
    schedule();
    unreachable!("a dead thread was scheduled")
}

/// End another thread. Only user programs can be killed this way.
pub fn kill(id: u32) -> Result<(), &'static str> {
    util::without_interrupts(|| {
        let me = current().id;
        let thread = find(id).filter(|t| t.state != State::Dead).ok_or(tr!("no such thread" | "nie ma takiego wątku"))?;
        if !thread.user {
            return Err(tr!("kernel threads cannot be killed" | "wątków jądra nie można zatrzymać"));
        }
        if thread.id == me {
            return Err(tr!("a thread cannot kill itself this way" | "wątek nie może zatrzymać się w ten sposób"));
        }
        thread.state = State::Dead;
        notify_all();
        Ok(())
    })
}

pub fn alive(id: u32) -> bool {
    util::without_interrupts(|| find(id).is_some_and(|t| t.state != State::Dead))
}

/// Set the start-up text of a program that has not run yet.
pub fn set_param(id: u32, text: &str) {
    util::without_interrupts(|| {
        if let Some(thread) = find(id) {
            thread.param = FmtBuf::new();
            let _ = thread.param.write_str(text);
        }
    });
}

/// The text the running program was started with.
pub fn current_param() -> FmtBuf<96> {
    let mut copy = FmtBuf::new();
    let _ = copy.write_str(current().param.as_str());
    copy
}

pub fn current_id() -> u32 {
    current().id
}

pub fn current_dir() -> u32 {
    current().page_dir
}

/// Id and name of the running thread, if scheduling has started.
pub fn current_summary() -> Option<(u32, FmtBuf<24>)> {
    if !active() {
        return None;
    }
    let thread = THREADS.get()[*CURRENT.get()].as_ref()?;
    let mut name = FmtBuf::new();
    let _ = name.write_str(thread.name.as_str());
    Some((thread.id, name))
}

/// Release finished threads right now instead of at the next switch.
pub fn collect() {
    util::without_interrupts(reap);
}

pub struct Info {
    pub id: u32,
    pub name: FmtBuf<24>,
    pub state: State,
    pub user: bool,
    pub cpu_ticks: u32,
}

/// Snapshot of all threads, for the `threads` command.
pub fn list(mut each: impl FnMut(&Info)) {
    for i in 0..MAX_THREADS {
        let info = util::without_interrupts(|| {
            THREADS.get()[i].as_ref().map(|t| {
                let mut name = FmtBuf::new();
                let _ = name.write_str(t.name.as_str());
                Info { id: t.id, name, state: t.state, user: t.user, cpu_ticks: t.cpu_ticks }
            })
        });
        if let Some(info) = info {
            each(&info);
        }
    }
}
