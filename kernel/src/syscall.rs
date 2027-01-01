//! System calls: the only way from a user program into the kernel.
//!
//! Calling convention (KairOS's own): `int 0x4B` with the call number in
//! EAX and arguments in EBX, ECX, EDX. The result comes back in EAX;
//! 0xFFFF_FFFF means the call failed.

use crate::interrupts::Frame;
use crate::uwin::{self, Event};
use crate::{console, font, fs, paging, process, rtc, sched, serial, status, timer, wm};
use core::fmt::Write;

pub const SYS_EXIT: u32 = 1;
pub const SYS_WRITE: u32 = 2;
pub const SYS_SLEEP: u32 = 3;
pub const SYS_UPTIME: u32 = 4;
pub const SYS_ID: u32 = 5;
pub const SYS_YIELD: u32 = 6;
pub const SYS_CLOCK: u32 = 7;
pub const SYS_DATE: u32 = 8;
/// 0: English, 1: Polish.
pub const SYS_LANGUAGE: u32 = 9;
pub const SYS_WINDOW: u32 = 16;
pub const SYS_PRESENT: u32 = 17;
pub const SYS_EVENT: u32 = 18;
pub const SYS_FONT: u32 = 19;
pub const SYS_GLYPH: u32 = 20;
pub const SYS_RESIZABLE: u32 = 21;
pub const SYS_RESIZE: u32 = 22;
pub const SYS_FILE_READ: u32 = 32;
pub const SYS_FILE_WRITE: u32 = 33;
pub const SYS_DIR_LIST: u32 = 34;
pub const SYS_REMOVE: u32 = 35;
pub const SYS_MKDIR: u32 = 36;
pub const SYS_SPAWN: u32 = 37;
pub const SYS_PARAM: u32 = 38;
pub const SYS_DISK_FREE: u32 = 39;
pub const SYS_FILE_READ_AT: u32 = 40;
pub const SYS_FILE_WRITE_AT: u32 = 41;
pub const SYS_FILE_SIZE: u32 = 42;
pub const SYS_HTTP: u32 = 48;

const ERROR: u32 = u32::MAX;
const MAX_WRITE: u32 = 4096;

pub fn dispatch(frame: &mut Frame) {
    // System calls are for ring 3. Nothing in the kernel uses them.
    if !frame.from_user() {
        return;
    }
    frame.eax = match frame.eax {
        SYS_EXIT => process::exit(frame.ebx),
        SYS_WRITE => write(frame.ebx, frame.ecx),
        SYS_SLEEP => {
            sched::sleep_ticks(timer::ms_to_ticks(frame.ebx.min(3_600_000)));
            0
        }
        SYS_UPTIME => timer::uptime_ms(),
        SYS_ID => sched::current_id(),
        SYS_YIELD => {
            sched::yield_now();
            0
        }
        SYS_CLOCK => {
            let (h, m, s) = status::clock();
            h * 3600 + m * 60 + s
        }
        SYS_DATE => {
            let now = rtc::now();
            now.year << 16 | now.month << 8 | now.day
        }
        SYS_LANGUAGE => crate::lang::polish() as u32,
        SYS_WINDOW => window(frame.ebx, frame.ecx, frame.edx),
        SYS_RESIZABLE => uwin::allow_resize(sched::current_id()) as u32,
        SYS_RESIZE => {
            let (width, height) = (frame.ebx & 0xFFFF, frame.ebx >> 16);
            uwin::resize(sched::current_id(), sched::current_dir(), width, height) as u32
        }
        SYS_PRESENT => {
            let (pos, size) = (frame.ebx, frame.ecx);
            let ok = uwin::present(sched::current_id(), pos & 0xFFFF, pos >> 16, size & 0xFFFF, size >> 16);
            if ok { 0 } else { ERROR }
        }
        SYS_EVENT => event(frame.ebx, frame.ecx),
        SYS_FONT => copy_font(frame.ebx, frame.ecx),
        SYS_GLYPH => glyph(frame.ebx),
        SYS_FILE_READ => file_read(frame.ebx),
        SYS_FILE_WRITE => file_write(frame.ebx),
        SYS_DIR_LIST => dir_list(frame.ebx),
        SYS_REMOVE => status(user_str(frame.ebx, frame.ecx).filter(|path| !protected(path)).map(fs::remove)),
        SYS_MKDIR => status(user_str(frame.ebx, frame.ecx).filter(|path| !protected(path)).map(fs::mkdir)),
        SYS_SPAWN => spawn(frame.ebx),
        SYS_PARAM => param(frame.ebx, frame.ecx),
        SYS_DISK_FREE => fs::usage().map_or(ERROR, |usage| usage.free_kb),
        SYS_FILE_READ_AT => file_read_at(frame.ebx),
        SYS_FILE_WRITE_AT => file_write_at(frame.ebx),
        SYS_FILE_SIZE => file_size(frame.ebx, frame.ecx, frame.edx),
        SYS_HTTP => http(frame.ebx),
        _ => ERROR,
    };
}

/// Parts of the disk no program may change, whoever runs it: the system's
/// programs, the list of approved programs, the trusted authorities and
/// the vault. Only the kernel's own shell writes there.
fn protected(path: &str) -> bool {
    let mut parts = path.split('/').filter(|part| !part.is_empty());
    match (parts.next(), parts.next()) {
        (Some("bin"), _) => true,
        (Some("etc"), Some(name)) => matches!(name, "approved" | "trust" | "vault.sealed" | "seed"),
        _ => false,
    }
}

/// Print text from user memory. The kernel never trusts the pointer: the
/// whole range must be mapped and readable by the calling program.
fn write(ptr: u32, len: u32) -> u32 {
    if len > MAX_WRITE || !paging::user_range_ok(sched::current_dir(), ptr, len, false) {
        return ERROR;
    }
    let bytes = unsafe { core::slice::from_raw_parts(ptr as *const u8, len as usize) };
    for chunk in bytes.utf8_chunks() {
        serial::write_str(chunk.valid());
        console::write_str(chunk.valid());
        if !chunk.invalid().is_empty() {
            console::write_str("?");
        }
    }
    len
}

/// Borrow a string from user memory after checking the whole range.
fn user_str(ptr: u32, len: u32) -> Option<&'static str> {
    if len > MAX_WRITE || !paging::user_range_ok(sched::current_dir(), ptr, len, false) {
        return None;
    }
    let bytes = unsafe { core::slice::from_raw_parts(ptr as *const u8, len as usize) };
    core::str::from_utf8(bytes).ok()
}

/// Open the program's window: size packed as width | height << 16.
fn window(size: u32, title_ptr: u32, title_len: u32) -> u32 {
    if !wm::running() {
        return 0;
    }
    let Some(title) = user_str(title_ptr, title_len) else {
        return 0;
    };
    uwin::create(sched::current_id(), sched::current_dir(), size & 0xFFFF, size >> 16, title).unwrap_or(0)
}

/// Wait up to `timeout_ms` for a window event and copy it to user memory
/// as four 32-bit words. Returns the event kind, or 0 if none arrived.
fn event(buffer: u32, timeout_ms: u32) -> u32 {
    if !paging::user_range_ok(sched::current_dir(), buffer, 16, true) {
        return ERROR;
    }
    let me = sched::current_id();
    let ticks = timer::ms_to_ticks(timeout_ms.min(60_000));
    let event = if timeout_ms == 0 {
        uwin::pop_event(me)
    } else {
        sched::wait_until_timeout(|| uwin::pop_event(me), ticks)
    };
    let Event { kind, a, b, c } = event.unwrap_or_default();
    unsafe { (buffer as *mut [u32; 4]).write_unaligned([kind, a, b, c]) };
    kind
}

/// How to show a character: glyph number in bits 0-15, width in cells in
/// bits 16-17, and one more than the index of its color, if it has one of
/// its own, in bits 20-23. Bit 31 is always set.
fn glyph(code: u32) -> u32 {
    let c = char::from_u32(code).unwrap_or('?');
    let glyph = font::glyph_for(c);
    let color = font::color(glyph).map_or(0, |index| index as u32 + 1);
    1 << 31 | color << 20 | (font::width(c) as u32) << 16 | glyph as u32
}

/// Copy the first `count` glyphs of the system font (16 bytes each) to
/// user memory. Returns how many were copied.
fn copy_font(buffer: u32, count: u32) -> u32 {
    let count = count.min(font::COUNT as u32);
    if !paging::user_range_ok(sched::current_dir(), buffer, count * 16, true) {
        return ERROR;
    }
    for glyph in 0..count {
        let rows = font::glyph(glyph as u16);
        unsafe {
            core::ptr::copy_nonoverlapping(rows.as_ptr(), (buffer + glyph * 16) as *mut u8, 16);
        }
    }
    count
}

/// Larger calls pass a block of four words in user memory: two
/// (pointer, length) pairs.
fn request(ptr: u32) -> Option<[u32; 4]> {
    paging::user_range_ok(sched::current_dir(), ptr, 16, false)
        .then(|| unsafe { (ptr as *const [u32; 4]).read_unaligned() })
}

/// Borrow a writable buffer in user memory after checking the whole range.
fn user_buffer(ptr: u32, len: u32) -> Option<&'static mut [u8]> {
    paging::user_range_ok(sched::current_dir(), ptr, len, true)
        .then(|| unsafe { core::slice::from_raw_parts_mut(ptr as *mut u8, len as usize) })
}

fn status(result: Option<Result<(), fs::Error>>) -> u32 {
    match result {
        Some(Ok(())) => 0,
        _ => ERROR,
    }
}

/// Request: path, buffer. Returns the file's size; the buffer receives as
/// much of the file as fits.
fn file_read(req: u32) -> u32 {
    let Some([path, path_len, buffer, buffer_len]) = request(req) else {
        return ERROR;
    };
    let (Some(path), Some(out)) = (user_str(path, path_len), user_buffer(buffer, buffer_len)) else {
        return ERROR;
    };
    match (fs::size(path), fs::read_at(path, 0, out)) {
        (Ok(size), Ok(_)) => size.min(ERROR as u64 - 1) as u32,
        _ => ERROR,
    }
}

/// Six-word request for calls that work on part of a file: path, buffer
/// and a 64-bit offset (low word first).
fn request_at(ptr: u32) -> Option<(&'static str, u32, u32, u64)> {
    if !paging::user_range_ok(sched::current_dir(), ptr, 24, false) {
        return None;
    }
    let [path, path_len, buffer, buffer_len, low, high] = unsafe { (ptr as *const [u32; 6]).read_unaligned() };
    Some((user_str(path, path_len)?, buffer, buffer_len.min(MAX_TRANSFER), low as u64 | (high as u64) << 32))
}

/// Largest piece of a file moved by one call.
const MAX_TRANSFER: u32 = 1024 * 1024;

/// Read part of a file. Returns the number of bytes read; fewer than the
/// buffer holds means the end of the file.
fn file_read_at(req: u32) -> u32 {
    let Some((path, buffer, length, offset)) = request_at(req) else {
        return ERROR;
    };
    let Some(out) = user_buffer(buffer, length) else {
        return ERROR;
    };
    fs::read_at(path, offset, out).map_or(ERROR, |count| count as u32)
}

/// Write part of a file, creating or extending it as needed. Returns the
/// number of bytes written.
fn file_write_at(req: u32) -> u32 {
    let Some((path, data, length, offset)) = request_at(req) else {
        return ERROR;
    };
    if !paging::user_range_ok(sched::current_dir(), data, length, false) {
        return ERROR;
    }
    if protected(path) {
        return ERROR;
    }
    let bytes = unsafe { core::slice::from_raw_parts(data as *const u8, length as usize) };
    fs::write_at(path, offset, bytes).map_or(ERROR, |()| length)
}

/// Store a file's size as a 64-bit number at `out`.
fn file_size(path: u32, path_len: u32, out: u32) -> u32 {
    let (Some(path), Some(out)) = (user_str(path, path_len), user_buffer(out, 8)) else {
        return ERROR;
    };
    match fs::size(path) {
        Ok(size) => {
            out.copy_from_slice(&size.to_le_bytes());
            0
        }
        Err(_) => ERROR,
    }
}

/// Request: path, data.
fn file_write(req: u32) -> u32 {
    let Some([path, path_len, data, data_len]) = request(req) else {
        return ERROR;
    };
    // Whole-file writes are for small files; larger ones go in pieces.
    if data_len > 4 * MAX_TRANSFER || !paging::user_range_ok(sched::current_dir(), data, data_len, false) {
        return ERROR;
    }
    let bytes = unsafe { core::slice::from_raw_parts(data as *const u8, data_len as usize) };
    status(user_str(path, path_len).filter(|path| !protected(path)).map(|path| fs::write(path, bytes)))
}

/// Request: path, buffer. The buffer receives one line per entry:
/// "D 0 name" for a directory, "F <size> name" for a file. Returns the
/// length of the full listing, which may be more than fitted.
fn dir_list(req: u32) -> u32 {
    let Some([path, path_len, buffer, buffer_len]) = request(req) else {
        return ERROR;
    };
    let (Some(path), Some(out)) = (user_str(path, path_len), user_buffer(buffer, buffer_len)) else {
        return ERROR;
    };
    let Ok(entries) = fs::list(path) else {
        return ERROR;
    };
    let mut written = 0;
    for entry in entries {
        let mut line = alloc::string::String::new();
        let kind = if entry.kind == fs::Kind::Dir { 'D' } else { 'F' };
        let _ = writeln!(line, "{} {} {}", kind, entry.size, entry.name);
        let end = written + line.len();
        if end <= out.len() {
            out[written..end].copy_from_slice(line.as_bytes());
        }
        written = end;
    }
    written as u32
}

/// Request: program name, start-up text. Returns the new thread's id.
fn spawn(req: u32) -> u32 {
    let Some([name, name_len, text, text_len]) = request(req) else {
        return ERROR;
    };
    let (Some(name), Some(text)) = (user_str(name, name_len), user_str(text, text_len)) else {
        return ERROR;
    };
    process::launch(name, text).unwrap_or(ERROR)
}

/// Copy the program's start-up text to user memory. Returns its length.
fn param(buffer: u32, max: u32) -> u32 {
    let text = sched::current_param();
    let bytes = text.as_str().as_bytes();
    let count = bytes.len().min(max as usize);
    let Some(out) = user_buffer(buffer, count as u32) else {
        return ERROR;
    };
    out.copy_from_slice(&bytes[..count]);
    count as u32
}

/// One HTTP or HTTPS request, start to finish. The request block is ten
/// words: address, extra header lines, body to send (length 0 = GET) and
/// reply buffer, each as (pointer, length), then two words the kernel
/// fills in: the number of reply bytes stored and the HTTP status.
///
/// When the request fails before a reply arrives, the status is 0 and the
/// buffer holds a sentence saying why.
fn http(req: u32) -> u32 {
    use crate::net::http;
    const MAX_BODY: u32 = 256 * 1024;
    const MAX_REPLY: u32 = 1024 * 1024;

    let dir = sched::current_dir();
    if !paging::user_range_ok(dir, req, 40, true) {
        return ERROR;
    }
    let block = req as *mut [u32; 10];
    let [url, url_len, headers, headers_len, body, body_len, out, out_len, _, _] = unsafe { block.read_unaligned() };
    let (Some(url), Some(headers)) = (user_str(url, url_len), user_str(headers, headers_len)) else {
        return ERROR;
    };
    if body_len > MAX_BODY || !paging::user_range_ok(dir, body, body_len, false) {
        return ERROR;
    }
    let Some(out) = user_buffer(out, out_len.min(MAX_REPLY)) else {
        return ERROR;
    };
    let body = unsafe { core::slice::from_raw_parts(body as *const u8, body_len as usize) };

    // Header lines as "Name: value", one per line.
    let mut pairs = alloc::vec::Vec::new();
    for line in headers.lines() {
        if let Some((name, value)) = line.split_once(':') {
            let (name, value) = (name.trim(), value.trim());
            // A name or value must not be able to start a new line.
            if !name.is_empty() && !name.contains(char::is_whitespace) && !value.contains(['\r', '\n']) {
                pairs.push((name, value));
            }
        }
    }

    let mut sent = 0;
    let mut next = |buffer: &mut [u8]| {
        let count = buffer.len().min(body.len() - sent);
        buffer[..count].copy_from_slice(&body[sent..sent + count]);
        sent += count;
        count
    };
    let upload = (!body.is_empty()).then_some(http::Upload { length: body.len() as u64, next: &mut next });
    let mut stored = 0;
    let result = http::request(http::Request { url, headers: &pairs, upload }, |data| {
        // What does not fit is dropped; the caller sees a full buffer.
        let count = data.len().min(out.len() - stored);
        out[stored..stored + count].copy_from_slice(&data[..count]);
        stored += count;
        true
    });
    let status = match result {
        Ok(response) => response.status,
        Err(error) => {
            let text = error.text().as_bytes();
            stored = text.len().min(out.len());
            out[..stored].copy_from_slice(&text[..stored]);
            0
        }
    };
    unsafe {
        (*block)[8] = stored as u32;
        (*block)[9] = status;
    }
    0
}
