//! USB sticks and disks ("bulk-only transport": SCSI commands wrapped in
//! small envelopes, sent over a pair of bulk pipes).

use super::xhci::{Controller, EndpointInfo, Event, Pipe, Speed, STALL};
use super::{Error, Interface, Result};
use crate::sched::Mutex;
use crate::util::{self, Racy};
use crate::{memory, timer};
use alloc::boxed::Box;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, Ordering};

pub const SECTOR: usize = 512;
const BUFFER: usize = 64 * 1024;
const ENVELOPE: usize = 31;
const RECEIPT: usize = 13;
/// Partition type of a KairOS file system.
const KFS_PARTITION: u8 = 0x4B;

struct Unit {
    /// Stays the same for as long as the stick is plugged in and is not
    /// given to another one afterwards.
    number: u32,
    interface: u16,
    input: Pipe,
    output: Pipe,
    /// Data on its way (64 KB), and a frame for envelopes and receipts.
    buffer: u32,
    notes: u32,
    sectors: u32,
    tag: u32,
    /// Pulled out. The buffers are given back then; the rest of the unit is
    /// not, as some thread may still hold on to it.
    gone: AtomicBool,
    lock: Mutex,
}

// Boxed, so that a unit in use stays where it is when the list changes.
#[allow(clippy::vec_box)]
static UNITS: Racy<Vec<Box<Unit>>> = Racy::new(Vec::new());
/// The transfer that has finished: (unit, inward, how it went). One place
/// is enough, as only the thread holding the bus has one under way.
static DONE: Racy<Option<(u32, bool, Event)>> = Racy::new(None);
static NEXT_NUMBER: Racy<u32> = Racy::new(1);

/// The interface to use, if this is a disk with the bulk-only transport.
pub fn supports(interface: &Interface) -> bool {
    (interface.class, interface.subclass, interface.protocol) == (0x08, 0x06, 0x50)
        && interface.endpoint(2, true).is_some()
        && interface.endpoint(2, false).is_some()
}

pub fn attach(controller: &mut Controller, slot: u8, speed: Speed, configuration: u8, interface: &Interface) -> Result<()> {
    let endpoints: Vec<EndpointInfo> = [interface.endpoint(2, true), interface.endpoint(2, false)].into_iter().flatten().collect();
    let mut pipes = controller.open(slot, speed, &endpoints, None)?.into_iter();
    let (Some(input), Some(output)) = (pipes.next(), pipes.next()) else {
        return Err(Error::Malformed);
    };
    controller.control(slot, 0x00, 9, configuration as u16, 0, &mut [])?;
    if interface.alternate != 0 {
        controller.control(slot, 0x01, 11, interface.alternate as u16, interface.number as u16, &mut [])?;
    }
    let buffer = memory::alloc_aligned(BUFFER / 4096, BUFFER / 4096).ok_or(Error::NoMemory)?;
    let Some(notes) = memory::alloc_zeroed_frame() else {
        free_buffer(buffer);
        return Err(Error::NoMemory);
    };
    let number = NEXT_NUMBER.get();
    let unit = Box::new(Unit {
        number: *number,
        interface: interface.number as u16,
        input,
        output,
        buffer,
        notes,
        sectors: 0,
        tag: 1,
        gone: AtomicBool::new(false),
        lock: Mutex::new(),
    });
    *number += 1;
    // Events are matched against the list, so it must be on it first.
    util::without_interrupts(|| UNITS.get().push(unit));
    let unit = UNITS.get().last_mut().ok_or(Error::Malformed)?;
    unit.sectors = unit.prepare(controller)?;
    Ok(())
}

fn free_buffer(buffer: u32) {
    for page in 0..BUFFER as u32 / 4096 {
        memory::free_frame(buffer + page * 4096);
    }
}

pub fn detach(controller: usize, slot: u8) {
    let Some(at) = UNITS.get().iter().position(|u| u.input.controller == controller && u.input.slot == slot) else {
        return;
    };
    // Whoever is waiting for this unit notices and lets go.
    UNITS.get()[at].gone.store(true, Ordering::Release);
    let unit = &UNITS.get()[at];
    unit.lock.with(|| {});
    let unit = Box::leak(util::without_interrupts(|| UNITS.get().remove(at)));
    free_buffer(unit.buffer);
    memory::free_frame(unit.notes);
}

pub fn on_event(event: &Event) -> bool {
    for unit in UNITS.get().iter_mut() {
        if unit.input.owns(event) {
            *DONE.get() = Some((unit.number, true, *event));
            return true;
        }
        if unit.output.owns(event) {
            *DONE.get() = Some((unit.number, false, *event));
            return true;
        }
    }
    false
}

impl Unit {
    fn is_gone(&self) -> bool {
        self.gone.load(Ordering::Acquire)
    }

    /// Wait for a pipe to finish; returns the number of bytes moved.
    fn finish(&mut self, controller: &mut Controller, inward: bool, length: usize, ms: u32) -> Result<usize> {
        let mut done = None;
        super::xhci::wait(ms, || {
            super::pump_into(controller);
            done = DONE.get().take().filter(|d| (d.0, d.1) == (self.number, inward)).map(|d| d.2);
            done.is_some() || self.is_gone()
        });
        match done {
            Some(event) if event.ok() => Ok(length - (event.left as usize).min(length)),
            Some(event) if event.code == STALL => Err(Error::Stall),
            Some(event) => Err(Error::Failed(event.code)),
            None => Err(Error::Timeout),
        }
    }

    fn receive(&mut self, controller: &mut Controller, to: u32, length: usize) -> Result<usize> {
        *DONE.get() = None;
        self.input.submit(to, length);
        self.finish(controller, true, length, 10_000)
    }

    fn send(&mut self, controller: &mut Controller, from: u32, length: usize) -> Result<usize> {
        *DONE.get() = None;
        self.output.submit(from, length);
        self.finish(controller, false, length, 10_000)
    }

    /// One SCSI command; data goes through `buffer`. True if it succeeded,
    /// false if the device reports a problem.
    fn command(&mut self, controller: &mut Controller, command: &[u8], inward: bool, length: usize) -> Result<bool> {
        let result = self.exchange(controller, command, inward, length);
        if matches!(result, Err(e) if e != Error::NoMemory) && !self.is_gone() {
            // Out of step: the device's own reset, then both pipes afresh.
            let _ = controller.control(self.input.slot, 0x21, 0xFF, 0, self.interface, &mut []);
            let _ = controller.revive_pipe(&self.input);
            let _ = controller.revive_pipe(&self.output);
        }
        result
    }

    fn exchange(&mut self, controller: &mut Controller, command: &[u8], inward: bool, length: usize) -> Result<bool> {
        self.tag = self.tag.wrapping_add(1);
        let mut envelope = [0u8; ENVELOPE];
        envelope[..4].copy_from_slice(b"USBC");
        envelope[4..8].copy_from_slice(&self.tag.to_le_bytes());
        envelope[8..12].copy_from_slice(&(length as u32).to_le_bytes());
        envelope[12] = if inward { 0x80 } else { 0 };
        envelope[14] = command.len() as u8;
        envelope[15..15 + command.len()].copy_from_slice(command);
        unsafe { core::ptr::copy_nonoverlapping(envelope.as_ptr(), self.notes as *mut u8, ENVELOPE) };
        self.send(controller, self.notes, ENVELOPE)?;

        let mut whole = true;
        if length > 0 {
            let moved = if inward { self.receive(controller, self.buffer, length) } else { self.send(controller, self.buffer, length) };
            match moved {
                Ok(count) => whole = count == length,
                // The device cuts the data short this way; the receipt follows.
                Err(Error::Stall) => {
                    controller.revive_pipe(if inward { &self.input } else { &self.output })?;
                    whole = false;
                }
                Err(error) => return Err(error),
            }
        }
        let place = self.notes + 64;
        let count = match self.receive(controller, place, RECEIPT) {
            Err(Error::Stall) => {
                controller.revive_pipe(&self.input)?;
                self.receive(controller, place, RECEIPT)?
            }
            other => other?,
        };
        let receipt = unsafe { core::slice::from_raw_parts(place as *const u8, RECEIPT) };
        if count != RECEIPT || receipt[..4] != *b"USBS" || receipt[4..8] != self.tag.to_le_bytes() || receipt[12] > 1 {
            return Err(Error::Malformed);
        }
        Ok(receipt[12] == 0 && (whole || command[0] == 0x12))
    }

    /// Wait for the medium to be ready and ask for its size.
    fn prepare(&mut self, controller: &mut Controller) -> Result<u32> {
        // INQUIRY: only direct-access devices (type 0), not CD drives.
        self.command(controller, &[0x12, 0, 0, 0, 36, 0], true, 36)?;
        if unsafe { *(self.buffer as *const u8) } & 0x1F != 0 {
            return Err(Error::Malformed);
        }
        for attempt in 0..30 {
            if self.command(controller, &[0; 6], false, 0)? {
                break;
            }
            // REQUEST SENSE clears the note about having been plugged in.
            let _ = self.command(controller, &[0x03, 0, 0, 0, 18, 0], true, 18)?;
            if attempt > 1 {
                timer::sleep_ms(100);
            }
        }
        if !self.command(controller, &[0x25, 0, 0, 0, 0, 0, 0, 0, 0, 0], true, 8)? {
            return Err(Error::Malformed);
        }
        let answer = unsafe { core::slice::from_raw_parts(self.buffer as *const u8, 8) };
        let word = |at: usize| u32::from_be_bytes([answer[at], answer[at + 1], answer[at + 2], answer[at + 3]]);
        if word(4) != SECTOR as u32 {
            return Err(Error::Malformed); // sectors of another size
        }
        Ok(word(0).saturating_add(1))
    }

    fn transfer(&mut self, write: bool, lba: u32, data: Data) -> bool {
        let length = data.len();
        let count = length / SECTOR;
        if count == 0 || count * SECTOR != length || lba.checked_add(count as u32).is_none_or(|end| end > self.sectors) {
            return false;
        }
        let mut at = 0;
        while at < length {
            let piece = (length - at).min(BUFFER);
            let (sector, sectors) = ((lba + (at / SECTOR) as u32).to_be_bytes(), ((piece / SECTOR) as u16).to_be_bytes());
            let command = [if write { 0x2A } else { 0x28 }, 0, sector[0], sector[1], sector[2], sector[3], 0, sectors[0], sectors[1], 0];
            if let Data::Write(from) = &data {
                unsafe { core::ptr::copy_nonoverlapping(from[at..].as_ptr(), self.buffer as *mut u8, piece) };
            }
            if !self.persist(&command, !write, piece) {
                return false;
            }
            if let Data::Read(to, _) = &data {
                // The slice came in mutable; see `read`.
                unsafe { core::ptr::copy_nonoverlapping(self.buffer as *const u8, to.add(at), piece) };
            }
            at += piece;
        }
        true
    }

    /// A command from an ordinary thread, tried three times. It needs the
    /// bus to itself, as repairs mean commands to the controller.
    fn persist(&mut self, command: &[u8], inward: bool, length: usize) -> bool {
        for _ in 0..3 {
            if self.is_gone() {
                return false;
            }
            let controller = &mut super::USB.get().controllers[self.input.controller];
            // The bus is only tried for, never waited for: the USB thread
            // may hold it while it waits for this unit (see `detach`).
            let mut result = None;
            while result.is_none() && !self.is_gone() {
                result = super::BUS.try_with(|| self.command(controller, command, inward, length));
                if result.is_none() {
                    timer::sleep_ms(1);
                }
            }
            match result {
                Some(Ok(true)) => return true,
                Some(Ok(false)) => {
                    let _ = super::BUS.try_with(|| self.command(controller, &[0x03, 0, 0, 0, 18, 0], true, 18));
                }
                _ => {}
            }
        }
        false
    }
}

enum Data<'a> {
    Read(*mut u8, usize),
    Write(&'a [u8]),
}

impl Data<'_> {
    fn len(&self) -> usize {
        match self {
            Data::Read(_, length) => *length,
            Data::Write(data) => data.len(),
        }
    }
}

fn with_unit(number: u32, f: impl FnOnce(&mut Unit) -> bool) -> bool {
    let Some(unit) = UNITS.get().iter_mut().find(|u| u.number == number && !u.is_gone()) else {
        return false;
    };
    let unit: *mut Unit = &mut **unit;
    unsafe { (*unit).lock.with(|| !(*unit).is_gone() && f(&mut *unit)) }
}

pub fn read(number: u32, lba: u32, buffer: &mut [u8]) -> bool {
    with_unit(number, |unit| unit.transfer(false, lba, Data::Read(buffer.as_mut_ptr(), buffer.len())))
}

pub fn write(number: u32, lba: u32, data: &[u8]) -> bool {
    with_unit(number, |unit| unit.transfer(true, lba, Data::Write(data)))
}

/// Make the stick put everything written so far into its lasting memory.
pub fn flush(number: u32) -> bool {
    with_unit(number, |unit| {
        let controller = &mut super::USB.get().controllers[unit.input.controller];
        // Many sticks do not know the command and keep nothing back.
        super::BUS.try_with(|| unit.command(controller, &[0x35, 0, 0, 0, 0, 0, 0, 0, 0, 0], false, 0)).is_some() || !unit.is_gone()
    })
}

pub fn present(number: u32) -> bool {
    UNITS.get().iter().any(|u| u.number == number && !u.is_gone())
}

/// Places on the sticks where a KairOS file system may be: (unit, first
/// sector, number of sectors). A partition of KairOS's own type, or the
/// place it has on a disk written from the BIOS image.
pub fn places(plain_start: u32) -> Vec<(u32, u32, u32)> {
    let mut found = Vec::new();
    let units: Vec<(u32, u32)> = UNITS.get().iter().map(|u| (u.number, u.sectors)).collect();
    for (number, sectors) in units {
        let mut table = [0u8; SECTOR];
        if !read(number, 0, &mut table) {
            continue;
        }
        if table[510..] == [0x55, 0xAA] {
            for entry in table[446..510].chunks_exact(16) {
                let word = |at: usize| u32::from_le_bytes([entry[at], entry[at + 1], entry[at + 2], entry[at + 3]]);
                let (start, length) = (word(8), word(12));
                if entry[4] == KFS_PARTITION && start > 0 && start.checked_add(length).is_some_and(|end| end <= sectors) {
                    found.push((number, start, length));
                }
            }
        }
        if sectors > plain_start {
            found.push((number, plain_start, sectors - plain_start));
        }
    }
    found
}
