# KairOS

An operating system for x86 PCs, written from scratch: its own boot loader,
its own kernel, no code from Linux, BSD or Windows.

Current version: **0.13 "Frania"** (2027-01-01).

**Native Claude support:** the chat window is part of the system and talks to
the Anthropic API directly, over the system's own TLS 1.3 and its own TCP/IP
stack - no browser, no proxy, no third-party libraries.

Author: **Mateusz Fatek**. License: MIT (see `LICENSE`).

![A conversation with Claude in the KairOS chat window](docs/chat-claude.png)

*The first conversation with Claude from inside KairOS, in Polish, on
28 December 2026 (version 0.11, in an emulator). The question marks stand
where emoji were; since version 0.12 the system can show them.*

![The KairOS desktop](docs/screen-apps.png)

*The interface in English. It can be switched to Polish at any time:*

![The KairOS desktop in Polish](docs/screen-polish.png)

## What KairOS is

A complete, small operating system written from the first byte of the boot
sector: not a Linux distribution, not a shell around someone else's system
and not a clone of an existing one.

- **Everything is its own.** The boot loader, kernel, drivers, file system,
  network stack, TLS, cryptography, desktop and programs were made in this
  project. What comes from elsewhere is listed in `NOTICE.md`: the list of
  public certificate authorities and the shapes of one fallback font.
- **Its own file system, KFS.** Nothing is overwritten in place
  (copy-on-write), every block has a checksum, and a snapshot of the whole
  disk takes a fraction of a second and costs nothing. It is not compatible
  with FAT, NTFS or ext, and does not try to be.
- **Its own formats.** The boot protocol, the program format (KXP) and the
  system calls were designed for this system, not inherited.
- **Low-level.** Rust without the standard library plus as little assembly
  as possible; the kernel talks to the hardware directly.
- **No ballast.** No background services, telemetry, store, cloud accounts,
  advertisements or updates nobody asked for. What runs after start-up is
  what the `threads` command shows: a handful of threads. The system sends
  nothing to the network on its own account beyond asking for an address,
  and every request a program makes is logged (`net log`).
- **Small.** About 28,000 lines of code, tools included. The kernel with its
  fourteen built-in programs takes about 520 KB; the whole disk image is 16 MB, most
  of it empty. A Pentium-class processor and 8 MB of memory are enough.
- **Private by design.** Checksums on data, file encryption, a password
  vault, a network switch and running only approved programs are parts of
  the system, not add-ons (`docs/FEATURES.md`).

What it is not: a system for everyday work. So far it has run only in the
QEMU emulator. It does not run Windows or Linux programs and has neither
a web browser nor Wi-Fi. Nobody has measured its speed on real hardware yet.
The full list of gaps is under "Known limitations" below.

## What version 0.13 can do

- starts from a disk or a USB stick through its own two-stage boot loader
  (BIOS) or its own UEFI loader (newer computers),
- protects memory: paging, a separate address space for every program,
- runs many threads at once, switching between them every 20 ms,
- runs user programs in ring 3; a fault in a program ends only that program,
- has a desktop that works with a mouse, with the keyboard alone, or both:
  a menu, a task bar, windows that move, resize and fill the screen, and a
  legend of keys at the bottom,
- has its own file system: files survive a restart, and every read is
  checked against a checksum,
- has a network: its own TCP/IP stack, an address from DHCP, names from DNS,
  fetching and sending files over HTTP (Intel e1000 and Realtek RTL8139
  cards, USB adapters, and telephones sharing their connection by cable),
- supports USB (xHCI): keyboards, mice, hubs, sticks and network adapters,
  plugged in and out while running,
- shows pictures up to 3840x2400 and enlarges them on dense screens,
- has encrypted connections: its own TLS 1.3 with its own cryptography,
  checking the server's certificate (`https://`),
- looks after data: snapshots of the whole disk, a frozen session, a disk
  check, file encryption, a password vault, a log of network connections,
  only approved programs (`docs/FEATURES.md`),
- has sound: an Intel HD Audio driver, playing WAV files,
- has native Claude support: a built-in chat window that talks to the
  Anthropic API (or to any server using the OpenAI format) and keeps the
  conversations,
- has windowed applications that run outside the kernel: a text editor,
  a file manager, a calculator, Paint, Mines, a clock,
- speaks English or Polish, switched while running; commands are the same in
  both,
- has a terminal with a scrollable history and a shell (`help` lists the
  commands), and a system monitor,
- when the kernel fails, shows a readable screen, even after a stack
  overflow.

Requirements: a Pentium-class processor or newer and 8 MB of memory
(comfortable from 32 MB).

## Running it

Ready-made images are in `images/`:

| File | For |
|---|---|
| `kairos-0.13-frania.img` | the basic image (desktop) |
| `kairos-0.13-frania-text.img` | fallback, always in 80x25 text mode |
| `kairos-0.13-frania-uefi.img` | computers with UEFI only (no Legacy mode); files live on the stick's second partition |

### In an emulator (no risk, on ordinary Windows)

1. Install QEMU: <https://www.qemu.org/download/#windows>.
2. Run `run-in-qemu.bat` from the project's main folder.
3. Click the emulator's window so that it takes the mouse (Ctrl+Alt+G
   releases it).

The first run creates `images\my-kairos.img` - your own disk. Files and
settings, the API key included, stay on it; a new version of the system
replaces only the system itself. To start from nothing, delete that file.
Git ignores it; do not give it to anyone while there is a key on it.

- The emulator's window can be resized; Ctrl+Alt+F switches full screen.
- The picture is 1920x1080. For another size: `screen 2560x1440`, then
  `reboot`.
- `paste-into-kairos.bat` types the Windows clipboard into the active
  KairOS window.

On Linux: `qemu-system-i386 -drive format=raw,file=images/kairos-0.13-frania.img -m 256`.

### On a real computer

1. Write `kairos-0.13-frania.img` to a USB stick with Rufus ("DD image" mode)
   or balenaEtcher. **The whole stick is overwritten.**
2. In the BIOS settings of the test computer, allow starting from USB in
   Legacy/CSM mode (not pure UEFI) and "USB Legacy Support" for the keyboard
   and mouse.
3. Start the computer from the stick.

For a computer without Legacy mode (most since about 2020), write
`kairos-0.13-frania-uefi.img` in the same way, switch off Secure Boot in the
UEFI settings and start from the stick. `docs/LAPTOP-TRIAL.md` has detailed
instructions with a table of what may be seen and what it means.

Holding Shift during start-up forces text mode - useful when the screen stays
black (BIOS only).

KairOS writes only to its own file system, and only when it finds one on an
IDE disk or a USB stick (on an xHCI controller). It does not touch other
disks. When it cannot reach the stick, it works on a copy of the files in
memory (started by UEFI) or with the built-in programs alone (started by
a BIOS).

## Using the desktop

| Key | What it does |
|---|---|
| F1 | menu (arrows choose, Enter opens, Esc closes) |
| F2 | next window |
| F4 | close the window (and its program) |
| F11 | fill the desktop with the window, and back |
| Alt + arrows | move the window |
| Page Up, Page Down, Home | scroll the terminal and the chat |
| F12 | pointer from the keyboard: arrows move it (Shift slows it down), Space = left button, F = right; holding Space drags |

With the mouse: open windows from the "KairOS" menu, switch between them on
the bar at the top, move them by the title bar, close them with the cross.
Drag the right or lower edge to change the size (terminal, Chat, Notes). A
double click on the title bar, or the button next to the cross, makes a window
fill the desktop; programs of a fixed size are then enlarged as a whole. The
wheel and the scroll bars scroll. Keys go to the active window.

| Program | Mouse | Keyboard |
|---|---|---|
| Chat | Settings, History and New at the top | F3, F5, F6; Enter sends |
| Notes | a click places the cursor | typing, arrows, F5 saves |
| Files | a click selects, another opens | arrows, Enter, Backspace (up), `d` deletes, `n` new folder |
| Calculator | buttons | digits, `+ - * /`, Enter, Backspace, Esc |
| Paint | draw with the button held, Save button | `1`-`8` color, `[` `]` brush, `c` clears, `s` saves |
| Mines | left uncovers, right places a flag | arrows, Space, `f`, `n` new game |
| Clock | - | - |

The interface can be in English or Polish: choose "Polski" (or "English") in the
menu, or type `language pl` (`language en`). Open windows change at once and the
choice is remembered. Commands, the start-up log and the self-test stay in
English.

Letters with accents are typed with Alt. The Polish layer is on by default
(Alt+L gives ł); `keys de` and `keys us` change or switch it off. The font
covers Polish, Czech, Slovak, Romanian, Hungarian, Scandinavian and Western
European letters, typographic and mathematical signs, and about 50 color
emoji drawn for this system.

## Terminal commands

| Command | What it does |
|---|---|
| `help` | list of commands |
| `system`, `memory`, `threads` | state of the system |
| `ls`, `cat`, `write`, `mkdir`, `rm`, `cp` | files |
| `append <file> <text>` | add a line to the end of a file |
| `disk`, `disk grow` | size and free space; stretch the file system over the whole disk |
| `mkfile <file> <MB>`, `sum <file>` | test file of a given size; size and CRC-32 of a file |
| `programs` | list of programs (built-in and on the disk) |
| `notes /home/file.txt` | the editor with a given file |
| `hello`, `counter` | plain text programs |
| `chat`, `files`, `calc`, `paint`, `mines`, `clock` | programs with windows (also in the menu) |
| `bg counter` | a program in the background |
| `spin`, then Ctrl+C | a program that never gives the processor back by itself |
| `poke`, `peek`, `priv`, `deep` | programs that attack the system - each is stopped |
| `snapshot`, `snapshot list`, `snapshot restore n`, `snapshot drop n` | snapshot of all files; list; return to one; remove one. Old versions: `/.snapshots/n/...` |
| `freeze`, `thaw` | nothing survives a restart until thawed |
| `scrub` | check every block of the disk against its checksum |
| `hash <file>`, `dupes [folder]` | SHA-256 fingerprint; files with identical contents |
| `seal <file>`, `unseal <file>.sealed` | encrypt a file with a passphrase; decrypt it |
| `vault`, `vault add/new/show/remove <name>` | vault for passwords and keys |
| `approve <program>` | allow a program that did not come with the system |
| `net` | network card, address, neighbors; `net dhcp`, `net static ...`, `net dns ...` |
| `net log`, `net off`, `net on` | what went out to the network; cutting off all traffic |
| `ping <host>`, `resolve <name>` | does a host answer; the address for a name |
| `fetch <url> [file]` | fetch a document over HTTP or HTTPS, to the screen or a file |
| `post <url> <file>` | send a file over HTTP |
| `trust` | certificate authorities the system trusts |
| `sound`, `volume <0-100>` | sound card and its outputs; volume (30% by default) |
| `beep [Hz] [ms]`, `play <file.wav>` | test tone; play a WAV file (16 bits, 44.1 or 48 kHz) |
| `screen [<width>x<height>]` | size of the picture, in emulators |
| `usb` | USB devices; `usb net rndis`, `ncm`, `ecm`, `auto`: how to talk to a telephone or adapter |
| `pci` | devices on the PCI bus |
| `keys [us\|de\|pl]` | letters under the Alt key |
| `language [en\|pl]` | language of the interface |
| `test` | kernel self-test |
| `panic stack` | a deliberate kernel failure |

## Large files and larger disks

A file can be up to about 500 GB; the limit is the disk, not the file system.
The image is only 16 MB so that it builds and copies quickly. On a larger
medium `disk grow` enlarges the file system in a fraction of a second, without
losing data.

In the emulator, make the disk larger by extending the image file, for example
to 2 GB, and then run `disk grow` in the KairOS terminal:

```
qemu-img resize -f raw images\my-kairos.img 2G
```

## Network

In the emulator the network works at once: QEMU gives the system an Intel
e1000 card and lets it out to the Internet through the host. A few seconds
after start-up `net` shows the address 10.0.2.15, and `fetch
https://example.org/` fetches the page (checked on 2026-12-28).

A real computer needs a wired Intel card of the 8254x family (e1000) or
a Realtek RTL8139 with a cable to the router, a USB Ethernet adapter, or an
Android telephone on a cable with USB tethering switched on. There is no
Wi-Fi.

### Encrypted connections

`https://` works through the system's own implementation of TLS 1.3. The
system checks that the server's certificate was issued for that name, that it
is valid on the day (by the computer's clock) and that the chain of signatures
leads to one of the authorities in `/etc/trust` (116 from Mozilla's list;
`trust` shows them). If any of these fails, there is no connection.

One set of algorithms is supported: X25519 key exchange, the ChaCha20-Poly1305
cipher, and certificates with ECDSA (P-256, P-384) or RSA (2048-4096 bits)
keys. A server that does not know TLS 1.3 or this cipher is refused with a
message that says so.

## Talking to a model

Menu → Chat (or `chat` in the terminal). The first time, a settings page opens:
service, model, API key, address. Enter saves; the settings are remembered,
and F3 brings the page back. Only the beginning and end of the key are shown.

Left and Right in the "Model" field step through the usual names; any other
can be typed. For a server that speaks the OpenAI format (Hugging Face, or your
own server on the local network), change the "Service" field and enter an
address that ends in `/v1/chat/completions`.

There is no need to type a long key. In the emulator, copy it in Windows,
select the "API key" field in the chat window and double-click
`paste-into-kairos.bat`. Claude API keys come from the developer console
(console.anthropic.com) and are billed separately from a Claude subscription.

Conversations are kept, each as a file in `/home/chats`. F5 lists them (Enter
opens one to continue it, Delete twice removes it), F6 starts a new one.
Keeping them can be switched off in the settings.

The settings are stored in `/etc/chat.conf`. Two more can be added there:
`max_tokens=...` (1024 by default) and `system=...` (instructions for the
model).

Worth knowing:

- The key and the conversations are stored unencrypted, and every program in
  the system can read them (there are no file permissions yet). They end up in
  the disk image or on the stick: do not give it away or upload it.
- The whole conversation is sent with every question, so long ones cost more.
- An answer appears all at once, not word by word; while waiting, the window
  does not respond. Markdown is shown as it arrives, asterisks and all.
- The computer's clock must show the right date, or the server's certificate
  will be considered invalid.
- Tried with the real Anthropic API on 2026-12-28, in the emulator (model
  `claude-opus-5-6`). The OpenAI format: only with a test server.
- KairOS is an independent hobby project, not affiliated with Anthropic.

## Documents

- `docs/GOALS.md` - goals, decisions and the history of versions.
- `docs/DESIGN-1.0.md` - design of what is still missing (accounts,
  permissions, desktop, programs, installer) and the order of versions.
- `docs/FEATURES.md` - twenty features meant to set the system apart: ten
  done, ten designed.
- `docs/INTERNET.md` - the steps to an Internet connection on a real laptop
  and how far they have got.
- `docs/LAPTOP-TRIAL.md` - the first try on a computer with UEFI.
- `docs/HARDWARE-UX582ZW.md` - what the target laptop needs.
- `docs/WORK-LOG.md` - what was done in each version, what was checked, which
  bugs were found.
- `docs/demo-0.7.mp4` - a short walkthrough of version 0.7.

## Known limitations

- The system has not been run on real hardware yet, only in an emulator.
- Starting through UEFI requires Secure Boot to be off (no signature).
- The BIOS must support LBA reads and the E820 memory map (practically every
  one since 1998).
- The kernel uses at most 1 GB of memory and one processor core.
- USB only through an xHCI controller (computers since about 2012); on older
  ones a USB keyboard and mouse work through the BIOS's PS/2 emulation.
- Disks: IDE controllers and USB storage; no SATA/AHCI, no NVMe.
- An iPhone cannot share its connection (Apple's own protocol).
- Every program sees all files (no permissions yet).
- One window per program; only the terminal, Chat and Notes can change size.
- Sound: playback only, one source at a time. The driver does not know
  individual codecs; built-in laptop speakers may stay silent until their
  model is supported.
- Network: two families of wired cards and USB, no Wi-Fi, IPv4 only. TCP works
  as a client; it does not accept connections.
- TLS: version 1.3 only, ChaCha20-Poly1305 only (no AES-GCM), no check for
  revoked certificates. Tried with a test server (OpenSSL) and, in the
  emulator, with two real servers on the Internet.
- The cryptography has passed published test vectors but has not been reviewed
  by anyone else. Do not rely on it for anything that matters.
- On processors without RDRAND, random numbers come from the timing of
  interrupts and a seed kept on the disk, which is a weaker source.

## Layout of the project

```
boot/stage1.asm     boot sector (512 B): loads stage 2
boot/stage2.asm     stage 2: A20, memory map, kernel, font, graphics mode
uefi/               loader for computers with UEFI
kernel/src/         kernel (Rust, no standard library)
  main.rs             start-up sequence
  boot.rs             entry point, data from the loader
  interrupts.rs       GDT, TSS, IDT, PIC, exceptions
  apic.rs             clock and interrupts on newer computers
  memory.rs           memory map, 4 KB frames
  paging.rs           virtual memory, address spaces
  heap.rs             kernel heap
  sched.rs            threads and the scheduler
  process.rs          loading programs, entering ring 3
  syscall.rs          system calls
  programs.rs         programs built into the image
  console.rs          console (screen, text mode or window), its history
  font.rs             font, letters with accents; font_extra.rs: signs, emoji
  gfx.rs              off-screen buffer, drawing, mouse pointer
  wm.rs               desktop and window manager
  uwin.rs             windows of user programs
  bochs.rs            size of the picture in emulators
  pci.rs, usb/        buses; USB keyboards, mice, hubs, network, storage
  ata.rs              IDE disks; images in memory and places on USB sticks
  fs.rs               the KFS file system
  net/, tls/, crypto/ network stack, TLS 1.3, cryptography
  audio.rs            Intel HD Audio
  lang.rs             language of the interface
  keyboard.rs, mouse.rs, serial.rs, timer.rs, rtc.rs, cpu.rs, input.rs
  shell.rs            the shell
user/               user programs and their library (ring 3)
  src/lib.rs          system calls, program start
  src/gui.rs          windows, drawing, events
  src/fs.rs           files
  src/bin/            the programs
trust/              root certificates
tools/build.py      builds the disk images, file system included
tools/test.py       runs an image in QEMU: commands, keys, mouse, screenshots
tools/check.sh      the full check (more than 100 scenarios)
tools/telephone.py  a pretend telephone sharing its connection, for tests
docs/               documents and screenshots
images/             ready-made images
```

## Building

Needed: Rust (stable 1.100 with the sources of the standard library), NASM,
binutils (`objcopy`) and Python 3; mtools for the UEFI image; QEMU and the
OVMF firmware for the tests.

```
python3 tools/build.py            # -> build/kairos.img and build/kairos-uefi.img
python3 tools/test.py system test # start in QEMU and run commands
python3 tools/test.py --uefi --image build/kairos-uefi.img --mem 256 system
sh tools/check.sh                 # the full check
```

The kernel and programs are compiled for their own target,
`kernel/i586-kairos.json` (Pentium, no SSE), so the `core` library is built
from source (`-Zbuild-std`). With a stable compiler this needs
`RUSTC_BOOTSTRAP=1`, which the script sets itself. The library sources must be
in `$(rustc --print sysroot)/lib/rustlib/src/rust/library`; where `rustup
component add rust-src` is not available, the `library/` folder of the
rust-lang/rust repository at the commit shown by `rustc -vV` will do.

The finished kernel file contains no function names, symbols or paths from the
build machine. The script's `--debug` option adds the file and line number to
panic messages, for hunting bugs.
