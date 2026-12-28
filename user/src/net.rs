//! Network access for programs: whole HTTP and HTTPS requests.
//!
//! The system does the connecting, the encryption and the checking of the
//! server's certificate; a program hands over an address and gets back
//! the reply.

use crate::syscall;

pub struct Reply<'a> {
    /// The HTTP status, such as 200.
    pub status: u32,
    pub body: &'a [u8],
}

/// Send a request and wait for the reply, which is stored in `out` (what
/// does not fit is cut off). `headers` are extra header lines of the form
/// "Name: value", one per line. With a `body` the request is a POST,
/// without one a GET.
///
/// If no reply could be had, the error is a sentence saying why.
pub fn http<'a>(url: &str, headers: &str, body: &[u8], out: &'a mut [u8]) -> Result<Reply<'a>, &'a str> {
    let mut block = [
        url.as_ptr() as u32,
        url.len() as u32,
        headers.as_ptr() as u32,
        headers.len() as u32,
        body.as_ptr() as u32,
        body.len() as u32,
        out.as_mut_ptr() as u32,
        out.len() as u32,
        0,
        0,
    ];
    if syscall(48, block.as_mut_ptr() as u32, 0, 0) != 0 {
        return Err("the request was not accepted");
    }
    let stored = &out[..(block[8] as usize).min(out.len())];
    match block[9] {
        0 => Err(core::str::from_utf8(stored).unwrap_or("the request failed")),
        status => Ok(Reply { status, body: stored }),
    }
}
