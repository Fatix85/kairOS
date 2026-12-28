//! Shell commands that look after the user's data: snapshots, freezing,
//! checking the disk, hashing, finding duplicates, sealing files with a
//! passphrase, the password vault, and approving programs.

use crate::console::{self, AMBER, CYAN, DIM, GREEN, RED};
use crate::crypto::seal::{self, Sealer};
use crate::crypto::sha2::{Hash, Sha256};
use crate::crypto::{equal, random};
use crate::input::{self, BACKSPACE, CTRL_C, ENTER};
use crate::tls::trust;
use crate::{fs, kcolor, kprint, kprintln, net, timer};
use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

fn fail(what: &str, reason: &str) {
    kcolor!(RED, "{}: ", what);
    kprintln!("{}", reason);
}

/// Ask for a line without showing it. None if the user pressed Ctrl+C.
pub fn read_secret(prompt: &str) -> Option<String> {
    kprint!("{}", prompt);
    console::cursor(true);
    let mut line = String::new();
    let result = loop {
        match input::read_key() {
            ENTER => break Some(line),
            CTRL_C => break None,
            BACKSPACE => {
                if line.pop().is_some() {
                    kprint!("\x08 \x08");
                }
            }
            key => {
                if let Some(c) = char::from_u32(key).filter(|c| !c.is_control()) {
                    if line.len() < 200 {
                        line.push(c);
                        kprint!("*");
                    }
                }
            }
        }
    };
    console::cursor(false);
    kprintln!();
    result
}

/// Ask for a new passphrase twice.
fn new_passphrase() -> Option<String> {
    let first = read_secret("Passphrase: ")?;
    if first.chars().count() < 8 {
        kprintln!("A passphrase needs at least 8 characters.");
        return None;
    }
    let second = read_secret("Once more:  ")?;
    if !equal(first.as_bytes(), second.as_bytes()) {
        kprintln!("The two do not match.");
        return None;
    }
    Some(first)
}

// --- snapshots -------------------------------------------------------------------

fn stamp(time: u64) -> String {
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}",
        time / 10_000_000_000,
        time / 100_000_000 % 100,
        time / 1_000_000 % 100,
        time / 10_000 % 100,
        time / 100 % 100
    )
}

/// snapshot [name] | snapshot list | snapshot restore <n> | snapshot drop <n>
pub fn snapshot(args: &str) {
    let mut words = args.split_whitespace();
    let first = words.next();
    let number = |word: Option<&str>| word.and_then(|w| w.parse::<u32>().ok());
    match first {
        Some("list") => match fs::snapshots() {
            Ok(list) if list.is_empty() => kprintln!("No snapshots. \"snapshot\" takes one."),
            Ok(list) => {
                kprintln!("  number  taken             name      look inside");
                for s in list {
                    kprintln!("  {:>6}  {}  {:<8}  /{}/{}", s.id, stamp(s.time), s.label, fs::SNAPSHOT_DIR, s.id);
                }
            }
            Err(error) => fail("snapshot", error.text()),
        },
        Some("drop") => match number(words.next()) {
            Some(id) => match fs::snapshot_drop(id) {
                Ok(()) => kprintln!("Snapshot {} dropped.", id),
                Err(error) => fail("snapshot", error.text()),
            },
            None => kprintln!("Usage: snapshot drop <number>"),
        },
        Some("restore") => match number(words.next()) {
            Some(id) => {
                // The state being left is kept too, so a restore can be undone.
                let saved = fs::snapshot_create("before", trust::now());
                match fs::snapshot_restore(id) {
                    Ok(()) => {
                        kprintln!("The disk is back at snapshot {}.", id);
                        match saved {
                            Ok(before) => kprintln!("What it held a moment ago is kept as snapshot {}.", before),
                            Err(error) => kcolor!(AMBER, "The previous state could not be kept: {}.\n", error.text()),
                        }
                    }
                    Err(error) => {
                        if let Ok(before) = saved {
                            let _ = fs::snapshot_drop(before);
                        }
                        fail("snapshot", error.text());
                    }
                }
            }
            None => kprintln!("Usage: snapshot restore <number>"),
        },
        label => match fs::snapshot_create(label.unwrap_or(""), trust::now()) {
            Ok(id) => kprintln!("Snapshot {} taken. Its files are under /{}/{}.", id, fs::SNAPSHOT_DIR, id),
            Err(error) => fail("snapshot", error.text()),
        },
    }
}

pub fn freeze() {
    match fs::freeze() {
        Ok(()) => {
            kprintln!("The disk is frozen: nothing written from now on survives a restart.");
            kprintln!("\"thaw\" ends the freeze and keeps the changes; a restart discards them.");
        }
        Err(error) => fail("freeze", error.text()),
    }
}

pub fn thaw() {
    match fs::thaw() {
        Ok(()) => kprintln!("The disk is thawed. Changes made while frozen are kept."),
        Err(error) => fail("thaw", error.text()),
    }
}

pub fn scrub() {
    let started = timer::uptime_ms();
    match fs::scrub() {
        Ok(report) => {
            let ms = timer::uptime_ms().wrapping_sub(started);
            kprintln!("Checked {} files, {} blocks ({} KB) in {}.{} s.", report.files, report.blocks, report.blocks * 4, ms / 1000, ms % 1000 / 100);
            if report.damaged.is_empty() {
                kcolor!(GREEN, "Every block matches its checksum.\n");
            } else {
                kcolor!(RED, "{} damaged:\n", report.damaged.len());
                for path in report.damaged {
                    kprintln!("  {}", path);
                }
            }
        }
        Err(error) => fail("scrub", error.text()),
    }
}

// --- hashing -----------------------------------------------------------------------

fn file_hash(path: &str) -> Result<([u8; 32], u64), fs::Error> {
    let mut hash = Sha256::new();
    let mut buffer = vec![0u8; 64 * 1024];
    let mut offset = 0u64;
    loop {
        let count = fs::read_at(path, offset, &mut buffer)?;
        if count == 0 {
            break;
        }
        hash.update(&buffer[..count]);
        offset += count as u64;
    }
    Ok((hash.finish().as_bytes().try_into().unwrap(), offset))
}

fn hex(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        text.push_str(&format!("{:02x}", byte));
    }
    text
}

pub fn hash(args: &str) {
    if args.is_empty() {
        kprintln!("Usage: hash <file>");
        return;
    }
    match file_hash(args) {
        Ok((digest, size)) => kprintln!("{}  {} ({} bytes, SHA-256)", hex(&digest), args, size),
        Err(error) => fail(args, error.text()),
    }
}

fn walk(dir: &str, files: &mut Vec<(String, u64)>) {
    for entry in fs::list(dir).unwrap_or_default() {
        let path = format!("{}/{}", dir.trim_end_matches('/'), entry.name);
        match entry.kind {
            fs::Kind::Dir => walk(&path, files),
            fs::Kind::File => files.push((path, entry.size)),
        }
    }
}

/// dupes [directory]: files with identical contents.
pub fn dupes(args: &str) {
    let root = if args.is_empty() { "/" } else { args };
    let mut files = Vec::new();
    walk(root, &mut files);
    // Only files that share their size with another can be duplicates.
    files.sort_by_key(|(_, size)| *size);
    let mut hashed: Vec<([u8; 32], u64, String)> = Vec::new();
    for (index, (path, size)) in files.iter().enumerate() {
        let twin = |other: Option<&(String, u64)>| other.is_some_and(|(_, s)| s == size);
        if *size == 0 || !(twin(index.checked_sub(1).and_then(|i| files.get(i))) || twin(files.get(index + 1))) {
            continue;
        }
        if let Ok((digest, _)) = file_hash(path) {
            hashed.push((digest, *size, path.clone()));
        }
    }
    hashed.sort();
    let (mut groups, mut wasted) = (0, 0u64);
    let mut index = 0;
    while index < hashed.len() {
        let same = hashed[index..].iter().take_while(|h| h.0 == hashed[index].0).count();
        if same > 1 {
            groups += 1;
            wasted += hashed[index].1 * (same as u64 - 1);
            kcolor!(CYAN, "{} bytes, {} copies:\n", hashed[index].1, same);
            for copy in &hashed[index..index + same] {
                kprintln!("  {}", copy.2);
            }
        }
        index += same;
    }
    match groups {
        0 => kprintln!("No duplicate files under {}.", root),
        _ => kprintln!("{} sets of duplicates; removing the extra copies would free {} KB.", groups, wasted / 1024),
    }
}

// --- sealing files -------------------------------------------------------------------

const SUFFIX: &str = ".sealed";

fn seal_stream(passphrase: &str, source: &str, target: &str) -> Result<(), &'static str> {
    let size = fs::size(source).map_err(fs::Error::text)?;
    if fs::size(target).is_ok() {
        return Err("the sealed file already exists");
    }
    let sealer = Sealer::new(passphrase.as_bytes());
    let io = |result: Result<(), fs::Error>| result.map_err(fs::Error::text);
    io(fs::write(target, &sealer.header))?;
    let mut buffer = vec![0u8; seal::PIECE + seal::TAG];
    let (mut offset, mut out, mut index) = (0u64, seal::HEADER as u64, 0u64);
    loop {
        let count = fs::read_at(source, offset, &mut buffer[..seal::PIECE]).map_err(fs::Error::text)?;
        offset += count as u64;
        let last = offset >= size;
        let tag = sealer.seal(index, last, &mut buffer[..count]);
        buffer[count..count + seal::TAG].copy_from_slice(&tag);
        io(fs::write_at(target, out, &buffer[..count + seal::TAG]))?;
        out += (count + seal::TAG) as u64;
        index += 1;
        if last {
            return Ok(());
        }
    }
}

fn unseal_stream(passphrase: &str, source: &str, target: &str) -> Result<(), &'static str> {
    let size = fs::size(source).map_err(fs::Error::text)?;
    if fs::size(target).is_ok() {
        return Err("a file with the original name already exists");
    }
    let mut header = [0u8; seal::HEADER];
    let got = fs::read_at(source, 0, &mut header).map_err(fs::Error::text)?;
    let sealer = Sealer::open(passphrase.as_bytes(), &header[..got]).ok_or("not a sealed file")?;
    let io = |result: Result<(), fs::Error>| result.map_err(fs::Error::text);
    let mut buffer = vec![0u8; seal::PIECE + seal::TAG];
    let (mut offset, mut out, mut index) = (seal::HEADER as u64, 0u64, 0u64);
    let mut started = false;
    loop {
        let count = fs::read_at(source, offset, &mut buffer).map_err(fs::Error::text)?;
        if count < seal::TAG {
            break Err("the sealed file is cut short");
        }
        offset += count as u64;
        let last = offset >= size;
        let (data, tag) = buffer[..count].split_at_mut(count - seal::TAG);
        if !sealer.unseal(index, last, data, tag) {
            break Err(if index == 0 { "wrong passphrase, or the file was changed" } else { "the sealed file was changed or damaged" });
        }
        // The first piece proved the passphrase; only now create the file.
        if !started {
            io(fs::write(target, &[]))?;
            started = true;
        }
        io(fs::write_at(target, out, data))?;
        out += data.len() as u64;
        index += 1;
        if last {
            return Ok(());
        }
    }
    .inspect_err(|_| {
        if started {
            let _ = fs::remove(target);
        }
    })
}

pub fn seal_file(args: &str) {
    if args.is_empty() {
        kprintln!("Usage: seal <file>   (makes <file>.sealed, readable only with the passphrase)");
        return;
    }
    let Some(passphrase) = new_passphrase() else { return };
    let target = format!("{}{}", args, SUFFIX);
    match seal_stream(&passphrase, args, &target) {
        Ok(()) => {
            kprintln!("Sealed as {}.", target);
            kcolor!(DIM, "The original is untouched; remove it yourself once you have checked the sealed copy.\n");
        }
        Err(reason) => {
            let _ = fs::remove(&target);
            fail(args, reason);
        }
    }
}

pub fn unseal_file(args: &str) {
    let Some(target) = args.strip_suffix(SUFFIX).filter(|t| !t.is_empty()) else {
        kprintln!("Usage: unseal <file>.sealed");
        return;
    };
    let Some(passphrase) = read_secret("Passphrase: ") else { return };
    match unseal_stream(&passphrase, args, target) {
        Ok(()) => kprintln!("Opened as {}.", target),
        Err(reason) => fail(args, reason),
    }
}

// --- password vault ------------------------------------------------------------------

const VAULT: &str = "/etc/vault.sealed";

/// The vault is one sealed piece: lines of "name<TAB>secret".
fn vault_load(passphrase: &str) -> Result<String, &'static str> {
    let data = fs::read(VAULT).map_err(fs::Error::text)?;
    let sealer = Sealer::open(passphrase.as_bytes(), &data).ok_or("the vault file is not a vault")?;
    if data.len() < seal::HEADER + seal::TAG {
        return Err("the vault file is cut short");
    }
    let mut body = data[seal::HEADER..data.len() - seal::TAG].to_vec();
    if !sealer.unseal(0, true, &mut body, &data[data.len() - seal::TAG..]) {
        return Err("wrong passphrase, or the vault was changed");
    }
    String::from_utf8(body).map_err(|_| "the vault holds something unreadable")
}

fn vault_save(passphrase: &str, contents: &str) -> Result<(), &'static str> {
    if contents.len() > seal::PIECE {
        return Err("the vault is full");
    }
    let sealer = Sealer::new(passphrase.as_bytes());
    let mut body = contents.as_bytes().to_vec();
    let tag = sealer.seal(0, true, &mut body);
    let mut data = sealer.header.to_vec();
    data.extend_from_slice(&body);
    data.extend_from_slice(&tag);
    fs::write(VAULT, &data).map_err(fs::Error::text)
}

/// Open the vault, or set one up if there is none yet.
fn vault_open() -> Option<(String, String)> {
    if fs::size(VAULT).is_err() {
        kprintln!("There is no vault yet. Choose its passphrase; it cannot be recovered if forgotten.");
        let passphrase = new_passphrase()?;
        return Some((passphrase, String::new()));
    }
    let passphrase = read_secret("Vault passphrase: ")?;
    match vault_load(&passphrase) {
        Ok(contents) => Some((passphrase, contents)),
        Err(reason) => {
            fail("vault", reason);
            None
        }
    }
}

/// A random password: letters and digits, without the look-alikes
/// (0/O, 1/l/I), in groups that are easy to read and type.
fn generate(length: usize) -> String {
    const ALPHABET: &[u8] = b"abcdefghijkmnopqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    let mut out = String::new();
    while out.chars().filter(|c| *c != '-').count() < length {
        let mut bytes = [0u8; 32];
        random::fill(&mut bytes);
        for byte in bytes {
            // Reject values that would make some letters likelier than others.
            let limit = (256 / ALPHABET.len() * ALPHABET.len()) as u8;
            let have = out.chars().filter(|c| *c != '-').count();
            if byte < limit && have < length {
                if have != 0 && have % 5 == 0 {
                    out.push('-');
                }
                out.push(ALPHABET[byte as usize % ALPHABET.len()] as char);
            }
        }
    }
    out
}

/// vault | vault add <name> | vault new <name> [length] | vault show <name> | vault remove <name>
pub fn vault(args: &str) {
    let mut words = args.split_whitespace();
    let action = words.next().unwrap_or("list");
    let name = words.next();
    if !matches!(action, "list" | "add" | "new" | "show" | "remove") || (action != "list" && name.is_none()) {
        kprintln!("Usage: vault [list | add <name> | new <name> [length] | show <name> | remove <name>]");
        return;
    }
    let name = name.unwrap_or("");
    let Some((passphrase, contents)) = vault_open() else { return };
    let entries: Vec<(&str, &str)> = contents.lines().filter_map(|line| line.split_once('\t')).collect();
    let others = |skip: &str| {
        let mut text = String::new();
        for (n, secret) in entries.iter().filter(|(n, _)| *n != skip) {
            text.push_str(&format!("{}\t{}\n", n, secret));
        }
        text
    };
    let store = |text: String, done: &str| match vault_save(&passphrase, &text) {
        Ok(()) => kprintln!("{}", done),
        Err(reason) => fail("vault", reason),
    };
    match action {
        "list" => {
            if entries.is_empty() {
                kprintln!("The vault is empty. \"vault add <name>\" stores a secret, \"vault new <name>\" makes one up.");
                if contents.is_empty() && fs::size(VAULT).is_err() {
                    store(String::new(), "Vault created.");
                }
            }
            for (n, _) in &entries {
                kprintln!("  {}", n);
            }
        }
        "show" => match entries.iter().find(|(n, _)| *n == name) {
            Some((_, secret)) => kprintln!("{}", secret),
            None => fail(name, "not in the vault"),
        },
        "remove" => {
            if entries.iter().any(|(n, _)| *n == name) {
                store(others(name), "Removed.");
            } else {
                fail(name, "not in the vault");
            }
        }
        "add" => {
            let Some(secret) = read_secret("Secret to store: ") else { return };
            if secret.is_empty() || secret.contains('\t') {
                kprintln!("Nothing stored.");
                return;
            }
            store(format!("{}{}\t{}\n", others(name), name, secret), "Stored.");
        }
        _ => {
            let length = words.next().and_then(|w| w.parse::<usize>().ok()).unwrap_or(20).clamp(8, 64);
            let secret = generate(length);
            kprintln!("{}", secret);
            store(format!("{}{}\t{}\n", others(name), name, secret), "Stored under that name.");
        }
    }
}

// --- approved programs ---------------------------------------------------------------

const APPROVED: &str = "/etc/approved";

/// Has the user approved a program with exactly these contents?
pub fn is_approved(image: &[u8]) -> bool {
    let digest = hex(Sha256::digest(image).as_bytes());
    fs::read(APPROVED).is_ok_and(|list| {
        core::str::from_utf8(&list).is_ok_and(|text| text.lines().any(|line| line.split(' ').next() == Some(digest.as_str())))
    })
}

/// approve <program file>: allow this exact program to run.
pub fn approve(args: &str) {
    if args.is_empty() {
        kprintln!("Usage: approve <program file>");
        return;
    }
    let image = match fs::read(args) {
        Ok(image) => image,
        Err(error) => return fail(args, error.text()),
    };
    if image.len() < 16 || &image[..4] != b"KXP1" {
        return fail(args, "not a KairOS program");
    }
    if is_approved(&image) {
        kprintln!("Already approved.");
        return;
    }
    let line = format!("{} {}\n", hex(Sha256::digest(&image).as_bytes()), args);
    let end = fs::size(APPROVED).unwrap_or(0);
    match fs::write_at(APPROVED, end, line.as_bytes()) {
        Ok(()) => kprintln!("Approved. This program runs for as long as its contents stay exactly as they are now."),
        Err(error) => fail(APPROVED, error.text()),
    }
}

// --- network journal -------------------------------------------------------------------

pub fn net_log() {
    let journal = net::journal();
    if journal.is_empty() {
        kprintln!("Nothing has been requested from the network since the system started.");
        return;
    }
    kprintln!("  time      asked by      to                                 sent  received  result");
    for c in journal {
        let target = format!("{}{}:{}", if c.encrypted { "https://" } else { "http://" }, c.host, c.port);
        kprint!("  {:02}:{:02}:{:02}  {:<12}  {:<32}  {:>5}  {:>8}  ", c.at / 3600, c.at / 60 % 60, c.at % 60, c.who, target, c.sent, c.received);
        match c.status {
            0 => kcolor!(RED, "failed\n"),
            status => kprintln!("{}", status),
        }
    }
}
