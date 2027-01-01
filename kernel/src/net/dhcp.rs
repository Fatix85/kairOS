//! DHCP client: asks the local network for an address, a gateway and a
//! name server, and renews the lease half way through.
//!
//! Runs inside the network thread as a small state machine, so it never
//! blocks packet handling.

use super::{mac, random, set_config, udp, Config, Ip, BROADCAST_MAC};
use crate::timer;
use crate::util::Racy;

pub const CLIENT_PORT: u16 = 68;
const SERVER_PORT: u16 = 67;

const DISCOVER: u8 = 1;
const OFFER: u8 = 2;
const REQUEST: u8 = 3;
const ACK: u8 = 5;
const NAK: u8 = 6;

#[derive(Clone, Copy, PartialEq)]
enum Phase {
    /// Switched off: the address was set by hand.
    Manual,
    Start,
    Discovering,
    Requesting,
    Bound,
    Renewing,
}

struct State {
    phase: Phase,
    xid: u32,
    next_at: u32,
    tries: u32,
    offered: Ip,
    server: Ip,
    bound_at: u32,
    lease: u32,
}

static STATE: Racy<State> = Racy::new(State {
    phase: Phase::Start,
    xid: 0,
    next_at: 0,
    tries: 0,
    offered: Ip::ZERO,
    server: Ip::ZERO,
    bound_at: 0,
    lease: 0,
});

/// Stop asking (after "net static") or start over (after "net dhcp").
pub fn set_manual(manual: bool) {
    crate::util::without_interrupts(|| {
        STATE.get().phase = if manual { Phase::Manual } else { Phase::Start };
    });
}

pub fn describe() -> &'static str {
    match STATE.get().phase {
        Phase::Manual => tr!("set by hand" | "ustawiony ręcznie"),
        Phase::Start | Phase::Discovering => tr!("looking for a DHCP server" | "szukanie serwera DHCP"),
        Phase::Requesting => tr!("requesting an address" | "prośba o adres"),
        Phase::Bound | Phase::Renewing => tr!("assigned by DHCP" | "przydzielony przez DHCP"),
    }
}

fn send(kind: u8) {
    let state = STATE.get();
    let renewing = state.phase == Phase::Renewing;
    let mut p = [0u8; 300];
    p[0] = 1; // request
    p[1] = 1; // Ethernet
    p[2] = 6;
    p[4..8].copy_from_slice(&state.xid.to_be_bytes());
    if renewing {
        p[12..16].copy_from_slice(&state.offered.0);
    } else {
        p[10] = 0x80; // answer by broadcast: we have no address to answer to
    }
    p[28..34].copy_from_slice(&mac());
    p[236..240].copy_from_slice(&[99, 130, 83, 99]);
    let mut at = 240;
    let mut option = |code: u8, data: &[u8]| {
        p[at] = code;
        p[at + 1] = data.len() as u8;
        p[at + 2..at + 2 + data.len()].copy_from_slice(data);
        at += 2 + data.len();
    };
    option(53, &[kind]);
    if kind == REQUEST && !renewing {
        option(50, &state.offered.0);
        option(54, &state.server.0);
    }
    option(12, b"kairos");
    option(55, &[1, 3, 6, 51]);
    p[at] = 255;
    let source = if renewing { state.offered } else { Ip::ZERO };
    let _ = udp::send_raw(BROADCAST_MAC, source, CLIENT_PORT, Ip::BROADCAST, SERVER_PORT, &p);
}

/// Called by the network thread a few dozen times per second.
pub(super) fn poll() {
    let now = timer::ticks();
    let state = STATE.get();
    let due = now.wrapping_sub(state.next_at) < u32::MAX / 2;
    match state.phase {
        Phase::Manual => {}
        Phase::Start => {
            state.xid = random();
            state.tries = 0;
            state.phase = Phase::Discovering;
            state.next_at = now + 2 * timer::HZ;
            send(DISCOVER);
        }
        Phase::Discovering if due => {
            state.tries += 1;
            // 2, 4, 8, then every 16 seconds for as long as it takes.
            state.next_at = now + (2 << state.tries.min(3)) * timer::HZ;
            send(DISCOVER);
        }
        Phase::Requesting | Phase::Renewing if due => {
            state.tries += 1;
            if state.tries > 3 {
                let expired = timer::uptime_secs().wrapping_sub(state.bound_at) >= state.lease;
                if state.phase == Phase::Requesting || expired {
                    set_config(None);
                    state.phase = Phase::Start;
                } else {
                    // Keep the address and try again later.
                    state.phase = Phase::Bound;
                    state.bound_at += state.lease / 8;
                }
            } else {
                state.next_at = now + 3 * timer::HZ;
                send(REQUEST);
            }
        }
        Phase::Bound if timer::uptime_secs().wrapping_sub(state.bound_at) >= state.lease / 2 => {
            state.phase = Phase::Renewing;
            state.tries = 0;
            state.xid = random();
            state.next_at = now + 3 * timer::HZ;
            send(REQUEST);
        }
        _ => {}
    }
}

pub(super) fn on_packet(p: &[u8]) {
    let state = STATE.get();
    if p.len() < 244 || p[0] != 2 || p[4..8] != state.xid.to_be_bytes() || p[28..34] != mac() {
        return;
    }
    if p[236..240] != [99, 130, 83, 99] {
        return;
    }
    let yours = Ip(p[16..20].try_into().unwrap());
    let (mut kind, mut server, mut mask, mut gateway, mut dns, mut lease) =
        (0, Ip::ZERO, Ip([255, 255, 255, 0]), Ip::ZERO, Ip::ZERO, 3600u32);
    let mut at = 240;
    while at < p.len() && p[at] != 255 {
        if p[at] == 0 {
            at += 1;
            continue;
        }
        let Some(&length) = p.get(at + 1) else { break };
        let Some(data) = p.get(at + 2..at + 2 + length as usize) else { break };
        let ip = |d: &[u8]| d.get(..4).map(|b| Ip(b.try_into().unwrap()));
        match p[at] {
            53 if length == 1 => kind = data[0],
            54 => server = ip(data).unwrap_or(server),
            1 => mask = ip(data).unwrap_or(mask),
            3 => gateway = ip(data).unwrap_or(gateway),
            6 => dns = ip(data).unwrap_or(dns),
            51 if length == 4 => lease = u32::from_be_bytes(data.try_into().unwrap()),
            _ => {}
        }
        at += 2 + length as usize;
    }

    match (state.phase, kind) {
        (Phase::Discovering, OFFER) if !yours.is_zero() => {
            state.offered = yours;
            state.server = server;
            state.phase = Phase::Requesting;
            state.tries = 0;
            state.next_at = timer::ticks() + 3 * timer::HZ;
            send(REQUEST);
        }
        (Phase::Requesting | Phase::Renewing, ACK) => {
            state.offered = yours;
            state.lease = lease.max(60);
            state.bound_at = timer::uptime_secs();
            state.phase = Phase::Bound;
            set_config(Some(Config { ip: yours, mask, gateway, dns, lease: state.lease }));
        }
        (Phase::Requesting | Phase::Renewing, NAK) => {
            set_config(None);
            state.phase = Phase::Start;
        }
        _ => {}
    }
}
