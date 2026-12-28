//! Checking ECDSA signatures on the NIST curves P-256 and P-384.
//!
//! Only verification is needed (the keys and signatures of servers are
//! public), so nothing here tries to run in constant time. Numbers are
//! little-endian arrays of 32-bit limbs; arithmetic modulo the field prime
//! and the group order uses Montgomery multiplication.

pub(super) type Num<const N: usize> = [u32; N];

pub(super) fn is_zero<const N: usize>(a: &Num<N>) -> bool {
    a.iter().all(|&limb| limb == 0)
}

pub(super) fn less<const N: usize>(a: &Num<N>, b: &Num<N>) -> bool {
    for i in (0..N).rev() {
        if a[i] != b[i] {
            return a[i] < b[i];
        }
    }
    false
}

/// a + b; returns the carry out.
fn add_raw<const N: usize>(a: &mut Num<N>, b: &Num<N>) -> u32 {
    let mut carry = 0u64;
    for i in 0..N {
        let sum = a[i] as u64 + b[i] as u64 + carry;
        a[i] = sum as u32;
        carry = sum >> 32;
    }
    carry as u32
}

/// a - b; returns the borrow out.
fn sub_raw<const N: usize>(a: &mut Num<N>, b: &Num<N>) -> u32 {
    let mut borrow = 0i64;
    for i in 0..N {
        let diff = a[i] as i64 - b[i] as i64 - borrow;
        a[i] = diff as u32;
        borrow = (diff < 0) as i64;
    }
    borrow as u32
}

/// Big-endian bytes to a number; None if it does not fit.
pub(super) fn from_bytes<const N: usize>(bytes: &[u8]) -> Option<Num<N>> {
    let bytes = &bytes[bytes.iter().take_while(|&&b| b == 0).count()..];
    if bytes.len() > N * 4 {
        return None;
    }
    let mut out = [0u32; N];
    for (i, &byte) in bytes.iter().rev().enumerate() {
        out[i / 4] |= (byte as u32) << (8 * (i % 4));
    }
    Some(out)
}

/// Arithmetic modulo an odd number.
pub(super) struct Modulus<const N: usize> {
    m: Num<N>,
    /// -1/m modulo 2^32.
    inverse: u32,
    /// 2^(32N) modulo m: the number one in Montgomery form.
    pub(super) one: Num<N>,
    /// 2^(64N) modulo m: multiplying by it converts to Montgomery form.
    r2: Num<N>,
}

impl<const N: usize> Modulus<N> {
    pub(super) fn new(m: Num<N>) -> Self {
        // Newton's iteration doubles the number of correct bits each time.
        let mut inverse = 1u32;
        for _ in 0..5 {
            inverse = inverse.wrapping_mul(2u32.wrapping_sub(m[0].wrapping_mul(inverse)));
        }
        let mut this = Modulus { m, inverse: inverse.wrapping_neg(), one: [0; N], r2: [0; N] };
        let mut x = [0u32; N];
        x[0] = 1;
        for step in 0..64 * N {
            x = this.double(&x);
            if step + 1 == 32 * N {
                this.one = x;
            }
        }
        this.r2 = x;
        this
    }

    fn reduce_once(&self, a: &mut Num<N>, carry: u32) {
        if carry != 0 || !less(a, &self.m) {
            sub_raw(a, &self.m);
        }
    }

    fn add(&self, a: &Num<N>, b: &Num<N>) -> Num<N> {
        let mut out = *a;
        let carry = add_raw(&mut out, b);
        self.reduce_once(&mut out, carry);
        out
    }

    fn double(&self, a: &Num<N>) -> Num<N> {
        self.add(a, a)
    }

    fn sub(&self, a: &Num<N>, b: &Num<N>) -> Num<N> {
        let mut out = *a;
        if sub_raw(&mut out, b) != 0 {
            add_raw(&mut out, &self.m);
        }
        out
    }

    /// Montgomery product: a * b / 2^(32N) modulo m.
    pub(super) fn mul(&self, a: &Num<N>, b: &Num<N>) -> Num<N> {
        let mut t = [0u32; N];
        let mut high = 0u32;
        for i in 0..N {
            let mut carry = 0u64;
            for j in 0..N {
                let sum = t[j] as u64 + a[j] as u64 * b[i] as u64 + carry;
                t[j] = sum as u32;
                carry = sum >> 32;
            }
            let sum = high as u64 + carry;
            let top = sum as u32;
            let top2 = (sum >> 32) as u32;

            let factor = t[0].wrapping_mul(self.inverse);
            let mut carry = (t[0] as u64 + factor as u64 * self.m[0] as u64) >> 32;
            for j in 1..N {
                let sum = t[j] as u64 + factor as u64 * self.m[j] as u64 + carry;
                t[j - 1] = sum as u32;
                carry = sum >> 32;
            }
            let sum = top as u64 + carry;
            t[N - 1] = sum as u32;
            high = top2 + (sum >> 32) as u32;
        }
        self.reduce_once(&mut t, high);
        t
    }

    pub(super) fn square(&self, a: &Num<N>) -> Num<N> {
        self.mul(a, a)
    }

    pub(super) fn to_mont(&self, a: &Num<N>) -> Num<N> {
        self.mul(a, &self.r2)
    }

    pub(super) fn from_mont(&self, a: &Num<N>) -> Num<N> {
        let mut one = [0u32; N];
        one[0] = 1;
        self.mul(a, &one)
    }

    /// 1/a for a prime modulus (a in Montgomery form, result too):
    /// a^(m-2) by squaring and multiplying.
    fn invert(&self, a: &Num<N>) -> Num<N> {
        let mut exponent = self.m;
        let mut two = [0u32; N];
        two[0] = 2;
        sub_raw(&mut exponent, &two);
        let mut result = self.one;
        for i in (0..32 * N).rev() {
            result = self.square(&result);
            if exponent[i / 32] >> (i % 32) & 1 != 0 {
                result = self.mul(&result, a);
            }
        }
        result
    }
}

/// A point in Jacobian coordinates (x = X/Z^2, y = Y/Z^3), Montgomery
/// form. Z = 0 is the point at infinity.
#[derive(Clone, Copy)]
struct Point<const N: usize> {
    x: Num<N>,
    y: Num<N>,
    z: Num<N>,
}

struct Curve<const N: usize> {
    field: Modulus<N>,
    order: Modulus<N>,
    /// The constant b of y^2 = x^3 - 3x + b, Montgomery form.
    b: Num<N>,
    generator: Point<N>,
}

impl<const N: usize> Curve<N> {
    fn new(p: &[u8], n: &[u8], b: &[u8], gx: &[u8], gy: &[u8]) -> Self {
        let field = Modulus::new(from_bytes(p).unwrap());
        let order = Modulus::new(from_bytes(n).unwrap());
        let b = field.to_mont(&from_bytes(b).unwrap());
        let generator = Point {
            x: field.to_mont(&from_bytes(gx).unwrap()),
            y: field.to_mont(&from_bytes(gy).unwrap()),
            z: field.one,
        };
        Curve { field, order, b, generator }
    }

    fn infinity(&self) -> Point<N> {
        Point { x: self.field.one, y: self.field.one, z: [0; N] }
    }

    fn on_curve(&self, x: &Num<N>, y: &Num<N>) -> bool {
        let f = &self.field;
        let three_x = f.add(&f.double(x), x);
        let right = f.add(&f.sub(&f.mul(&f.square(x), x), &three_x), &self.b);
        f.square(y) == right
    }

    fn double(&self, p: &Point<N>) -> Point<N> {
        let f = &self.field;
        if is_zero(&p.z) {
            return *p;
        }
        let delta = f.square(&p.z);
        let gamma = f.square(&p.y);
        let beta = f.mul(&p.x, &gamma);
        let t = f.mul(&f.sub(&p.x, &delta), &f.add(&p.x, &delta));
        let alpha = f.add(&f.double(&t), &t);
        let beta4 = f.double(&f.double(&beta));
        let x = f.sub(&f.square(&alpha), &f.double(&beta4));
        let z = f.sub(&f.sub(&f.square(&f.add(&p.y, &p.z)), &gamma), &delta);
        let gamma2 = f.square(&gamma);
        let gamma8 = f.double(&f.double(&f.double(&gamma2)));
        let y = f.sub(&f.mul(&alpha, &f.sub(&beta4, &x)), &gamma8);
        Point { x, y, z }
    }

    fn add(&self, p: &Point<N>, q: &Point<N>) -> Point<N> {
        let f = &self.field;
        if is_zero(&p.z) {
            return *q;
        }
        if is_zero(&q.z) {
            return *p;
        }
        let z1z1 = f.square(&p.z);
        let z2z2 = f.square(&q.z);
        let u1 = f.mul(&p.x, &z2z2);
        let u2 = f.mul(&q.x, &z1z1);
        let s1 = f.mul(&f.mul(&p.y, &q.z), &z2z2);
        let s2 = f.mul(&f.mul(&q.y, &p.z), &z1z1);
        let h = f.sub(&u2, &u1);
        let r = f.sub(&s2, &s1);
        if is_zero(&h) {
            return if is_zero(&r) { self.double(p) } else { self.infinity() };
        }
        let i = f.square(&f.double(&h));
        let j = f.mul(&h, &i);
        let r = f.double(&r);
        let v = f.mul(&u1, &i);
        let x = f.sub(&f.sub(&f.square(&r), &j), &f.double(&v));
        let y = f.sub(&f.mul(&r, &f.sub(&v, &x)), &f.double(&f.mul(&s1, &j)));
        let z = f.mul(&f.sub(&f.sub(&f.square(&f.add(&p.z, &q.z)), &z1z1), &z2z2), &h);
        Point { x, y, z }
    }

    /// a*G + b*Q, sharing the doublings between the two products.
    fn double_mult(&self, a: &Num<N>, b: &Num<N>, q: &Point<N>) -> Point<N> {
        let both = self.add(&self.generator, q);
        let mut result = self.infinity();
        for i in (0..32 * N).rev() {
            result = self.double(&result);
            let bit_a = a[i / 32] >> (i % 32) & 1 != 0;
            let bit_b = b[i / 32] >> (i % 32) & 1 != 0;
            match (bit_a, bit_b) {
                (true, true) => result = self.add(&result, &both),
                (true, false) => result = self.add(&result, &self.generator),
                (false, true) => result = self.add(&result, q),
                (false, false) => {}
            }
        }
        result
    }

    /// `public` is 04 || X || Y; `hash` the digest of the signed message;
    /// `r` and `s` the two halves of the signature, big-endian.
    fn verify(&self, public: &[u8], hash: &[u8], r: &[u8], s: &[u8]) -> bool {
        let (f, o) = (&self.field, &self.order);
        if public.len() != 1 + 8 * N || public[0] != 4 {
            return false;
        }
        let (Some(x), Some(y)) = (from_bytes::<N>(&public[1..1 + 4 * N]), from_bytes::<N>(&public[1 + 4 * N..])) else {
            return false;
        };
        let (Some(r), Some(s)) = (from_bytes::<N>(r), from_bytes::<N>(s)) else {
            return false;
        };
        if !less(&x, &f.m) || !less(&y, &f.m) {
            return false;
        }
        if is_zero(&r) || is_zero(&s) || !less(&r, &o.m) || !less(&s, &o.m) {
            return false;
        }
        let q = Point { x: f.to_mont(&x), y: f.to_mont(&y), z: f.one };
        if !self.on_curve(&q.x, &q.y) {
            return false;
        }
        // The leftmost bits of the hash, as many as the order has.
        let Some(mut e) = from_bytes::<N>(&hash[..hash.len().min(4 * N)]) else {
            return false;
        };
        o.reduce_once(&mut e, 0);

        let w = o.invert(&o.to_mont(&s));
        let u1 = o.from_mont(&o.mul(&o.to_mont(&e), &w));
        let u2 = o.from_mont(&o.mul(&o.to_mont(&r), &w));
        let point = self.double_mult(&u1, &u2, &q);
        if is_zero(&point.z) {
            return false;
        }
        let z_inverse = f.invert(&point.z);
        let mut x = f.from_mont(&f.mul(&point.x, &f.square(&z_inverse)));
        o.reduce_once(&mut x, 0);
        x == r
    }
}

fn hex<const L: usize>(text: &str) -> [u8; L] {
    let digits = text.as_bytes();
    core::array::from_fn(|i| {
        let nibble = |c: u8| (c as char).to_digit(16).unwrap() as u8;
        nibble(digits[2 * i]) << 4 | nibble(digits[2 * i + 1])
    })
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CurveId {
    P256,
    P384,
}

pub fn verify(curve: CurveId, public: &[u8], hash: &[u8], r: &[u8], s: &[u8]) -> bool {
    match curve {
        CurveId::P256 => Curve::<8>::new(
            &hex::<32>("ffffffff00000001000000000000000000000000ffffffffffffffffffffffff"),
            &hex::<32>("ffffffff00000000ffffffffffffffffbce6faada7179e84f3b9cac2fc632551"),
            &hex::<32>("5ac635d8aa3a93e7b3ebbd55769886bc651d06b0cc53b0f63bce3c3e27d2604b"),
            &hex::<32>("6b17d1f2e12c4247f8bce6e563a440f277037d812deb33a0f4a13945d898c296"),
            &hex::<32>("4fe342e2fe1a7f9b8ee7eb4a7c0f9e162bce33576b315ececbb6406837bf51f5"),
        )
        .verify(public, hash, r, s),
        CurveId::P384 => Curve::<12>::new(
            &hex::<48>("fffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffeffffffff0000000000000000ffffffff"),
            &hex::<48>("ffffffffffffffffffffffffffffffffffffffffffffffffc7634d81f4372ddf581a0db248b0a77aecec196accc52973"),
            &hex::<48>("b3312fa7e23ee7e4988e056be3f82d19181d9c6efe8141120314088f5013875ac656398d8a2ed19d2a85c8edd3ec2aef"),
            &hex::<48>("aa87ca22be8b05378eb1c71ef320ad746e1d3b628ba79b9859f741e082542a385502f25dbf55296c3a545e3872760ab7"),
            &hex::<48>("3617de4a96262c6f5d9e98bf9292dc29f8f41dbd289a147ce9da3113b5f0b8c00a60b1ce1d7e819d7a431d7c90ea0e5f"),
        )
        .verify(public, hash, r, s),
    }
}
