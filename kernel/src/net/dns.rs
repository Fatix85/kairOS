//! DNS: turning a host name into an IPv4 address by asking the name
//! server the network assigned.

use super::{config, random, udp, Error, Ip, Result};
use alloc::vec::Vec;

fn query(name: &str, id: u16) -> Result<Vec<u8>> {
    let name = name.strip_suffix('.').unwrap_or(name);
    if name.is_empty() || name.len() > 253 {
        return Err(Error::BadName);
    }
    let mut q = Vec::with_capacity(18 + name.len());
    q.extend_from_slice(&id.to_be_bytes());
    q.extend_from_slice(&[0x01, 0x00, 0, 1, 0, 0, 0, 0, 0, 0]); // recursion wanted, one question
    for label in name.split('.') {
        let valid = (1..=63).contains(&label.len())
            && label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
        if !valid {
            return Err(Error::BadName);
        }
        q.push(label.len() as u8);
        q.extend_from_slice(label.as_bytes());
    }
    q.extend_from_slice(&[0, 0, 1, 0, 1]); // end of name, type A, class IN
    Ok(q)
}

/// Step over a (possibly compressed) name; returns the offset after it.
fn skip_name(p: &[u8], mut at: usize) -> Option<usize> {
    loop {
        let length = *p.get(at)? as usize;
        if length & 0xC0 == 0xC0 {
            return Some(at + 2);
        }
        if length == 0 {
            return Some(at + 1);
        }
        at += 1 + length;
    }
}

fn parse(p: &[u8], id: u16) -> Option<Result<Ip>> {
    if p.len() < 12 || p[..2] != id.to_be_bytes() || p[2] & 0x80 == 0 {
        return None; // not the answer to our question
    }
    match p[3] & 0x0F {
        0 => {}
        3 => return Some(Err(Error::NotFound)),
        _ => return Some(Err(Error::BadReply)),
    }
    let questions = u16::from_be_bytes([p[4], p[5]]);
    let answers = u16::from_be_bytes([p[6], p[7]]);
    let mut at = 12;
    for _ in 0..questions {
        at = skip_name(p, at)? + 4;
    }
    for _ in 0..answers {
        at = skip_name(p, at)?;
        let fixed = p.get(at..at + 10)?;
        let kind = u16::from_be_bytes([fixed[0], fixed[1]]);
        let length = u16::from_be_bytes([fixed[8], fixed[9]]) as usize;
        let data = p.get(at + 10..at + 10 + length)?;
        if kind == 1 && length == 4 {
            return Some(Ok(Ip(data.try_into().unwrap())));
        }
        at += 10 + length;
    }
    Some(Err(Error::NotFound))
}

pub fn lookup(name: &str) -> Result<Ip> {
    let server = config()?.dns;
    if server.is_zero() {
        return Err(Error::NotConfigured);
    }
    let socket = udp::Socket::bind(0)?;
    for _ in 0..3 {
        let id = random() as u16;
        socket.send_to(server, 53, &query(name, id)?)?;
        // Other datagrams may arrive first; keep reading until time is up.
        while let Some(reply) = socket.receive(2000) {
            if reply.from != server || reply.port != 53 {
                continue;
            }
            if let Some(result) = parse(&reply.data, id) {
                return result;
            }
        }
    }
    Err(Error::Timeout)
}
