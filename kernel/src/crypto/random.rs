//! Random numbers for cryptography.
//!
//! Unpredictability is gathered from the exact moments of hardware
//! interrupts (keys, mouse, network, clock), measured with the processor's
//! cycle counter, from the processor's own generator where it has one, and
//! from a seed file that carries the state from one boot to the next. All
//! of it is hashed into a key; output is ChaCha20 key stream, and the key
//! is replaced after every request.

use super::chacha;
use super::sha2::{Hash, Sha256};
use crate::util::{self, Racy};
use crate::{cpu, fs, rtc, timer};

const SEED_FILE: &str = "/etc/seed";

struct Pool {
    /// Recent interrupt timings, overwritten in a circle.
    samples: [u32; 64],
    next: usize,
    /// Timings gathered since the pool was last drained.
    fresh: u32,
    total: u32,
    key: [u8; 32],
    requests: u64,
}

static POOL: Racy<Pool> =
    Racy::new(Pool { samples: [0; 64], next: 0, fresh: 0, total: 0, key: [0; 32], requests: 0 });

fn cycles() -> u64 {
    if cpu::info().features_edx & (1 << 4) == 0 {
        return timer::ticks() as u64;
    }
    let (low, high): (u32, u32);
    unsafe { core::arch::asm!("rdtsc", out("eax") low, out("edx") high, options(nomem, nostack)) };
    (high as u64) << 32 | low as u64
}

/// The processor's hardware generator (newer processors only).
fn hardware() -> Option<u32> {
    if cpu::info().features_ecx & (1 << 30) == 0 {
        return None;
    }
    for _ in 0..10 {
        let value: u32;
        let ok: u8;
        unsafe { core::arch::asm!("rdrand {v}", "setc {ok}", v = out(reg) value, ok = out(reg_byte) ok, options(nomem, nostack)) };
        if ok != 0 {
            return Some(value);
        }
    }
    None
}

/// Note the moment of an event. Cheap enough for interrupt handlers.
pub fn event(kind: u32) {
    let pool = POOL.get();
    let now = cycles() as u32;
    let slot = pool.next % 64;
    pool.samples[slot] = pool.samples[slot].rotate_left(5) ^ now ^ kind.rotate_left(27);
    pool.next = pool.next.wrapping_add(1);
    pool.fresh = pool.fresh.saturating_add(1);
    pool.total = pool.total.saturating_add(1);
}

/// Fold everything gathered so far, plus `extra`, into the key.
fn stir(extra: &[u8]) {
    let mut hash = Sha256::new();
    util::without_interrupts(|| {
        let pool = POOL.get();
        hash.update(&pool.key);
        for sample in pool.samples {
            hash.update(&sample.to_le_bytes());
        }
        pool.fresh = 0;
    });
    hash.update(&cycles().to_le_bytes());
    for _ in 0..8 {
        if let Some(value) = hardware() {
            hash.update(&value.to_le_bytes());
        }
    }
    hash.update(extra);
    let digest = hash.finish();
    util::without_interrupts(|| POOL.get().key.copy_from_slice(digest.as_bytes()));
}

/// Fill `out` with random bytes.
pub fn fill(out: &mut [u8]) {
    stir(&[]);
    let (key, requests) = util::without_interrupts(|| {
        let pool = POOL.get();
        pool.requests += 1;
        (pool.key, pool.requests)
    });
    let mut nonce = [0u8; 12];
    nonce[..8].copy_from_slice(&requests.to_le_bytes());
    // The first block becomes the next key, so earlier output cannot be
    // recomputed from a later state.
    let next = chacha::block(&key, 0, &nonce);
    util::without_interrupts(|| POOL.get().key.copy_from_slice(&next[..32]));
    out.fill(0);
    chacha::apply(&key, 1, &nonce, out);
}

/// Called once at boot, after the disk is mounted: mix in the saved seed,
/// the clock and timing noise, then save a fresh seed for next time.
pub fn init() {
    let now = rtc::now();
    let mut extra = [0u8; 24];
    for (slot, value) in extra.chunks_exact_mut(4).zip([now.year, now.month, now.day, now.hour, now.minute, now.second]) {
        slot.copy_from_slice(&value.to_le_bytes());
    }
    stir(&extra);
    // Time a memory-heavy loop a few hundred times: its duration wobbles
    // with caches, interrupts and (on real hardware) clock drift.
    let mut scratch = [0u8; 256];
    for round in 0..512u32 {
        let before = cycles();
        for (i, byte) in scratch.iter_mut().enumerate() {
            *byte = byte.wrapping_add((before as u8) ^ i as u8);
        }
        event(round ^ (cycles().wrapping_sub(before) as u32));
    }
    stir(&scratch);
    if let Ok(seed) = fs::read(SEED_FILE) {
        stir(&seed);
    }
    save_seed();
}

/// Write a new seed file. The seed is output of the generator, so reading
/// the file does not reveal the state it was made from.
pub fn save_seed() {
    let mut seed = [0u8; 64];
    fill(&mut seed);
    let _ = fs::write(SEED_FILE, &seed);
}

/// Interrupt timings gathered since boot (shown by the "system" command).
pub fn events_seen() -> u32 {
    POOL.get().total
}
