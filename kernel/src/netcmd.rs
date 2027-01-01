//! Shell commands for the network: net, ping, resolve, fetch, post, pci.

use crate::console::{AMBER, CYAN, DIM, GREEN, RED};
use crate::net::{self, dhcp, http, Ip};
use crate::{audio, fs, kcolor, kprint, kprintln, pci, timer};
use alloc::vec::Vec;

fn label(name: &str) {
    kcolor!(CYAN, "  {:<14}", name);
}

fn fail(what: &str, reason: &str) {
    kcolor!(RED, "{}: ", what);
    kprintln!("{}", reason);
}

pub fn pci_list() {
    let devices = pci::devices();
    if devices.is_empty() {
        kprintln!("No PCI bus found." | "Nie znaleziono szyny PCI.");
        return;
    }
    kprintln!("  bus:slot.fn  vendor:device  irq  kind" | "  szyna:gn.fn  prod.:urząd.   irq  rodzaj");
    for d in &devices {
        kprint!("  {:02x}:{:02x}.{}      {:04x}:{:04x}     ", d.bus, d.slot, d.function, d.vendor, d.device);
        match d.irq {
            1..=15 => kprint!("{:>3}  ", d.irq),
            _ => kprint!("  -  "),
        }
        kprintln!("{}", pci::class_name(d));
    }
}

fn status() {
    let Some(status) = net::status() else {
        kprintln!("No supported network card found (Intel e1000 and Realtek RTL8139 are)." | "Nie ma obsługiwanej karty sieciowej (są nimi Intel e1000 i Realtek RTL8139).");
        return;
    };
    let m = status.mac;
    label(tr!("Card" | "Karta"));
    kprintln!("{}", status.card);
    label(tr!("Address" | "Adres"));
    kprintln!("{:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}", m[0], m[1], m[2], m[3], m[4], m[5]);
    if net::offline() {
        label(tr!("State" | "Stan"));
        kcolor!(AMBER, "switched off (\"net on\" switches it back on)\n" | "wyłączona (włącza ją \"net on\")\n");
    }
    label(tr!("Link" | "Łącze"));
    if status.link {
        kcolor!(GREEN, "up" | "działa");
        kprintln!(", {} Mb/s", status.speed);
    } else {
        kcolor!(RED, "down\n" | "brak\n");
    }
    match status.config {
        Some(config) => {
            label(tr!("IP address" | "Adres IP"));
            kprint!("{}", config.ip);
            kcolor!(DIM, "  ({})\n", dhcp::describe());
            label(tr!("Netmask" | "Maska"));
            kprintln!("{}", config.mask);
            label(tr!("Gateway" | "Brama"));
            kprintln!("{}", config.gateway);
            label(tr!("Name server" | "Serwer nazw"));
            kprintln!("{}", config.dns);
            if config.lease != 0 {
                label(tr!("Lease" | "Dzierżawa"));
                kprintln!("{} s", config.lease);
            }
        }
        None => {
            label(tr!("IP address" | "Adres IP"));
            kcolor!(AMBER, "none yet" | "jeszcze brak");
            kcolor!(DIM, "  ({})\n", dhcp::describe());
        }
    }
    let c = status.counters;
    label(tr!("Received" | "Odebrano"));
    kprintln!("{} frames, {} KB" | "ramki: {}, {} KB", c.rx_frames, c.rx_bytes / 1024);
    label(tr!("Sent" | "Wysłano"));
    kprintln!("{} frames, {} KB" | "ramki: {}, {} KB", c.tx_frames, c.tx_bytes / 1024);
    if c.dropped != 0 {
        label(tr!("Dropped" | "Odrzucono"));
        kprintln!("{} damaged or fragmented packets" | "pakiety uszkodzone lub podzielone: {}", c.dropped);
    }
    let mut first = true;
    net::arp_table(|ip, mac| {
        label(if first { tr!("Neighbours" | "Sąsiedzi") } else { "" });
        first = false;
        kprintln!(
            "{:<15} {:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}",
            ip, mac[0], mac[1], mac[2], mac[3], mac[4], mac[5]
        );
    });
}

pub fn net_command(args: &str) {
    let mut words = args.split_whitespace();
    match words.next() {
        None => status(),
        Some("dhcp") => {
            dhcp::set_manual(false);
            net::set_config(None);
            kprintln!("Asking the network for an address." | "Pytam sieć o adres.");
        }
        Some("static") => {
            let mut next = || words.next().and_then(Ip::parse);
            let (Some(ip), Some(mask), Some(gateway), Some(dns)) = (next(), next(), next(), next()) else {
                kprintln!("Usage: net static <address> <netmask> <gateway> <name server>" | "Użycie: net static <adres> <maska> <brama> <serwer nazw>");
                return;
            };
            dhcp::set_manual(true);
            net::set_config(Some(net::Config { ip, mask, gateway, dns, lease: 0 }));
            kprintln!("Address set to {}." | "Ustawiono adres {}.", ip);
        }
        Some("dns") => match words.next().and_then(Ip::parse) {
            Some(dns) => match net::set_dns(dns) {
                Ok(()) => kprintln!("Name server set to {}." | "Ustawiono serwer nazw {}.", dns),
                Err(error) => fail("net", error.text()),
            },
            None => kprintln!("Usage: net dns <address>" | "Użycie: net dns <adres>"),
        },
        Some("log") => crate::tools::net_log(),
        Some("off") => {
            net::set_offline(true);
            kprintln!("The network is off: nothing is sent, and whatever arrives is discarded." | "Sieć wyłączona: nic nie wychodzi, a to, co przychodzi, jest odrzucane.");
        }
        Some("on") => {
            net::set_offline(false);
            kprintln!("The network is on." | "Sieć włączona.");
        }
        Some("loss") => {
            let one_in = words.next().and_then(|n| n.parse().ok()).unwrap_or(0);
            net::set_loss(one_in);
            match one_in {
                0 => kprintln!("No frames are dropped on purpose." | "Żadne ramki nie są gubione celowo."),
                n => kprintln!("Test mode: one frame in {} is dropped in each direction." | "Tryb próbny: w każdą stronę ginie jedna ramka na {}.", n),
            }
        }
        Some(_) => kprintln!("Usage: net [dhcp | static <address> <netmask> <gateway> <name server> | dns <address>]" | "Użycie: net [dhcp | static <adres> <maska> <brama> <serwer nazw> | dns <adres>]"),
    }
}

pub fn resolve(args: &str) {
    if args.is_empty() {
        kprintln!("Usage: resolve <host name>" | "Użycie: resolve <nazwa>");
        return;
    }
    match net::resolve(args) {
        Ok(ip) => kprintln!("{} is {}" | "{} to {}", args, ip),
        Err(error) => fail(args, error.text()),
    }
}

pub fn ping(args: &str) {
    let mut words = args.split_whitespace();
    let Some(host) = words.next() else {
        kprintln!("Usage: ping <host> [count]" | "Użycie: ping <komputer> [ile razy]");
        return;
    };
    let count = words.next().and_then(|n| n.parse::<u16>().ok()).unwrap_or(4).clamp(1, 100);
    let ip = match net::resolve(host) {
        Ok(ip) => ip,
        Err(error) => return fail(host, error.text()),
    };
    kprintln!("Pinging {} ({}):" | "Pytam {} ({}):", host, ip);
    let mut answered = 0;
    for sequence in 1..=count {
        match net::ping(ip, sequence, 2000) {
            Ok(ms) => {
                answered += 1;
                if ms == 0 {
                    kprintln!("  reply {}: under 10 ms" | "  odpowiedź {}: poniżej 10 ms", sequence);
                } else {
                    kprintln!("  reply {}: {} ms" | "  odpowiedź {}: {} ms", sequence, ms);
                }
            }
            Err(net::Error::Timeout) => kprintln!("  reply {}: none" | "  odpowiedź {}: brak", sequence),
            Err(error) => return fail(host, error.text()),
        }
        if sequence != count {
            timer::sleep_ms(500);
        }
    }
    kprintln!("{} of {} answered." | "Odpowiedzi: {} z {}.", answered, count);
}

/// fetch <url>          print the document
/// fetch <url> <file>   save it
pub fn fetch(args: &str) {
    let mut words = args.split_whitespace();
    let Some(url) = words.next() else {
        kprintln!("Usage: fetch <http://host/path> [file]" | "Użycie: fetch <http://komputer/ścieżka> [plik]");
        return;
    };
    let started = timer::uptime_ms();
    let result = match words.next() {
        None => {
            // To the screen: text only, and not without end.
            const LIMIT: usize = 4096;
            let mut shown = 0;
            let mut last = b'\n';
            let result = http::get(url, |data| {
                let take = data.len().min(LIMIT - shown);
                last = data[..take].last().copied().unwrap_or(last);
                for &byte in &data[..take] {
                    match byte {
                        b'\n' | b'\t' | 0x20..=0x7E => kprint!("{}", byte as char),
                        b'\r' => {}
                        _ => kprint!("?"),
                    }
                }
                shown += take;
                true
            });
            if last != b'\n' {
                kprintln!();
            }
            if shown == LIMIT {
                kcolor!(DIM, "(first {} bytes shown; give a file name to save all of it)\n" | "(pokazano początek, bajtów: {}; podaj nazwę pliku, by zapisać całość)\n", LIMIT);
            }
            result
        }
        Some(path) => {
            // File writes are whole commits, so gather large pieces first.
            const PIECE: usize = 256 * 1024;
            let mut pending: Vec<u8> = Vec::with_capacity(PIECE);
            let mut offset = 0u64;
            let mut disk: Result<(), fs::Error> = fs::write(path, &[]);
            let result = http::get(url, |data| {
                if disk.is_err() {
                    return false;
                }
                pending.extend_from_slice(data);
                if pending.len() >= PIECE - 2048 {
                    disk = fs::write_at(path, offset, &pending);
                    offset += pending.len() as u64;
                    pending.clear();
                }
                disk.is_ok()
            });
            if disk.is_ok() && !pending.is_empty() {
                disk = fs::write_at(path, offset, &pending);
            }
            if let Err(error) = disk {
                let _ = fs::remove(path);
                return fail(path, error.text());
            }
            if result.is_err() {
                let _ = fs::remove(path);
            }
            result
        }
    };
    match result {
        Ok(response) => {
            let ms = timer::uptime_ms().wrapping_sub(started).max(1) as u64;
            kcolor!(DIM, "HTTP {} from {}{}: {} bytes in {}.{} s ({} KB/s)\n" | "HTTP {} z {}{}: bajtów: {} w {}.{} s ({} KB/s)\n",
                response.status, response.server, if response.encrypted { tr!(" (encrypted)" | " (szyfrowane)") } else { "" }, response.length,
                ms / 1000, ms % 1000 / 100, response.length * 1000 / 1024 / ms);
        }
        Err(error) => fail(url, error.text()),
    }
}

/// post <url> <file>   send a file, print the reply
pub fn post(args: &str) {
    let mut words = args.split_whitespace();
    let (Some(url), Some(path)) = (words.next(), words.next()) else {
        kprintln!("Usage: post <http://host/path> <file>" | "Użycie: post <http://komputer/ścieżka> <plik>");
        return;
    };
    let length = match fs::size(path) {
        Ok(length) => length,
        Err(error) => return fail(path, error.text()),
    };
    let started = timer::uptime_ms();
    let mut offset = 0u64;
    let mut next = |buffer: &mut [u8]| {
        let count = fs::read_at(path, offset, buffer).unwrap_or(0);
        offset += count as u64;
        count
    };
    let mut shown = 0;
    let mut last = b'\n';
    let upload = http::Upload { length, next: &mut next };
    let result = http::request(http::Request { url, headers: &[], upload: Some(upload) }, |data| {
        for &byte in data.iter().take(1024 - shown) {
            last = byte;
            match byte {
                b'\n' | b'\t' | 0x20..=0x7E => kprint!("{}", byte as char),
                _ => {}
            }
        }
        shown = (shown + data.len()).min(1024);
        true
    });
    if last != b'\n' {
        kprintln!();
    }
    match result {
        Ok(response) => {
            let ms = timer::uptime_ms().wrapping_sub(started).max(1) as u64;
            kcolor!(DIM, "HTTP {} from {}{}: sent {} bytes in {}.{} s ({} KB/s)\n" | "HTTP {} z {}{}: wysłano bajtów: {} w {}.{} s ({} KB/s)\n",
                response.status, response.server, if response.encrypted { tr!(" (encrypted)" | " (szyfrowane)") } else { "" }, length, ms / 1000, ms % 1000 / 100, length * 1000 / 1024 / ms);
        }
        Err(error) => fail(url, error.text()),
    }
}

/// trust: the certificate authorities in /etc/trust.
pub fn trust() {
    use crate::tls::{trust, x509};
    let now = trust::now();
    let (mut usable, mut total) = (0, 0);
    let files = trust::load();
    for raw in trust::certificates(&files) {
        total += 1;
        match x509::Certificate::parse(raw) {
            Ok(certificate) => {
                let kind = certificate.key.map_or(tr!("other" | "inny"), |key| key.describe());
                let until = certificate.not_after / 1_000_000;
                kprint!("  {:<8} until {:04}-{:02}-{:02}  " | "  {:<8} do {:04}-{:02}-{:02}  ", kind, until / 10000, until / 100 % 100, until % 100);
                if certificate.key.is_none() {
                    kcolor!(RED, "{} (key type not supported)\n" | "{} (nieobsługiwany rodzaj klucza)\n", certificate.name());
                } else if now > certificate.not_after || now < certificate.not_before {
                    kcolor!(RED, "{} (not valid today)\n" | "{} (dziś nieważny)\n", certificate.name());
                } else {
                    usable += 1;
                    kprintln!("{}", certificate.name());
                }
            }
            Err(_) => kcolor!(RED, "  a file that is not a readable certificate\n" | "  plik, który nie jest czytelnym certyfikatem\n"),
        }
    }
    kprintln!("{} of {} certificates in {} are usable." | "Certyfikaty nadające się do użycia: {} z {} w {}.", usable, total, trust::DIRECTORY);
}

// --- sound -------------------------------------------------------------------------

pub fn sound(args: &str) {
    if args.trim() == "nodes" {
        // The codec's own description of itself, for supporting new chips.
        kprintln!("  codec node  type       capabilities  pin caps  config    inputs");
        for w in audio::widgets() {
            let kind = match w.capabilities >> 20 & 0xF {
                0 => "output",
                1 => "input",
                2 => "mixer",
                3 => "selector",
                4 => "pin",
                5 => "power",
                6 => "volume",
                7 => "beep",
                _ => "vendor",
            };
            kprint!("  {:>5} {:>4}  {:<9}  {:08x}      {:08x}  {:08x} ", w.codec, w.node, kind, w.capabilities, w.pin_capabilities, w.config);
            for input in &w.inputs {
                kprint!(" {}", input);
            }
            kprintln!();
        }
        return;
    }
    if let Some(rest) = args.trim().strip_prefix("raw ") {
        // sound raw <codec> <node> <verb> <payload>, all hexadecimal.
        let mut numbers = rest.split_whitespace().map(|w| u32::from_str_radix(w, 16).ok());
        let mut next = || numbers.next().flatten();
        let (Some(codec), Some(node), Some(verb), Some(payload)) = (next(), next(), next(), next()) else {
            kprintln!("Usage: sound raw <codec> <node> <verb> <payload>   (hexadecimal)" | "Użycie: sound raw <kodek> <węzeł> <polecenie> <dane>   (szesnastkowo)");
            return;
        };
        match audio::raw(codec as u8, node as u8, verb, payload) {
            Some(answer) => kprintln!("{:08x}", answer),
            None => kprintln!("no answer" | "brak odpowiedzi"),
        }
        return;
    }
    let Some(status) = audio::status() else {
        kprintln!("No sound card found (Intel HD Audio is the one supported)." | "Nie ma karty dźwiękowej (obsługiwana jest Intel HD Audio).");
        return;
    };
    label(tr!("Card" | "Karta"));
    kprintln!("Intel HD Audio");
    label(tr!("Codec" | "Kodek"));
    kprintln!("{:04x}:{:04x}", status.codec >> 16, status.codec & 0xFFFF);
    label(tr!("Volume" | "Głośność"));
    kprintln!("{}%", status.volume);
    if status.outputs.is_empty() {
        label(tr!("Outputs" | "Wyjścia"));
        kcolor!(RED, "none this driver can switch on\n" | "żadne, które ten sterownik umie włączyć\n");
    }
    for (index, output) in status.outputs.iter().enumerate() {
        label(if index == 0 { tr!("Outputs" | "Wyjścia") } else { "" });
        let kind = match output.kind {
            0 => tr!("line out" | "wyjście liniowe"),
            1 => tr!("speaker" | "głośnik"),
            _ => tr!("headphones" | "słuchawki"),
        };
        kprintln!("{} (pin {}, converter {})" | "{} (gniazdo {}, przetwornik {})", kind, output.pin, output.dac);
    }
}

pub fn volume(args: &str) {
    match args.trim().parse::<u32>() {
        Ok(percent) if percent <= 100 => {
            audio::set_volume(percent);
            kprintln!("Volume set to {}%." | "Głośność: {}%.", percent);
        }
        _ => kprintln!("Usage: volume <0-100>" | "Użycie: volume <0-100>"),
    }
}

/// beep [frequency in Hz] [length in ms]
pub fn beep(args: &str) {
    let mut words = args.split_whitespace();
    let frequency = words.next().and_then(|w| w.parse::<u32>().ok()).unwrap_or(880).clamp(50, 12000);
    let length = words.next().and_then(|w| w.parse::<u32>().ok()).unwrap_or(300).clamp(20, 10000);
    const RATE: u32 = 48000;
    let total = RATE / 1000 * length;
    let step = ((frequency as u64) << 32) / RATE as u64;
    let (mut phase, mut done) = (0u64, 0u32);
    let result = audio::play(RATE, |out| {
        let mut written = 0;
        for frame in out.chunks_exact_mut(2) {
            if done == total {
                break;
            }
            // A sine made of two parabolas: close enough for the ear.
            let turn = (phase >> 16) as u32 & 0xFFFF;
            let half = (turn & 0x7FFF) as i32;
            let mut value = (half * (32767 - half)) >> 13;
            if turn >= 0x8000 {
                value = -value;
            }
            // Fade in and out over 5 ms so the tone does not click.
            let edge = done.min(total - done).min(240) as i32;
            let sample = (value * edge / 240) as i16;
            frame[0] = sample;
            frame[1] = sample;
            phase = phase.wrapping_add(step);
            done += 1;
            written += 2;
        }
        written
    });
    if let Err(error) = result {
        fail("beep", error.text());
    }
}

/// play <file.wav>
pub fn play(args: &str) {
    let path = args.trim();
    if path.is_empty() {
        kprintln!("Usage: play <file.wav>" | "Użycie: play <plik.wav>");
        return;
    }
    let mut head = [0u8; 4096];
    let got = match fs::read_at(path, 0, &mut head) {
        Ok(got) => got,
        Err(error) => return fail(path, error.text()),
    };
    let head = &head[..got];
    if head.len() < 12 || &head[..4] != b"RIFF" || &head[8..12] != b"WAVE" {
        return fail(path, audio::Error::BadFile.text());
    }
    // Walk the chunks for the format and the start of the samples.
    let (mut at, mut format, mut data) = (12, None, None);
    while at + 8 <= head.len() {
        let size = u32::from_le_bytes(head[at + 4..at + 8].try_into().unwrap()) as usize;
        match &head[at..at + 4] {
            b"fmt " if at + 24 <= head.len() => {
                let word = |o: usize| u16::from_le_bytes([head[at + o], head[at + o + 1]]);
                let rate = u32::from_le_bytes(head[at + 12..at + 16].try_into().unwrap());
                format = Some((word(8), word(10), rate, word(22)));
            }
            b"data" => {
                data = Some((at as u64 + 8, size as u64));
                break;
            }
            _ => {}
        }
        at += 8 + size + (size & 1);
    }
    let (Some((kind, channels, rate, bits)), Some((start, length))) = (format, data) else {
        return fail(path, audio::Error::BadFile.text());
    };
    if kind != 1 || bits != 16 || !(1..=2).contains(&channels) {
        return fail(path, audio::Error::UnsupportedFormat.text());
    }
    let length = length.min(fs::size(path).unwrap_or(0).saturating_sub(start)) & !1;
    let seconds = length / (rate as u64 * channels as u64 * 2).max(1);
    kprintln!("Playing {}: {} Hz, {}, {}:{:02}" | "Odtwarzam {}: {} Hz, {}, {}:{:02}", path, rate, if channels == 2 { "stereo" } else { "mono" }, seconds / 60, seconds % 60);

    let mut bytes = alloc::vec![0u8; 16 * 1024];
    let (mut offset, mut have, mut used) = (0u64, 0usize, 0usize);
    let result = audio::play(rate, |out| {
        let mut written = 0;
        while written < out.len() {
            if used == have {
                let want = bytes.len().min((length - offset) as usize);
                if want == 0 {
                    break;
                }
                have = fs::read_at(path, start + offset, &mut bytes[..want]).unwrap_or(0) & !1;
                used = 0;
                offset += have as u64;
                if have == 0 {
                    break;
                }
            }
            let sample = i16::from_le_bytes([bytes[used], bytes[used + 1]]);
            used += 2;
            out[written] = sample;
            written += 1;
            if channels == 1 {
                out[written] = sample; // out always holds an even number of slots
                written += 1;
            }
        }
        written
    });
    if let Err(error) = result {
        fail(path, error.text());
    }
}

/// "usb": what is plugged in. "usb net <protocol>": talk to a network
/// adapter another way.
pub fn usb(args: &str) {
    use crate::usb;
    let mut words = args.split_whitespace();
    if let Some("net") = words.next() {
        if usb::net::prefer(words.next().unwrap_or("")) {
            usb::request_network_restart();
            kprintln!("The network adapter is being started again." | "Karta sieciowa jest uruchamiana ponownie.");
        } else {
            kprintln!("Usage: usb net auto | ncm | ecm | rndis" | "Użycie: usb net auto | ncm | ecm | rndis");
        }
        return;
    }
    let mut any = false;
    usb::controllers(|number, vendor, device, ports, dead| {
        any = true;
        let state = if dead { tr!(" - stopped answering" | " - przestał odpowiadać") } else { "" };
        kprintln!("Controller {}: {:04x}:{:04x}, {} ports{}" | "Kontroler {}: {:04x}:{:04x}, porty: {}{}", number, vendor, device, ports, state);
    });
    if !any {
        kprintln!("No USB controller of a supported kind (xHCI)." | "Nie ma kontrolera USB obsługiwanego rodzaju (xHCI).");
        return;
    }
    usb::list(|controller, port, speed, (vendor, product), class, name, driver| {
        kcolor!(CYAN, "  {}:{:<8}", controller, port);
        kprintln!("{:<9} {:04x}:{:04x}  {:<18} {:<16} {}", speed, vendor, product, class, driver, name);
    });
}
