//! The shell: KairOS's command line.

use crate::console::{self, AMBER, CYAN, DIM, FG, GREEN, RED, WHITE};
use crate::input::{self, BACKSPACE, CTRL_C, DOWN, ENTER, UP};
use crate::keyboard::{self, Layout};
use crate::{boot, cpu, font, fs, heap, kcolor, kprint, kprintln, memory, paging, power, process, programs};
use crate::{lang, netcmd, sched, status, timer, tools, util, wm};
use crate::{CODENAME, VERSION};
use alloc::string::String;
use alloc::vec::Vec;
use core::arch::asm;
use core::fmt::Write;
use core::sync::atomic::{AtomicU32, Ordering};

const HISTORY_MAX: usize = 32;

pub fn run() -> ! {
    let mut history: Vec<String> = Vec::new();
    loop {
        let line = read_line(&history);
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if history.last().map(String::as_str) != Some(line) {
            if history.len() == HISTORY_MAX {
                history.remove(0);
            }
            history.push(String::from(line));
        }
        execute(line);
    }
}

fn prompt() {
    kcolor!(AMBER, "kairos");
    kcolor!(DIM, "> ");
}

/// Longest command line, in characters.
const LINE_MAX: usize = 1000;

/// Replace the line being typed (used when browsing history).
fn replace_line(line: &mut String, new: &str) {
    for _ in 0..line.chars().map(font::width).sum::<usize>() {
        kprint!("\x08 \x08");
    }
    line.clear();
    line.push_str(new);
    kprint!("{}", new);
}

/// Read a line. One longer than the window goes on in the next row.
fn read_line(history: &[String]) -> String {
    prompt();
    console::cursor(true);
    let mut line = String::new();
    let mut position = history.len();
    loop {
        match input::read_key() {
            ENTER => {
                console::cursor(false);
                kprintln!();
                return line;
            }
            BACKSPACE => {
                for _ in 0..line.pop().map_or(0, font::width) {
                    kprint!("\x08 \x08");
                }
            }
            CTRL_C => replace_line(&mut line, ""),
            UP => {
                if position > 0 {
                    position -= 1;
                    replace_line(&mut line, &history[position]);
                }
            }
            DOWN => {
                if position < history.len() {
                    position += 1;
                    let new = history.get(position).map_or("", String::as_str);
                    replace_line(&mut line, new);
                }
            }
            key => {
                if let Some(c) = char::from_u32(key).filter(|c| !c.is_control()) {
                    if line.chars().count() < LINE_MAX {
                        line.push(c);
                        kprint!("{}", c);
                    }
                }
            }
        }
    }
}

fn execute(line: &str) {
    let command = line.split_whitespace().next().unwrap_or("");
    let args = line[command.len()..].trim();
    match command {
        "help" | "?" => help(),
        "system" => system(),
        "memory" => memory_report(),
        "time" => time(),
        "clear" => console::clear(),
        "echo" => kprintln!("{}", args),
        "base" => base(args),
        "glyphs" => glyphs(),
        "colors" => colors(),
        "keys" => keys(args),
        "language" => language(args),
        "ls" => list_files(args),
        "cat" => show_file(args),
        "write" => write_file(args),
        "append" => append_file(args),
        "mkdir" => report(args, fs::mkdir(args)),
        "rm" => report(args, fs::remove(args)),
        "disk" => disk(args),
        "cp" => copy_file(args),
        "sum" => checksum(args),
        "mkfile" => make_file(args),
        "net" => netcmd::net_command(args),
        "ping" => netcmd::ping(args),
        "resolve" => netcmd::resolve(args),
        "fetch" => netcmd::fetch(args),
        "post" => netcmd::post(args),
        "trust" => netcmd::trust(),
        "pci" => netcmd::pci_list(),
        "screen" => screen(args),
        "usb" => netcmd::usb(args),
        "snapshot" => tools::snapshot(args),
        "freeze" => tools::freeze(),
        "thaw" => tools::thaw(),
        "scrub" => tools::scrub(),
        "hash" => tools::hash(args),
        "dupes" => tools::dupes(args),
        "seal" => tools::seal_file(args),
        "unseal" => tools::unseal_file(args),
        "vault" => tools::vault(args),
        "approve" => tools::approve(args),
        "sound" => netcmd::sound(args),
        "volume" => netcmd::volume(args),
        "beep" => netcmd::beep(args),
        "play" => netcmd::play(args),
        "programs" => list_programs(),
        "run" => {
            run_program(args, false, true);
        }
        "bg" => {
            run_program(args, true, true);
        }
        "threads" => threads(),
        "kill" => kill(args),
        "test" => self_test(),
        "frania" => frania(),
        "panic" => panic_command(args),
        "reboot" => reboot(),
        // Anything else may be the name of a program.
        _ => {
            if !run_program(line, false, false) {
                kcolor!(RED, "Unknown command: " | "Nieznane polecenie: ");
                kprintln!("{}", command);
                kprintln!("Type \"help\" for a list of commands." | "Lista poleceń: \"help\".");
            }
        }
    }
}

fn help() {
    let commands: &[(&str, &str)] = &[
        ("help", tr!("this list" | "ta lista")),
        ("system", tr!("version, processor, memory, video" | "wersja, procesor, pamięć, obraz")),
        ("memory", tr!("BIOS memory map, frames and heap" | "mapa pamięci z BIOS-u, ramki i sterta")),
        ("time", tr!("date, time of day and uptime" | "data, godzina i czas pracy")),
        ("clear", tr!("clear the screen" | "czyści ekran")),
        ("echo <text>", tr!("print text" | "wypisuje tekst")),
        ("base <radix> <number>", tr!("write a number in any base from 2 to 36" | "zapis liczby w systemie o podstawie od 2 do 36")),
        ("glyphs", tr!("accented letters and the full font table" | "litery ze znakami i cała tablica czcionki")),
        ("colors", tr!("color palette" | "paleta kolorów")),
        ("keys [us|de|pl]", tr!("show or set the right-Alt letter layer" | "litery pod klawiszem Alt: podgląd i zmiana")),
        ("language [en|pl]", tr!("language of the interface; commands stay the same" | "język interfejsu; polecenia zostają te same")),
        ("ls [path]", tr!("list a directory" | "zawartość folderu")),
        ("cat <file>", tr!("print a text file" | "wypisuje plik tekstowy")),
        ("write <file> <text>", tr!("create a file or replace its contents" | "tworzy plik albo zastępuje jego treść")),
        ("append <file> <text>", tr!("add a line to the end of a file" | "dopisuje wiersz na końcu pliku")),
        ("mkdir <path>", tr!("create a directory" | "tworzy folder")),
        ("rm <path>", tr!("delete a file or an empty directory" | "usuwa plik albo pusty folder")),
        ("cp <from> <to>", tr!("copy a file" | "kopiuje plik")),
        ("sum <file>", tr!("size and CRC-32 checksum of a file" | "rozmiar i suma CRC-32 pliku")),
        ("mkfile <file> <MB>", tr!("create a file of the given size with test data" | "tworzy plik próbny o podanym rozmiarze")),
        ("disk [grow]", tr!("file system size and free space; grow it to fill the drive" | "rozmiar i wolne miejsce; rozciągnięcie na cały dysk")),
        ("snapshot [name|list|restore n|drop n]", tr!("keep the present state of all files; go back to it" | "zapamiętuje stan wszystkich plików; powrót do niego")),
        ("freeze / thaw", tr!("make nothing permanent until thawed (a restart discards it)" | "nic nie zostaje na stałe aż do \"thaw\" (restart cofa zmiany)")),
        ("scrub", tr!("check every block on the disk against its checksum" | "sprawdza sumę kontrolną każdego bloku na dysku")),
        ("hash <file>", tr!("SHA-256 fingerprint of a file" | "odcisk SHA-256 pliku")),
        ("dupes [dir]", tr!("find files with identical contents" | "szuka plików o tej samej treści")),
        ("seal <file> / unseal <file>.sealed", tr!("encrypt a file with a passphrase; decrypt it" | "szyfruje plik hasłem; odszyfrowuje go")),
        ("vault [add|new|show|remove <name>]", tr!("encrypted store for passwords and keys" | "zaszyfrowany sejf na hasła i klucze")),
        ("approve <program>", tr!("allow a program that did not come with the system to run" | "dopuszcza program spoza systemu")),
        ("net [dhcp|static|dns]", tr!("network card, address and neighbours; change settings" | "karta sieciowa, adres i sąsiedzi; zmiana ustawień")),
        ("net log / net off / net on", tr!("what was requested from the network; cut all traffic" | "co wychodziło do sieci; odcięcie całego ruchu")),
        ("ping <host> [count]", tr!("check that a host answers" | "sprawdza, czy komputer odpowiada")),
        ("resolve <name>", tr!("look up the address of a host name" | "podaje adres dla nazwy")),
        ("fetch <url> [file]", tr!("get a document over HTTP or HTTPS; print it or save it" | "pobiera dokument przez HTTP(S): na ekran lub do pliku")),
        ("trust", tr!("list the certificate authorities trusted for HTTPS" | "urzędy certyfikacji, którym system ufa")),
        ("post <url> <file>", tr!("send a file over HTTP and print the reply" | "wysyła plik przez HTTP i wypisuje odpowiedź")),
        ("screen [auto|<width>x<height>]", tr!("size of the picture, where it can be chosen (emulators)" | "rozmiar obrazu, jeśli da się go wybrać (emulatory)")),
        ("pci", tr!("list devices on the PCI bus" | "urządzenia na szynie PCI")),
        ("usb [net auto|ncm|ecm|rndis]", tr!("list USB devices; how to talk to a network adapter" | "urządzenia USB; sposób rozmowy z kartą sieciową")),
        ("sound [nodes]", tr!("sound card and its outputs; the chip's own description" | "karta dźwiękowa i jej wyjścia; opis układu")),
        ("volume <0-100>", tr!("set the loudness" | "głośność")),
        ("beep [Hz] [ms]", tr!("play a tone" | "ton próbny")),
        ("play <file.wav>", tr!("play a sound file (16-bit, 44100 or 48000 Hz)" | "odtwarza plik WAV (16 bitów, 44,1 lub 48 kHz)")),
        ("programs", tr!("list built-in programs (calc, paint, mines, clock open windows)" | "wbudowane programy (część ma okna)")),
        ("run <program>", tr!("run a program and wait for it (Ctrl+C stops it)" | "uruchamia program i czeka na koniec (Ctrl+C przerywa)")),
        ("bg <program>", tr!("run a program in the background" | "uruchamia program w tle")),
        ("threads", tr!("list threads" | "lista wątków")),
        ("kill <id>", tr!("stop a user program" | "zatrzymuje program użytkownika")),
        ("test", tr!("kernel self-test" | "autotest jądra")),
        ("frania", tr!("wash cycle" | "cykl prania")),
        ("panic [rust|stack|null]", tr!("crash the kernel on purpose" | "celowa awaria jądra")),
        ("reboot", tr!("restart the computer" | "uruchamia komputer ponownie")),
    ];
    kprintln!("Commands:" | "Polecenia:");
    for (name, description) in commands {
        kprint!("  ");
        kcolor!(AMBER, "{:<41}", name);
        kprintln!("{}", description);
    }
    kcolor!(DIM, "Up and down arrows recall earlier commands. A program name alone runs it.\n" | "Strzałki w górę i w dół przywołują poprzednie polecenia. Sama nazwa programu go uruchamia.\n");
}

fn label(name: &str) {
    kcolor!(CYAN, "  {:<14}", name);
}

fn system() {
    let info = boot::info();
    let cpu = cpu::info();
    let mem = memory::stats();
    let (start, image_end, end) = boot::kernel_range();

    label("System");
    kprintln!("KairOS {} \"{}\" (x86, 32-bit)", VERSION, CODENAME);

    label(tr!("Processor" | "Procesor"));
    if !cpu.has_cpuid {
        kprintln!("not identified (no CPUID)" | "nierozpoznany (brak CPUID)");
    } else {
        let name = if cpu.brand().is_empty() { cpu.vendor() } else { cpu.brand() };
        kprintln!("{}", name);
        label("");
        kprintln!("{}, family {}, model {}, stepping {}" | "{}, rodzina {}, model {}, wersja {}", cpu.vendor(), cpu.family, cpu.model, cpu.stepping);
        label(tr!("Extensions" | "Rozszerzenia"));
        for (name, present) in cpu.features() {
            if present {
                kprint!("{} ", name);
            }
        }
        kprintln!();
    }

    label(tr!("Memory" | "Pamięć"));
    kprintln!("{} MB usable, {} of {} frames free" | "{} MB do użycia, wolne ramki: {} z {}", mem.usable_kb / 1024, mem.free_frames, mem.total_frames);
    if mem.usable_kb / 1024 > mem.managed_kb / 1024 + 1 {
        label("");
        kprintln!("this version manages the first {} MB only" | "ta wersja używa tylko pierwszych {} MB", mem.managed_kb / 1024);
    }

    label(tr!("Paging" | "Stronicowanie"));
    if paging::pae() {
        kprintln!("extended (PAE): devices above 4 GB can be reached" | "rozszerzone (PAE): urządzenia powyżej 4 GB są dostępne");
    } else {
        kprintln!("classic: devices up to 4 GB" | "klasyczne: urządzenia do 4 GB");
    }

    label(tr!("Video" | "Obraz"));
    let mut video = util::FmtBuf::<96>::new();
    let _ = console::describe(&mut video);
    kprintln!("{}", video.as_str());

    label(tr!("Kernel" | "Jądro"));
    kprintln!(
        "{:#x}-{:#x}: code and data {} KB, working memory {} KB" | "{:#x}-{:#x}: kod i dane {} KB, pamięć robocza {} KB",
        start,
        end,
        (image_end - start) / 1024,
        (end - image_end) / 1024
    );

    if crate::boot::uefi() {
        label(tr!("Started by" | "Start przez"));
        kprintln!("UEFI firmware" | "oprogramowanie UEFI");
    } else {
        label(tr!("Boot drive" | "Dysk startowy"));
        kprintln!("{:#04x} (BIOS number)" | "{:#04x} (numer w BIOS-ie)", info.boot_drive);
    }

    label(tr!("Clock" | "Zegar"));
    match crate::apic::clock() {
        crate::apic::Clock::Pit => kprintln!("timer 8253" | "układ 8253"),
        crate::apic::Clock::PitThroughApic => kprintln!("timer 8253 through the local APIC" | "układ 8253 przez lokalny APIC"),
        crate::apic::Clock::Local(rate) => kprintln!("local APIC timer, {}.{:02} MHz" | "zegar lokalnego APIC, {}.{:02} MHz", rate / 62_500, rate % 62_500 / 625),
        crate::apic::Clock::Dead => kprintln!("none" | "brak"),
    }

    label(tr!("Keys" | "Klawiatura"));
    kprintln!("{}", keyboard::layout().name());

    label(tr!("Uptime" | "Czas pracy"));
    let up = timer::uptime_secs();
    kprintln!("{}:{:02}:{:02}", up / 3600, up / 60 % 60, up % 60);
}

/// "screen 1600x900": remembered in /etc/screen, applied at the next start.
fn screen(args: &str) {
    use crate::bochs;
    if args.is_empty() {
        let mut video = util::FmtBuf::<96>::new();
        let _ = console::describe(&mut video);
        kprintln!("{}", video.as_str());
        if bochs::present() {
            kprintln!("\"screen <width>x<height>\" chooses another size, \"screen auto\" the usual one." | "\"screen <szerokość>x<wysokość>\" wybiera inny rozmiar, \"screen auto\" zwykły.");
        } else {
            kprintln!("The size is chosen by the computer's firmware at start-up." | "Rozmiar wybiera oprogramowanie komputera przy starcie.");
        }
        return;
    }
    if !bochs::present() {
        kprintln!("This display has a fixed size." | "Ten ekran ma stały rozmiar.");
        return;
    }
    if args == "auto" {
        let _ = fs::remove(bochs::SETTING);
        kprintln!("The usual size will be used from the next start (\"reboot\")." | "Zwykły rozmiar wróci przy następnym starcie (\"reboot\").");
    } else if bochs::parse(args).is_some_and(|(w, h)| bochs::fits(w, h)) {
        match fs::write(bochs::SETTING, args.as_bytes()) {
            Ok(()) => kprintln!("{} will be used from the next start (\"reboot\")." | "{} zacznie działać przy następnym starcie (\"reboot\").", args),
            Err(error) => kprintln!("{}", error.text()),
        }
    } else {
        kprintln!("Not possible. Examples: 1280x800, 1600x900, 1920x1080, 2560x1440." | "Nie da się. Przykłady: 1280x800, 1600x900, 1920x1080, 2560x1440.");
    }
}

fn memory_report() {
    kprintln!("BIOS memory map (E820):" | "Mapa pamięci z BIOS-u (E820):");
    for entry in memory::map() {
        let (base, length) = (entry.base, entry.length);
        kprint!("  {:#012x} - {:#012x}  ", base, base + length - 1);
        if length >= 1024 * 1024 {
            kprint!("{:>7} MB  ", length / (1024 * 1024));
        } else {
            kprint!("{:>7} KB  ", length / 1024);
        }
        if entry.kind == 1 {
            kcolor!(GREEN, "{}\n", entry.kind_name());
        } else {
            kcolor!(DIM, "{}\n", entry.kind_name());
        }
    }

    let mem = memory::stats();
    kprintln!();
    kprintln!(
        "4 KB frames: {} free of {} ({} MB free)" | "Ramki 4 KB: wolne {} z {} (wolne {} MB)",
        mem.free_frames,
        mem.total_frames,
        mem.free_frames / 256
    );

    let h = heap::stats();
    kprintln!(
        "Kernel heap: {} B used of {} KB, peak {} B, {} allocations, {} free blocks" | "Sterta jądra: zajęte {} B z {} KB, najwięcej {} B, przydziały: {}, wolne bloki: {}",
        h.used,
        heap::HEAP_SIZE / 1024,
        h.peak,
        h.allocations,
        h.free_blocks
    );
}

fn time() {
    let (h, m, s) = status::clock();
    if let Some(boot) = status::boot_time() {
        label(tr!("Date" | "Data"));
        kprintln!("{:04}-{:02}-{:02} (at boot)" | "{:04}-{:02}-{:02} (w chwili startu)", boot.year, boot.month, boot.day);
    }
    label(tr!("Time" | "Godzina"));
    kprintln!("{:02}:{:02}:{:02} (hardware clock)" | "{:02}:{:02}:{:02} (zegar sprzętowy)", h, m, s);
    label(tr!("Uptime" | "Czas pracy"));
    let ms = timer::uptime_ms();
    kprintln!("{}:{:02}:{:02}.{:02}", ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000 / 10);
}

/// Write a number in any positional system.
fn base(args: &str) {
    let mut parts = args.split_whitespace();
    let radix = parts.next().and_then(|p| p.parse::<u32>().ok());
    let number = parts.next().and_then(|text| {
        match text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
            Some(hex) => u64::from_str_radix(hex, 16).ok(),
            None => text.parse::<u64>().ok(),
        }
    });
    let (radix, number) = match (radix, number) {
        (Some(r), Some(n)) if (2..=36).contains(&r) => (r as u64, n),
        _ => {
            kprintln!("Usage: base <2-36> <number>     e.g. base 14 255" | "Użycie: base <2-36> <liczba>     np. base 14 255");
            kprintln!("Give the number in decimal, or in hexadecimal with a 0x prefix." | "Liczbę podaj dziesiętnie albo szesnastkowo z przedrostkiem 0x.");
            return;
        }
    };

    const DIGITS: &[u8; 36] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ";
    let mut buffer = [0u8; 64];
    let mut at = buffer.len();
    let mut rest = number;
    loop {
        at -= 1;
        buffer[at] = DIGITS[(rest % radix) as usize];
        rest /= radix;
        if rest == 0 {
            break;
        }
    }
    let digits = core::str::from_utf8(&buffer[at..]).unwrap_or("?");
    kprint!("{} (decimal) = " | "{} (dziesiętnie) = ", number);
    kcolor!(AMBER, "{}", digits);
    kprintln!(" (base {})" | " (podstawa {})", radix);
}

fn glyphs() {
    kprintln!("From the video ROM:  ä ö ü ß é è ê à ç ñ å æ ô û ï á í ó ú ¿ ¡ £ ½ ° ± µ" | "Z pamięci karty:     ä ö ü ß é è ê à ç ñ å æ ô û ï á í ó ú ¿ ¡ £ ½ ° ± µ");
    kprintln!("Built by the kernel: ą ć ę ł ń ś ź ż č ě ň ř š ž ý" | "Złożone przez jądro: ą ć ę ł ń ś ź ż č ě ň ř š ž ý");
    kprintln!("                     Ą Ć Ę Ł Ń Ó Ś Ź Ż Č Š Ž Á Í Ú");
    kprintln!("Box drawing:         ┌────┐ │ └────┘ ═══ █▓▒░ ▀▄ • ← → ↑ ↓" | "Ramki:               ┌────┐ │ └────┘ ═══ █▓▒░ ▀▄ • ← → ↑ ↓");
    kprintln!();
    kprintln!("Font table ({} glyphs):" | "Tablica czcionki (znaków: {}):", font::COUNT);
    for row in 0..font::COUNT.div_ceil(32) {
        kprint!("  ");
        for col in 0..32 {
            let glyph = row * 32 + col;
            // Glyph 0 is blank; the last row is only partly filled.
            console::put_glyph(if glyph == 0 || glyph >= font::COUNT { b' ' as u16 } else { glyph });
            console::put_glyph(b' ' as u16);
        }
        kprintln!();
    }
}

fn colors() {
    let names: &[(u8, &str)] = &[
        (FG, tr!("text" | "tekst")),
        (DIM, tr!("dim" | "przygaszony")),
        (AMBER, tr!("amber" | "bursztynowy")),
        (GREEN, tr!("green" | "zielony")),
        (RED, tr!("red" | "czerwony")),
        (CYAN, tr!("cyan" | "błękitny")),
        (WHITE, tr!("white" | "biały")),
    ];
    for (color, name) in names {
        kprint!("  ");
        kcolor!(*color, "████████  {}\n", name);
    }
}

fn keys(args: &str) {
    if args.is_empty() {
        kprint!("Right-Alt letter layer: " | "Litery pod klawiszem Alt: ");
        kcolor!(AMBER, "{}", keyboard::layout().name());
        kprint!("  (available:" | "  (do wyboru:");
        for layout in Layout::ALL {
            kprint!(" {}", layout.name());
        }
        kprintln!(")");
        return;
    }
    match Layout::ALL.into_iter().find(|l| l.name() == args) {
        Some(layout) => {
            keyboard::set_layout(layout);
            // Remembered across restarts when there is a disk.
            let saved = fs::write("/etc/keys", layout.name().as_bytes()).is_ok();
            kprintln!(
                "Right-Alt letter layer set to {}{}." | "Litery pod klawiszem Alt: {}{}.",
                layout.name(),
                if saved { tr!(" and saved" | ", zapamiętane") } else { "" }
            );
        }
        None => kprintln!("Unknown layout. Usage: keys [us|de|pl]" | "Nieznany układ. Użycie: keys [us|de|pl]"),
    }
}

fn language(args: &str) {
    match args {
        "" => {
            kprintln!("The interface is in English. \"language pl\" changes it to Polish." | "Interfejs jest po polsku. Na angielski zmienia go \"language en\".");
        }
        "en" | "pl" => {
            if lang::choose(args == "pl") {
                kprintln!("The interface is in English now." | "Interfejs jest teraz po polsku.");
            } else {
                kprintln!("The interface is in English until the next start; the choice could not be saved." | "Interfejs jest po polsku do następnego startu; wyboru nie udało się zapisać.");
            }
        }
        _ => kprintln!("Usage: language [en|pl]" | "Użycie: language [en|pl]"),
    }
}

// --- files -------------------------------------------------------------------

fn report(path: &str, result: Result<(), fs::Error>) {
    if let Err(error) = result {
        kcolor!(RED, "{}: ", if path.is_empty() { tr!("(no path)" | "(brak ścieżki)") } else { path });
        kprintln!("{}", error.text());
    }
}

fn list_files(path: &str) {
    let path = if path.is_empty() { "/" } else { path };
    match fs::list(path) {
        Ok(entries) => {
            for entry in &entries {
                match entry.kind {
                    fs::Kind::Dir => {
                        kprint!("  {:>11}  ", "<dir>");
                        kcolor!(CYAN, "{}/\n", entry.name);
                    }
                    fs::Kind::File => kprintln!("  {:>11}  {}", entry.size, entry.name),
                }
            }
            if entries.is_empty() {
                kcolor!(DIM, "  (empty)\n" | "  (pusto)\n");
            }
        }
        Err(error) => report(path, Err(error)),
    }
}

fn show_file(path: &str) {
    match fs::read(path) {
        Ok(data) => {
            for chunk in data.utf8_chunks() {
                kprint!("{}", chunk.valid());
                if !chunk.invalid().is_empty() {
                    kprint!("?");
                }
            }
            if !data.ends_with(b"\n") {
                kprintln!();
            }
        }
        Err(error) => report(path, Err(error)),
    }
}

fn write_file(args: &str) {
    let (path, text) = args.split_once(' ').unwrap_or((args, ""));
    if path.is_empty() {
        kprintln!("Usage: write <file> <text>" | "Użycie: write <plik> <tekst>");
        return;
    }
    let mut data = String::from(text);
    data.push('\n');
    report(path, fs::write(path, data.as_bytes()));
}

fn append_file(args: &str) {
    let (path, text) = args.split_once(' ').unwrap_or((args, ""));
    if path.is_empty() {
        kprintln!("Usage: append <file> <text>" | "Użycie: append <plik> <tekst>");
        return;
    }
    let mut data = String::from(text);
    data.push('\n');
    let end = fs::size(path).unwrap_or(0);
    report(path, fs::write_at(path, end, data.as_bytes()));
}

/// Size of the pieces large files are moved in.
const CHUNK: usize = 256 * 1024;

/// Read a file piece by piece, handing each piece to `each`. Returns the
/// number of bytes read.
fn for_each_chunk(path: &str, mut each: impl FnMut(u64, &[u8]) -> Result<(), fs::Error>) -> Result<u64, fs::Error> {
    let mut buffer = alloc::vec![0u8; CHUNK];
    let mut offset = 0u64;
    loop {
        let count = fs::read_at(path, offset, &mut buffer)?;
        if count == 0 {
            return Ok(offset);
        }
        each(offset, &buffer[..count])?;
        offset += count as u64;
    }
}

fn print_size(bytes: u64) {
    if bytes >= 10 * 1024 * 1024 {
        kprint!("{} MB", bytes / (1024 * 1024));
    } else if bytes >= 10 * 1024 {
        kprint!("{} KB", bytes / 1024);
    } else {
        kprint!("{} B", bytes);
    }
}

fn copy_file(args: &str) {
    let Some((from, to)) = args.split_once(' ').map(|(a, b)| (a, b.trim())).filter(|(_, b)| !b.is_empty()) else {
        kprintln!("Usage: cp <from> <to>" | "Użycie: cp <skąd> <dokąd>");
        return;
    };
    if let Err(error) = fs::size(from) {
        return report(from, Err(error));
    }
    // Start from an empty file, then add the pieces.
    let result = fs::write(to, &[]).and_then(|()| for_each_chunk(from, |offset, data| fs::write_at(to, offset, data)));
    match result {
        Ok(bytes) => {
            kprint!("Copied " | "Skopiowano ");
            print_size(bytes);
            kprintln!(".");
        }
        Err(error) => {
            // Do not leave half a copy behind.
            let _ = fs::remove(to);
            report(to, Err(error));
        }
    }
}

fn checksum(path: &str) {
    let mut crc = 0;
    let started = timer::uptime_ms();
    match for_each_chunk(path, |_, data| {
        crc = fs::crc32_update(crc, data);
        Ok(())
    }) {
        Ok(bytes) => {
            let ms = timer::uptime_ms().wrapping_sub(started).max(1) as u64;
            kprintln!("{:08x}  {} bytes  ({} KB/s)" | "{:08x}  bajtów: {}  ({} KB/s)", crc, bytes, bytes * 1000 / 1024 / ms);
        }
        Err(error) => report(path, Err(error)),
    }
}

/// Create a file of a given size. The contents follow a fixed pattern, so
/// its checksum depends only on the size.
fn make_file(args: &str) {
    let parsed = args.split_once(' ').and_then(|(path, mb)| Some((path, mb.trim().parse::<u64>().ok()?)));
    let Some((path, megabytes)) = parsed.filter(|&(_, mb)| mb > 0) else {
        kprintln!("Usage: mkfile <file> <megabytes>" | "Użycie: mkfile <plik> <megabajty>");
        return;
    };
    let total = megabytes * 1024 * 1024;
    let mut buffer = alloc::vec![0u8; CHUNK];
    let started = timer::uptime_ms();
    let mut result = fs::write(path, &[]);
    let mut offset = 0u64;
    while result.is_ok() && offset < total {
        for (i, pair) in buffer.chunks_exact_mut(4).enumerate() {
            let word = (offset / 4) as u32 + i as u32;
            pair.copy_from_slice(&word.wrapping_mul(2_654_435_761).to_le_bytes());
        }
        let count = CHUNK.min((total - offset) as usize);
        result = fs::write_at(path, offset, &buffer[..count]);
        offset += count as u64;
    }
    match result {
        Ok(()) => {
            let ms = timer::uptime_ms().wrapping_sub(started).max(1) as u64;
            kprintln!("Wrote {} MB ({} KB/s)." | "Zapisano {} MB ({} KB/s).", megabytes, total * 1000 / 1024 / ms);
        }
        Err(error) => {
            // Do not leave half a file behind.
            let _ = fs::remove(path);
            report(path, Err(error));
        }
    }
}

fn disk(args: &str) {
    if args == "grow" {
        match fs::grow() {
            Ok(0) => kprintln!("The file system already fills the drive." | "System plików zajmuje już cały dysk."),
            Ok(added) => kprintln!("File system grown by {} MB." | "System plików powiększony o {} MB.", added / 1024),
            Err(error) => kprintln!("{}", error.text()),
        }
        return;
    }
    match fs::usage() {
        Ok(usage) => {
            label(tr!("File system" | "System plików"));
            kprintln!("KFS, {} MB in 4 KB blocks" | "KFS, {} MB w blokach po 4 KB", usage.total_kb / 1024);
            label(tr!("Kept" | "Miejsce"));
            if fs::in_memory() {
                kcolor!(AMBER, "{}\n", fs::place());
            } else {
                kprintln!("{}", fs::place());
            }
            label(tr!("Free" | "Wolne"));
            kprintln!("{} MB ({} KB)", usage.free_kb / 1024, usage.free_kb);
            if usage.capacity_kb > usage.total_kb {
                label(tr!("Drive" | "Dysk"));
                kprintln!(
                    "{} MB more available; \"disk grow\" adds it" | "jest jeszcze {} MB; \"disk grow\" je dołączy",
                    (usage.capacity_kb - usage.total_kb) / 1024
                );
            }
            if usage.snapshots != 0 {
                label(tr!("Snapshots" | "Migawki"));
                kprintln!("{} (\"snapshot list\" shows them)" | "{} (listę pokazuje \"snapshot list\")", usage.snapshots);
            }
            if usage.frozen {
                label(tr!("State" | "Stan"));
                kcolor!(AMBER, "frozen: changes are not kept after a restart\n" | "zamrożony: zmiany znikną po restarcie\n");
            }
            label(tr!("Generation" | "Pokolenie"));
            kprintln!("{} (changes committed since the disk was made)" | "{} (tyle zmian zapisano od utworzenia dysku)", usage.generation - 1);
        }
        Err(error) => kprintln!("{}", error.text()),
    }
}

// --- programs and threads ----------------------------------------------------

fn list_programs() {
    kprintln!("Built into the kernel (all run in ring 3):" | "Wbudowane w jądro (wszystkie działają w pierścieniu 3):");
    for program in programs::PROGRAMS {
        kprint!("  ");
        kcolor!(AMBER, "{:<10}", program.name);
        kprint!("{:>6} B  ", program.image.len());
        kprintln!("{}", if lang::polish() { program.about_pl } else { program.about });
    }
    if let Ok(entries) = fs::list("/bin") {
        kprintln!("On disk in /bin (these take precedence):" | "Na dysku w /bin (te mają pierwszeństwo):");
        kprint!(" ");
        for entry in entries {
            if let Some(name) = entry.name.strip_suffix(".kxp") {
                kprint!(" {}", name);
            }
        }
        kprintln!();
    }
}

/// Start a program: the first word is its name, the rest is handed to it.
/// Returns false if there is no such program (and `complain` is off).
fn run_program(args: &str, background: bool, complain: bool) -> bool {
    let (name, param) = args.split_once(' ').unwrap_or((args, ""));
    match process::launch(name, param.trim()) {
        Ok(id) if background => kprintln!("Started {} as thread {}." | "Uruchomiono {} jako wątek {}.", name, id),
        Ok(id) => wait_foreground(id),
        Err(process::NO_SUCH_PROGRAM) if !complain => return false,
        Err(reason) => {
            let reason = if reason == process::NO_SUCH_PROGRAM { tr!("no such program" | "nie ma takiego programu") } else { reason };
            kcolor!(RED, "Cannot start {}: " | "Nie można uruchomić {}: ", if name.is_empty() { tr!("(nothing)" | "(niczego)") } else { name });
            kprintln!("{}", reason);
        }
    }
    true
}

/// Sleep until the program ends. Ctrl+C stops it.
fn wait_foreground(id: u32) {
    loop {
        let finished = sched::wait_until(|| {
            if !sched::alive(id) {
                return Some(true);
            }
            match input::try_pop() {
                Some(CTRL_C) => Some(false),
                _ => None,
            }
        });
        if finished {
            break;
        }
        if sched::kill(id).is_ok() {
            kcolor!(DIM, "[kernel] ");
            kprintln!("thread {} stopped by Ctrl+C" | "wątek {} zatrzymany przez Ctrl+C", id);
        }
    }
}

fn threads() {
    kcolor!(CYAN, "  {:>3}  {:<12} {:<7} {:<9} {:>9}\n", "ID", tr!("NAME" | "NAZWA"), tr!("RING" | "TRYB"), tr!("STATE" | "STAN"), tr!("CPU TIME" | "CZAS CPU"));
    sched::list(|t| {
        let ms = t.cpu_ticks * (1000 / timer::HZ);
        kprintln!(
            "  {:>3}  {:<12} {:<7} {:<9} {:>5}.{:02} s",
            t.id,
            t.name.as_str(),
            if t.user { tr!("user" | "użytk.") } else { tr!("kernel" | "jądro") },
            t.state.name(),
            ms / 1000,
            ms % 1000 / 10
        );
    });
}

fn kill(args: &str) {
    let Ok(id) = args.parse::<u32>() else {
        kprintln!("Usage: kill <thread id>     (see \"threads\")" | "Użycie: kill <numer wątku>     (patrz \"threads\")");
        return;
    };
    match sched::kill(id) {
        Ok(()) => kprintln!("Thread {} stopped." | "Wątek {} zatrzymany.", id),
        Err(reason) => kprintln!("Cannot stop thread {}: {}." | "Nie można zatrzymać wątku {}: {}.", id, reason),
    }
}

// --- self-test ---------------------------------------------------------------

static TEST_COUNTER: AtomicU32 = AtomicU32::new(0);

fn counting_thread(rounds: usize) {
    for _ in 0..rounds {
        TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
        sched::yield_now();
    }
}

/// Run a program and wait for it to end, with no keyboard handling.
fn run_and_wait(name: &str) -> bool {
    let Some(program) = programs::find(name) else {
        return false;
    };
    match process::spawn(program.name, program.image, "") {
        Ok(id) => {
            sched::wait_until(|| (!sched::alive(id)).then_some(()));
            sched::collect();
            true
        }
        Err(_) => false,
    }
}

/// Quick check of the kernel's basic mechanisms.
fn self_test() {
    let mut passed = 0;
    let mut total = 0;
    let mut check = |name: &str, ok: bool| {
        total += 1;
        kprint!("  [ ");
        if ok {
            passed += 1;
            kcolor!(GREEN, "ok");
        } else {
            kcolor!(RED, "!!");
        }
        kprintln!(" ]  {}", name);
    };

    // Heap: allocate, use, free without a leak.
    let before = heap::stats().used;
    let heap_ok = {
        let numbers: Vec<u32> = (0..1000).collect();
        let mut text = String::new();
        for i in 0..50 {
            let _ = write!(text, "{} ", i);
        }
        let boxed: Vec<Vec<u8>> = (1..40).map(|n| alloc::vec![n as u8; n * 13]).collect();
        numbers.iter().sum::<u32>() == 499_500
            && text.ends_with("49 ")
            && boxed.iter().all(|v| v.iter().all(|&b| b as usize == v.len() / 13))
            && heap::stats().used > before
    };
    check("heap: allocate and read back", heap_ok);
    check("heap: free without a leak", heap::stats().used == before);

    // Frames: three distinct ones above 1 MB, write and read, give back.
    sched::collect();
    let free_before = memory::stats().free_frames;
    let frames = [memory::alloc_frame(), memory::alloc_frame(), memory::alloc_frame()];
    let frames_ok = match frames {
        [Some(a), Some(b), Some(c)] => {
            let distinct = a != b && b != c && a != c;
            let mut rw = true;
            for (i, addr) in [a, b, c].into_iter().enumerate() {
                let ptr = addr as *mut u32;
                let pattern = 0xA5A5_0000 | i as u32;
                unsafe {
                    ptr.write_volatile(pattern);
                    rw &= ptr.read_volatile() == pattern;
                }
            }
            distinct && rw && a >= 0x10_0000 && memory::stats().free_frames == free_before - 3
        }
        _ => false,
    };
    for frame in frames.into_iter().flatten() {
        memory::free_frame(frame);
    }
    check("memory: allocate frames", frames_ok);
    check("memory: return frames", memory::stats().free_frames == free_before);

    // Clock: about five ticks should pass in 50 ms.
    let t0 = timer::ticks();
    timer::sleep_ms(50);
    let elapsed = timer::ticks().wrapping_sub(t0);
    check("clock: interrupt every 10 ms", (4..=7).contains(&elapsed));
    check("interrupts enabled", util::interrupts_enabled());

    // Cryptography against published answers.
    use crate::crypto::{random, selftest};
    check("crypto: SHA-256, SHA-384, SHA-512, HMAC", selftest::hashes());
    check("crypto: ChaCha20-Poly1305", selftest::cipher());
    check("crypto: X25519 key agreement", selftest::key_agreement());
    check("crypto: PBKDF2 password stretching", selftest::password_keys());
    check("crypto: ECDSA P-256 and P-384 signatures", selftest::signatures());
    check("crypto: RSA signatures, 2048 to 4096 bits", selftest::rsa_signatures());
    let (mut a, mut b) = ([0u8; 32], [0u8; 32]);
    random::fill(&mut a);
    random::fill(&mut b);
    check("crypto: random numbers differ", a != b && a != [0; 32] && random::events_seen() > 100);

    // Paging: the null page and the stack guard must not be mapped, and a
    // page mapped by hand must show the frame behind it.
    let dir = paging::kernel_dir();
    let (guard, _) = boot::boot_stack();
    check(
        "paging: null page and stack guard unmapped",
        paging::translate(dir, 0).is_none() && paging::translate(dir, guard).is_none(),
    );
    let paging_ok = memory::alloc_zeroed_frame().is_some_and(|frame| {
        const PROBE: u32 = 0xF43F_F000; // top of the device window, unused
        let mapped = paging::map(dir, PROBE, frame, paging::WRITABLE);
        let seen = mapped && unsafe {
            (PROBE as *mut u32).write_volatile(0xC0FF_EE00);
            (frame as *const u32).read_volatile() == 0xC0FF_EE00
        };
        let unmapped = paging::unmap(dir, PROBE) == Some(frame);
        memory::free_frame(frame);
        seen && unmapped && paging::translate(dir, PROBE).is_none()
    });
    check("paging: map, access, unmap", paging_ok);

    check("usb: reading a device's description", crate::usb::parser_works());
    check("usb: packing network frames", crate::usb::net::packing_works());

    // Threads: three of them count concurrently.
    TEST_COUNTER.store(0, Ordering::Relaxed);
    let workers = [(); 3].map(|_| sched::spawn_kernel("worker", counting_thread, 500));
    sched::wait_until(|| workers.iter().flatten().all(|&id| !sched::alive(id)).then_some(()));
    check(
        "threads: three workers ran to completion",
        workers.iter().all(Option::is_some) && TEST_COUNTER.load(Ordering::Relaxed) == 1500,
    );

    // User programs: a well-behaved one, then one that attacks the kernel.
    let user_ok = run_and_wait("hello");
    check("ring 3: program ran and exited", user_ok);
    let survived = run_and_wait("poke");
    check("ring 3: kernel survived a hostile program", survived);
    sched::collect();
    check("ring 3: all program memory returned", memory::stats().free_frames == free_before);

    // Disk: a file survives a round trip, and deleting it gives the space
    // back.
    if let Ok(before) = fs::usage() {
        const PATH: &str = "/selftest.tmp";
        let data: Vec<u8> = (0..10_000u32).map(|i| (i * 7 + i / 251) as u8).collect();
        let stored = fs::write(PATH, &data).is_ok();
        let same = fs::read(PATH).is_ok_and(|back| back == data);
        check("disk: write a file and read it back", stored && same);
        let removed = fs::remove(PATH).is_ok() && fs::read(PATH) == Err(fs::Error::NotFound);
        let space_back = fs::usage().is_ok_and(|after| after.free_kb == before.free_kb);
        check("disk: delete it and get the space back", removed && space_back);

        // A file too big for direct pointers, written in pieces out of
        // order, with a gap that was never written.
        const SIZE: u64 = 3 * 1024 * 1024;
        let pattern = |offset: u64| (offset / 4096 * 31 + offset % 251) as u8;
        let mut piece = alloc::vec![0u8; 128 * 1024];
        let mut written = true;
        for start in [2_500_000u64, 0, 1_000_000, SIZE - piece.len() as u64] {
            for (i, byte) in piece.iter_mut().enumerate() {
                *byte = pattern(start + i as u64);
            }
            written &= fs::write_at(PATH, start, &piece).is_ok();
        }
        let mut large_ok = written && fs::size(PATH) == Ok(SIZE);
        for (start, filled) in [(0u64, true), (1_000_000, true), (2_500_000, true), (500_000, false), (SIZE - 1000, true)] {
            let count = fs::read_at(PATH, start, &mut piece[..1000]).unwrap_or(0);
            large_ok &= count == 1000;
            large_ok &= piece[..1000].iter().enumerate().all(|(i, &byte)| {
                byte == if filled { pattern(start + i as u64) } else { 0 }
            });
        }
        // Overwrite a few bytes in the middle; the neighbours must stay.
        large_ok &= fs::write_at(PATH, 1_000_010, b"KairOS").is_ok();
        large_ok &= fs::read_at(PATH, 1_000_008, &mut piece[..10]) == Ok(10);
        large_ok &= piece[2..8] == *b"KairOS" && piece[0] == pattern(1_000_008) && piece[9] == pattern(1_000_017);
        check("disk: large file in pieces, with a gap", large_ok);
        let cleaned = fs::remove(PATH).is_ok() && fs::usage().is_ok_and(|after| after.free_kb == before.free_kb);
        check("disk: large file deleted, space back", cleaned);
    }

    // Desktop: a program opens a window, is stopped, and its window memory
    // comes back.
    if wm::running() {
        let window_ok = programs::find("clock")
            .and_then(|p| process::spawn(p.name, p.image, "").ok())
            .is_some_and(|id| {
                timer::sleep_ms(400);
                let had_window = memory::stats().free_frames < free_before;
                let killed = sched::kill(id).is_ok();
                timer::sleep_ms(200);
                sched::collect();
                had_window && killed
            });
        check("desktop: program opened a window", window_ok);
        check("desktop: window memory returned", memory::stats().free_frames == free_before);
    }

    kprintln!("Result: {}/{}" | "Wynik: {}/{}", passed, total);
}

/// Wash cycle. No water involved.
fn frania() {
    const SPINNER: [char; 4] = ['|', '/', '-', '\\'];
    let stages: &[(&str, u32, u32)] =
        &[(tr!("Prewash" | "Pranie wst."), 10, 90), (tr!("Main wash" | "Pranie"), 14, 70), (tr!("Rinse" | "Płukanie"), 10, 70), (tr!("Spin" | "Wirowanie"), 28, 25)];
    for (name, turns, delay) in stages {
        kprint!("  {:<12}", name);
        for i in 0..*turns {
            kcolor!(AMBER, "{}", SPINNER[(i % 4) as usize]);
            timer::sleep_ms(*delay);
            kprint!("\x08");
        }
        kcolor!(GREEN, "done\n" | "gotowe\n");
    }
    kprintln!("  Finished. The floor is dry." | "  Koniec. Podłoga sucha.");
}

#[inline(never)]
#[allow(unconditional_recursion)]
fn recurse(depth: u32) -> u32 {
    let filler = [depth; 64];
    core::hint::black_box(&filler);
    recurse(depth + 1) + filler[0]
}

fn panic_command(args: &str) {
    match args {
        "rust" => panic!("panic requested by the user"),
        "stack" => {
            recurse(0);
        }
        "null" => unsafe {
            core::ptr::null::<u32>().read_volatile();
        },
        // UD2 exists precisely to raise an invalid opcode exception.
        _ => unsafe { asm!("ud2", options(noreturn)) },
    }
}

fn reboot() -> ! {
    kprintln!("Rebooting..." | "Ponowne uruchamianie...");
    timer::sleep_ms(200);
    power::reboot()
}
