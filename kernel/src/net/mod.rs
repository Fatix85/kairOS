//! Network: card drivers and a small IPv4 stack of our own.
//!
//! One kernel thread ("net") takes frames from the card and handles them:
//! ARP, ICMP echo, UDP sockets, DHCP and TCP connections. Everything else
//! in the kernel talks to the network through the functions below.

pub mod dhcp;
pub mod dns;
mod e1000;
pub mod http;
mod rtl8139;
pub mod tcp;
pub mod udp;

use crate::util::{self, Racy};
use crate::{cpu, interrupts, pci, sched, timer, usb};
use alloc::vec;
use core::fmt;

// --- addresses -----------------------------------------------------------------

pub type Mac = [u8; 6];
const BROADCAST_MAC: Mac = [0xFF; 6];

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Ip(pub [u8; 4]);

impl Ip {
    pub const ZERO: Ip = Ip([0; 4]);
    pub const BROADCAST: Ip = Ip([255; 4]);

    pub fn parse(text: &str) -> Option<Ip> {
        let mut out = [0u8; 4];
        let mut parts = text.split('.');
        for byte in &mut out {
            let part = parts.next()?;
            if part.is_empty() || part.len() > 3 || !part.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            *byte = part.parse().ok()?;
        }
        parts.next().is_none().then_some(Ip(out))
    }

    fn bits(self) -> u32 {
        u32::from_be_bytes(self.0)
    }

    pub fn is_zero(self) -> bool {
        self == Ip::ZERO
    }
}

impl fmt::Display for Ip {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}.{}.{}.{}", self.0[0], self.0[1], self.0[2], self.0[3])
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Error {
    NoCard,
    NoLink,
    NotConfigured,
    Unreachable,
    Timeout,
    Refused,
    Reset,
    Closed,
    TooMany,
    BadName,
    NotFound,
    BadReply,
    SendFailed,
    Offline,
}

impl Error {
    pub fn text(self) -> &'static str {
        match self {
            Error::NoCard => tr!("no network card" | "brak karty sieciowej"),
            Error::NoLink => tr!("the network cable is not connected" | "kabel sieciowy nie jest podłączony"),
            Error::NotConfigured => tr!("the network has no address yet" | "sieć nie ma jeszcze adresu"),
            Error::Unreachable => tr!("no answer on the local network" | "brak odpowiedzi w sieci lokalnej"),
            Error::Timeout => tr!("timed out" | "upłynął limit czasu"),
            Error::Refused => tr!("connection refused" | "połączenie odrzucone"),
            Error::Reset => tr!("connection reset by the other side" | "połączenie zerwane przez drugą stronę"),
            Error::Closed => tr!("connection closed" | "połączenie zamknięte"),
            Error::TooMany => tr!("too many connections open" | "za dużo otwartych połączeń"),
            Error::BadName => tr!("not a valid host name" | "niepoprawna nazwa komputera"),
            Error::NotFound => tr!("host name not found" | "nie znaleziono komputera o tej nazwie"),
            Error::BadReply => tr!("unexpected reply" | "nieoczekiwana odpowiedź"),
            Error::SendFailed => tr!("the card did not send the packet" | "karta nie wysłała pakietu"),
            Error::Offline => tr!("the network is switched off (\"net on\" switches it back on)" | "sieć jest wyłączona (włącza ją \"net on\")"),
        }
    }
}

pub type Result<T> = core::result::Result<T, Error>;

// --- the card ------------------------------------------------------------------

enum Card {
    E1000(e1000::E1000),
    Rtl8139(rtl8139::Rtl8139),
    Usb(usb::net::Card),
}

macro_rules! each_card {
    ($self:expr, $card:ident => $body:expr) => {
        match $self {
            Card::E1000($card) => $body,
            Card::Rtl8139($card) => $body,
            Card::Usb($card) => $body,
        }
    };
}

impl Card {
    fn name(&self) -> &'static str {
        match self {
            Card::E1000(_) => "Intel e1000",
            Card::Rtl8139(_) => "Realtek RTL8139",
            Card::Usb(card) => card.name(),
        }
    }
}

static CARD: Racy<Option<Card>> = Racy::new(None);

fn card() -> Option<&'static mut Card> {
    CARD.get().as_mut()
}

fn on_irq() {
    if let Some(card) = card() {
        each_card!(card, c => c.on_irq());
    }
    sched::notify_all();
}

fn rx_pending() -> bool {
    card().is_some_and(|card| each_card!(card, c => c.rx_pending()))
}

// --- configuration ---------------------------------------------------------------

#[derive(Clone, Copy)]
pub struct Config {
    pub ip: Ip,
    pub mask: Ip,
    pub gateway: Ip,
    pub dns: Ip,
    /// Seconds the address is ours for; 0 when set by hand.
    pub lease: u32,
}

#[derive(Clone, Copy)]
struct ArpEntry {
    ip: Ip,
    mac: Mac,
    seen: u32,
}

#[derive(Clone, Copy, Default)]
pub struct Counters {
    pub rx_frames: u32,
    pub tx_frames: u32,
    pub rx_bytes: u64,
    pub tx_bytes: u64,
    pub dropped: u32,
}

struct Net {
    mac: Mac,
    config: Option<Config>,
    arp: [Option<ArpEntry>; 16],
    thread: u32,
    ip_id: u16,
    counters: Counters,
    /// Waiting ping: (identifier, sequence, tick the reply arrived at).
    ping: Option<(u16, u16, Option<u32>)>,
    seed: u32,
}

static NET: Racy<Net> = Racy::new(Net {
    mac: [0; 6],
    config: None,
    arp: [None; 16],
    thread: 0,
    ip_id: 1,
    counters: Counters { rx_frames: 0, tx_frames: 0, rx_bytes: 0, tx_bytes: 0, dropped: 0 },
    ping: None,
    seed: 0x4B41_4952,
});

pub struct Status {
    pub card: &'static str,
    pub mac: Mac,
    pub link: bool,
    pub speed: u32,
    pub config: Option<Config>,
    pub counters: Counters,
}

pub fn status() -> Option<Status> {
    let card = card()?;
    util::without_interrupts(|| {
        let net = NET.get();
        Some(Status {
            card: card.name(),
            mac: net.mac,
            link: each_card!(card, c => c.link_up()),
            speed: each_card!(card, c => c.speed()),
            config: net.config,
            counters: net.counters,
        })
    })
}

pub fn config() -> Result<Config> {
    if card().is_none() {
        return Err(Error::NoCard);
    }
    util::without_interrupts(|| NET.get().config).ok_or(Error::NotConfigured)
}

pub fn set_config(config: Option<Config>) {
    util::without_interrupts(|| NET.get().config = config);
    sched::notify_all();
}

/// Change the name server only (the rest stays as assigned).
pub fn set_dns(dns: Ip) -> Result<()> {
    util::without_interrupts(|| match &mut NET.get().config {
        Some(config) => {
            config.dns = dns;
            Ok(())
        }
        None => Err(Error::NotConfigured),
    })
}

pub fn mac() -> Mac {
    NET.get().mac
}

/// Unpredictable-enough numbers for ports, sequence numbers and query ids.
/// Mixes the processor's cycle counter into a running state.
pub fn random() -> u32 {
    util::without_interrupts(|| {
        let net = NET.get();
        let mut x = net.seed ^ timer::ticks().rotate_left(16);
        if cpu::info().features_edx & (1 << 4) != 0 {
            let (low, high): (u32, u32);
            unsafe {
                core::arch::asm!("rdtsc", out("eax") low, out("edx") high, options(nomem, nostack));
            }
            x ^= low ^ high.rotate_left(13);
        }
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        net.seed = x.wrapping_add(0x9E37_79B9);
        x
    })
}

/// Test aid: lose one frame in `LOSS` in each direction (0 = none), to
/// exercise retransmission on a network that never loses anything.
static LOSS: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

pub fn set_loss(one_in: u32) {
    LOSS.store(one_in, core::sync::atomic::Ordering::Relaxed);
}

fn lose() -> bool {
    let one_in = LOSS.load(core::sync::atomic::Ordering::Relaxed);
    one_in != 0 && random() % one_in == 0
}

/// The switch behind "net off": while set, nothing is sent and everything
/// received is discarded.
static OFFLINE: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

pub fn set_offline(offline: bool) {
    OFFLINE.store(offline, core::sync::atomic::Ordering::Relaxed);
}

pub fn offline() -> bool {
    OFFLINE.load(core::sync::atomic::Ordering::Relaxed)
}

// --- journal of connections -----------------------------------------------------

/// One request that left this computer.
#[derive(Clone)]
pub struct Contact {
    /// Clock time, as seconds since midnight.
    pub at: u32,
    /// Name of the thread that asked.
    pub who: alloc::string::String,
    pub host: alloc::string::String,
    pub port: u16,
    pub encrypted: bool,
    pub sent: u64,
    pub received: u64,
    /// HTTP status, or 0 if the request failed.
    pub status: u32,
}

const JOURNAL: usize = 64;
static CONTACTS: Racy<alloc::collections::VecDeque<Contact>> = Racy::new(alloc::collections::VecDeque::new());

/// Record a request. Nothing leaves through the HTTP client without
/// passing here, so the journal is complete for everything it does.
pub fn record(contact: Contact) {
    util::without_interrupts(|| {
        let journal = CONTACTS.get();
        if journal.len() == JOURNAL {
            journal.pop_front();
        }
        journal.push_back(contact);
    });
}

pub fn journal() -> alloc::vec::Vec<Contact> {
    util::without_interrupts(|| CONTACTS.get().iter().cloned().collect())
}

// --- start -----------------------------------------------------------------------

/// Find a supported card and bring it up. Returns its name.
pub fn init() -> Option<&'static str> {
    let mut irq = 0;
    for device in pci::devices() {
        let started = if e1000::matches(&device) {
            e1000::E1000::start(&device).map(|c| {
                (irq, NET.get().mac) = (c.irq, c.mac);
                Card::E1000(c)
            })
        } else if rtl8139::matches(&device) {
            rtl8139::Rtl8139::start(&device).map(|c| {
                (irq, NET.get().mac) = (c.irq, c.mac);
                Card::Rtl8139(c)
            })
        } else {
            None
        };
        if let Some(card) = started {
            *CARD.get() = Some(card);
            break;
        }
    }
    let name = card()?.name();
    // Without a usable interrupt line the thread still polls on the clock.
    interrupts::set_irq_handler(irq, on_irq);
    start_thread()?;
    Some(name)
}

fn start_thread() -> Option<()> {
    if NET.get().thread == 0 {
        NET.get().thread = sched::spawn_kernel("net", thread, 0)?;
    }
    Some(())
}

pub fn has_card() -> bool {
    card().is_some()
}

/// A network adapter was plugged into USB. Only called without a card.
pub fn attach_usb(mac: Mac) {
    util::without_interrupts(|| {
        let net = NET.get();
        net.mac = mac;
        net.config = None;
        net.arp = [None; 16];
        *CARD.get() = Some(Card::Usb(usb::net::Card));
        dhcp::set_manual(false);
    });
    start_thread();
    sched::notify_all();
}

pub fn detach_usb() {
    util::without_interrupts(|| {
        *CARD.get() = None;
        NET.get().config = None;
    });
    sched::notify_all();
}

fn thread(_: usize) {
    let mut frame = vec![0u8; 1600];
    loop {
        let mut handled = 0;
        while handled < 64 {
            let Some(card) = card() else { break };
            let Some(length) = util::without_interrupts(|| each_card!(card, c => c.receive(&mut frame))) else {
                break;
            };
            handled += 1;
            if length >= 14 && !lose() && !offline() {
                let counters = &mut NET.get().counters;
                counters.rx_frames += 1;
                counters.rx_bytes += length as u64;
                on_frame(&frame[..length]);
            }
        }
        if card().is_none() {
            // Unplugged; what was open still has to time out.
            tcp::poll();
            sched::wait_until_timeout(|| card().is_some().then_some(()), 10);
            continue;
        }
        dhcp::poll();
        tcp::poll();
        if handled == 64 {
            sched::yield_now();
        } else {
            sched::wait_until_timeout(|| rx_pending().then_some(()), 2);
        }
    }
}

fn in_net_thread() -> bool {
    sched::current_id() == NET.get().thread
}

// --- Ethernet ----------------------------------------------------------------------

const ETH_ARP: u16 = 0x0806;
const ETH_IP: u16 = 0x0800;

fn send_frame(dst: Mac, ethertype: u16, parts: &[&[u8]]) -> Result<()> {
    let mut frame = [0u8; 1514];
    frame[..6].copy_from_slice(&dst);
    frame[6..12].copy_from_slice(&mac());
    frame[12..14].copy_from_slice(&ethertype.to_be_bytes());
    let mut at = 14;
    for part in parts {
        if at + part.len() > frame.len() {
            return Err(Error::SendFailed);
        }
        frame[at..at + part.len()].copy_from_slice(part);
        at += part.len();
    }
    let card = card().ok_or(Error::NoCard)?;
    if offline() {
        return Err(Error::Offline);
    }
    if lose() {
        return Ok(());
    }
    let sent = util::without_interrupts(|| {
        let ok = each_card!(card, c => c.send(&frame[..at]));
        let counters = &mut NET.get().counters;
        if ok {
            counters.tx_frames += 1;
            counters.tx_bytes += at as u64;
        }
        ok
    });
    if sent {
        Ok(())
    } else {
        Err(Error::SendFailed)
    }
}

fn on_frame(frame: &[u8]) {
    let ethertype = u16::from_be_bytes([frame[12], frame[13]]);
    let src: Mac = frame[6..12].try_into().unwrap();
    match ethertype {
        ETH_ARP => on_arp(&frame[14..]),
        ETH_IP => on_ip(src, &frame[14..]),
        _ => {}
    }
}

// --- ARP ---------------------------------------------------------------------------

fn arp_learn(ip: Ip, mac: Mac) {
    if ip.is_zero() || mac == BROADCAST_MAC {
        return;
    }
    util::without_interrupts(|| {
        let table = &mut NET.get().arp;
        let now = timer::ticks();
        let slot = table
            .iter()
            .position(|e| e.is_some_and(|e| e.ip == ip))
            .or_else(|| table.iter().position(|e| e.is_none()))
            .unwrap_or_else(|| {
                // Full: replace the entry not heard from for the longest.
                let mut oldest = 0;
                for (i, entry) in table.iter().enumerate() {
                    let age = |e: &Option<ArpEntry>| now.wrapping_sub(e.unwrap().seen);
                    if age(entry) > age(&table[oldest]) {
                        oldest = i;
                    }
                }
                oldest
            });
        table[slot] = Some(ArpEntry { ip, mac, seen: now });
    });
    sched::notify_all();
}

fn arp_lookup(ip: Ip) -> Option<Mac> {
    util::without_interrupts(|| NET.get().arp.iter().flatten().find(|e| e.ip == ip).map(|e| e.mac))
}

pub fn arp_table(mut each: impl FnMut(Ip, Mac)) {
    let table = util::without_interrupts(|| NET.get().arp);
    for entry in table.iter().flatten() {
        each(entry.ip, entry.mac);
    }
}

fn arp_packet(operation: u16, target_mac: Mac, target_ip: Ip) -> [u8; 28] {
    let our_ip = NET.get().config.map_or(Ip::ZERO, |c| c.ip);
    let mut p = [0u8; 28];
    p[..8].copy_from_slice(&[0, 1, 8, 0, 6, 4, 0, operation as u8]);
    p[8..14].copy_from_slice(&mac());
    p[14..18].copy_from_slice(&our_ip.0);
    p[18..24].copy_from_slice(&target_mac);
    p[24..28].copy_from_slice(&target_ip.0);
    p
}

fn on_arp(p: &[u8]) {
    if p.len() < 28 || p[..6] != [0, 1, 8, 0, 6, 4] {
        return;
    }
    let operation = u16::from_be_bytes([p[6], p[7]]);
    let sender_mac: Mac = p[8..14].try_into().unwrap();
    let sender_ip = Ip(p[14..18].try_into().unwrap());
    let target_ip = Ip(p[24..28].try_into().unwrap());
    let Some(config) = NET.get().config else { return };
    if target_ip != config.ip {
        return;
    }
    arp_learn(sender_ip, sender_mac);
    if operation == 1 {
        let _ = send_frame(sender_mac, ETH_ARP, &[&arp_packet(2, sender_mac, sender_ip)]);
    }
}

/// The Ethernet address to send to in order to reach `dst`: the host
/// itself on the local network, the gateway otherwise. May wait for an
/// ARP answer unless called from the network thread itself.
pub fn route(dst: Ip) -> Result<Mac> {
    if dst == Ip::BROADCAST {
        return Ok(BROADCAST_MAC);
    }
    let config = config()?;
    if !card().is_some_and(|card| each_card!(card, c => c.link_up())) {
        return Err(Error::NoLink);
    }
    let local = dst.bits() & config.mask.bits() == config.ip.bits() & config.mask.bits();
    if local && dst.bits() | config.mask.bits() == u32::MAX {
        return Ok(BROADCAST_MAC);
    }
    let hop = if local { dst } else { config.gateway };
    if hop.is_zero() {
        return Err(Error::Unreachable);
    }
    if let Some(mac) = arp_lookup(hop) {
        return Ok(mac);
    }
    let request = arp_packet(1, [0; 6], hop);
    if in_net_thread() {
        // Cannot wait for our own work: ask, and let the caller's retry
        // find the answer.
        let _ = send_frame(BROADCAST_MAC, ETH_ARP, &[&request]);
        return Err(Error::Unreachable);
    }
    for _ in 0..3 {
        send_frame(BROADCAST_MAC, ETH_ARP, &[&request])?;
        if let Some(mac) = sched::wait_until_timeout(|| arp_lookup(hop), timer::HZ) {
            return Ok(mac);
        }
    }
    Err(Error::Unreachable)
}

// --- IPv4 --------------------------------------------------------------------------

pub const PROTO_ICMP: u8 = 1;
pub const PROTO_TCP: u8 = 6;
pub const PROTO_UDP: u8 = 17;

/// Internet checksum over several pieces, as if they were one.
pub fn checksum(parts: &[&[u8]]) -> u16 {
    let mut sum = 0u32;
    let mut odd: Option<u8> = None;
    for part in parts {
        for &byte in *part {
            match odd.take() {
                Some(high) => sum += u16::from_be_bytes([high, byte]) as u32,
                None => odd = Some(byte),
            }
        }
    }
    if let Some(high) = odd {
        sum += (high as u32) << 8;
    }
    while sum >> 16 != 0 {
        sum = (sum & 0xFFFF) + (sum >> 16);
    }
    !(sum as u16)
}

/// The part of the header that TCP and UDP include in their checksum.
pub fn pseudo_header(src: Ip, dst: Ip, protocol: u8, length: usize) -> [u8; 12] {
    let mut p = [0u8; 12];
    p[..4].copy_from_slice(&src.0);
    p[4..8].copy_from_slice(&dst.0);
    p[9] = protocol;
    p[10..12].copy_from_slice(&(length as u16).to_be_bytes());
    p
}

/// Send an IP packet to a known Ethernet address.
pub fn send_ip_via(mac: Mac, src: Ip, dst: Ip, protocol: u8, parts: &[&[u8]]) -> Result<()> {
    let length: usize = 20 + parts.iter().map(|p| p.len()).sum::<usize>();
    if length > 1500 {
        return Err(Error::SendFailed);
    }
    let id = util::without_interrupts(|| {
        let net = NET.get();
        net.ip_id = net.ip_id.wrapping_add(1);
        net.ip_id
    });
    let mut header = [0u8; 20];
    header[0] = 0x45;
    header[2..4].copy_from_slice(&(length as u16).to_be_bytes());
    header[4..6].copy_from_slice(&id.to_be_bytes());
    header[6] = 0x40; // do not fragment
    header[8] = 64;
    header[9] = protocol;
    header[12..16].copy_from_slice(&src.0);
    header[16..20].copy_from_slice(&dst.0);
    let sum = checksum(&[&header]);
    header[10..12].copy_from_slice(&sum.to_be_bytes());

    let mut all: [&[u8]; 4] = [&header, &[], &[], &[]];
    for (slot, part) in all[1..].iter_mut().zip(parts) {
        *slot = part;
    }
    send_frame(mac, ETH_IP, &all)
}

pub fn send_ip(dst: Ip, protocol: u8, parts: &[&[u8]]) -> Result<()> {
    let mac = route(dst)?;
    send_ip_via(mac, config()?.ip, dst, protocol, parts)
}

fn on_ip(src_mac: Mac, p: &[u8]) {
    if p.len() < 20 || p[0] >> 4 != 4 {
        return;
    }
    let header = (p[0] & 0xF) as usize * 4;
    let total = u16::from_be_bytes([p[2], p[3]]) as usize;
    if header < 20 || total < header || total > p.len() || checksum(&[&p[..header]]) != 0 {
        NET.get().counters.dropped += 1;
        return;
    }
    // Fragments are not reassembled.
    if u16::from_be_bytes([p[6], p[7]]) & 0x3FFF != 0 {
        NET.get().counters.dropped += 1;
        return;
    }
    let src = Ip(p[12..16].try_into().unwrap());
    let dst = Ip(p[16..20].try_into().unwrap());
    let payload = &p[header..total];
    let protocol = p[9];

    let config = NET.get().config;
    match config {
        Some(config) => {
            let broadcast = dst == Ip::BROADCAST || dst.bits() == config.ip.bits() | !config.mask.bits();
            if dst != config.ip && !broadcast {
                return;
            }
            // A neighbour that talks to us can be answered without asking.
            if src.bits() & config.mask.bits() == config.ip.bits() & config.mask.bits() {
                arp_learn(src, src_mac);
            }
        }
        // No address yet: only address assignment is listened to.
        None if protocol == PROTO_UDP => {}
        None => return,
    }

    match protocol {
        PROTO_ICMP => on_icmp(src, payload),
        PROTO_UDP => udp::on_packet(src, dst, payload),
        PROTO_TCP if config.is_some() => tcp::on_segment(src, dst, payload),
        _ => {}
    }
}

// --- ICMP --------------------------------------------------------------------------

fn on_icmp(src: Ip, p: &[u8]) {
    if p.len() < 8 || checksum(&[p]) != 0 {
        return;
    }
    match p[0] {
        // Echo request: answer with the same data.
        8 => {
            let mut header = [0u8; 8];
            header[4..8].copy_from_slice(&p[4..8]);
            let sum = checksum(&[&header, &p[8..]]);
            header[2..4].copy_from_slice(&sum.to_be_bytes());
            let _ = send_ip(src, PROTO_ICMP, &[&header, &p[8..]]);
        }
        // Echo reply: is anyone waiting for it?
        0 => {
            let id = u16::from_be_bytes([p[4], p[5]]);
            let seq = u16::from_be_bytes([p[6], p[7]]);
            let ping = &mut NET.get().ping;
            if let Some((want_id, want_seq, arrived)) = ping {
                if (*want_id, *want_seq) == (id, seq) && arrived.is_none() {
                    *arrived = Some(timer::ticks());
                    sched::notify_all();
                }
            }
        }
        _ => {}
    }
}

/// Send one echo request and wait for the answer. Returns the round trip
/// in milliseconds (the clock ticks every 10 ms).
pub fn ping(dst: Ip, sequence: u16, timeout_ms: u32) -> Result<u32> {
    let id = random() as u16;
    let mut header = [8u8, 0, 0, 0, 0, 0, 0, 0];
    header[4..6].copy_from_slice(&id.to_be_bytes());
    header[6..8].copy_from_slice(&sequence.to_be_bytes());
    let data = *b"KairOS echo request, 32 bytes...";
    let sum = checksum(&[&header, &data]);
    header[2..4].copy_from_slice(&sum.to_be_bytes());

    let mac = route(dst)?;
    util::without_interrupts(|| NET.get().ping = Some((id, sequence, None)));
    let started = timer::ticks();
    send_ip_via(mac, config()?.ip, dst, PROTO_ICMP, &[&header, &data])?;
    let arrived = sched::wait_until_timeout(|| NET.get().ping.and_then(|(_, _, at)| at), timer::ms_to_ticks(timeout_ms));
    util::without_interrupts(|| NET.get().ping = None);
    arrived.map(|at| at.wrapping_sub(started) * (1000 / timer::HZ)).ok_or(Error::Timeout)
}

/// Turn "example.org" or "10.0.2.2" into an address.
pub fn resolve(host: &str) -> Result<Ip> {
    match Ip::parse(host) {
        Some(ip) => Ok(ip),
        None => dns::lookup(host),
    }
}
