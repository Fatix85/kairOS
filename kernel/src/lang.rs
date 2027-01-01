//! The language of the interface: English or Polish. Commands, file names
//! and the start-up log are English in both.

use crate::{fs, sched};
use core::sync::atomic::{AtomicBool, Ordering};

const SETTING: &str = "/etc/language";

static POLISH: AtomicBool = AtomicBool::new(false);

pub fn polish() -> bool {
    POLISH.load(Ordering::Relaxed)
}

/// The language chosen earlier, if any.
pub fn load() {
    POLISH.store(fs::read(SETTING).is_ok_and(|text| text.trim_ascii() == b"pl"), Ordering::Relaxed);
}

/// Change the language at once. Returns whether the choice could be saved.
pub fn choose(polish: bool) -> bool {
    POLISH.store(polish, Ordering::Relaxed);
    sched::notify_all(); // the desktop draws itself again
    fs::write(SETTING, if polish { b"pl" } else { b"en" }).is_ok()
}

/// A text in both languages: `tr!("File" | "Plik")`.
macro_rules! tr {
    ($en:literal | $pl:literal) => {
        if $crate::lang::polish() { $pl } else { $en }
    };
}

/// `write!` with the format given in both languages.
macro_rules! twrite {
    ($out:expr, $en:literal | $pl:literal $(, $arg:expr)* $(,)?) => {
        if $crate::lang::polish() { write!($out, $pl $(, $arg)*) } else { write!($out, $en $(, $arg)*) }
    };
}
