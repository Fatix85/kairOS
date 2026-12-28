//! ChaCha20 stream cipher, Poly1305 authenticator, and the two combined
//! into the ChaCha20-Poly1305 authenticated cipher (RFC 8439).

use super::equal;

fn quarter(s: &mut [u32; 16], a: usize, b: usize, c: usize, d: usize) {
    s[a] = s[a].wrapping_add(s[b]);
    s[d] = (s[d] ^ s[a]).rotate_left(16);
    s[c] = s[c].wrapping_add(s[d]);
    s[b] = (s[b] ^ s[c]).rotate_left(12);
    s[a] = s[a].wrapping_add(s[b]);
    s[d] = (s[d] ^ s[a]).rotate_left(8);
    s[c] = s[c].wrapping_add(s[d]);
    s[b] = (s[b] ^ s[c]).rotate_left(7);
}

/// One 64-byte block of key stream.
pub fn block(key: &[u8; 32], counter: u32, nonce: &[u8; 12]) -> [u8; 64] {
    let mut state = [0u32; 16];
    state[..4].copy_from_slice(&[0x61707865, 0x3320646e, 0x79622d32, 0x6b206574]);
    for (slot, word) in state[4..12].iter_mut().zip(key.chunks_exact(4)) {
        *slot = u32::from_le_bytes(word.try_into().unwrap());
    }
    state[12] = counter;
    for (slot, word) in state[13..].iter_mut().zip(nonce.chunks_exact(4)) {
        *slot = u32::from_le_bytes(word.try_into().unwrap());
    }
    let mut working = state;
    for _ in 0..10 {
        quarter(&mut working, 0, 4, 8, 12);
        quarter(&mut working, 1, 5, 9, 13);
        quarter(&mut working, 2, 6, 10, 14);
        quarter(&mut working, 3, 7, 11, 15);
        quarter(&mut working, 0, 5, 10, 15);
        quarter(&mut working, 1, 6, 11, 12);
        quarter(&mut working, 2, 7, 8, 13);
        quarter(&mut working, 3, 4, 9, 14);
    }
    let mut out = [0u8; 64];
    for (i, chunk) in out.chunks_exact_mut(4).enumerate() {
        chunk.copy_from_slice(&working[i].wrapping_add(state[i]).to_le_bytes());
    }
    out
}

/// Encrypt or decrypt in place (the operation is its own inverse).
pub fn apply(key: &[u8; 32], mut counter: u32, nonce: &[u8; 12], data: &mut [u8]) {
    for chunk in data.chunks_mut(64) {
        let stream = block(key, counter, nonce);
        for (byte, k) in chunk.iter_mut().zip(stream) {
            *byte ^= k;
        }
        counter = counter.wrapping_add(1);
    }
}

/// Poly1305 with 26-bit limbs.
struct Poly1305 {
    r: [u32; 5],
    h: [u32; 5],
    pad: [u32; 4],
    buffer: [u8; 16],
    filled: usize,
}

impl Poly1305 {
    fn new(key: &[u8; 32]) -> Poly1305 {
        let word = |i: usize| u32::from_le_bytes(key[i..i + 4].try_into().unwrap());
        Poly1305 {
            r: [
                word(0) & 0x3ffffff,
                (word(3) >> 2) & 0x3ffff03,
                (word(6) >> 4) & 0x3ffc0ff,
                (word(9) >> 6) & 0x3f03fff,
                (word(12) >> 8) & 0x00fffff,
            ],
            h: [0; 5],
            pad: [word(16), word(20), word(24), word(28)],
            buffer: [0; 16],
            filled: 0,
        }
    }

    fn block(&mut self, m: &[u8; 16], high_bit: u32) {
        let word = |i: usize| u32::from_le_bytes(m[i..i + 4].try_into().unwrap());
        let [r0, r1, r2, r3, r4] = self.r.map(|v| v as u64);
        let (s1, s2, s3, s4) = (r1 * 5, r2 * 5, r3 * 5, r4 * 5);
        let h0 = (self.h[0] + (word(0) & 0x3ffffff)) as u64;
        let h1 = (self.h[1] + ((word(3) >> 2) & 0x3ffffff)) as u64;
        let h2 = (self.h[2] + ((word(6) >> 4) & 0x3ffffff)) as u64;
        let h3 = (self.h[3] + ((word(9) >> 6) & 0x3ffffff)) as u64;
        let h4 = (self.h[4] + ((word(12) >> 8) | high_bit)) as u64;

        let d0 = h0 * r0 + h1 * s4 + h2 * s3 + h3 * s2 + h4 * s1;
        let mut d1 = h0 * r1 + h1 * r0 + h2 * s4 + h3 * s3 + h4 * s2;
        let mut d2 = h0 * r2 + h1 * r1 + h2 * r0 + h3 * s4 + h4 * s3;
        let mut d3 = h0 * r3 + h1 * r2 + h2 * r1 + h3 * r0 + h4 * s4;
        let mut d4 = h0 * r4 + h1 * r3 + h2 * r2 + h3 * r1 + h4 * r0;

        let mut carry = d0 >> 26;
        let mut out = [0u32; 5];
        out[0] = d0 as u32 & 0x3ffffff;
        d1 += carry;
        carry = d1 >> 26;
        out[1] = d1 as u32 & 0x3ffffff;
        d2 += carry;
        carry = d2 >> 26;
        out[2] = d2 as u32 & 0x3ffffff;
        d3 += carry;
        carry = d3 >> 26;
        out[3] = d3 as u32 & 0x3ffffff;
        d4 += carry;
        carry = d4 >> 26;
        out[4] = d4 as u32 & 0x3ffffff;
        out[0] += carry as u32 * 5;
        out[1] += out[0] >> 26;
        out[0] &= 0x3ffffff;
        self.h = out;
    }

    fn update(&mut self, mut data: &[u8]) {
        while !data.is_empty() {
            let take = (16 - self.filled).min(data.len());
            self.buffer[self.filled..self.filled + take].copy_from_slice(&data[..take]);
            self.filled += take;
            data = &data[take..];
            if self.filled == 16 {
                let block = self.buffer;
                self.block(&block, 1 << 24);
                self.filled = 0;
            }
        }
    }

    /// Zero-fill up to the next 16-byte boundary (as the combined cipher wants).
    fn pad16(&mut self) {
        if self.filled != 0 {
            let zeros = [0u8; 16];
            let count = 16 - self.filled;
            self.update(&zeros[..count]);
        }
    }

    fn finish(mut self) -> [u8; 16] {
        if self.filled != 0 {
            let mut block = [0u8; 16];
            block[..self.filled].copy_from_slice(&self.buffer[..self.filled]);
            block[self.filled] = 1;
            self.block(&block, 0);
        }
        let mut h = self.h;
        // Carry fully, then subtract the modulus if the value reaches it.
        let mut carry = h[1] >> 26;
        h[1] &= 0x3ffffff;
        for i in 2..5 {
            h[i] += carry;
            carry = h[i] >> 26;
            h[i] &= 0x3ffffff;
        }
        h[0] += carry * 5;
        carry = h[0] >> 26;
        h[0] &= 0x3ffffff;
        h[1] += carry;

        let mut g = [0u32; 5];
        let mut carry = 5;
        for i in 0..5 {
            g[i] = h[i] + carry;
            carry = g[i] >> 26;
            g[i] &= 0x3ffffff;
        }
        // carry is 1 exactly when h >= 2^130 - 5.
        let mask = 0u32.wrapping_sub(carry);
        for i in 0..5 {
            h[i] = (h[i] & !mask) | (g[i] & mask);
        }

        let words = [
            h[0] | h[1] << 26,
            h[1] >> 6 | h[2] << 20,
            h[2] >> 12 | h[3] << 14,
            h[3] >> 18 | h[4] << 8,
        ];
        let mut out = [0u8; 16];
        let mut carry = 0u64;
        for i in 0..4 {
            let sum = words[i] as u64 + self.pad[i] as u64 + carry;
            out[i * 4..i * 4 + 4].copy_from_slice(&(sum as u32).to_le_bytes());
            carry = sum >> 32;
        }
        out
    }
}

fn tag(key: &[u8; 32], nonce: &[u8; 12], aad: &[u8], ciphertext: &[u8]) -> [u8; 16] {
    let first = block(key, 0, nonce);
    let mut mac = Poly1305::new(first[..32].try_into().unwrap());
    mac.update(aad);
    mac.pad16();
    mac.update(ciphertext);
    mac.pad16();
    mac.update(&(aad.len() as u64).to_le_bytes());
    mac.update(&(ciphertext.len() as u64).to_le_bytes());
    mac.finish()
}

/// Encrypt `data` in place and return the tag that authenticates it
/// together with `aad`.
pub fn seal(key: &[u8; 32], nonce: &[u8; 12], aad: &[u8], data: &mut [u8]) -> [u8; 16] {
    apply(key, 1, nonce, data);
    tag(key, nonce, aad, data)
}

/// Check the tag and, only if it is right, decrypt `data` in place.
pub fn open(key: &[u8; 32], nonce: &[u8; 12], aad: &[u8], data: &mut [u8], expected: &[u8]) -> bool {
    if !equal(&tag(key, nonce, aad, data), expected) {
        return false;
    }
    apply(key, 1, nonce, data);
    true
}
