//! The certificates this computer trusts: the files in /etc/trust. A
//! *.der file holds one certificate, a *.bundle file several, one after
//! another. Nothing is built into the kernel; what is trusted is what is
//! on disk.

use crate::{fs, rtc};
use alloc::format;
use alloc::vec::Vec;

pub const DIRECTORY: &str = "/etc/trust";

/// The contents of every trust file. Use `certificates` to walk them.
pub fn load() -> Vec<Vec<u8>> {
    let mut files = Vec::new();
    for entry in fs::list(DIRECTORY).unwrap_or_default() {
        let known = entry.name.ends_with(".der") || entry.name.ends_with(".bundle");
        if entry.kind == fs::Kind::File && known {
            if let Ok(data) = fs::read(&format!("{}/{}", DIRECTORY, entry.name)) {
                files.push(data);
            }
        }
    }
    files
}

/// Every certificate in the loaded files, one after another. Each
/// certificate announces its own length, so a file may hold several.
pub fn certificates(files: &[Vec<u8>]) -> impl Iterator<Item = &[u8]> {
    files.iter().flat_map(|file| {
        let mut reader = super::x509::Reader(file);
        core::iter::from_fn(move || reader.next().ok().map(|certificate| certificate.whole))
    })
}

/// The date and time as one number, YYYYMMDDHHMMSS, from the hardware clock.
pub fn now() -> u64 {
    let t = rtc::now();
    let date = (t.year as u64 * 100 + t.month as u64) * 100 + t.day as u64;
    ((date * 100 + t.hour as u64) * 100 + t.minute as u64) * 100 + t.second as u64
}
