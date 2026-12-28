//! Realtek RTL8139: the 10/100 card found in countless older computers.

use crate::memory;
use crate::pci;
use crate::port::{inb, inl, inw, outb, outl, outw};
use crate::timer;

const IDR0: u16 = 0x00;
const TSD0: u16 = 0x10;
const TSAD0: u16 = 0x20;
const RBSTART: u16 = 0x30;
const CR: u16 = 0x37;
const CAPR: u16 = 0x38;
const IMR: u16 = 0x3C;
const ISR: u16 = 0x3E;
const TCR: u16 = 0x40;
const RCR: u16 = 0x44;
const CONFIG1: u16 = 0x52;
const MSR: u16 = 0x58;

const RING: usize = 8192;

pub struct Rtl8139 {
    io: u16,
    rx: u32,
    tx: u32,
    offset: usize,
    tx_next: usize,
    pub mac: [u8; 6],
    pub irq: u8,
}

pub fn matches(device: &pci::Device) -> bool {
    (device.vendor, device.device) == (0x10EC, 0x8139)
}

impl Rtl8139 {
    pub fn start(device: &pci::Device) -> Option<Rtl8139> {
        let bar = device.bar(0);
        if bar & 1 == 0 {
            return None;
        }
        device.enable();
        let io = (bar & 0xFFFC) as u16;
        // Receive ring with room for one packet running past its end,
        // then four 2 KB transmit buffers.
        let rx = memory::alloc_contiguous(3)?;
        let tx = memory::alloc_contiguous(2)?;

        outb(io + CONFIG1, 0x00); // power on
        outb(io + CR, 0x10); // reset
        let mut waited = 0;
        while inb(io + CR) & 0x10 != 0 {
            timer::sleep_ms(10);
            waited += 1;
            if waited > 50 {
                return None;
            }
        }
        let mut mac = [0; 6];
        for (i, byte) in mac.iter_mut().enumerate() {
            *byte = inb(io + IDR0 + i as u16);
        }
        outb(io + CR, 0x0C); // receiver and transmitter on
        outl(io + RBSTART, rx);
        // Accept broadcast, multicast and our own address; 8 KB ring; a
        // packet at the end of the ring continues past it.
        outl(io + RCR, 0x0E | 1 << 7);
        outl(io + TCR, 0x0300_0700);
        outw(io + IMR, 0x0005 | 0x0010 | 0x0040); // received, sent, overflow
        Some(Rtl8139 { io, rx, tx, offset: 0, tx_next: 0, mac, irq: device.irq })
    }

    pub fn link_up(&self) -> bool {
        inb(self.io + MSR) & 0x04 == 0
    }

    pub fn speed(&self) -> u32 {
        if inb(self.io + MSR) & 0x08 != 0 {
            10
        } else {
            100
        }
    }

    pub fn on_irq(&self) {
        outw(self.io + ISR, inw(self.io + ISR));
    }

    pub fn rx_pending(&self) -> bool {
        inb(self.io + CR) & 0x01 == 0
    }

    pub fn receive(&mut self, out: &mut [u8]) -> Option<usize> {
        if !self.rx_pending() {
            return None;
        }
        // Each packet: status word, length word (with checksum), data.
        let head = (self.rx as usize + self.offset) as *const u16;
        let (status, length) = unsafe { (head.read_volatile(), head.add(1).read_volatile() as usize) };
        if status & 1 == 0 || !(8..=1518).contains(&length) {
            // The ring is out of step: restart the receiver.
            outb(self.io + CR, 0x04);
            self.offset = 0;
            outw(self.io + CAPR, 0xFFF0);
            outb(self.io + CR, 0x0C);
            outl(self.io + RCR, 0x0E | 1 << 7);
            return Some(0);
        }
        let payload = length - 4;
        let good = payload <= out.len();
        if good {
            let data = (self.rx as usize + self.offset + 4) as *const u8;
            unsafe { core::ptr::copy_nonoverlapping(data, out.as_mut_ptr(), payload) };
        }
        self.offset = ((self.offset + length + 4 + 3) & !3) % RING;
        outw(self.io + CAPR, (self.offset as u16).wrapping_sub(16));
        Some(if good { payload } else { 0 })
    }

    pub fn send(&mut self, frame: &[u8]) -> bool {
        if frame.len() > 1514 {
            return false;
        }
        let slot = self.tx_next as u16;
        // Bit 13: the slot is ours again.
        let mut spins = 0;
        while inl(self.io + TSD0 + slot * 4) & (1 << 13) == 0 {
            spins += 1;
            if spins > 2_000_000 {
                return false;
            }
        }
        let data = (self.tx as usize + self.tx_next * 2048) as *mut u8;
        let length = frame.len().max(60);
        unsafe {
            core::ptr::copy_nonoverlapping(frame.as_ptr(), data, frame.len());
            core::ptr::write_bytes(data.add(frame.len()), 0, length - frame.len());
        }
        outl(self.io + TSAD0 + slot * 4, data as u32);
        outl(self.io + TSD0 + slot * 4, length as u32);
        self.tx_next = (self.tx_next + 1) % 4;
        true
    }
}
