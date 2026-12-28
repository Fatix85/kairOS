//! User programs shipped inside the kernel image.
//!
//! The build embeds every program here, so they work even when no disk is
//! available. Copies in /bin on disk take precedence. Each one is a
//! separately compiled ring 3 binary (see ../../user).

pub struct Program {
    pub name: &'static str,
    pub about: &'static str,
    pub image: &'static [u8],
}

macro_rules! program {
    ($name:literal, $about:literal) => {
        Program {
            name: $name,
            about: $about,
            image: include_bytes!(concat!("../../build/user/", $name, ".kxp")),
        }
    };
}

pub static PROGRAMS: &[Program] = &[
    program!("hello", "prints a greeting and exits"),
    program!("counter", "counts to five, one step every half second"),
    program!("spin", "busy loop that never yields (stop it with Ctrl+C or kill)"),
    program!("poke", "tries to overwrite kernel memory"),
    program!("peek", "tries to read kernel memory"),
    program!("priv", "tries to disable interrupts"),
    program!("deep", "recurses until its stack runs out"),
    program!("calc", "calculator (window)"),
    program!("paint", "drawing board (window)"),
    program!("mines", "minesweeper (window)"),
    program!("clock", "analog clock (window)"),
    program!("notes", "text editor (window)"),
    program!("files", "file manager (window)"),
    program!("chat", "conversation with a language model over its API (window)"),
];

pub fn find(name: &str) -> Option<&'static Program> {
    PROGRAMS.iter().find(|p| p.name == name)
}
