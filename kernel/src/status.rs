//! Status bar at the top of the screen: system name, uptime and clock.

use crate::rtc::{self, DateTime};
use crate::util::{FmtBuf, Racy};
use crate::{console, timer, CODENAME, VERSION};
use core::fmt::Write;
use core::sync::atomic::{AtomicU32, Ordering};

static BOOT_TIME: Racy<Option<DateTime>> = Racy::new(None);
static LAST_DRAWN: AtomicU32 = AtomicU32::new(u32::MAX);

pub fn init() {
    *BOOT_TIME.get() = Some(rtc::now());
    refresh();
}

/// Current time of day: the reading taken at boot plus uptime. This avoids
/// polling the slow CMOS chip every second.
pub fn clock() -> (u32, u32, u32) {
    let base = BOOT_TIME.get().map_or(0, |t| t.hour * 3600 + t.minute * 60 + t.second);
    let now = (base + timer::uptime_secs()) % 86_400;
    (now / 3600, now / 60 % 60, now % 60)
}

pub fn boot_time() -> Option<DateTime> {
    *BOOT_TIME.get()
}

/// Redraw the bar if a second has passed since the last time.
pub fn refresh() {
    let up = timer::uptime_secs();
    if LAST_DRAWN.swap(up, Ordering::Relaxed) == up {
        return;
    }
    let mut left = FmtBuf::<48>::new();
    let _ = write!(left, "KairOS {} \"{}\"", VERSION, CODENAME);
    let (h, m, s) = clock();
    let mut right = FmtBuf::<64>::new();
    let _ = twrite!(
        right,
        "up {}:{:02}:{:02} | {:02}:{:02}:{:02}" | "praca {}:{:02}:{:02} | {:02}:{:02}:{:02}",
        up / 3600,
        up / 60 % 60,
        up % 60,
        h,
        m,
        s
    );
    console::status_bar(left.as_str(), right.as_str());
}

/// Body of the status bar thread.
pub fn thread(_: usize) {
    loop {
        refresh();
        timer::sleep_ms(200);
    }
}
