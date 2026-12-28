//! Intel gigabit Ethernet cards of the 8254x family ("e1000").

use crate::memory;
use crate::paging;
use crate::pci;
use crate::timer;
use core::ptr::{read_volatile, write_volatile};

const CTRL: u32 = 0x0000;
const STATUS: u32 = 0x0008;
const EERD: u32 = 0x0014;
const ICR: u32 = 0x00C0;
const IMS: u32 = 0x00D0;
const IMC: u32 = 0x00D8;
const RCTL: u32 = 0x0100;
const TCTL: u32 = 0x0400;
const TIPG: u32 = 0x0410;
const RDBAL: u32 = 0x2800;
const RDBAH: u32 = 0x2804;
const RDLEN: u32 = 0x2808;
const RDH: u32 = 0x2810;
const RDT: u32 = 0x2818;
const TDBAL: u32 = 0x3800;
const TDBAH: u32 = 0x3804;
const TDLEN: u32 = 0x3808;
const TDH: u32 = 0x3810;
const TDT: u32 = 0x3818;
const MTA: u32 = 0x5200;
const RAL0: u32 = 0x5400;
const RAH0: u32 = 0x5404;

const RX_COUNT: usize = 64;
const TX_COUNT: usize = 16;
const BUFFER: usize = 2048;

/// Device numbers of cards this driver knows how to start.
const KNOWN: [u16; 12] =
    [0x1000, 0x1001, 0x1004, 0x1008, 0x100E, 0x100F, 0x1010, 0x1011, 0x1026, 0x1027, 0x1076, 0x107C];

#[repr(C)]
struct RxDesc {
    addr: u64,
    length: u16,
    checksum: u16,
    status: u8,
    errors: u8,
    special: u16,
}

#[repr(C)]
struct TxDesc {
    addr: u64,
    length: u16,
    cso: u8,
    cmd: u8,
    status: u8,
    css: u8,
    special: u16,
}

pub struct E1000 {
    regs: u32,
    rx: *mut RxDesc,
    tx: *mut TxDesc,
    buffers: u32,
    rx_next: usize,
    tx_next: usize,
    pub mac: [u8; 6],
    pub irq: u8,
}

pub fn matches(device: &pci::Device) -> bool {
    device.vendor == 0x8086 && KNOWN.contains(&device.device)
}

impl E1000 {
    fn read(&self, reg: u32) -> u32 {
        unsafe { read_volatile((self.regs + reg) as *const u32) }
    }

    fn write(&self, reg: u32, value: u32) {
        unsafe { write_volatile((self.regs + reg) as *mut u32, value) }
    }

    fn eeprom(&self, word: u32) -> Option<u16> {
        self.write(EERD, 1 | word << 8);
        for _ in 0..100_000 {
            let value = self.read(EERD);
            if value & 0x10 != 0 {
                return Some((value >> 16) as u16);
            }
        }
        None
    }

    pub fn start(device: &pci::Device) -> Option<E1000> {
        let bar = device.bar(0);
        if bar & 1 != 0 || bar & 0x6 == 0x4 && device.bar(1) != 0 {
            return None; // not memory-mapped, or above 4 GB
        }
        device.enable();
        let regs = paging::map_device(bar & !0xF, 0x20000)?;
        // One frame for both descriptor rings, then the packet buffers.
        let rings = memory::alloc_zeroed_frame()?;
        let buffers = memory::alloc_contiguous((RX_COUNT + TX_COUNT) * BUFFER / 4096)?;
        let mut card = E1000 {
            regs,
            rx: rings as *mut RxDesc,
            tx: (rings + 2048) as *mut TxDesc,
            buffers,
            rx_next: 0,
            tx_next: 0,
            mac: [0; 6],
            irq: device.irq,
        };

        card.write(IMC, 0xFFFF_FFFF);
        card.write(CTRL, card.read(CTRL) | 1 << 26); // reset
        timer::sleep_ms(20);
        card.write(IMC, 0xFFFF_FFFF);
        card.read(ICR);

        // Address: from the receive filter if the BIOS left one, otherwise
        // from the card's EEPROM.
        let (low, high) = (card.read(RAL0), card.read(RAH0));
        let mut mac = [low as u8, (low >> 8) as u8, (low >> 16) as u8, (low >> 24) as u8, high as u8, (high >> 8) as u8];
        if mac == [0; 6] || mac == [0xFF; 6] {
            for i in 0..3 {
                let word = card.eeprom(i as u32)?;
                mac[i * 2] = word as u8;
                mac[i * 2 + 1] = (word >> 8) as u8;
            }
        }
        card.mac = mac;
        card.write(RAL0, u32::from_le_bytes([mac[0], mac[1], mac[2], mac[3]]));
        card.write(RAH0, u32::from_le_bytes([mac[4], mac[5], 0, 0x80]));
        for i in 0..128 {
            card.write(MTA + i * 4, 0);
        }

        // Link up, speed detected by the card.
        card.write(CTRL, (card.read(CTRL) | 1 << 6 | 1 << 5) & !(1 << 3) & !(1 << 31) & !(1 << 7));

        for i in 0..RX_COUNT {
            unsafe { (*card.rx.add(i)).addr = (buffers + (i * BUFFER) as u32) as u64 };
        }
        card.write(RDBAL, rings);
        card.write(RDBAH, 0);
        card.write(RDLEN, (RX_COUNT * 16) as u32);
        card.write(RDH, 0);
        card.write(RDT, RX_COUNT as u32 - 1);
        // Enable, accept broadcast, 2048-byte buffers, strip the checksum.
        card.write(RCTL, 1 << 1 | 1 << 15 | 1 << 26);

        for i in 0..TX_COUNT {
            unsafe {
                (*card.tx.add(i)).addr = (buffers + ((RX_COUNT + i) * BUFFER) as u32) as u64;
                (*card.tx.add(i)).status = 1; // free
            }
        }
        card.write(TDBAL, rings + 2048);
        card.write(TDBAH, 0);
        card.write(TDLEN, (TX_COUNT * 16) as u32);
        card.write(TDH, 0);
        card.write(TDT, 0);
        card.write(TCTL, 1 << 1 | 1 << 3 | 0x10 << 4 | 0x40 << 12);
        card.write(TIPG, 0x0060_200A);

        // Interrupts: packet received, link changed, ring nearly full.
        card.write(IMS, 0x80 | 0x04 | 0x10 | 0x40);
        Some(card)
    }

    pub fn link_up(&self) -> bool {
        self.read(STATUS) & 0x2 != 0
    }

    /// Megabits per second, as negotiated.
    pub fn speed(&self) -> u32 {
        match self.read(STATUS) >> 6 & 0x3 {
            0 => 10,
            1 => 100,
            _ => 1000,
        }
    }

    /// Acknowledge an interrupt (reading the cause register clears it).
    pub fn on_irq(&self) {
        self.read(ICR);
    }

    pub fn rx_pending(&self) -> bool {
        unsafe { read_volatile(&raw const (*self.rx.add(self.rx_next)).status) & 1 != 0 }
    }

    pub fn receive(&mut self, out: &mut [u8]) -> Option<usize> {
        if !self.rx_pending() {
            return None;
        }
        let desc = unsafe { &mut *self.rx.add(self.rx_next) };
        let length = desc.length as usize;
        // Only whole, error-free frames (end-of-packet bit set).
        let good = desc.status & 0x2 != 0 && desc.errors == 0 && length <= out.len();
        if good {
            let data = (self.buffers + (self.rx_next * BUFFER) as u32) as *const u8;
            unsafe { core::ptr::copy_nonoverlapping(data, out.as_mut_ptr(), length) };
        }
        desc.status = 0;
        self.write(RDT, self.rx_next as u32);
        self.rx_next = (self.rx_next + 1) % RX_COUNT;
        Some(if good { length } else { 0 })
    }

    pub fn send(&mut self, frame: &[u8]) -> bool {
        if frame.len() > 1514 {
            return false;
        }
        let desc = unsafe { &mut *self.tx.add(self.tx_next) };
        // The card sets the "done" bit when a slot has gone out.
        let mut spins = 0;
        while unsafe { read_volatile(&raw const desc.status) } & 1 == 0 {
            spins += 1;
            if spins > 2_000_000 {
                return false;
            }
        }
        let data = (self.buffers + ((RX_COUNT + self.tx_next) * BUFFER) as u32) as *mut u8;
        let length = frame.len().max(60);
        unsafe {
            core::ptr::copy_nonoverlapping(frame.as_ptr(), data, frame.len());
            core::ptr::write_bytes(data.add(frame.len()), 0, length - frame.len());
        }
        desc.length = length as u16;
        desc.status = 0;
        desc.cmd = 0x01 | 0x02 | 0x08; // end of packet, add checksum, report
        self.tx_next = (self.tx_next + 1) % TX_COUNT;
        self.write(TDT, self.tx_next as u32);
        true
    }
}
