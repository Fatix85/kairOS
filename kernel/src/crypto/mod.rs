//! Cryptography, written for this kernel: hashes, key derivation, an
//! authenticated cipher, key agreement and signature checking. Just what
//! TLS 1.3 needs, nothing configurable.

pub mod chacha;
pub mod ecdsa;
pub mod random;
pub mod rsa;
pub mod seal;
pub mod selftest;
pub mod sha2;
pub mod x25519;

/// Compare without stopping at the first difference, so the time taken
/// says nothing about where two secrets differ.
pub fn equal(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut difference = 0u8;
    for (x, y) in a.iter().zip(b) {
        difference |= x ^ y;
    }
    difference == 0
}
