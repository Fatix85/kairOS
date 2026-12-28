//! Processor identification through CPUID.

use crate::util::Racy;
use core::arch::asm;

pub struct CpuInfo {
    pub has_cpuid: bool,
    pub vendor: [u8; 12],
    pub brand: [u8; 48],
    pub family: u32,
    pub model: u32,
    pub stepping: u32,
    pub features_edx: u32,
    pub features_ecx: u32,
    pub ext_edx: u32,
}

static INFO: Racy<CpuInfo> = Racy::new(CpuInfo {
    has_cpuid: false,
    vendor: [0; 12],
    brand: [0; 48],
    family: 0,
    model: 0,
    stepping: 0,
    features_edx: 0,
    features_ecx: 0,
    ext_edx: 0,
});

/// CPUID exists if bit 21 (ID) of EFLAGS can be toggled.
fn cpuid_supported() -> bool {
    let before: u32;
    let after: u32;
    unsafe {
        asm!(
            "pushfd",
            "pop {a}",
            "mov {b}, {a}",
            "xor {b}, 0x200000",
            "push {b}",
            "popfd",
            "pushfd",
            "pop {b}",
            "push {a}",
            "popfd",
            a = out(reg) before,
            b = out(reg) after,
        );
    }
    (before ^ after) & 0x0020_0000 != 0
}

fn cpuid(leaf: u32) -> (u32, u32, u32, u32) {
    let (a, b, c, d): (u32, u32, u32, u32);
    unsafe {
        asm!(
            "cpuid",
            inout("eax") leaf => a,
            out("ebx") b,
            inout("ecx") 0u32 => c,
            out("edx") d,
            options(nomem, nostack, preserves_flags),
        );
    }
    (a, b, c, d)
}

pub fn init() {
    let info = INFO.get();
    info.has_cpuid = cpuid_supported();
    if !info.has_cpuid {
        return;
    }

    let (max_leaf, b, c, d) = cpuid(0);
    info.vendor[0..4].copy_from_slice(&b.to_le_bytes());
    info.vendor[4..8].copy_from_slice(&d.to_le_bytes());
    info.vendor[8..12].copy_from_slice(&c.to_le_bytes());

    if max_leaf >= 1 {
        let (a, _, c, d) = cpuid(1);
        info.stepping = a & 0xF;
        info.model = (a >> 4) & 0xF;
        info.family = (a >> 8) & 0xF;
        if info.family == 6 || info.family == 15 {
            info.model |= ((a >> 16) & 0xF) << 4;
        }
        if info.family == 15 {
            info.family += (a >> 20) & 0xFF;
        }
        info.features_edx = d;
        info.features_ecx = c;
    }

    let (max_ext, _, _, _) = cpuid(0x8000_0000);
    if max_ext >= 0x8000_0001 {
        info.ext_edx = cpuid(0x8000_0001).3;
    }
    if max_ext >= 0x8000_0004 {
        for (i, leaf) in (0x8000_0002u32..=0x8000_0004).enumerate() {
            let (a, b, c, d) = cpuid(leaf);
            for (j, reg) in [a, b, c, d].iter().enumerate() {
                let at = i * 16 + j * 4;
                info.brand[at..at + 4].copy_from_slice(&reg.to_le_bytes());
            }
        }
    }
}

pub fn info() -> &'static CpuInfo {
    INFO.get()
}

fn trimmed(bytes: &[u8]) -> &str {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    core::str::from_utf8(&bytes[..end]).unwrap_or("?").trim()
}

impl CpuInfo {
    /// 4 MB pages (Page Size Extension).
    pub fn has_pse(&self) -> bool {
        self.features_edx & (1 << 3) != 0
    }

    pub fn vendor(&self) -> &str {
        trimmed(&self.vendor)
    }

    /// Marketing name of the processor; older chips do not report one.
    pub fn brand(&self) -> &str {
        trimmed(&self.brand)
    }

    /// Selected extensions as (name, present) pairs.
    pub fn features(&self) -> [(&'static str, bool); 9] {
        let d = self.features_edx;
        let c = self.features_ecx;
        let e = self.ext_edx;
        [
            ("FPU", d & (1 << 0) != 0),
            ("TSC", d & (1 << 4) != 0),
            ("PAE", d & (1 << 6) != 0),
            ("APIC", d & (1 << 9) != 0),
            ("MMX", d & (1 << 23) != 0),
            ("SSE", d & (1 << 25) != 0),
            ("SSE2", d & (1 << 26) != 0),
            ("SSE3", c & (1 << 0) != 0),
            ("64-bit", e & (1 << 29) != 0),
        ]
    }
}
