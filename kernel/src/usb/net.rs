//! Network adapters on USB, and telephones sharing their connection.
//!
//! Three ways of carrying Ethernet frames over USB are in use, and a device
//! offers one or more of them:
//!
//!   RNDIS   Microsoft's; most Android telephones, some modems
//!   ECM     the plain one: a frame is a transfer; many cable adapters
//!   NCM     several frames per transfer; newer telephones and adapters

use super::xhci::{Controller, Event, Pipe, Speed};
use super::{Error, Interface, Result};
use crate::net::Mac;
use crate::util::{self, FmtBuf, Racy};
use crate::{memory, sched, timer};
use alloc::collections::VecDeque;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU8, Ordering};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum Protocol {
    Ncm = 1,
    Ecm = 2,
    Rndis = 3,
}

/// One way a device offers to act as a network adapter.
pub struct Offer {
    protocol: Protocol,
    control: Interface,
    data: Interface,
}

/// Protocol asked for with "usb net", or 0.
static PREFERRED: AtomicU8 = AtomicU8::new(0);

pub fn prefer(name: &str) -> bool {
    let value = match name {
        "auto" => 0,
        "ncm" => Protocol::Ncm as u8,
        "ecm" => Protocol::Ecm as u8,
        "rndis" => Protocol::Rndis as u8,
        _ => return false,
    };
    PREFERRED.store(value, Ordering::Relaxed);
    true
}

impl Offer {
    /// Lower is better.
    pub fn rank(&self) -> u32 {
        if PREFERRED.load(Ordering::Relaxed) == self.protocol as u8 { 0 } else { self.protocol as u32 }
    }

    pub fn is_rndis(&self) -> bool {
        self.protocol == Protocol::Rndis
    }
}

/// The network functions among the interfaces of one configuration.
pub fn offers(interfaces: &[Interface]) -> Vec<Offer> {
    let mut found = Vec::new();
    for control in interfaces {
        let protocol = match (control.class, control.subclass, control.protocol) {
            (0x02, 0x06, _) => Protocol::Ecm,
            (0x02, 0x0D, _) => Protocol::Ncm,
            (0xE0, 1, 3) | (0x02, 2, 0xFF) | (0xEF, 4, 1) => Protocol::Rndis,
            _ => continue,
        };
        // Some devices leave the note about the data interface out; it is
        // then the next one.
        let number = control.data_interface.unwrap_or(control.number + 1);
        // The data interface may have an alternate form without endpoints
        // (at rest) and one with (at work).
        let data = interfaces
            .iter()
            .find(|i| i.number == number && i.endpoint(2, true).is_some() && i.endpoint(2, false).is_some());
        if let Some(data) = data {
            found.push(Offer { protocol, control: control.clone(), data: data.clone() });
        }
    }
    found
}

const SEND_BUFFERS: u32 = 16;
const SEND_SIZE: u32 = 2048;
const FRAME: usize = 1514;

/// A filled buffer and the frames in it not yet taken: (offset, length).
struct Arrived {
    buffer: u32,
    frames: VecDeque<(usize, usize)>,
}

struct Adapter {
    protocol: Protocol,
    notices: Option<Pipe>,
    notice_buffer: u32,
    input: Pipe,
    output: Pipe,
    receive: u32,
    receive_count: u32,
    receive_size: u32,
    arrived: VecDeque<Arrived>,
    send: u32,
    send_free: Vec<u32>,
    link: bool,
    /// Mb/s as reported, or from the speed of the plug.
    speed: u32,
    input_stalled: bool,
    output_stalled: bool,
    sequence: u16,
    /// NCM: where a frame may start: (divisor, remainder).
    placement: (usize, usize),
}

static ADAPTER: Racy<Option<Adapter>> = Racy::new(None);

pub fn protocol_name() -> &'static str {
    match ADAPTER.get() {
        Some(adapter) => match adapter.protocol {
            Protocol::Ncm => tr!("network (NCM)" | "sieć (NCM)"),
            Protocol::Ecm => tr!("network (ECM)" | "sieć (ECM)"),
            Protocol::Rndis => tr!("network (RNDIS)" | "sieć (RNDIS)"),
        },
        None => tr!("network" | "sieć"),
    }
}

// --- attaching --------------------------------------------------------------------

pub fn attach(controller: &mut Controller, slot: u8, speed: Speed, configuration: u8, offer: Offer) -> Result<()> {
    if ADAPTER.get().is_some() || crate::net::has_card() {
        return Err(Error::NoMemory); // one network connection at a time
    }
    let (Some(input), Some(output)) = (offer.data.endpoint(2, true), offer.data.endpoint(2, false)) else {
        return Err(Error::Malformed);
    };
    let mut endpoints = alloc::vec![input, output];
    endpoints.extend(offer.control.endpoint(3, true));
    let mut pipes = controller.open(slot, speed, &endpoints, None)?.into_iter();
    let (Some(input), Some(output)) = (pipes.next(), pipes.next()) else {
        return Err(Error::Malformed);
    };
    let notices = pipes.next();
    controller.control(slot, 0x00, 9, configuration as u16, 0, &mut [])?;
    let (control, data) = (offer.control.number as u16, offer.data.number as u16);

    let (receive_count, receive_size) = match offer.protocol {
        Protocol::Ecm => (32, 2048),
        _ => (8, 16384),
    };
    let mut placement = (4, 0);
    let mac = match offer.protocol {
        Protocol::Rndis => rndis_start(controller, slot, control, receive_size)?,
        protocol => {
            let mac = address_from_text(controller, slot, offer.control.address_text).ok_or(Error::Malformed)?;
            if protocol == Protocol::Ncm {
                let mut p = [0u8; 28];
                controller.control(slot, 0xA1, 0x80, 0, control, &mut p)?;
                let word = |at: usize| u16::from_le_bytes([p[at], p[at + 1]]) as usize;
                placement = (word(20).clamp(1, 512), word(22));
                let _ = controller.control(slot, 0x21, 0x86, 0, control, &mut (receive_size).to_le_bytes());
            }
            if offer.data.alternate != 0 {
                controller.control(slot, 0x01, 11, offer.data.alternate as u16, data, &mut [])?;
            }
            // Pass on frames for this address, broadcast and multicast.
            // Devices without a filter refuse, which is fine.
            let _ = controller.control(slot, 0x21, 0x43, 0x0E, control, &mut []);
            mac
        }
    };

    let pages = |bytes: u32| bytes.div_ceil(4096) as usize;
    let receive = memory::alloc_aligned(pages(receive_count * receive_size), 4).ok_or(Error::NoMemory)?;
    let Some(send) = memory::alloc_aligned(pages(SEND_BUFFERS * SEND_SIZE), 1) else {
        free_pages(receive, receive_count * receive_size);
        return Err(Error::NoMemory);
    };
    let Some(notice_buffer) = memory::alloc_zeroed_frame() else {
        free_pages(receive, receive_count * receive_size);
        free_pages(send, SEND_BUFFERS * SEND_SIZE);
        return Err(Error::NoMemory);
    };
    let mut adapter = Adapter {
        protocol: offer.protocol,
        notices,
        notice_buffer,
        input,
        output,
        receive,
        receive_count,
        receive_size,
        arrived: VecDeque::new(),
        send,
        send_free: (0..SEND_BUFFERS).map(|i| send + i * SEND_SIZE).collect(),
        link: true,
        speed: match speed {
            Speed::Low => 1,
            Speed::Full => 12,
            Speed::High => 480,
            Speed::Super => 5000,
            Speed::SuperPlus => 10000,
        },
        input_stalled: false,
        output_stalled: false,
        sequence: 0,
        placement,
    };
    adapter.fill();
    if let Some(pipe) = &mut adapter.notices {
        pipe.submit(notice_buffer, 64);
    }
    util::without_interrupts(|| *ADAPTER.get() = Some(adapter));
    crate::net::attach_usb(mac);
    Ok(())
}

fn free_pages(start: u32, bytes: u32) {
    for page in (start..start + bytes).step_by(4096) {
        memory::free_frame(page);
    }
}

pub fn detach(controller: usize, slot: u8) {
    let gone = util::without_interrupts(|| {
        let adapter = ADAPTER.get();
        match adapter {
            Some(a) if a.input.controller == controller && a.input.slot == slot => adapter.take(),
            _ => None,
        }
    });
    if let Some(adapter) = gone {
        crate::net::detach_usb();
        free_pages(adapter.receive, adapter.receive_count * adapter.receive_size);
        free_pages(adapter.send, SEND_BUFFERS * SEND_SIZE);
        memory::free_frame(adapter.notice_buffer);
    }
}

/// ECM and NCM give the address as twelve hexadecimal digits of text.
fn address_from_text(controller: &mut Controller, slot: u8, number: u8) -> Option<Mac> {
    let mut text = FmtBuf::<48>::new();
    super::text(controller, slot, number, &mut text);
    parse_address(text.as_str())
}

fn parse_address(text: &str) -> Option<Mac> {
    if text.len() != 12 || !text.is_ascii() {
        return None;
    }
    let mut mac = [0; 6];
    for (i, byte) in mac.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[i * 2..i * 2 + 2], 16).ok()?;
    }
    // Bit 0 of the first byte marks group addresses; nobody has one.
    (mac[0] & 1 == 0 && mac != [0; 6]).then_some(mac)
}

// --- RNDIS set-up -------------------------------------------------------------------

const RNDIS_INITIALIZE: u32 = 2;
const RNDIS_QUERY: u32 = 4;
const RNDIS_SET: u32 = 5;
const RNDIS_DONE: u32 = 0x8000_0000;
const OID_ADDRESS: u32 = 0x0101_0101;
const OID_FILTER: u32 = 0x0001_010E;

fn get32(data: &[u8], at: usize) -> u32 {
    data.get(at..at + 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn get16(data: &[u8], at: usize) -> usize {
    data.get(at..at + 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]) as usize)
}

/// Send one RNDIS request and wait for its answer.
fn rndis(controller: &mut Controller, slot: u8, interface: u16, number: u32, words: &[u32], extra: usize) -> Result<Vec<u8>> {
    let mut message = Vec::new();
    for word in words {
        message.extend_from_slice(&word.to_le_bytes());
    }
    message.resize(message.len() + extra, 0);
    let length = message.len() as u32;
    message[4..8].copy_from_slice(&length.to_le_bytes());
    message[8..12].copy_from_slice(&number.to_le_bytes());
    controller.control(slot, 0x21, 0, 0, interface, &mut message)?;
    for _ in 0..40 {
        let mut answer = alloc::vec![0u8; 1025];
        match controller.control(slot, 0xA1, 1, 0, interface, &mut answer) {
            Ok(length) if length >= 16 => {
                answer.truncate(length);
                if get32(&answer, 0) == words[0] | RNDIS_DONE && get32(&answer, 8) == number {
                    return if get32(&answer, 12) == 0 { Ok(answer) } else { Err(Error::Malformed) };
                }
                // Something else it had to say; ask again at once.
            }
            Ok(_) | Err(Error::Stall) => timer::sleep_ms(20), // not ready yet
            Err(error) => return Err(error),
        }
    }
    Err(Error::Timeout)
}

fn rndis_start(controller: &mut Controller, slot: u8, interface: u16, receive_size: u32) -> Result<Mac> {
    // Version 1.0 and the largest transfer this side takes.
    rndis(controller, slot, interface, 1, &[RNDIS_INITIALIZE, 0, 0, 1, 0, receive_size], 0)?;
    // Some devices want room for the answer inside the question.
    let answer = rndis(controller, slot, interface, 2, &[RNDIS_QUERY, 0, 0, OID_ADDRESS, 48, 20, 0], 48)?;
    let (length, offset) = (get32(&answer, 16) as usize, get32(&answer, 20) as usize + 8);
    let mac: Mac = match answer.get(offset..offset.saturating_add(6)) {
        Some(bytes) if length >= 6 => bytes.try_into().map_err(|_| Error::Malformed)?,
        _ => return Err(Error::Malformed),
    };
    // Directed, multicast and broadcast frames; this also starts the flow.
    rndis(controller, slot, interface, 3, &[RNDIS_SET, 0, 0, OID_FILTER, 4, 20, 0, 0x0B | 0x04], 0)?;
    Ok(mac)
}

// --- packing and unpacking frames ------------------------------------------------------

/// Find the Ethernet frames in a received transfer: (offset, length).
/// Everything in it is checked: the device may be broken or hostile.
fn unpack(protocol: Protocol, data: &[u8]) -> VecDeque<(usize, usize)> {
    let mut frames = VecDeque::new();
    let mut add = |offset: usize, length: usize| {
        let fits = offset.checked_add(length).is_some_and(|end| end <= data.len());
        if fits && (14..=FRAME + 4).contains(&length) {
            frames.push_back((offset, length));
        }
        fits
    };
    match protocol {
        Protocol::Ecm => {
            add(0, data.len());
        }
        Protocol::Rndis => {
            let mut at = 0;
            while data.len() - at >= 44 {
                let (kind, length) = (get32(data, at), get32(data, at + 4) as usize);
                if length < 44 || length > data.len() - at {
                    break;
                }
                if kind == 1 {
                    add(at + 8 + (get32(data, at + 8) as usize).min(data.len()), get32(data, at + 12) as usize);
                }
                at += length;
            }
        }
        Protocol::Ncm => {
            if data.len() < 12 || &data[..4] != b"NCMH" {
                return frames;
            }
            let mut table = get16(data, 10);
            // Each table names the next; a limit stops circles.
            for _ in 0..16 {
                if table < 12 || table + 16 > data.len() || !matches!(&data[table..table + 4], b"NCM0" | b"NCM1") {
                    break;
                }
                let end = table + get16(data, table + 4).min(data.len() - table);
                let mut at = table + 8;
                while at + 4 <= end {
                    let (offset, length) = (get16(data, at), get16(data, at + 2));
                    if offset == 0 || length == 0 || !add(offset, length) {
                        break;
                    }
                    at += 4;
                }
                table = get16(data, table + 6);
            }
        }
    }
    frames
}

/// Wrap one frame for sending; returns the length of the transfer.
fn pack(protocol: Protocol, frame: &[u8], out: &mut [u8], sequence: u16, (divisor, remainder): (usize, usize), packet: usize) -> usize {
    let start = match protocol {
        Protocol::Ecm => 0,
        Protocol::Rndis => 44,
        // Header (12) and table (16), then the first permitted place.
        Protocol::Ncm => 28 + (remainder + divisor - 28 % divisor) % divisor,
    };
    let mut length = start + frame.len();
    if length + 1 > out.len() {
        return 0;
    }
    out[..start].fill(0);
    out[start..length].copy_from_slice(frame);
    let mut put = |at: usize, bytes: &[u8]| out[at..at + bytes.len()].copy_from_slice(bytes);
    match protocol {
        Protocol::Ecm => return length, // ended by an empty packet if need be
        Protocol::Rndis => {
            put(0, &1u32.to_le_bytes());
            put(4, &(length as u32).to_le_bytes());
            put(8, &36u32.to_le_bytes());
            put(12, &(frame.len() as u32).to_le_bytes());
        }
        Protocol::Ncm => {
            put(0, b"NCMH");
            put(4, &12u16.to_le_bytes());
            put(6, &sequence.to_le_bytes());
            put(10, &12u16.to_le_bytes());
            put(12, b"NCM0");
            put(16, &16u16.to_le_bytes());
            put(20, &(start as u16).to_le_bytes());
            put(22, &(frame.len() as u16).to_le_bytes());
        }
    }
    // A transfer that fills its last packet would not be seen to end; one
    // more byte makes the end visible.
    if length % packet == 0 {
        put(length, &[0]);
        length += 1;
    }
    if protocol == Protocol::Ncm {
        put(8, &(length as u16).to_le_bytes());
    }
    length
}

// --- running ---------------------------------------------------------------------------

impl Adapter {
    /// Hand every receive buffer that is not waiting to be read to the device.
    fn fill(&mut self) {
        for i in 0..self.receive_count {
            let buffer = self.receive + i * self.receive_size;
            if !self.arrived.iter().any(|a| a.buffer == buffer) {
                self.input.submit(buffer, self.receive_size as usize);
            }
        }
    }
}

pub fn on_event(event: &Event) -> bool {
    let Some(adapter) = ADAPTER.get() else {
        return false;
    };
    if adapter.input.owns(event) {
        if !event.ok() {
            adapter.input_stalled = true;
            return true;
        }
        let length = adapter.receive_size.saturating_sub(event.left) as usize;
        let data = unsafe { core::slice::from_raw_parts(event.buffer as *const u8, length) };
        let frames = unpack(adapter.protocol, data);
        if frames.is_empty() {
            let size = adapter.receive_size as usize;
            adapter.input.submit(event.buffer, size);
        } else {
            adapter.arrived.push_back(Arrived { buffer: event.buffer, frames });
            sched::notify_all();
        }
        return true;
    }
    if adapter.output.owns(event) {
        if (adapter.send..adapter.send + SEND_BUFFERS * SEND_SIZE).contains(&event.buffer) && !adapter.send_free.contains(&event.buffer) {
            adapter.send_free.push(event.buffer);
        }
        adapter.output_stalled |= !event.ok();
        return true;
    }
    if adapter.notices.as_ref().is_some_and(|pipe| pipe.owns(event)) {
        if event.ok() {
            let data = unsafe { core::slice::from_raw_parts(event.buffer as *const u8, 16) };
            match (data[0], data[1]) {
                (0xA1, 0x00) => adapter.link = get16(data, 2) != 0,
                (0xA1, 0x2A) if event.left <= 48 => adapter.speed = get32(data, 8) / 1_000_000,
                _ => {}
            }
            if let Some(pipe) = &mut adapter.notices {
                pipe.submit(event.buffer, 64);
            }
        }
        return true;
    }
    false
}

pub fn recover(revive: impl Fn(&Pipe) -> bool) {
    let Some(adapter) = ADAPTER.get() else {
        return;
    };
    if core::mem::replace(&mut adapter.input_stalled, false) && revive(&adapter.input) {
        util::without_interrupts(|| adapter.fill());
    }
    if core::mem::replace(&mut adapter.output_stalled, false) && revive(&adapter.output) {
        util::without_interrupts(|| adapter.send_free = (0..SEND_BUFFERS).map(|i| adapter.send + i * SEND_SIZE).collect());
    }
}

/// The adapter as the network code sees a card.
pub struct Card;

impl Card {
    pub fn name(&self) -> &'static str {
        match ADAPTER.get() {
            Some(adapter) if adapter.protocol == Protocol::Ncm => "USB network adapter (NCM)",
            Some(adapter) if adapter.protocol == Protocol::Ecm => "USB network adapter (ECM)",
            _ => "USB network adapter (RNDIS)",
        }
    }

    pub fn link_up(&self) -> bool {
        ADAPTER.get().as_ref().is_some_and(|a| a.link)
    }

    pub fn speed(&self) -> u32 {
        ADAPTER.get().as_ref().map_or(0, |a| a.speed)
    }

    pub fn on_irq(&self) {}

    pub fn rx_pending(&self) -> bool {
        ADAPTER.get().as_ref().is_some_and(|a| !a.arrived.is_empty())
    }

    pub fn receive(&mut self, out: &mut [u8]) -> Option<usize> {
        let adapter = ADAPTER.get().as_mut()?;
        let first = adapter.arrived.front_mut()?;
        let buffer = first.buffer;
        let mut length = 0;
        if let Some((offset, count)) = first.frames.pop_front() {
            if count <= out.len() {
                unsafe { core::ptr::copy_nonoverlapping((buffer + offset as u32) as *const u8, out.as_mut_ptr(), count) };
                length = count;
            }
        }
        if first.frames.is_empty() {
            adapter.arrived.pop_front();
            let size = adapter.receive_size as usize;
            adapter.input.submit(buffer, size);
        }
        Some(length)
    }

    pub fn send(&mut self, frame: &[u8]) -> bool {
        let Some(adapter) = ADAPTER.get() else {
            return false;
        };
        if frame.len() > FRAME || adapter.output_stalled {
            return false;
        }
        let Some(buffer) = adapter.send_free.pop() else {
            return false; // all on their way; the sender tries again
        };
        let out = unsafe { core::slice::from_raw_parts_mut(buffer as *mut u8, SEND_SIZE as usize) };
        let packet = (adapter.output.packet as usize).max(8);
        let length = pack(adapter.protocol, frame, out, adapter.sequence, adapter.placement, packet);
        adapter.sequence = adapter.sequence.wrapping_add(1);
        adapter.output.submit(buffer, length);
        if adapter.protocol == Protocol::Ecm && length % packet == 0 {
            adapter.output.submit_quietly(buffer, 0);
        }
        true
    }
}

/// Self-test: what is packed must unpack to the same frame, and damaged
/// transfers must be survived.
pub fn packing_works() -> bool {
    let mut out = [0u8; SEND_SIZE as usize];
    for protocol in [Protocol::Ecm, Protocol::Rndis, Protocol::Ncm] {
        for size in [60usize, 61, 468, 484, 512, 980, 1024, 1514] {
            let frame: Vec<u8> = (0..size).map(|i| (i * 13 + size) as u8).collect();
            for placement in [(4, 0), (32, 14), (512, 0)] {
                let length = pack(protocol, &frame, &mut out, 7, placement, 512);
                let frames = unpack(protocol, &out[..length]);
                let [(offset, count)] = Vec::from(frames)[..] else {
                    return false;
                };
                if out[offset..offset + count] != frame[..] || protocol != Protocol::Ecm && length % 512 == 0 {
                    return false;
                }
                if protocol == Protocol::Ncm && offset % placement.0 != placement.1 % placement.0 {
                    return false;
                }
                // Damage each byte of the headers in turn.
                for at in 0..offset.min(64) {
                    let saved = core::mem::replace(&mut out[at], 0xFF);
                    if unpack(protocol, &out[..length]).iter().any(|&(o, c)| o + c > length) {
                        return false;
                    }
                    out[at] = saved;
                }
            }
        }
    }
    // Two frames in one RNDIS transfer.
    let first = pack(Protocol::Rndis, &[1; 60], &mut out, 0, (4, 0), 512);
    let mut both = out[..first].to_vec();
    let second = pack(Protocol::Rndis, &[2; 70], &mut out, 0, (4, 0), 512);
    both.extend_from_slice(&out[..second]);
    Vec::from(unpack(Protocol::Rndis, &both))[..] == [(44, 60), (first + 44, 70)]
        && parse_address("0202AbCd0042") == Some([2, 2, 0xAB, 0xCD, 0, 0x42])
        && parse_address("0302ABCD0042").is_none()
        && parse_address("0202ABCD004").is_none()
}
