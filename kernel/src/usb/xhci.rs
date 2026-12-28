//! xHCI: the USB controller of every computer made since about 2012. One
//! controller serves devices of all speeds.
//!
//! The controller and the driver talk through rings of 16-byte records
//! (TRBs) in ordinary memory: one ring for commands, one per endpoint for
//! transfers, and one on which the controller reports what happened. A
//! record is new to its reader when its lowest control bit (the cycle bit)
//! differs from the previous round.

use crate::pci;
use crate::{memory, paging, timer, util};
use core::ptr::{read_volatile, write_volatile};
use core::sync::atomic::{fence, Ordering};

const RING_ENTRIES: usize = 256; // one 4 KB frame

// Record types.
const NORMAL: u32 = 1;
const SETUP: u32 = 2;
const DATA: u32 = 3;
const STATUS: u32 = 4;
const LINK: u32 = 6;
const ENABLE_SLOT: u32 = 9;
const DISABLE_SLOT: u32 = 10;
const ADDRESS_DEVICE: u32 = 11;
const CONFIGURE_ENDPOINT: u32 = 12;
const EVALUATE_CONTEXT: u32 = 13;
const RESET_ENDPOINT: u32 = 14;
const STOP_ENDPOINT: u32 = 15;
const SET_DEQUEUE: u32 = 16;
const TRANSFER_EVENT: u32 = 32;
const COMMAND_EVENT: u32 = 33;

const TOGGLE_CYCLE: u32 = 1 << 1;
const SHORT_REPORT: u32 = 1 << 2;
const ON_COMPLETION: u32 = 1 << 5;
const IMMEDIATE: u32 = 1 << 6;
const DIRECTION_IN: u32 = 1 << 16;

// Completion codes.
pub const SUCCESS: u8 = 1;
pub const STALL: u8 = 6;
pub const SHORT_PACKET: u8 = 13;

// Operational registers.
const USBCMD: u32 = 0x00;
const USBSTS: u32 = 0x04;
const CRCR: u32 = 0x18;
const DCBAAP: u32 = 0x30;
const CONFIG: u32 = 0x38;
const PORTS: u32 = 0x400;

const RUN: u32 = 1 << 0;
const RESET: u32 = 1 << 1;
const INTERRUPTS: u32 = 1 << 2;
const HALTED: u32 = 1 << 0;
const EVENT_INTERRUPT: u32 = 1 << 3;
const NOT_READY: u32 = 1 << 11;

// Port status bits.
pub const CONNECTED: u32 = 1 << 0;
const ENABLED: u32 = 1 << 1;
const PORT_RESET: u32 = 1 << 4;
const POWER: u32 = 1 << 9;
const CONNECT_CHANGE: u32 = 1 << 17;
const RESET_CHANGE: u32 = 1 << 21;
const ALL_CHANGES: u32 = 0x7F << 17;
/// Bits to write back as they are; the rest act when written as 1.
const PORT_KEEP: u32 = 0x0E00_C200;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Error {
    NoMemory,
    /// The device or the controller did not answer in time.
    Timeout,
    /// The device refused the request.
    Stall,
    /// Another completion code from the controller.
    Failed(u8),
    /// The device's description of itself makes no sense.
    Malformed,
}

pub type Result<T> = core::result::Result<T, Error>;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Speed {
    Full = 1,
    Low = 2,
    High = 3,
    Super = 4,
    SuperPlus = 5,
}

impl Speed {
    pub fn from_id(id: u32) -> Option<Speed> {
        Some(match id {
            1 => Speed::Full,
            2 => Speed::Low,
            3 => Speed::High,
            4 => Speed::Super,
            5..=7 => Speed::SuperPlus,
            _ => return None,
        })
    }

    pub fn text(self) -> &'static str {
        match self {
            Speed::Low => "1.5 Mb/s",
            Speed::Full => "12 Mb/s",
            Speed::High => "480 Mb/s",
            Speed::Super => "5 Gb/s",
            Speed::SuperPlus => "10 Gb/s",
        }
    }

    pub fn is_super(self) -> bool {
        matches!(self, Speed::Super | Speed::SuperPlus)
    }
}

#[repr(C)]
struct Trb {
    parameter: u64,
    status: u32,
    control: u32,
}

/// A ring the driver writes and the controller reads.
pub struct Ring {
    base: u32,
    next: usize,
    cycle: u32,
}

impl Ring {
    fn new() -> Result<Ring> {
        let base = memory::alloc_zeroed_frame().ok_or(Error::NoMemory)?;
        Ok(Ring { base, next: 0, cycle: 1 })
    }

    /// Add a record; returns its address, which completion events quote.
    fn push(&mut self, parameter: u64, status: u32, control: u32) -> u32 {
        let address = self.base + self.next as u32 * 16;
        unsafe { put(address, parameter, status, control | self.cycle) };
        self.next += 1;
        if self.next == RING_ENTRIES - 1 {
            // The last record leads back to the first.
            unsafe { put(self.base + self.next as u32 * 16, self.base as u64, 0, LINK << 10 | TOGGLE_CYCLE | self.cycle) };
            self.next = 0;
            self.cycle ^= 1;
        }
        address
    }

    /// Where the controller is to continue, with the cycle bit.
    fn position(&self) -> u64 {
        (self.base + self.next as u32 * 16) as u64 | self.cycle as u64
    }

    fn free(&self) {
        memory::free_frame(self.base);
    }
}

/// Write a record so that it becomes valid as a whole.
unsafe fn put(address: u32, parameter: u64, status: u32, control: u32) {
    let trb = address as *mut Trb;
    write_volatile(&raw mut (*trb).parameter, parameter);
    write_volatile(&raw mut (*trb).status, status);
    fence(Ordering::SeqCst);
    write_volatile(&raw mut (*trb).control, control);
}

/// One direction of data flow to or from a device, owned by its driver.
pub struct Pipe {
    pub controller: usize,
    pub slot: u8,
    /// Number of the endpoint inside the controller: 2 x number + (1 if in).
    pub index: u8,
    pub packet: u16,
    /// The endpoint address the device knows (bit 7: towards the computer).
    pub address: u8,
    ring: Ring,
    doorbell: u32,
}

impl Pipe {
    /// Hand a buffer to the controller: to be filled, or to be sent. The
    /// buffer must not cross a 64 KB boundary.
    pub fn submit(&mut self, buffer: u32, length: usize) {
        self.queue(buffer, length, ON_COMPLETION | SHORT_REPORT);
    }

    /// The same without a report at the end.
    pub fn submit_quietly(&mut self, buffer: u32, length: usize) {
        self.queue(buffer, length, 0);
    }

    fn queue(&mut self, buffer: u32, length: usize, flags: u32) {
        util::without_interrupts(|| {
            self.ring.push(buffer as u64, length as u32, NORMAL << 10 | flags);
            fence(Ordering::SeqCst);
            unsafe { write_volatile(self.doorbell as *mut u32, self.index as u32) };
        });
    }

    pub fn owns(&self, event: &Event) -> bool {
        event.controller == self.controller && event.slot == self.slot && event.endpoint == self.index
    }
}

impl Drop for Pipe {
    fn drop(&mut self) {
        self.ring.free();
    }
}

/// A finished transfer.
#[derive(Clone, Copy)]
pub struct Event {
    pub controller: usize,
    pub slot: u8,
    pub endpoint: u8,
    pub code: u8,
    /// Bytes of the buffer left unused.
    pub left: u32,
    /// The buffer handed over with `submit`.
    pub buffer: u32,
    record: u32,
}

impl Event {
    pub fn ok(&self) -> bool {
        matches!(self.code, SUCCESS | SHORT_PACKET)
    }
}

/// What the controller must know about an endpoint.
#[derive(Clone, Copy, Debug)]
pub struct EndpointInfo {
    pub address: u8,
    /// 2 = bulk, 3 = interrupt.
    pub kind: u8,
    pub packet: u16,
    pub interval: u8,
    pub burst: u8,
}

impl EndpointInfo {
    pub fn is_in(&self) -> bool {
        self.address & 0x80 != 0
    }

    fn index(&self) -> u8 {
        (self.address & 0xF) * 2 + self.is_in() as u8
    }
}

/// Where a device is attached.
#[derive(Clone, Copy)]
pub struct Place {
    pub root_port: u8,
    /// Port numbers of the hubs on the way, 4 bits each.
    pub route: u32,
    pub depth: u8,
    pub speed: Speed,
    /// For a slow device behind a fast hub: that hub's slot and port.
    pub translator: Option<(u8, u8)>,
}

pub struct Controller {
    number: usize,
    pub vendor: u16,
    pub device: u16,
    operational: u32,
    runtime: u32,
    doorbells: u32,
    pub ports: u8,
    context_size: u32,
    contexts: *mut u64,
    commands: Ring,
    events: u32,
    event_next: usize,
    event_cycle: u32,
    /// Report of the last command: (record, code, slot).
    command_done: Option<(u32, u8, u8)>,
    /// Report of the last control transfer.
    control_done: Option<Event>,
    /// Control endpoint rings, by slot.
    control_rings: [Option<Ring>; 64],
    /// The controller stopped working; leave it alone.
    pub dead: bool,
}

fn read(address: u32) -> u32 {
    unsafe { read_volatile(address as *const u32) }
}

fn write(address: u32, value: u32) {
    unsafe { write_volatile(address as *mut u32, value) }
}

fn write64(address: u32, value: u64) {
    write(address, value as u32);
    write(address + 4, (value >> 32) as u32);
}

/// Wait for a condition, up to `ms` milliseconds.
fn wait(ms: u32, mut condition: impl FnMut() -> bool) -> bool {
    let start = timer::ticks();
    let limit = timer::ms_to_ticks(ms) + 1;
    loop {
        if condition() {
            return true;
        }
        if timer::ticks().wrapping_sub(start) > limit {
            return condition();
        }
        // Most answers take microseconds; afterwards let others run.
        for _ in 0..2000 {
            core::hint::spin_loop();
        }
        if timer::ticks() != start {
            timer::sleep_ms(1);
        }
    }
}

/// Take the controller over from the firmware, which may be driving it to
/// make USB keyboards look like PS/2 ones.
fn take_from_firmware(base: u32, capabilities: u32) {
    let mut at = (capabilities >> 16) * 4;
    let mut address = base;
    for _ in 0..64 {
        if at == 0 {
            return;
        }
        address += at;
        let header = read(address);
        if header & 0xFF == 1 {
            write(address, header | 1 << 24);
            wait(1000, || read(address) & 1 << 16 == 0);
            // No more management interrupts for the firmware; clear what
            // is pending (bits that act when written as 1).
            let control = read(address + 4);
            write(address + 4, control & 0x000E_1FEE | 0xE000_0000);
            return;
        }
        at = (header >> 8 & 0xFF) * 4;
    }
}

impl Controller {
    pub fn start(number: usize, pci: &pci::Device) -> Option<Controller> {
        let bar = pci.memory_bar(0)?;
        pci.enable();
        let base = paging::map_device(bar, 0x10000)?;
        let capability_length = read(base) & 0xFF;
        let (structure1, structure2) = (read(base + 0x04), read(base + 0x08));
        let capabilities = read(base + 0x10);
        let operational = base + capability_length;
        let ports = (structure1 >> 24) as u8;
        let slots = (structure1 & 0xFF).min(63);
        take_from_firmware(base, capabilities);

        // Stop, then reset.
        write(operational + USBCMD, read(operational + USBCMD) & !(RUN | INTERRUPTS));
        if !wait(100, || read(operational + USBSTS) & HALTED != 0) {
            return None;
        }
        write(operational + USBCMD, RESET);
        timer::sleep_ms(10);
        if !wait(1000, || read(operational + USBCMD) & RESET == 0 && read(operational + USBSTS) & NOT_READY == 0) {
            return None;
        }

        // Table of device contexts; entry 0 lists memory the controller
        // wants for itself.
        let contexts = memory::alloc_zeroed_frame()? as *mut u64;
        let scratch = (structure2 >> 21 & 0x1F) << 5 | structure2 >> 27;
        if scratch > 0 {
            let list = memory::alloc_contiguous((scratch as usize * 8).div_ceil(4096))?;
            for i in 0..scratch {
                let frame = memory::alloc_zeroed_frame()?;
                unsafe { ((list + i * 8) as *mut u64).write_volatile(frame as u64) };
            }
            unsafe { contexts.write_volatile(list as u64) };
        }
        let commands = Ring::new().ok()?;
        let events = memory::alloc_zeroed_frame()?;
        // The table of event ring parts: one part, all of the frame.
        let parts = memory::alloc_zeroed_frame()?;
        unsafe {
            (parts as *mut u64).write_volatile(events as u64);
            ((parts + 8) as *mut u32).write_volatile(RING_ENTRIES as u32);
        }

        let mut controller = Controller {
            number,
            vendor: pci.vendor,
            device: pci.device,
            operational,
            runtime: base + (read(base + 0x18) & !0x1F),
            doorbells: base + (read(base + 0x14) & !0x3),
            ports,
            context_size: if capabilities & 1 << 2 != 0 { 64 } else { 32 },
            contexts,
            commands,
            events,
            event_next: 0,
            event_cycle: 1,
            command_done: None,
            control_done: None,
            control_rings: [const { None }; 64],
            dead: false,
        };
        write(operational + CONFIG, slots);
        write64(operational + DCBAAP, contexts as u32 as u64);
        write64(operational + CRCR, controller.commands.position());
        let interrupter = controller.runtime + 0x20;
        write(interrupter + 0x08, 1);
        write64(interrupter + 0x18, events as u64 | 1 << 3);
        write64(interrupter + 0x10, parts as u64);
        // At most one interrupt per 0.25 ms (counted in 250 ns).
        write(interrupter + 0x04, 1000);
        write(interrupter, 0x3);
        write(operational + USBCMD, RUN | INTERRUPTS);
        if !wait(100, || read(operational + USBSTS) & HALTED == 0) {
            return None;
        }
        for port in 1..=ports {
            let status = controller.port(port);
            if status & POWER == 0 {
                controller.set_port(port, POWER);
            }
        }
        // A command that does nothing useful shows whether the rings work.
        controller.command(23, 0, 0).ok()?;
        Some(controller)
    }

    // --- interrupts and events ---------------------------------------------

    /// Quiet the interrupt line. Safe to call at any time.
    pub fn acknowledge(&self) {
        let status = read(self.operational + USBSTS);
        if status & EVENT_INTERRUPT != 0 {
            write(self.operational + USBSTS, EVENT_INTERRUPT);
            write(self.runtime + 0x20, 0x3);
        }
    }

    pub fn event_waiting(&self) -> bool {
        let control = unsafe { read_volatile(&raw const (*((self.events + self.event_next as u32 * 16) as *const Trb)).control) };
        control & 1 == self.event_cycle
    }

    /// The next finished transfer that belongs to a driver. Reports about
    /// commands and control transfers are noted for whoever waits.
    pub fn next_event(&mut self) -> Option<Event> {
        while self.event_waiting() {
            fence(Ordering::SeqCst);
            let trb = (self.events + self.event_next as u32 * 16) as *const Trb;
            let (parameter, status, control) = unsafe {
                (read_volatile(&raw const (*trb).parameter), read_volatile(&raw const (*trb).status), read_volatile(&raw const (*trb).control))
            };
            self.event_next += 1;
            if self.event_next == RING_ENTRIES {
                self.event_next = 0;
                self.event_cycle ^= 1;
            }
            write64(self.runtime + 0x20 + 0x18, (self.events + self.event_next as u32 * 16) as u64 | 1 << 3);
            let (code, slot) = ((status >> 24) as u8, (control >> 24) as u8);
            match control >> 10 & 0x3F {
                COMMAND_EVENT => self.command_done = Some((parameter as u32, code, slot)),
                TRANSFER_EVENT => {
                    let record = parameter as u32;
                    // The record still holds the address of the buffer.
                    let buffer = if record != 0 { unsafe { read_volatile(record as *const u32) } } else { 0 };
                    let event = Event {
                        controller: self.number,
                        slot,
                        endpoint: (control >> 16 & 0x1F) as u8,
                        code,
                        left: status & 0xFF_FFFF,
                        buffer,
                        record,
                    };
                    if event.endpoint == 1 {
                        self.note_control(event);
                    } else {
                        return Some(event);
                    }
                }
                _ => {} // port changes are found by looking at the ports
            }
        }
        None
    }

    /// Control transfers report twice when data came up short: once for
    /// the data, once at the end. Keep the count from the first.
    fn note_control(&mut self, event: Event) {
        let left = match self.control_done {
            Some(earlier) if earlier.slot == event.slot && earlier.code == SHORT_PACKET => earlier.left,
            _ => event.left,
        };
        self.control_done = Some(Event { left, ..event });
    }

    // --- commands ------------------------------------------------------------

    fn command(&mut self, kind: u32, parameter: u64, control: u32) -> Result<u8> {
        if self.dead {
            return Err(Error::Timeout);
        }
        self.command_done = None;
        let record = self.commands.push(parameter, 0, kind << 10 | control);
        fence(Ordering::SeqCst);
        write(self.doorbells, 0);
        let mut result = None;
        let number = self.number;
        wait(2000, || {
            super::pump_into(self);
            result = self.command_done.filter(|done| done.0 == record);
            result.is_some()
        });
        match result {
            Some((_, SUCCESS, slot)) => Ok(slot),
            Some((_, code, _)) => Err(Error::Failed(code)),
            None => {
                let _ = number;
                self.dead = true;
                Err(Error::Timeout)
            }
        }
    }

    // --- ports -----------------------------------------------------------------

    pub fn port(&self, port: u8) -> u32 {
        read(self.operational + PORTS + (port as u32 - 1) * 16)
    }

    fn set_port(&self, port: u8, bits: u32) {
        let keep = self.port(port) & PORT_KEEP;
        write(self.operational + PORTS + (port as u32 - 1) * 16, keep | bits);
    }

    /// Has something been plugged in or out since the last call?
    pub fn port_changed(&self, port: u8) -> bool {
        let status = self.port(port);
        if status & CONNECT_CHANGE != 0 {
            self.set_port(port, CONNECT_CHANGE);
            return true;
        }
        false
    }

    /// Bring a port with something plugged in to the working state;
    /// returns the speed of the device.
    pub fn reset_port(&self, port: u8) -> Option<Speed> {
        // USB 3 ports get there by themselves; USB 2 ports need a reset.
        if self.port(port) & ENABLED == 0 {
            wait(50, || self.port(port) & ENABLED != 0);
        }
        if self.port(port) & ENABLED == 0 {
            self.set_port(port, PORT_RESET);
            wait(500, || self.port(port) & RESET_CHANGE != 0);
            timer::sleep_ms(20);
        }
        self.set_port(port, ALL_CHANGES);
        let status = self.port(port);
        if status & CONNECTED == 0 || status & ENABLED == 0 {
            return None;
        }
        Speed::from_id(status >> 10 & 0xF)
    }

    // --- devices ---------------------------------------------------------------

    /// Address of context `index` within a block of contexts.
    fn context(&self, block: u32, index: u32) -> *mut u32 {
        (block + index * self.context_size) as *mut u32
    }

    fn output(&self, slot: u8) -> u32 {
        unsafe { self.contexts.add(slot as usize).read_volatile() as u32 }
    }

    /// Give a newly attached device a slot and an address.
    pub fn address(&mut self, place: &Place) -> Result<u8> {
        let slot = self.command(ENABLE_SLOT, 0, 0)?;
        if slot == 0 || slot as usize >= self.control_rings.len() {
            return Err(Error::Failed(0));
        }
        let result = self.address_slot(slot, place);
        if result.is_err() {
            self.release(slot);
        }
        result.map(|()| slot)
    }

    fn address_slot(&mut self, slot: u8, place: &Place) -> Result<()> {
        let output = memory::alloc_zeroed_frame().ok_or(Error::NoMemory)?;
        unsafe { self.contexts.add(slot as usize).write_volatile(output as u64) };
        let ring = Ring::new()?;
        let packet = match place.speed {
            Speed::Low | Speed::Full => 8,
            Speed::High => 64,
            _ => 512,
        };
        let input = memory::alloc_zeroed_frame().ok_or(Error::NoMemory)?;
        unsafe {
            // Contexts to add: the slot and the control endpoint.
            self.context(input, 0).add(1).write(0b11);
            let slot_context = self.context(input, 1);
            slot_context.write(place.route | (place.speed as u32) << 20 | 1 << 27);
            slot_context.add(1).write((place.root_port as u32) << 16);
            if let Some((hub, port)) = place.translator {
                slot_context.add(2).write(hub as u32 | (port as u32) << 8);
            }
            let endpoint = self.context(input, 2);
            // Control endpoint, three attempts per transfer.
            endpoint.add(1).write(3 << 1 | 4 << 3 | packet << 16);
            endpoint.add(2).write(ring.position() as u32);
            endpoint.add(4).write(8);
        }
        self.control_rings[slot as usize] = Some(ring);
        let result = self.command(ADDRESS_DEVICE, input as u64, (slot as u32) << 24);
        memory::free_frame(input);
        timer::sleep_ms(10);
        result.map(|_| ())
    }

    /// Correct the packet size of the control endpoint.
    pub fn set_control_packet(&mut self, slot: u8, packet: u32) -> Result<()> {
        let input = memory::alloc_zeroed_frame().ok_or(Error::NoMemory)?;
        unsafe {
            self.context(input, 0).add(1).write(0b10);
            let from = self.context(self.output(slot), 1);
            let to = self.context(input, 2);
            for i in 0..5 {
                to.add(i).write(from.add(i).read_volatile());
            }
            to.add(1).write(to.add(1).read() & 0xFFFF | packet << 16);
        }
        let result = self.command(EVALUATE_CONTEXT, input as u64, (slot as u32) << 24);
        memory::free_frame(input);
        result.map(|_| ())
    }

    /// Set up endpoints; `hub_ports` is given when the device is a hub.
    pub fn open(&mut self, slot: u8, speed: Speed, endpoints: &[EndpointInfo], hub_ports: Option<u8>) -> Result<alloc::vec::Vec<Pipe>> {
        let mut pipes = alloc::vec::Vec::new();
        let input = memory::alloc_zeroed_frame().ok_or(Error::NoMemory)?;
        let mut add = 1u32;
        let mut last = 1;
        for info in endpoints {
            let ring = match Ring::new() {
                Ok(ring) => ring,
                Err(error) => {
                    memory::free_frame(input);
                    return Err(error);
                }
            };
            let index = info.index();
            add |= 1 << index;
            last = last.max(index as u32);
            // How often to ask an interrupt endpoint, as a power of two
            // times 125 microseconds.
            let interval = match (info.kind, speed) {
                (3, Speed::Low | Speed::Full) => (info.interval.max(1) as u32 * 8).ilog2().clamp(3, 10),
                (3, _) => (info.interval.max(1) as u32 - 1).min(15),
                _ => 0,
            };
            let kind = info.kind as u32 + if info.is_in() { 4 } else { 0 };
            let packet = (info.packet & 0x7FF) as u32;
            let average = if info.kind == 3 { packet } else { 3072 };
            unsafe {
                let context = self.context(input, index as u32 + 1);
                context.write(interval << 16);
                context.add(1).write(3 << 1 | kind << 3 | (info.burst as u32) << 8 | packet << 16);
                context.add(2).write(ring.position() as u32);
                context.add(4).write(average | if info.kind == 3 { packet * (info.burst as u32 + 1) } else { 0 } << 16);
            }
            pipes.push(Pipe {
                controller: self.number,
                slot,
                index,
                packet: packet as u16,
                address: info.address,
                ring,
                doorbell: self.doorbells + slot as u32 * 4,
            });
        }
        unsafe {
            self.context(input, 0).add(1).write(add);
            let from = self.context(self.output(slot), 0);
            let to = self.context(input, 1);
            for i in 0..4 {
                to.add(i).write(from.add(i).read_volatile());
            }
            to.write(to.read() & 0x07FF_FFFF | last << 27);
            // The last word is the controller's own (address and state).
            to.add(3).write(0);
            if let Some(count) = hub_ports {
                to.write(to.read() | 1 << 26);
                to.add(1).write(to.add(1).read() & 0x00FF_FFFF | (count as u32) << 24);
            }
        }
        let result = self.command(CONFIGURE_ENDPOINT, input as u64, (slot as u32) << 24);
        memory::free_frame(input);
        result.map(|_| pipes)
    }

    /// Forget a device that is gone (or did not work out).
    pub fn release(&mut self, slot: u8) {
        let _ = self.command(DISABLE_SLOT, 0, (slot as u32) << 24);
        if let Some(ring) = self.control_rings[slot as usize].take() {
            ring.free();
        }
        let output = self.output(slot);
        if output != 0 {
            unsafe { self.contexts.add(slot as usize).write_volatile(0) };
            memory::free_frame(output);
        }
    }

    /// Continue after an endpoint refused a transfer: clear the halted
    /// state and drop what was queued.
    fn revive(&mut self, slot: u8, index: u8, position: u64) -> Result<()> {
        let target = (slot as u32) << 24 | (index as u32) << 16;
        self.command(RESET_ENDPOINT, 0, target)?;
        self.command(SET_DEQUEUE, position, target).map(|_| ())
    }

    pub fn revive_pipe(&mut self, pipe: &Pipe) -> Result<()> {
        self.revive(pipe.slot, pipe.index, pipe.ring.position())?;
        // Tell the device as well: CLEAR_FEATURE(ENDPOINT_HALT).
        self.control(pipe.slot, 0x02, 1, 0, pipe.address as u16, &mut []).map(|_| ())
    }

    /// A control transfer. The direction is in bit 7 of `kind`; returns the
    /// number of bytes moved.
    pub fn control(&mut self, slot: u8, kind: u8, request: u8, value: u16, index: u16, data: &mut [u8]) -> Result<usize> {
        if data.len() > 4096 {
            return Err(Error::Malformed);
        }
        let inward = kind & 0x80 != 0;
        let buffer = if data.is_empty() { 0 } else { memory::alloc_zeroed_frame().ok_or(Error::NoMemory)? };
        if !data.is_empty() && !inward {
            unsafe { core::ptr::copy_nonoverlapping(data.as_ptr(), buffer as *mut u8, data.len()) };
        }
        let result = self.control_at(slot, kind, request, value, index, buffer, data.len());
        if let Ok(count) = result {
            if inward && count > 0 {
                unsafe { core::ptr::copy_nonoverlapping(buffer as *const u8, data.as_mut_ptr(), count) };
            }
        }
        // After a timeout the controller might still write to the buffer:
        // it is then lost on purpose.
        if buffer != 0 && result != Err(Error::Timeout) {
            memory::free_frame(buffer);
        }
        result
    }

    #[allow(clippy::too_many_arguments)]
    fn control_at(&mut self, slot: u8, kind: u8, request: u8, value: u16, index: u16, buffer: u32, length: usize) -> Result<usize> {
        let inward = kind & 0x80 != 0;
        let packet = kind as u64 | (request as u64) << 8 | (value as u64) << 16 | (index as u64) << 32 | (length as u64) << 48;
        let direction = match (length, inward) {
            (0, _) => 0,
            (_, false) => 2 << 16,
            (_, true) => 3 << 16,
        };
        self.control_done = None;
        let ring = self.control_rings[slot as usize].as_mut().ok_or(Error::Malformed)?;
        ring.push(packet, 8, SETUP << 10 | IMMEDIATE | direction);
        if length > 0 {
            ring.push(buffer as u64, length as u32, DATA << 10 | SHORT_REPORT | if inward { DIRECTION_IN } else { 0 });
        }
        let last = ring.push(0, 0, STATUS << 10 | ON_COMPLETION | if inward && length > 0 { 0 } else { DIRECTION_IN });
        fence(Ordering::SeqCst);
        write(self.doorbells + slot as u32 * 4, 1);
        let mut result = None;
        wait(1000, || {
            super::pump_into(self);
            result = self.control_done.filter(|done| done.slot == slot && (done.record == last || !done.ok()));
            result.is_some()
        });
        match result {
            Some(done) if done.ok() => Ok(length - (done.left as usize).min(length)),
            Some(done) => {
                let position = self.control_rings[slot as usize].as_ref().ok_or(Error::Malformed)?.position();
                let _ = self.revive(slot, 1, position);
                Err(if done.code == STALL { Error::Stall } else { Error::Failed(done.code) })
            }
            None => {
                let target = (slot as u32) << 24 | 1 << 16;
                let position = self.control_rings[slot as usize].as_ref().ok_or(Error::Malformed)?.position();
                let _ = self.command(STOP_ENDPOINT, 0, target);
                let _ = self.command(SET_DEQUEUE, position, target);
                Err(Error::Timeout)
            }
        }
    }
}
