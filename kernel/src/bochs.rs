//! The display of emulators (QEMU, Bochs, VirtualBox): its picture can be
//! given any size through a pair of ports.

use crate::port::{inw, outw};
use crate::{boot, console, fs, memory, paging};

pub const SETTING: &str = "/etc/screen";

const INDEX: u16 = 0x1CE;
const DATA: u16 = 0x1CF;
const ID: u16 = 0;
const WIDTH: u16 = 1;
const HEIGHT: u16 = 2;
const DEPTH: u16 = 3;
const ENABLE: u16 = 4;
const VIRTUAL_WIDTH: u16 = 6;
const MEMORY: u16 = 10; // in units of 64 KB
const LINEAR: u16 = 0x41; // on, with a linear framebuffer

fn read(register: u16) -> u16 {
    outw(INDEX, register);
    inw(DATA)
}

fn write(register: u16, value: u16) {
    outw(INDEX, register);
    outw(DATA, value);
}

/// Is this such a display, showing a picture set up by the BIOS loader?
pub fn present() -> bool {
    !boot::uefi() && boot::info().fb_bpp == 32 && (0xB0C4..=0xB0C5).contains(&read(ID))
}

pub fn parse(text: &str) -> Option<(usize, usize)> {
    let (width, height) = text.trim().split_once('x')?;
    Some((width.parse().ok()?, height.parse().ok()?))
}

/// Can the display show this many pixels?
pub fn fits(width: usize, height: usize) -> bool {
    let memory = match read(MEMORY) {
        0 | 0xFFFF => 8 << 20,
        units => (units as usize) << 16,
    };
    (640..=3840).contains(&width) && (480..=2400).contains(&height) && width % 8 == 0 && width * height * 4 <= memory
}

/// Set the size asked for in /etc/screen; without one, full HD if there is
/// memory to go with it. Called once, before the desktop starts.
pub fn choose_size() {
    if !present() {
        return;
    }
    let wanted = fs::read(SETTING).ok().and_then(|text| parse(core::str::from_utf8(&text).ok()?));
    let usual = (memory::stats().managed_kb >= 120 * 1024).then_some((1920, 1080));
    let Some((width, height)) = wanted.or(usual).filter(|&(w, h)| fits(w, h)) else {
        return;
    };
    let pitch = width * 4;
    if !paging::extend_framebuffer((pitch * height) as u32) {
        return;
    }
    write(ENABLE, 0);
    write(WIDTH, width as u16);
    write(HEIGHT, height as u16);
    write(DEPTH, 32);
    write(ENABLE, LINEAR);
    write(VIRTUAL_WIDTH, width as u16);
    console::change_mode(width, height, pitch);
}
