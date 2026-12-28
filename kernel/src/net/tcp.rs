//! TCP, client side: reliable byte streams to a server.
//!
//! Deliberately plain: segments that arrive ahead of a gap are kept and
//! joined up once the gap is filled; lost segments are resent after a
//! timeout that doubles each time, or at once when the other side reports
//! the same gap three times; the amount in flight is bounded by the
//! receiver's window. No selective acknowledgment, no window scaling, no
//! congestion window.

use super::{checksum, config, pseudo_header, random, route, send_ip_via, Error, Ip, Mac, Result, PROTO_TCP};
use crate::util::{self, Racy};
use crate::{sched, timer};
use alloc::boxed::Box;
use alloc::collections::VecDeque;
use alloc::vec::Vec;

const MAX_CONNECTIONS: usize = 8;
const RX_CAPACITY: usize = 32 * 1024;
const TX_CAPACITY: usize = 8 * 1024;
const OUR_MSS: usize = 1460;
const FIRST_RTO: u32 = timer::HZ; // one second
const MAX_RTO: u32 = 8 * timer::HZ;
const MAX_RETRIES: u32 = 6;
/// Segments kept while waiting for an earlier one.
const MAX_AHEAD: usize = 24;

const FIN: u8 = 0x01;
const SYN: u8 = 0x02;
const RST: u8 = 0x04;
const PSH: u8 = 0x08;
const ACK: u8 = 0x10;

#[derive(Clone, Copy, PartialEq)]
enum State {
    SynSent,
    Established,
    Closed,
}

struct Connection {
    state: State,
    mac: Mac,
    local: Ip,
    remote: Ip,
    local_port: u16,
    remote_port: u16,
    /// Oldest byte not yet acknowledged; `tx` starts here.
    snd_una: u32,
    /// Next byte to send.
    snd_nxt: u32,
    /// Highest sequence number ever sent.
    snd_max: u32,
    snd_wnd: u32,
    mss: usize,
    rcv_nxt: u32,
    rx: VecDeque<u8>,
    /// Data that arrived ahead of a gap: (sequence number, bytes).
    ahead: Vec<(u32, Vec<u8>)>,
    /// Acknowledgments in a row that acknowledged nothing new.
    repeats: u32,
    tx: VecDeque<u8>,
    fin_wanted: bool,
    fin_sent: bool,
    fin_acked: bool,
    peer_fin: bool,
    error: Option<Error>,
    timer_on: bool,
    retx_at: u32,
    rto: u32,
    retries: u32,
    /// Window size last told to the other side.
    advertised: usize,
    /// False once the owner has let go of the connection.
    owned: bool,
    linger_until: u32,
}

static CONNECTIONS: Racy<[Option<Box<Connection>>; MAX_CONNECTIONS]> = Racy::new([const { None }; MAX_CONNECTIONS]);

/// a < b in sequence space (numbers wrap around).
fn before(a: u32, b: u32) -> bool {
    (a.wrapping_sub(b) as i32) < 0
}

fn due(at: u32) -> bool {
    timer::ticks().wrapping_sub(at) < u32::MAX / 2
}

impl Connection {
    fn window(&self) -> usize {
        RX_CAPACITY - self.rx.len()
    }

    fn segment(&mut self, seq: u32, flags: u8, data: &[u8]) {
        let mut header = [0u8; 24];
        let options = if flags & SYN != 0 { 4 } else { 0 };
        let length = 20 + options;
        header[..2].copy_from_slice(&self.local_port.to_be_bytes());
        header[2..4].copy_from_slice(&self.remote_port.to_be_bytes());
        header[4..8].copy_from_slice(&seq.to_be_bytes());
        if flags & ACK != 0 {
            header[8..12].copy_from_slice(&self.rcv_nxt.to_be_bytes());
        }
        header[12] = (length as u8 / 4) << 4;
        header[13] = flags;
        self.advertised = self.window();
        header[14..16].copy_from_slice(&(self.advertised.min(0xFFFF) as u16).to_be_bytes());
        if options != 0 {
            header[20..24].copy_from_slice(&[2, 4, (OUR_MSS >> 8) as u8, OUR_MSS as u8]);
        }
        let header = &mut header[..length];
        let pseudo = pseudo_header(self.local, self.remote, PROTO_TCP, length + data.len());
        let sum = checksum(&[&pseudo, header, data]);
        header[16..18].copy_from_slice(&sum.to_be_bytes());
        let _ = send_ip_via(self.mac, self.local, self.remote, PROTO_TCP, &[header, data]);
    }

    fn ack(&mut self) {
        self.segment(self.snd_nxt, ACK, &[]);
    }

    fn arm_timer(&mut self) {
        self.timer_on = true;
        self.retx_at = timer::ticks().wrapping_add(self.rto);
    }

    /// Send whatever the window allows, then the closing FIN if it is due.
    fn output(&mut self) {
        if self.state != State::Established {
            return;
        }
        let window = self.snd_wnd.max(1) as usize; // a closed window is probed with one byte
        let mut buffer = [0u8; OUR_MSS];
        loop {
            let offset = self.snd_nxt.wrapping_sub(self.snd_una) as usize;
            if self.fin_sent || offset >= self.tx.len() || offset >= window {
                break;
            }
            let count = self.mss.min(self.tx.len() - offset).min(window - offset);
            for (slot, byte) in buffer.iter_mut().zip(self.tx.range(offset..offset + count)) {
                *slot = *byte;
            }
            let last = offset + count == self.tx.len();
            self.segment(self.snd_nxt, if last { ACK | PSH } else { ACK }, &buffer[..count]);
            self.snd_nxt = self.snd_nxt.wrapping_add(count as u32);
        }
        let all_sent = self.snd_nxt.wrapping_sub(self.snd_una) as usize == self.tx.len();
        if self.fin_wanted && !self.fin_sent && all_sent {
            self.segment(self.snd_nxt, FIN | ACK, &[]);
            self.snd_nxt = self.snd_nxt.wrapping_add(1);
            self.fin_sent = true;
        }
        if before(self.snd_max, self.snd_nxt) {
            self.snd_max = self.snd_nxt;
        }
        if self.snd_nxt != self.snd_una && !self.timer_on {
            self.arm_timer();
        }
    }

    fn fail(&mut self, error: Error) {
        self.error = Some(error);
        self.state = State::Closed;
        self.timer_on = false;
    }

    fn on_timeout(&mut self) {
        self.retries += 1;
        if self.retries > MAX_RETRIES {
            self.fail(Error::Timeout);
            return;
        }
        self.rto = (self.rto * 2).min(MAX_RTO);
        match self.state {
            State::SynSent => self.segment(self.snd_una, SYN, &[]),
            State::Established => {
                // Go back to the first unacknowledged byte.
                self.snd_nxt = self.snd_una;
                self.fin_sent = false;
                self.output();
            }
            State::Closed => {}
        }
        self.arm_timer();
    }

    fn input(&mut self, seq: u32, ack: u32, flags: u8, window: u32, mss: Option<usize>, data: &[u8]) {
        match self.state {
            State::SynSent => {
                let acceptable = flags & ACK != 0 && ack == self.snd_nxt;
                if flags & RST != 0 {
                    if acceptable {
                        self.fail(Error::Refused);
                    }
                } else if flags & SYN != 0 && acceptable {
                    self.rcv_nxt = seq.wrapping_add(1);
                    self.snd_una = ack;
                    self.snd_wnd = window;
                    self.mss = mss.unwrap_or(536).clamp(64, OUR_MSS);
                    self.state = State::Established;
                    self.retries = 0;
                    self.rto = FIRST_RTO;
                    self.timer_on = false;
                    self.ack();
                }
            }
            State::Established => {
                if flags & RST != 0 {
                    if seq == self.rcv_nxt {
                        self.fail(Error::Reset);
                    }
                    return;
                }
                if flags & ACK != 0 && !before(ack, self.snd_una) && !before(self.snd_max, ack) {
                    let acked = ack.wrapping_sub(self.snd_una) as usize;
                    if acked > 0 {
                        let data_acked = acked.min(self.tx.len());
                        self.tx.drain(..data_acked);
                        self.snd_una = ack;
                        if before(self.snd_nxt, ack) {
                            self.snd_nxt = ack;
                        }
                        if self.fin_sent && acked > data_acked {
                            self.fin_acked = true;
                        }
                        self.retries = 0;
                        self.rto = FIRST_RTO;
                        self.timer_on = false;
                        if self.snd_nxt != self.snd_una {
                            self.arm_timer();
                        }
                        self.repeats = 0;
                    } else if data.is_empty() && flags & FIN == 0 && self.snd_nxt != self.snd_una {
                        self.repeats += 1;
                        if self.repeats == 3 {
                            // The same gap reported three times: resend
                            // without waiting for the timer.
                            self.snd_nxt = self.snd_una;
                            self.fin_sent = false;
                        }
                    }
                    self.snd_wnd = window;
                }

                let mut data = data;
                let mut seq = seq;
                // Drop the part already received.
                if before(seq, self.rcv_nxt) {
                    let old = self.rcv_nxt.wrapping_sub(seq) as usize;
                    if old >= data.len() && !(old == data.len() && flags & FIN != 0) {
                        if !data.is_empty() || flags & FIN != 0 {
                            self.ack();
                        }
                        self.output();
                        return;
                    }
                    data = &data[old.min(data.len())..];
                    seq = self.rcv_nxt;
                }
                let had_payload = !data.is_empty() || flags & FIN != 0;
                if seq == self.rcv_nxt && !self.peer_fin {
                    let take = data.len().min(self.window());
                    self.rx.extend(&data[..take]);
                    self.rcv_nxt = self.rcv_nxt.wrapping_add(take as u32);
                    if flags & FIN != 0 && take == data.len() {
                        self.peer_fin = true;
                        self.rcv_nxt = self.rcv_nxt.wrapping_add(1);
                    }
                    self.join_ahead();
                } else if !self.peer_fin && !data.is_empty() && flags & FIN == 0 {
                    // Ahead of a gap: keep it if it fits in the window.
                    let offset = seq.wrapping_sub(self.rcv_nxt) as usize;
                    let known = self.ahead.iter().any(|(s, _)| *s == seq);
                    if !known && self.ahead.len() < MAX_AHEAD && offset + data.len() <= self.window() {
                        self.ahead.push((seq, data.to_vec()));
                    }
                }
                if had_payload {
                    // In order or not, tell the sender what we expect next.
                    self.ack();
                }
                self.output();
            }
            State::Closed => {}
        }
    }

    /// Append kept segments that now continue the stream.
    fn join_ahead(&mut self) {
        loop {
            let next = self.rcv_nxt;
            // A kept segment that starts at or before the next expected byte.
            let Some(index) = self.ahead.iter().position(|(seq, _)| !before(next, *seq)) else {
                return;
            };
            let (seq, data) = self.ahead.swap_remove(index);
            let skip = next.wrapping_sub(seq) as usize;
            if skip < data.len() {
                let take = (data.len() - skip).min(self.window());
                self.rx.extend(&data[skip..skip + take]);
                self.rcv_nxt = self.rcv_nxt.wrapping_add(take as u32);
            }
        }
    }

    /// Both directions shut down cleanly?
    fn finished(&self) -> bool {
        self.fin_acked && self.peer_fin
    }
}

/// Answer a segment nobody is waiting for, so the sender gives up at once.
fn refuse(local: Ip, remote: Ip, p: &[u8], data_length: usize) {
    let flags = p[13];
    if flags & RST != 0 {
        return;
    }
    let Ok(mac) = route(remote) else { return };
    let seq = u32::from_be_bytes(p[4..8].try_into().unwrap());
    let ack = u32::from_be_bytes(p[8..12].try_into().unwrap());
    let mut header = [0u8; 20];
    header[..2].copy_from_slice(&p[2..4]);
    header[2..4].copy_from_slice(&p[..2]);
    if flags & ACK != 0 {
        header[4..8].copy_from_slice(&ack.to_be_bytes());
        header[13] = RST;
    } else {
        let expected = seq.wrapping_add(data_length as u32).wrapping_add((flags & (SYN | FIN) != 0) as u32);
        header[8..12].copy_from_slice(&expected.to_be_bytes());
        header[13] = RST | ACK;
    }
    header[12] = 5 << 4;
    let sum = checksum(&[&pseudo_header(local, remote, PROTO_TCP, 20), &header]);
    header[16..18].copy_from_slice(&sum.to_be_bytes());
    let _ = send_ip_via(mac, local, remote, PROTO_TCP, &[&header]);
}

pub(super) fn on_segment(src: Ip, dst: Ip, p: &[u8]) {
    if p.len() < 20 || checksum(&[&pseudo_header(src, dst, PROTO_TCP, p.len()), p]) != 0 {
        return;
    }
    let header = (p[12] >> 4) as usize * 4;
    if header < 20 || header > p.len() {
        return;
    }
    let from_port = u16::from_be_bytes([p[0], p[1]]);
    let to_port = u16::from_be_bytes([p[2], p[3]]);
    let seq = u32::from_be_bytes(p[4..8].try_into().unwrap());
    let ack = u32::from_be_bytes(p[8..12].try_into().unwrap());
    let flags = p[13];
    let window = u16::from_be_bytes([p[14], p[15]]) as u32;
    let data = &p[header..];

    // Options: only the maximum segment size is of interest.
    let mut mss = None;
    let mut options = &p[20..header];
    while let [kind, rest @ ..] = options {
        match *kind {
            0 => break,
            1 => options = rest,
            _ => {
                let Some(&length) = rest.first() else { break };
                let Some(body) = options.get(2..length as usize) else { break };
                if *kind == 2 && body.len() == 2 {
                    mss = Some(u16::from_be_bytes([body[0], body[1]]) as usize);
                }
                options = &options[length as usize..];
            }
        }
    }

    let found = util::without_interrupts(|| {
        let connection = CONNECTIONS.get().iter_mut().flatten().find(|c| {
            c.state != State::Closed && c.remote == src && c.remote_port == from_port && c.local_port == to_port
        });
        match connection {
            Some(connection) => {
                connection.input(seq, ack, flags, window, mss, data);
                true
            }
            None => false,
        }
    });
    if found {
        sched::notify_all();
    } else {
        refuse(dst, src, p, data.len());
    }
}

/// Timers: resend what was not acknowledged, free what was let go.
pub(super) fn poll() {
    let mut changed = false;
    for index in 0..MAX_CONNECTIONS {
        let dead = util::without_interrupts(|| {
            let slot = &mut CONNECTIONS.get()[index];
            let connection = slot.as_mut()?;
            if connection.timer_on && due(connection.retx_at) {
                connection.timer_on = false;
                connection.on_timeout();
                changed = true;
            }
            let gone = connection.state == State::Closed || connection.finished() || due(connection.linger_until);
            if !connection.owned && gone {
                if connection.state == State::Established && !connection.finished() {
                    // Let go without a clean close: tell the other side.
                    connection.segment(connection.snd_nxt, RST | ACK, &[]);
                }
                return slot.take();
            }
            None
        });
        drop(dead);
    }
    if changed {
        sched::notify_all();
    }
}

fn with<R>(index: usize, f: impl FnOnce(&mut Connection) -> R) -> R {
    util::without_interrupts(|| f(CONNECTIONS.get()[index].as_mut().expect("stream without a connection")))
}

/// One end of an open connection. Dropping it closes the connection.
pub struct Stream {
    index: usize,
}

impl Stream {
    pub fn connect(remote: Ip, port: u16, timeout_ms: u32) -> Result<Stream> {
        if super::offline() {
            return Err(Error::Offline);
        }
        let local = config()?.ip;
        let mac = route(remote)?;
        let iss = random();
        let connection = Box::new(Connection {
            state: State::SynSent,
            mac,
            local,
            remote,
            local_port: 0,
            remote_port: port,
            snd_una: iss,
            snd_nxt: iss.wrapping_add(1),
            snd_max: iss.wrapping_add(1),
            snd_wnd: 0,
            mss: 536,
            rcv_nxt: 0,
            rx: VecDeque::with_capacity(RX_CAPACITY),
            ahead: Vec::new(),
            repeats: 0,
            tx: VecDeque::with_capacity(TX_CAPACITY),
            fin_wanted: false,
            fin_sent: false,
            fin_acked: false,
            peer_fin: false,
            error: None,
            timer_on: false,
            retx_at: 0,
            rto: FIRST_RTO,
            retries: 0,
            advertised: RX_CAPACITY,
            owned: true,
            linger_until: 0,
        });
        let index = util::without_interrupts(move || {
            let table = CONNECTIONS.get();
            let index = table.iter().position(|c| c.is_none())?;
            let mut connection = connection;
            connection.local_port = loop {
                let candidate = 49152 + (random() % 16000) as u16;
                if !table.iter().flatten().any(|c| c.local_port == candidate) {
                    break candidate;
                }
            };
            connection.linger_until = timer::ticks().wrapping_add(u32::MAX / 4);
            connection.segment(iss, SYN, &[]);
            connection.arm_timer();
            table[index] = Some(connection);
            Some(index)
        })
        .ok_or(Error::TooMany)?;
        let stream = Stream { index };

        let outcome = sched::wait_until_timeout(
            || with(index, |c| match (c.state, c.error) {
                (_, Some(error)) => Some(Err(error)),
                (State::Established, _) => Some(Ok(())),
                _ => None,
            }),
            timer::ms_to_ticks(timeout_ms),
        );
        match outcome {
            Some(Ok(())) => Ok(stream),
            Some(Err(error)) => Err(error),
            None => Err(Error::Timeout),
        }
    }

    /// Queue all of `data` for sending; waits while the buffer is full.
    pub fn write_all(&mut self, mut data: &[u8]) -> Result<()> {
        let index = self.index;
        while !data.is_empty() {
            let taken = sched::wait_until_timeout(
                || with(index, |c| {
                    if let Some(error) = c.error {
                        return Some(Err(error));
                    }
                    if c.state != State::Established || c.fin_wanted {
                        return Some(Err(Error::Closed));
                    }
                    let room = TX_CAPACITY - c.tx.len();
                    if room == 0 {
                        return None;
                    }
                    let count = room.min(data.len());
                    c.tx.extend(&data[..count]);
                    c.output();
                    Some(Ok(count))
                }),
                60 * timer::HZ,
            )
            .unwrap_or(Err(Error::Timeout))?;
            data = &data[taken..];
        }
        Ok(())
    }

    /// Read what has arrived, waiting for at least one byte. Returns 0
    /// when the other side has finished sending.
    pub fn read(&mut self, out: &mut [u8], timeout_ms: u32) -> Result<usize> {
        let index = self.index;
        sched::wait_until_timeout(
            || with(index, |c| {
                if !c.rx.is_empty() {
                    let count = out.len().min(c.rx.len());
                    for (slot, byte) in out.iter_mut().zip(c.rx.drain(..count)) {
                        *slot = byte;
                    }
                    // Tell the sender when a closed window opens up again.
                    if c.state == State::Established && c.advertised < c.mss * 2 && c.window() >= RX_CAPACITY / 2 {
                        c.ack();
                    }
                    return Some(Ok(count));
                }
                if c.peer_fin {
                    return Some(Ok(0));
                }
                c.error.map(Err)
            }),
            timer::ms_to_ticks(timeout_ms),
        )
        .unwrap_or(Err(Error::Timeout))
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        with(self.index, |c| {
            c.owned = false;
            c.fin_wanted = true;
            c.linger_until = timer::ticks().wrapping_add(5 * timer::HZ);
            c.output();
        });
    }
}
