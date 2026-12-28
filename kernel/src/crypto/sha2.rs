//! SHA-256, SHA-384 and SHA-512, with HMAC and HKDF on top.

pub const MAX_OUTPUT: usize = 64;

/// A hash value: up to 64 bytes.
#[derive(Clone, Copy)]
pub struct Digest {
    bytes: [u8; MAX_OUTPUT],
    length: usize,
}

impl Digest {
    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes[..self.length]
    }
}

pub trait Hash: Clone {
    const OUTPUT: usize;
    const BLOCK: usize;
    fn new() -> Self;
    fn update(&mut self, data: &[u8]);
    fn finish(self) -> Digest;

    fn digest(data: &[u8]) -> Digest {
        let mut hash = Self::new();
        hash.update(data);
        hash.finish()
    }
}

// --- SHA-256 ---------------------------------------------------------------------

const K256: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

#[derive(Clone)]
pub struct Sha256 {
    state: [u32; 8],
    buffer: [u8; 64],
    filled: usize,
    total: u64,
}

impl Sha256 {
    fn block(state: &mut [u32; 8], block: &[u8]) {
        let mut w = [0u32; 64];
        for (i, word) in block.chunks_exact(4).enumerate() {
            w[i] = u32::from_be_bytes(word.try_into().unwrap());
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = *state;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ (!e & g);
            let t1 = h.wrapping_add(s1).wrapping_add(ch).wrapping_add(K256[i]).wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (s, v) in state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
            *s = s.wrapping_add(v);
        }
    }
}

impl Hash for Sha256 {
    const OUTPUT: usize = 32;
    const BLOCK: usize = 64;

    fn new() -> Self {
        Sha256 {
            state: [
                0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
            ],
            buffer: [0; 64],
            filled: 0,
            total: 0,
        }
    }

    fn update(&mut self, mut data: &[u8]) {
        self.total += data.len() as u64;
        while !data.is_empty() {
            if self.filled == 0 && data.len() >= 64 {
                Self::block(&mut self.state, &data[..64]);
                data = &data[64..];
                continue;
            }
            let take = (64 - self.filled).min(data.len());
            self.buffer[self.filled..self.filled + take].copy_from_slice(&data[..take]);
            self.filled += take;
            data = &data[take..];
            if self.filled == 64 {
                Self::block(&mut self.state, &self.buffer);
                self.filled = 0;
            }
        }
    }

    fn finish(mut self) -> Digest {
        let bits = self.total * 8;
        let mut pad = [0u8; 72];
        pad[0] = 0x80;
        let zeros = (119 - self.filled) % 64;
        pad[1 + zeros..9 + zeros].copy_from_slice(&bits.to_be_bytes());
        self.update(&pad[..9 + zeros]);
        let mut bytes = [0; MAX_OUTPUT];
        for (out, word) in bytes.chunks_exact_mut(4).zip(self.state) {
            out.copy_from_slice(&word.to_be_bytes());
        }
        Digest { bytes, length: 32 }
    }
}

// --- SHA-512 and SHA-384 ---------------------------------------------------------

const K512: [u64; 80] = [
    0x428a2f98d728ae22, 0x7137449123ef65cd, 0xb5c0fbcfec4d3b2f, 0xe9b5dba58189dbbc, 0x3956c25bf348b538,
    0x59f111f1b605d019, 0x923f82a4af194f9b, 0xab1c5ed5da6d8118, 0xd807aa98a3030242, 0x12835b0145706fbe,
    0x243185be4ee4b28c, 0x550c7dc3d5ffb4e2, 0x72be5d74f27b896f, 0x80deb1fe3b1696b1, 0x9bdc06a725c71235,
    0xc19bf174cf692694, 0xe49b69c19ef14ad2, 0xefbe4786384f25e3, 0x0fc19dc68b8cd5b5, 0x240ca1cc77ac9c65,
    0x2de92c6f592b0275, 0x4a7484aa6ea6e483, 0x5cb0a9dcbd41fbd4, 0x76f988da831153b5, 0x983e5152ee66dfab,
    0xa831c66d2db43210, 0xb00327c898fb213f, 0xbf597fc7beef0ee4, 0xc6e00bf33da88fc2, 0xd5a79147930aa725,
    0x06ca6351e003826f, 0x142929670a0e6e70, 0x27b70a8546d22ffc, 0x2e1b21385c26c926, 0x4d2c6dfc5ac42aed,
    0x53380d139d95b3df, 0x650a73548baf63de, 0x766a0abb3c77b2a8, 0x81c2c92e47edaee6, 0x92722c851482353b,
    0xa2bfe8a14cf10364, 0xa81a664bbc423001, 0xc24b8b70d0f89791, 0xc76c51a30654be30, 0xd192e819d6ef5218,
    0xd69906245565a910, 0xf40e35855771202a, 0x106aa07032bbd1b8, 0x19a4c116b8d2d0c8, 0x1e376c085141ab53,
    0x2748774cdf8eeb99, 0x34b0bcb5e19b48a8, 0x391c0cb3c5c95a63, 0x4ed8aa4ae3418acb, 0x5b9cca4f7763e373,
    0x682e6ff3d6b2b8a3, 0x748f82ee5defb2fc, 0x78a5636f43172f60, 0x84c87814a1f0ab72, 0x8cc702081a6439ec,
    0x90befffa23631e28, 0xa4506cebde82bde9, 0xbef9a3f7b2c67915, 0xc67178f2e372532b, 0xca273eceea26619c,
    0xd186b8c721c0c207, 0xeada7dd6cde0eb1e, 0xf57d4f7fee6ed178, 0x06f067aa72176fba, 0x0a637dc5a2c898a6,
    0x113f9804bef90dae, 0x1b710b35131c471b, 0x28db77f523047d84, 0x32caab7b40c72493, 0x3c9ebe0a15c9bebc,
    0x431d67c49c100d4c, 0x4cc5d4becb3e42b6, 0x597f299cfc657e2a, 0x5fcb6fab3ad6faec, 0x6c44198c4a475817,
];

#[derive(Clone)]
struct Core512 {
    state: [u64; 8],
    buffer: [u8; 128],
    filled: usize,
    total: u64,
}

impl Core512 {
    fn new(state: [u64; 8]) -> Core512 {
        Core512 { state, buffer: [0; 128], filled: 0, total: 0 }
    }

    fn block(state: &mut [u64; 8], block: &[u8]) {
        let mut w = [0u64; 80];
        for (i, word) in block.chunks_exact(8).enumerate() {
            w[i] = u64::from_be_bytes(word.try_into().unwrap());
        }
        for i in 16..80 {
            let s0 = w[i - 15].rotate_right(1) ^ w[i - 15].rotate_right(8) ^ (w[i - 15] >> 7);
            let s1 = w[i - 2].rotate_right(19) ^ w[i - 2].rotate_right(61) ^ (w[i - 2] >> 6);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = *state;
        for i in 0..80 {
            let s1 = e.rotate_right(14) ^ e.rotate_right(18) ^ e.rotate_right(41);
            let ch = (e & f) ^ (!e & g);
            let t1 = h.wrapping_add(s1).wrapping_add(ch).wrapping_add(K512[i]).wrapping_add(w[i]);
            let s0 = a.rotate_right(28) ^ a.rotate_right(34) ^ a.rotate_right(39);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (s, v) in state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
            *s = s.wrapping_add(v);
        }
    }

    fn update(&mut self, mut data: &[u8]) {
        self.total += data.len() as u64;
        while !data.is_empty() {
            let take = (128 - self.filled).min(data.len());
            self.buffer[self.filled..self.filled + take].copy_from_slice(&data[..take]);
            self.filled += take;
            data = &data[take..];
            if self.filled == 128 {
                Self::block(&mut self.state, &self.buffer);
                self.filled = 0;
            }
        }
    }

    fn finish(mut self, length: usize) -> Digest {
        let bits = self.total * 8;
        let mut pad = [0u8; 144];
        pad[0] = 0x80;
        let zeros = (239 - self.filled) % 128;
        // The length field is 128 bits; the high half is always zero here.
        pad[9 + zeros..17 + zeros].copy_from_slice(&bits.to_be_bytes());
        self.update(&pad[..17 + zeros]);
        let mut bytes = [0; MAX_OUTPUT];
        for (out, word) in bytes.chunks_exact_mut(8).zip(self.state) {
            out.copy_from_slice(&word.to_be_bytes());
        }
        Digest { bytes, length }
    }
}

#[derive(Clone)]
pub struct Sha384(Core512);

impl Hash for Sha384 {
    const OUTPUT: usize = 48;
    const BLOCK: usize = 128;

    fn new() -> Self {
        Sha384(Core512::new([
            0xcbbb9d5dc1059ed8, 0x629a292a367cd507, 0x9159015a3070dd17, 0x152fecd8f70e5939,
            0x67332667ffc00b31, 0x8eb44a8768581511, 0xdb0c2e0d64f98fa7, 0x47b5481dbefa4fa4,
        ]))
    }

    fn update(&mut self, data: &[u8]) {
        self.0.update(data)
    }

    fn finish(self) -> Digest {
        self.0.finish(48)
    }
}

#[derive(Clone)]
pub struct Sha512(Core512);

impl Hash for Sha512 {
    const OUTPUT: usize = 64;
    const BLOCK: usize = 128;

    fn new() -> Self {
        Sha512(Core512::new([
            0x6a09e667f3bcc908, 0xbb67ae8584caa73b, 0x3c6ef372fe94f82b, 0xa54ff53a5f1d36f1,
            0x510e527fade682d1, 0x9b05688c2b3e6c1f, 0x1f83d9abfb41bd6b, 0x5be0cd19137e2179,
        ]))
    }

    fn update(&mut self, data: &[u8]) {
        self.0.update(data)
    }

    fn finish(self) -> Digest {
        self.0.finish(64)
    }
}

// --- HMAC and HKDF ---------------------------------------------------------------

pub fn hmac<H: Hash>(key: &[u8], parts: &[&[u8]]) -> Digest {
    let mut block = [0u8; 128];
    if key.len() > H::BLOCK {
        let short = H::digest(key);
        block[..H::OUTPUT].copy_from_slice(short.as_bytes());
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let mut inner = H::new();
    let mut outer = H::new();
    let mut pad = [0u8; 128];
    for (p, b) in pad.iter_mut().zip(block) {
        *p = b ^ 0x36;
    }
    inner.update(&pad[..H::BLOCK]);
    for (p, b) in pad.iter_mut().zip(block) {
        *p = b ^ 0x5c;
    }
    outer.update(&pad[..H::BLOCK]);
    for part in parts {
        inner.update(part);
    }
    outer.update(inner.finish().as_bytes());
    outer.finish()
}

pub fn hkdf_extract<H: Hash>(salt: &[u8], key: &[u8]) -> Digest {
    hmac::<H>(salt, &[key])
}

/// Stretch `secret` into `out.len()` bytes bound to `info`.
pub fn hkdf_expand<H: Hash>(secret: &[u8], info: &[u8], out: &mut [u8]) {
    let mut previous: Option<Digest> = None;
    for (index, chunk) in out.chunks_mut(H::OUTPUT).enumerate() {
        let counter = [index as u8 + 1];
        let block = match &previous {
            Some(p) => hmac::<H>(secret, &[p.as_bytes(), info, &counter]),
            None => hmac::<H>(secret, &[info, &counter]),
        };
        chunk.copy_from_slice(&block.as_bytes()[..chunk.len()]);
        previous = Some(block);
    }
}

/// PBKDF2 (RFC 8018): turn a password into key material, slowly on
/// purpose, so that guessing passwords costs `iterations` hashes a guess.
pub fn pbkdf2<H: Hash>(password: &[u8], salt: &[u8], iterations: u32, out: &mut [u8]) {
    // The two keyed starting states of HMAC, computed once.
    let mut block = [0u8; 128];
    if password.len() > H::BLOCK {
        block[..H::OUTPUT].copy_from_slice(H::digest(password).as_bytes());
    } else {
        block[..password.len()].copy_from_slice(password);
    }
    let keyed = |pad: u8| {
        let mut bytes = [0u8; 128];
        for (b, k) in bytes.iter_mut().zip(block) {
            *b = k ^ pad;
        }
        let mut hash = H::new();
        hash.update(&bytes[..H::BLOCK]);
        hash
    };
    let (inner, outer) = (keyed(0x36), keyed(0x5c));
    let round = |parts: &[&[u8]]| {
        let mut first = inner.clone();
        for part in parts {
            first.update(part);
        }
        let mut second = outer.clone();
        second.update(first.finish().as_bytes());
        second.finish()
    };
    for (index, chunk) in out.chunks_mut(H::OUTPUT).enumerate() {
        let mut u = round(&[salt, &(index as u32 + 1).to_be_bytes()]);
        let mut total = [0u8; MAX_OUTPUT];
        total[..H::OUTPUT].copy_from_slice(u.as_bytes());
        for _ in 1..iterations {
            u = round(&[u.as_bytes()]);
            for (t, b) in total.iter_mut().zip(u.as_bytes()) {
                *t ^= b;
            }
        }
        chunk.copy_from_slice(&total[..chunk.len()]);
    }
}
