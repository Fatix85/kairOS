//! User programs shipped inside the kernel image.
//!
//! The build embeds every program here, so they work even when no disk is
//! available. Copies in /bin on disk take precedence. Each one is a
//! separately compiled ring 3 binary (see ../../user).

pub struct Program {
    pub name: &'static str,
    pub about: &'static str,
    pub about_pl: &'static str,
    pub image: &'static [u8],
}

macro_rules! program {
    ($name:literal, $about:literal, $about_pl:literal) => {
        Program {
            name: $name,
            about: $about,
            about_pl: $about_pl,
            image: include_bytes!(concat!("../../build/user/", $name, ".kxp")),
        }
    };
}

pub static PROGRAMS: &[Program] = &[
    program!("hello", "prints a greeting and exits", "wypisuje powitanie i kończy"),
    program!("counter", "counts to five, one step every half second", "liczy do pięciu, krok co pół sekundy"),
    program!("spin", "busy loop that never yields (stop it with Ctrl+C or kill)", "pętla, która nigdy nie oddaje procesora (przerywa ją Ctrl+C lub kill)"),
    program!("poke", "tries to overwrite kernel memory", "próbuje pisać po pamięci jądra"),
    program!("peek", "tries to read kernel memory", "próbuje czytać pamięć jądra"),
    program!("priv", "tries to disable interrupts", "próbuje wyłączyć przerwania"),
    program!("deep", "recurses until its stack runs out", "wywołuje sam siebie, aż skończy się stos"),
    program!("calc", "calculator (window)", "kalkulator (okno)"),
    program!("paint", "drawing board (window)", "rysowanie (okno)"),
    program!("mines", "minesweeper (window)", "saper (okno)"),
    program!("clock", "analog clock (window)", "zegar ze wskazówkami (okno)"),
    program!("notes", "text editor (window)", "edytor tekstu (okno)"),
    program!("files", "file manager (window)", "menedżer plików (okno)"),
    program!("chat", "conversation with a language model over its API (window)", "rozmowa z modelem językowym przez API (okno)"),
];

pub fn find(name: &str) -> Option<&'static Program> {
    PROGRAMS.iter().find(|p| p.name == name)
}

const VERSION_FILE: &str = "/etc/version";

/// After the kernel has been updated, bring the copies in /bin in step with
/// the programs it was built with. The user's own files stay as they are.
pub fn refresh() {
    use crate::fs;
    if fs::usage().is_err() || fs::read(VERSION_FILE).is_ok_and(|text| text == crate::VERSION.as_bytes()) {
        return;
    }
    for program in PROGRAMS {
        let path = alloc::format!("/bin/{}.kxp", program.name);
        if !fs::read(&path).is_ok_and(|image| image == program.image) && fs::write(&path, program.image).is_err() {
            return; // no room; the copies in the kernel are used then
        }
    }
    // Up to 0.11 disks came with the letter layer switched off. (One chosen
    // by hand is stored without the line break.)
    if fs::read("/etc/keys").is_ok_and(|text| text == b"us\n") {
        let _ = fs::write("/etc/keys", b"pl\n");
        crate::keyboard::set_layout(crate::keyboard::Layout::Pl);
    }
    let _ = fs::write(VERSION_FILE, crate::VERSION.as_bytes());
}
