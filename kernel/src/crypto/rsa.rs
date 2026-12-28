//! Checking RSA signatures (RFC 8017): the older PKCS #1 v1.5 padding
//! found in certificates, and PSS as used inside TLS 1.3.
//!
//! Keys up to 4096 bits. Verification only, on public data.

use super::ecdsa::{from_bytes, is_zero, less, Modulus, Num};
use super::sha2::{Hash, Sha256, Sha384, Sha512};
use alloc::vec::Vec;

/// 4096 bits in 32-bit limbs. Shorter keys are computed at this size too.
const LIMBS: usize = 128;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HashId {
    Sha256,
    Sha384,
    Sha512,
}

impl HashId {
    fn length(self) -> usize {
        match self {
            HashId::Sha256 => 32,
            HashId::Sha384 => 48,
            HashId::Sha512 => 64,
        }
    }

    fn digest(self, parts: &[&[u8]]) -> Vec<u8> {
        fn run<H: Hash>(parts: &[&[u8]]) -> Vec<u8> {
            let mut hash = H::new();
            for part in parts {
                hash.update(part);
            }
            hash.finish().as_bytes().to_vec()
        }
        match self {
            HashId::Sha256 => run::<Sha256>(parts),
            HashId::Sha384 => run::<Sha384>(parts),
            HashId::Sha512 => run::<Sha512>(parts),
        }
    }

    /// The fixed bytes that precede the digest in PKCS #1 v1.5 padding.
    fn prefix(self) -> [u8; 19] {
        let (id, length) = match self {
            HashId::Sha256 => (1, 0x20),
            HashId::Sha384 => (2, 0x30),
            HashId::Sha512 => (3, 0x40),
        };
        [
            0x30, 0x11 + length, 0x30, 0x0d, 0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, id, 0x05,
            0x00, 0x04, length,
        ]
    }
}

/// signature^exponent modulo the key: the padded message, as long as the
/// modulus. None if the key or signature is unusable.
fn public_operation(modulus: &[u8], exponent: &[u8], signature: &[u8]) -> Option<Vec<u8>> {
    let modulus = &modulus[modulus.iter().take_while(|&&b| b == 0).count()..];
    // Refuse keys under 2048 bits, and exponents that are even or huge.
    if modulus.len() < 256 || modulus.len() > LIMBS * 4 || signature.len() != modulus.len() {
        return None;
    }
    let n: Num<LIMBS> = from_bytes(modulus)?;
    let s: Num<LIMBS> = from_bytes(signature)?;
    let exponent = &exponent[exponent.iter().take_while(|&&b| b == 0).count()..];
    if exponent.len() > 4 || n[0] & 1 == 0 || !less(&s, &n) || is_zero(&s) {
        return None;
    }
    let e = exponent.iter().fold(0u32, |e, &b| e << 8 | b as u32);
    if e < 3 || e & 1 == 0 {
        return None;
    }
    let field = Modulus::new(n);
    let base = field.to_mont(&s);
    let mut result = field.one;
    for bit in (0..32 - e.leading_zeros()).rev() {
        result = field.square(&result);
        if e >> bit & 1 != 0 {
            result = field.mul(&result, &base);
        }
    }
    let result = field.from_mont(&result);
    let mut out = Vec::with_capacity(modulus.len());
    for i in (0..modulus.len()).rev() {
        out.push((result[i / 4] >> (8 * (i % 4))) as u8);
    }
    Some(out)
}

/// PKCS #1 v1.5: 00 01 FF..FF 00, the hash's identifier, the digest.
pub fn verify_pkcs1(modulus: &[u8], exponent: &[u8], hash: HashId, digest: &[u8], signature: &[u8]) -> bool {
    let Some(message) = public_operation(modulus, exponent, signature) else {
        return false;
    };
    let tail = 19 + digest.len();
    if digest.len() != hash.length() || message.len() < tail + 11 {
        return false;
    }
    let (padding, rest) = message.split_at(message.len() - tail);
    padding[..2] == [0, 1]
        && padding[2..padding.len() - 1].iter().all(|&b| b == 0xFF)
        && padding[padding.len() - 1] == 0
        && rest[..19] == hash.prefix()
        && rest[19..] == *digest
}

/// PSS with the mask built from the same hash and a salt as long as the
/// digest (the only form TLS 1.3 uses).
pub fn verify_pss(modulus: &[u8], exponent: &[u8], hash: HashId, digest: &[u8], signature: &[u8]) -> bool {
    let Some(message) = public_operation(modulus, exponent, signature) else {
        return false;
    };
    let h = hash.length();
    let bits = {
        let modulus = &modulus[modulus.iter().take_while(|&&b| b == 0).count()..];
        modulus.len() * 8 - modulus[0].leading_zeros() as usize
    };
    // The encoded message has one bit fewer than the modulus.
    let em_bits = bits - 1;
    let em_len = em_bits.div_ceil(8);
    let em = &message[message.len() - em_len..];
    if message[..message.len() - em_len].iter().any(|&b| b != 0) {
        return false;
    }
    if digest.len() != h || em_len < 2 * h + 2 || em[em_len - 1] != 0xBC {
        return false;
    }
    let (masked, rest) = em.split_at(em_len - h - 1);
    let seed = &rest[..h];
    let unused = 8 * em_len - em_bits;
    if unused != 0 && masked[0] >> (8 - unused) != 0 {
        return false;
    }
    // Unmask with MGF1(seed).
    let mut db = masked.to_vec();
    for (counter, chunk) in db.chunks_mut(h).enumerate() {
        let mask = hash.digest(&[seed, &(counter as u32).to_be_bytes()]);
        for (byte, m) in chunk.iter_mut().zip(mask) {
            *byte ^= m;
        }
    }
    if unused != 0 {
        db[0] &= 0xFF >> unused;
    }
    let salt_at = db.len() - h;
    if db[..salt_at - 1].iter().any(|&b| b != 0) || db[salt_at - 1] != 1 {
        return false;
    }
    let expected = hash.digest(&[&[0u8; 8], digest, &db[salt_at..]]);
    expected == seed
}
