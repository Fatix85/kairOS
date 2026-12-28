//! ATA (IDE) hard disks, read and written in polling mode.
//!
//! This covers the classic controller at the legacy port addresses, which
//! is what old machines have and what emulators provide. Disks behind
//! SATA controllers in AHCI mode need a driver of their own. Images in
//! memory and places on USB sticks are presented as drives here as well.

use crate::port::{inb, inw, outb};
use crate::usb::storage;
use alloc::vec::Vec;
use core::arch::asm;

pub const SECTOR: usize = 512;

const STATUS_ERR: u8 = 0x01;
const STATUS_DRQ: u8 = 0x08;
const STATUS_FAULT: u8 = 0x20;
const STATUS_BSY: u8 = 0x80;

const CMD_READ: u8 = 0x20;
const CMD_WRITE: u8 = 0x30;
const CMD_FLUSH: u8 = 0xE7;
const CMD_IDENTIFY: u8 = 0xEC;

const TIMEOUT: u32 = 2_000_000;

#[derive(Clone, Copy)]
pub struct Drive {
    io: u16,
    control: u16,
    slave: bool,
    pub sectors: u32,
    /// For a drive that is really an image in memory: where the image
    /// is, and which sector number its first byte stands for.
    memory: Option<(u32, u32)>,
    /// For a place on a USB stick: the stick, and the sector there that
    /// stands for sector `first` here: (stick, there, first).
    usb: Option<(u32, u32, u32)>,
}

impl Drive {
    /// The spec asks for 400 ns after selecting a drive; four reads of the
    /// alternate status register take about that long.
    fn settle(&self) {
        for _ in 0..4 {
            inb(self.control);
        }
    }

    fn wait_not_busy(&self) -> bool {
        (0..TIMEOUT).any(|_| inb(self.io + 7) & STATUS_BSY == 0)
    }

    /// Wait until the drive wants to transfer data.
    fn wait_data(&self) -> bool {
        for _ in 0..TIMEOUT {
            let status = inb(self.io + 7);
            if status & STATUS_BSY != 0 {
                continue;
            }
            if status & (STATUS_ERR | STATUS_FAULT) != 0 {
                return false;
            }
            if status & STATUS_DRQ != 0 {
                return true;
            }
        }
        false
    }

    fn start(&self, command: u8, lba: u32, count: u8) -> bool {
        if !self.wait_not_busy() {
            return false;
        }
        outb(self.io + 6, 0xE0 | (self.slave as u8) << 4 | ((lba >> 24) & 0x0F) as u8);
        self.settle();
        outb(self.io + 1, 0);
        outb(self.io + 2, count);
        outb(self.io + 3, lba as u8);
        outb(self.io + 4, (lba >> 8) as u8);
        outb(self.io + 5, (lba >> 16) as u8);
        outb(self.io + 7, command);
        true
    }

    /// Read whole sectors starting at `lba`; `buffer` holds a multiple of
    /// 512 bytes, at most 255 sectors.
    pub fn read(&self, lba: u32, buffer: &mut [u8]) -> bool {
        let count = buffer.len() / SECTOR;
        if let Some((address, first)) = self.memory {
            if lba < first || lba + count as u32 > self.sectors {
                return false;
            }
            let source = (address as usize + (lba - first) as usize * SECTOR) as *const u8;
            unsafe { core::ptr::copy_nonoverlapping(source, buffer.as_mut_ptr(), count * SECTOR) };
            return true;
        }
        if let Some((stick, start, first)) = self.usb {
            return lba >= first && lba + count as u32 <= self.sectors && storage::read(stick, start + (lba - first), buffer);
        }
        if count == 0 || count > 255 || lba + count as u32 > self.sectors {
            return false;
        }
        if !self.start(CMD_READ, lba, count as u8) {
            return false;
        }
        for sector in buffer.chunks_exact_mut(SECTOR) {
            if !self.wait_data() {
                return false;
            }
            // One instruction moves the whole sector.
            unsafe {
                asm!(
                    "rep insw",
                    in("dx") self.io,
                    inout("edi") sector.as_mut_ptr() => _,
                    inout("ecx") SECTOR / 2 => _,
                    options(nostack, preserves_flags),
                );
            }
        }
        true
    }

    /// Write whole sectors starting at `lba` and make the drive commit
    /// them to the platter.
    pub fn write(&self, lba: u32, data: &[u8]) -> bool {
        let count = data.len() / SECTOR;
        if let Some((address, first)) = self.memory {
            if lba < first || lba + count as u32 > self.sectors {
                return false;
            }
            let target = (address as usize + (lba - first) as usize * SECTOR) as *mut u8;
            unsafe { core::ptr::copy_nonoverlapping(data.as_ptr(), target, count * SECTOR) };
            return true;
        }
        if let Some((stick, start, first)) = self.usb {
            if lba < first || lba + count as u32 > self.sectors {
                return false;
            }
            // The first two blocks hold the note of which state of the file
            // system is current. Everything it refers to must be safe
            // before it is written, and itself right after.
            let decisive = lba < first + 16;
            return (!decisive || storage::flush(stick))
                && storage::write(stick, start + (lba - first), data)
                && (!decisive || storage::flush(stick));
        }
        if count == 0 || count > 255 || lba + count as u32 > self.sectors {
            return false;
        }
        if !self.start(CMD_WRITE, lba, count as u8) {
            return false;
        }
        for sector in data.chunks_exact(SECTOR) {
            if !self.wait_data() {
                return false;
            }
            // The compiler keeps ESI for itself, so borrow it for the
            // duration of the instruction and put it back.
            unsafe {
                asm!(
                    "xchg esi, {source}",
                    "rep outsw",
                    "xchg esi, {source}",
                    source = inout(reg) sector.as_ptr() => _,
                    in("dx") self.io,
                    inout("ecx") SECTOR / 2 => _,
                    options(nostack, preserves_flags),
                );
            }
        }
        if !self.wait_not_busy() {
            return false;
        }
        outb(self.io + 7, CMD_FLUSH);
        self.wait_not_busy() && inb(self.io + 7) & (STATUS_ERR | STATUS_FAULT) == 0
    }
}

fn identify(io: u16, control: u16, slave: bool) -> Option<Drive> {
    let mut drive = Drive { io, control, slave, sectors: 0, memory: None, usb: None };
    // Nothing connected: the bus floats high.
    if inb(io + 7) == 0xFF {
        return None;
    }
    outb(control, 0x02); // no interrupts; we poll
    outb(io + 6, 0xA0 | (slave as u8) << 4);
    drive.settle();
    for register in 2..=5 {
        outb(io + register, 0);
    }
    outb(io + 7, CMD_IDENTIFY);
    drive.settle();
    if inb(io + 7) == 0 || !drive.wait_not_busy() {
        return None;
    }
    // A CD drive or the like answers with a signature here instead.
    if inb(io + 4) != 0 || inb(io + 5) != 0 || !drive.wait_data() {
        return None;
    }
    let mut words = [0u16; 256];
    for word in words.iter_mut() {
        *word = inw(io);
    }
    drive.sectors = words[60] as u32 | (words[61] as u32) << 16;
    (drive.sectors != 0).then_some(drive)
}

impl Drive {
    pub fn in_memory(&self) -> bool {
        self.memory.is_some()
    }

    pub fn on_usb(&self) -> bool {
        self.usb.is_some()
    }

    /// Has the stick been pulled out?
    pub fn gone(&self) -> bool {
        self.usb.is_some_and(|(stick, _, _)| !storage::present(stick))
    }
}

/// Places on USB sticks where a file system may be, as drives on which it
/// starts at sector `first`.
pub fn usb_drives(first: u32) -> Vec<Drive> {
    storage::places(first)
        .into_iter()
        .filter_map(|(stick, start, sectors)| {
            let sectors = first.checked_add(sectors)?;
            Some(Drive { io: 0, control: 0, slave: false, sectors, memory: None, usb: Some((stick, start, first)) })
        })
        .collect()
}

/// The file system image the boot loader left in memory, as a drive. Its
/// first byte stands for sector `first`, where a real disk would have it.
pub fn memory_drive(first: u32) -> Option<Drive> {
    let info = crate::boot::info();
    if info.ramdisk_addr == 0 || info.ramdisk_size < SECTOR as u32 {
        return None;
    }
    let end = info.ramdisk_addr as u64 + info.ramdisk_size as u64;
    if end > crate::memory::DIRECT_LIMIT as u64 {
        return None; // beyond what the kernel maps
    }
    Some(Drive {
        io: 0,
        control: 0,
        slave: false,
        sectors: first + info.ramdisk_size / SECTOR as u32,
        memory: Some((info.ramdisk_addr, first)),
        usb: None,
    })
}

/// Find every ATA disk on the two legacy channels.
pub fn probe() -> Vec<Drive> {
    let mut drives = Vec::new();
    for (io, control) in [(0x1F0, 0x3F6), (0x170, 0x376)] {
        for slave in [false, true] {
            drives.extend(identify(io, control, slave));
        }
    }
    drives
}
