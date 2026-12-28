//! UDP: numbered ports, each with a short queue of received datagrams.

use super::{checksum, config, dhcp, pseudo_header, random, route, send_ip_via, Error, Ip, Mac, Result, PROTO_UDP};
use crate::util::{self, Racy};
use crate::{sched, timer};
use alloc::collections::VecDeque;
use alloc::vec::Vec;

const MAX_SOCKETS: usize = 8;
const QUEUE: usize = 8;

pub struct Datagram {
    pub from: Ip,
    pub port: u16,
    pub data: Vec<u8>,
}

struct Slot {
    port: u16,
    queue: VecDeque<Datagram>,
}

static SLOTS: Racy<Vec<Slot>> = Racy::new(Vec::new());

/// An open port. Dropping it closes the port.
pub struct Socket {
    port: u16,
}

impl Socket {
    /// Open a port; 0 picks a free one.
    pub fn bind(port: u16) -> Result<Socket> {
        util::without_interrupts(|| {
            let slots = SLOTS.get();
            if slots.len() >= MAX_SOCKETS {
                return Err(Error::TooMany);
            }
            let port = if port != 0 {
                port
            } else {
                loop {
                    let candidate = 49152 + (random() % 16000) as u16;
                    if !slots.iter().any(|s| s.port == candidate) {
                        break candidate;
                    }
                }
            };
            if slots.iter().any(|s| s.port == port) {
                return Err(Error::TooMany);
            }
            slots.push(Slot { port, queue: VecDeque::new() });
            Ok(Socket { port })
        })
    }

    pub fn send_to(&self, dst: Ip, port: u16, data: &[u8]) -> Result<()> {
        send_raw(route(dst)?, config()?.ip, self.port, dst, port, data)
    }

    /// Wait for the next datagram.
    pub fn receive(&self, timeout_ms: u32) -> Option<Datagram> {
        let port = self.port;
        sched::wait_until_timeout(
            || SLOTS.get().iter_mut().find(|s| s.port == port).and_then(|s| s.queue.pop_front()),
            timer::ms_to_ticks(timeout_ms),
        )
    }
}

impl Drop for Socket {
    fn drop(&mut self) {
        let port = self.port;
        // The queue is freed outside the critical section.
        let slot = util::without_interrupts(|| {
            let slots = SLOTS.get();
            slots.iter().position(|s| s.port == port).map(|i| slots.swap_remove(i))
        });
        drop(slot);
    }
}

/// Send a datagram with every address given by the caller (address
/// assignment has to send before the computer has an address).
pub(super) fn send_raw(mac: Mac, src: Ip, src_port: u16, dst: Ip, dst_port: u16, data: &[u8]) -> Result<()> {
    let mut header = [0u8; 8];
    header[..2].copy_from_slice(&src_port.to_be_bytes());
    header[2..4].copy_from_slice(&dst_port.to_be_bytes());
    header[4..6].copy_from_slice(&((8 + data.len()) as u16).to_be_bytes());
    let pseudo = pseudo_header(src, dst, PROTO_UDP, 8 + data.len());
    let sum = match checksum(&[&pseudo, &header, data]) {
        0 => 0xFFFF,
        sum => sum,
    };
    header[6..8].copy_from_slice(&sum.to_be_bytes());
    send_ip_via(mac, src, dst, PROTO_UDP, &[&header, data])
}

pub(super) fn on_packet(src: Ip, dst: Ip, p: &[u8]) {
    if p.len() < 8 {
        return;
    }
    let from_port = u16::from_be_bytes([p[0], p[1]]);
    let to_port = u16::from_be_bytes([p[2], p[3]]);
    let length = u16::from_be_bytes([p[4], p[5]]) as usize;
    if length < 8 || length > p.len() {
        return;
    }
    let p = &p[..length];
    // A zero checksum means the sender did not compute one.
    if p[6..8] != [0, 0] && checksum(&[&pseudo_header(src, dst, PROTO_UDP, length), p]) != 0 {
        return;
    }
    let data = &p[8..];
    if to_port == dhcp::CLIENT_PORT {
        dhcp::on_packet(data);
        return;
    }
    let datagram = Datagram { from: src, port: from_port, data: data.to_vec() };
    let delivered = util::without_interrupts(|| {
        match SLOTS.get().iter_mut().find(|s| s.port == to_port) {
            Some(slot) if slot.queue.len() < QUEUE => {
                slot.queue.push_back(datagram);
                true
            }
            _ => false,
        }
    });
    if delivered {
        sched::notify_all();
    }
}
