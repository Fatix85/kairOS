//! Sealing data with a passphrase.
//!
//! The passphrase is stretched into a key with PBKDF2-HMAC-SHA256 and a
//! random salt; the data is encrypted in pieces with ChaCha20-Poly1305.
//! Each piece is bound to its position and to the header, and the last
//! piece is marked as last, so pieces cannot be reordered, swapped between
//! files or cut off without the opening failing.
//!
//! Layout: 8 bytes "KSEAL1\0\0", 16 bytes salt, iterations (u32), piece
//! size (u32), then the pieces, each followed by its 16-byte tag.

use super::sha2::{pbkdf2, Sha256};
use super::{chacha, random};

pub const MAGIC: &[u8; 8] = b"KSEAL1\0\0";
pub const HEADER: usize = 32;
pub const PIECE: usize = 64 * 1024;
pub const TAG: usize = 16;
/// Guessing a passphrase costs this many hash rounds per guess.
pub const ITERATIONS: u32 = 100_000;

pub struct Sealer {
    key: [u8; 32],
    pub header: [u8; HEADER],
}

fn nonce(index: u64, last: bool) -> [u8; 12] {
    let mut nonce = [0u8; 12];
    nonce[..8].copy_from_slice(&index.to_le_bytes());
    nonce[11] = last as u8;
    nonce
}

impl Sealer {
    /// Start a new sealed stream: fresh salt, key from the passphrase.
    pub fn new(passphrase: &[u8]) -> Sealer {
        let mut header = [0u8; HEADER];
        header[..8].copy_from_slice(MAGIC);
        random::fill(&mut header[8..24]);
        header[24..28].copy_from_slice(&ITERATIONS.to_le_bytes());
        header[28..32].copy_from_slice(&(PIECE as u32).to_le_bytes());
        Sealer::with_header(passphrase, header).unwrap()
    }

    /// Prepare to open a stream that starts with `header`. None if this is
    /// not a sealed stream.
    pub fn open(passphrase: &[u8], header: &[u8]) -> Option<Sealer> {
        Sealer::with_header(passphrase, header.get(..HEADER)?.try_into().ok()?)
    }

    fn with_header(passphrase: &[u8], header: [u8; HEADER]) -> Option<Sealer> {
        let iterations = u32::from_le_bytes(header[24..28].try_into().unwrap());
        let piece = u32::from_le_bytes(header[28..32].try_into().unwrap());
        // Bounds keep a doctored header from stalling the computer.
        if &header[..8] != MAGIC || piece as usize != PIECE || !(1000..=10_000_000).contains(&iterations) {
            return None;
        }
        let mut key = [0u8; 32];
        pbkdf2::<Sha256>(passphrase, &header[8..24], iterations, &mut key);
        Some(Sealer { key, header })
    }

    /// Encrypt piece number `index` in place; returns its tag.
    pub fn seal(&self, index: u64, last: bool, data: &mut [u8]) -> [u8; TAG] {
        chacha::seal(&self.key, &nonce(index, last), &self.header, data)
    }

    /// Decrypt piece number `index` in place. False: wrong passphrase, or
    /// the data was changed.
    pub fn unseal(&self, index: u64, last: bool, data: &mut [u8], tag: &[u8]) -> bool {
        chacha::open(&self.key, &nonce(index, last), &self.header, data, tag)
    }
}
