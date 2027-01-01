//! PCI bus: finding devices through configuration space (mechanism #1).

use crate::port::{inl, outl};
use crate::util;
use alloc::vec::Vec;

const ADDRESS: u16 = 0xCF8;
const DATA: u16 = 0xCFC;

#[derive(Clone, Copy)]
pub struct Device {
    pub bus: u8,
    pub slot: u8,
    pub function: u8,
    pub vendor: u16,
    pub device: u16,
    pub class: u8,
    pub subclass: u8,
    pub interface: u8,
    pub irq: u8,
}

fn address(bus: u8, slot: u8, function: u8, offset: u8) -> u32 {
    0x8000_0000 | (bus as u32) << 16 | (slot as u32) << 11 | (function as u32) << 8 | (offset & 0xFC) as u32
}

pub fn read32(bus: u8, slot: u8, function: u8, offset: u8) -> u32 {
    util::without_interrupts(|| {
        outl(ADDRESS, address(bus, slot, function, offset));
        inl(DATA)
    })
}

pub fn write32(bus: u8, slot: u8, function: u8, offset: u8, value: u32) {
    util::without_interrupts(|| {
        outl(ADDRESS, address(bus, slot, function, offset));
        outl(DATA, value);
    })
}

impl Device {
    pub fn read(&self, offset: u8) -> u32 {
        read32(self.bus, self.slot, self.function, offset)
    }

    pub fn write(&self, offset: u8, value: u32) {
        write32(self.bus, self.slot, self.function, offset, value)
    }

    /// Base address register `index` (0-5), as stored.
    pub fn bar(&self, index: u8) -> u32 {
        self.read(0x10 + index * 4)
    }

    /// Physical address of the registers behind memory BAR `index`; None
    /// for an I/O port BAR, an unassigned one, or one this kernel cannot
    /// reach (above 4 GB on a processor without PAE).
    pub fn memory_bar(&self, index: u8) -> Option<u64> {
        let low = self.bar(index);
        if low & 1 != 0 {
            return None;
        }
        // Type 2: a 64-bit address, continued in the next BAR.
        let high = if low & 0x6 == 0x4 && index < 5 { self.bar(index + 1) } else { 0 };
        let address = (high as u64) << 32 | (low & !0xF) as u64;
        (address != 0 && (high == 0 || crate::paging::pae())).then_some(address)
    }

    /// Let the device decode its I/O ports and memory and start transfers
    /// on its own (bus mastering).
    pub fn enable(&self) {
        let command = self.read(0x04);
        self.write(0x04, (command & 0xFFFF) | 0x7);
    }
}

/// Is there a PCI bus at all? (Computers from before about 1994 have none.)
pub fn present() -> bool {
    util::without_interrupts(|| {
        let saved = inl(ADDRESS);
        outl(ADDRESS, 0x8000_0000);
        let found = inl(ADDRESS) == 0x8000_0000;
        outl(ADDRESS, saved);
        found
    })
}

fn probe(bus: u8, slot: u8, function: u8) -> Option<Device> {
    let id = read32(bus, slot, function, 0x00);
    if id & 0xFFFF == 0xFFFF {
        return None;
    }
    let class = read32(bus, slot, function, 0x08);
    Some(Device {
        bus,
        slot,
        function,
        vendor: id as u16,
        device: (id >> 16) as u16,
        class: (class >> 24) as u8,
        subclass: (class >> 16) as u8,
        interface: (class >> 8) as u8,
        irq: read32(bus, slot, function, 0x3C) as u8,
    })
}

/// Every device on every bus.
pub fn devices() -> Vec<Device> {
    let mut found = Vec::new();
    if !present() {
        return found;
    }
    for bus in 0..=255u8 {
        for slot in 0..32u8 {
            let Some(first) = probe(bus, slot, 0) else {
                continue;
            };
            found.push(first);
            // Bit 7 of the header type: the device has several functions.
            if read32(bus, slot, 0, 0x0C) & 0x0080_0000 != 0 {
                for function in 1..8 {
                    found.extend(probe(bus, slot, function));
                }
            }
        }
    }
    found
}

pub fn class_name(device: &Device) -> &'static str {
    match (device.class, device.subclass) {
        (0x01, 0x01) => tr!("IDE controller" | "kontroler IDE"),
        (0x01, 0x06) => tr!("SATA controller" | "kontroler SATA"),
        (0x01, 0x08) => tr!("NVMe controller" | "kontroler NVMe"),
        (0x01, _) => tr!("storage controller" | "kontroler pamięci masowej"),
        (0x02, 0x00) => tr!("Ethernet controller" | "karta Ethernet"),
        (0x02, 0x80) => tr!("wireless network controller" | "karta sieci bezprzewodowej"),
        (0x02, _) => tr!("network controller" | "karta sieciowa"),
        (0x03, _) => tr!("display controller" | "karta graficzna"),
        (0x04, _) => tr!("multimedia device" | "urządzenie multimedialne"),
        (0x06, 0x00) => tr!("host bridge" | "mostek główny"),
        (0x06, 0x01) => tr!("ISA bridge" | "mostek ISA"),
        (0x06, 0x04) => tr!("PCI bridge" | "mostek PCI"),
        (0x06, _) => tr!("bridge" | "mostek"),
        (0x0C, 0x03) => match device.interface {
            0x00 => tr!("USB controller (UHCI)" | "kontroler USB (UHCI)"),
            0x10 => tr!("USB controller (OHCI)" | "kontroler USB (OHCI)"),
            0x20 => tr!("USB controller (EHCI)" | "kontroler USB (EHCI)"),
            0x30 => tr!("USB controller (xHCI)" | "kontroler USB (xHCI)"),
            _ => tr!("USB controller" | "kontroler USB"),
        },
        (0x0C, 0x05) => tr!("SMBus controller" | "kontroler SMBus"),
        (0x0D, _) => tr!("wireless controller" | "kontroler bezprzewodowy"),
        _ => tr!("other device" | "inne urządzenie"),
    }
}
