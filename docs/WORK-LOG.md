# KairOS - work log

What was done in each version, how it was checked and what was left. Names of
documents and scripts are given as they are today; until January 2027 they
were Polish.

## 0.1 "Frania" (2026-11-09)

### Done

- The project started, its goals written down (`GOALS.md`).
- Boot loader, stage 1 (512 B): LBA reads, a check of stage 2's signature,
  a partition table and room for a BPB block for fussy BIOSes.
- Boot loader, stage 2: the A20 line (three methods, verified), the E820 memory
  map, loading the kernel at 1 MB in "unreal" mode, copying the 8x16 font from
  the video card's ROM, choosing a VBE mode (1024x768, 800x600, 640x480; 32 or
  24 bits; Shift = text mode), entering protected mode.
- Kernel (Rust, own target `i586-kairos`, no SSE): own GDT and IDT, 48 interrupt
  vectors, PIC remapped, exceptions with a failure screen, the PIT clock at
  100 Hz, a PS/2 keyboard with Polish letters, a console on the framebuffer that
  remembers its cells, Polish letters built from base letters, a status bar,
  serial port, CPUID, CMOS clock, frame allocator, heap, a shell with history.
- Tools: `build.py`, `test.py` (control through the serial port and keyboard,
  screenshots), a regression script.

### Checked in QEMU 8.2

Pentium 8 MB, Pentium II 32 MB, Pentium III 64 MB, Athlon 128 MB, a 64-bit
processor with 512 MB and 6 GB, starting from an emulated USB stick, PS/2
keyboard with Polish letters, text mode, restart, exception and panic screens.
Kernel self-test: 6/6 in every configuration.

Not run on real hardware yet.

### Bugs found and fixed

1. The compiler's built-in assembler turned `push ds` into the 16-bit form, so
   the interrupt frame was shifted and the clock stopped after its first tick.
   Segment registers now go through EAX.
2. The positions of color components in the VBE block were read one byte too far
   (the whole picture was green).

### Sizes

Kernel 43 KB (code and data) plus 1.2 MB of working memory (including a 1 MB
heap). Disk image 8 MB, about 76 KB of it used.

## 0.2 (2026-11-09/10)

### Done

- **Language:** the whole system rewritten in English (commands, messages of the
  kernel and loader, comments, names of tools). Keyboard layer switched with
  `keys` (us, de, pl); the font gained Western and Central European letters.
- **Virtual memory:** 4 KB paging; physical memory mapped one-to-one up to 1 GB
  (4 MB pages where the processor has them); page zero unmapped (catches null
  pointers); the framebuffer moved to a device window; CR0.WP and CR0.EM set.
- **Threads:** a preemptive scheduler (20 ms slices), a separate kernel stack per
  thread with a guard page, sleeping, waiting for events (also with a time
  limit), cleaning up after finished threads.
- **User space:** ring 3, a separate address space per program, TSS, an own
  program format (KXP1), own system calls (`int 0x4B`: exit, write, sleep,
  uptime, id, yield) that check pointers. Seven programs built into the kernel
  image.
- **Resilience:** a fault in a program ends only that program; a double fault is
  handled by a separate hardware task with its own stack, so a kernel stack
  overflow gives a readable screen instead of a restart.
- **Desktop, first stage:** PS/2 mouse driver, off-screen buffer, a window manager
  in its own thread, movable windows with focus and closing, a top bar with
  a clock. Windows: Terminal (the shell), System Monitor, Frania, About. Without
  graphics or memory the system stays in the console.
- Serial port and mouse work on interrupts; Ctrl+C stops a program.

### Checked in QEMU 8.2

`tools/check.sh`: 18 scenarios - Pentium 8 MB, Pentium without 4 MB pages,
Pentium II/III, Athlon, a 64-bit processor with 512 MB and 6 GB, start from USB,
text mode, a keyboard with accents, user programs, background work and `kill`,
Ctrl+C, restart, three kinds of kernel failure, windows with a mouse. Self-test:
12/12 in every hardware configuration.

Not run on real hardware.

### Sizes

Kernel 79 KB (with 7 user programs), about 6300 lines of code.

### Known limitations

- The kernel uses at most 1 GB of memory.
- Windowed applications (other than the terminal) are still part of the kernel;
  user programs write text only.
- The keyboard always goes to the shell, whatever window is active.
- No protection against executing data (needs PAE).

## 0.3 (2026-11-10)

### Done

- **Keyboard control (as in UEFI):** F1 menu, F2 next window, F4 close, Alt+arrows
  move a window, arrows/Enter/Esc in the menu. A permanent legend of keys at the
  bottom that changes with the mode.
- **Pointer from the keyboard:** F12 switches on a mode in which the arrows move
  the pointer (speeding up, Shift slows down), Space and Enter are the left
  button, F the right one. The keyboard driver passes on presses and releases, so
  holding Space drags and draws.
- **Keyboard focus:** keys go to the active window. Separate queues for the
  desktop and the shell; the serial port always goes to the shell.
- **Desktop:** start menu, task bar with a list of windows, shadows, highlighting
  under the pointer, a graph of processor load in the system monitor.
- **Windows of user programs:** a program asks for a window with a system call;
  the kernel allocates pixels and maps them into the program's address space; the
  program draws by writing to memory and reports the changed area. Events (keys,
  mouse) come back in a queue. Closing the window ends the program, the end of
  the program closes the window, memory returns.
- **The `gui` library and four applications in ring 3:** a calculator (fixed-point
  arithmetic, 6 places), Paint, Mines (mouse or keyboard), an analog clock.
- New system calls: 7 (clock), 16 (window), 17 (present), 18 (event), 19 (font).

### Checked in QEMU 8.2

`tools/check.sh`: 20 scenarios, three of them new for the desktop (menu and
programs from the keyboard, keyboard pointer, dragging and closing with a mouse).
Self-test: 14/14 with the desktop, 12/12 in text mode.

Not run on real hardware.

### Sizes

Kernel 114 KB (with 11 user programs), about 8300 lines of code.

### Known limitations

- One window per program, of a fixed size; no minimizing.
- Terminal, monitor, "Frania" and "About" are still drawn by the kernel.
- No clipboard, no selecting text in the terminal.
- With 8 MB of memory the desktop starts, but larger program windows may not fit.

## 0.4 (2026-11-10)

### Done

- **ATA (IDE) disk driver:** PIO with polling, LBA28, both channels, detection of
  disks, writes flushed to the medium.
- **The KFS file system (own):** 4 KB blocks, a tree of nodes. Nothing is
  overwritten in place: changing a file writes new blocks, new versions of the
  folders up to the root, and finally a new superblock (two slots written in
  turn; the valid one with the higher generation wins). Every data block and
  every node has a CRC-32 checked on reading. The map of free blocks is not
  stored: it is made when mounting, by walking the tree.
- **The build tool** creates the file system in the image: `/bin` (programs),
  `/home/welcome.txt`, `/etc/keys`. The image is now 16 MB, 14 MB of it the file
  system.
- **Shell:** `ls`, `cat`, `write`, `mkdir`, `rm`, `disk`.
- **Programs from the disk:** `/bin/<name>.kxp` comes before the copy built into
  the kernel; programs get a start-up text (such as the path of a file).
- **System calls:** 20 (glyph of a character), 32-36 (read, write, list, remove,
  make a folder), 37 (start a program), 38 (start-up text), 39 (free space).
- **Notes:** a text editor with line wrapping, Polish letters, mouse and saving
  (F5).
- **Files:** a file manager; opens text files in Notes, starts programs, deletes,
  creates folders.
- **Paint** saves its picture to the disk and loads it at start.
- **The keyboard layer** is remembered in `/etc/keys`.

### Checked in QEMU 8.2

`tools/check.sh`: 25 scenarios, including files and folders, surviving a restart
by files and by settings, editing and saving in Notes, starting without a disk.
Self-test: 16/16. Separately: after one bit of a file's data was changed in the
image, reading reports a checksum error instead of returning damaged data.

Resistance to power loss follows from the construction (a change becomes valid
with a single write of the superblock), but was not tested by interrupting
writes.

Not run on real hardware.

### Sizes

Kernel 158 KB (with 13 user programs), about 10,500 lines of code.

### Known limitations

- Disks only through a classic IDE controller. Started from a USB stick or a SATA
  disk in AHCI mode, the file system is out of reach; the system then works with
  the built-in programs and writes nothing.
- A file is at most about 2 MB; files are read and written whole.
- Every program has access to all files.
- No disk encryption.

## 0.4.1 - large files (2026-11-10)

### Done

- **KFS2:** a file's node has a level. Level 0: 507 pointers straight to data
  blocks (up to 2 MB). Levels 1 and 2: pointers lead through indirect blocks of
  512 pointers (up to about 1 GB and about 500 GB). The level rises by itself when
  a file no longer fits. File sizes are 64-bit.
- **Checksums in the tree:** every pointer carries the CRC-32 of the block it
  points to, indirect blocks included, so every block is checked by its parent.
- **Reading and writing in parts:** `read_at` / `write_at` (system calls 40-42).
  Writing a part replaces only the data blocks it touches and the indirect blocks
  above them; the rest is shared with the old version.
- **Holes:** parts of a file never written take no space and read as zeros.
- **Block maps outside the kernel heap** (own frames), so the size of the disk does
  not depend on the heap. Freeing uses a second map instead of a list.
- **`disk grow`:** stretches the file system over the whole disk with one write of
  the superblock.
- **Disk:** sectors moved with a single instruction (`rep insw`/`rep outsw`).
- New commands: `cp`, `sum`, `mkfile`, `disk grow`. Build tool: `--size`.

### Checked in QEMU 8.2

`tools/check.sh`: 27 scenarios. Self-test: 18/18, including a 3 MB file written in
pieces out of order, with a hole and an overwrite in the middle. Separately:
a 300 MB file on a 600 MB disk - the CRC-32 read by the system (7bd9be2c) agrees
with one computed independently in Python; after deleting the file all the space
came back. Speed in the emulator: about 6 MB/s writing, 7 MB/s reading.

The disk format changed (KFS1 to KFS2): images of 0.4 are not mounted by 0.4.1.

### Known limitations

- Every write of a part is a separate commit (rewriting the path of folders and
  flushing the disk), hence the moderate speed of writing.
- No file handles: every call gives a path, walked from the root.
- Mounting reads all indirect blocks; with hundreds of gigabytes it will take
  noticeably long.
- The disk driver addresses up to 128 GB (LBA28).
- There is no film player: video and sound decoders are missing.

## 0.5 - network (2026-11-10)

The goal: to get the system onto the network, without which there is no talking to
a model.

### Done

- **PCI:** finding devices on the bus, the `pci` command.
- **Card drivers:** Intel e1000 (8254x family; registers in memory, descriptor
  rings) and Realtek RTL8139 (I/O ports, circular buffer). The card's interrupt
  wakes the network thread; should the interrupt line not work, the thread looks
  at the card every 20 ms anyway.
- **A device window in kernel memory** (0xF400_0000) for registers above RAM, and
  registering interrupt handlers from drivers.
- **Own IPv4 stack:** Ethernet, ARP with a table of neighbors, ICMP (answers pings
  and sends them), UDP with sockets, TCP as a client.
- **DHCP:** address, mask, gateway and name server obtained after start-up, in the
  background; renewed halfway through the lease. By hand: `net static`.
- **DNS:** names to addresses (A records).
- **TCP:** opening and closing connections, retransmission after a timeout (1 s,
  doubling up to 8 s), fast retransmission after three repeated
  acknowledgements, reassembling segments that arrive out of order, a 32 KB
  receive window. Up to 8 connections at once.
- **HTTP:** `fetch` (GET, to the screen or a file) and `post` (sending a file).
- `net loss N` - a test mode that drops every N-th frame in both directions.
- Tools: `tools/webserver.py` and `tools/fakedns.py` play the outside world in
  tests; `tools/test.py --net e1000|rtl8139`.
- Fixed: the QEMU script of version 0.4.1 had a broken command line (a comma
  instead of a space before `-m`) and did not start the emulator.

### Checked in QEMU 8.2

`tools/check.sh`: 36 scenarios (27 earlier and 9 for the network), on both cards:
address from DHCP, ping, a 3 MB file fetched over HTTP with a CRC-32 that agrees
with one computed outside, names from DNS, fetching with 1% of frames lost,
sending 2 MB with 3% lost, a refused connection.

Speed in the emulator: fetching about 4.5 MB/s (with writing to the disk),
sending about 3 MB/s. With 1% loss fetching drops to about 200 KB/s, with 5% to
about 30 KB/s - the data arrives correct, but slowly.

Outside the emulator the network was not checked: neither with a real card nor
with the real Internet (the test servers were on the same machine).

### Known limitations

- No TLS: `http://` only. No IPv6. No Wi-Fi.
- TCP has no congestion window and no selective acknowledgements; with losses it
  is slow. It does not accept incoming connections.
- Fragmented IP packets are discarded.
- The e1000 driver knows 12 device numbers of the older 8254x family; newer Intel
  cards (I217, I219, I225) would have to be added.
- User programs have no network calls yet; only the kernel's shell uses the
  network.
- HTTP answers in `chunked` encoding are not taken apart (requests are HTTP/1.0,
  so servers do not use it).

## 0.6 - encryption and a chat with a model (2026-11-10)

The goal: to talk to a model from inside the system. The APIs of models work only
over HTTPS, so cryptography and TLS came first.

### Done

- **Cryptography, all of it own** (`kernel/src/crypto/`): SHA-256, SHA-384,
  SHA-512, HMAC, HKDF; the ChaCha20-Poly1305 cipher; X25519 key agreement;
  checking ECDSA (P-256, P-384) and RSA signatures (PKCS #1 v1.5 and PSS, keys of
  2048-4096 bits). Arithmetic on large numbers by Montgomery's method, shared by
  the curves and RSA.
- **Random number generator:** gathers the exact moments of hardware interrupts
  (processor cycle counter), RDRAND where there is one, and a seed from
  `/etc/seed` carried over restarts; the output is a ChaCha20 stream, with the key
  replaced after every request.
- **TLS 1.3** (`kernel/src/tls/`): the full handshake, the record layer, changing
  keys during a connection (KeyUpdate), an orderly close.
- **X.509 certificates:** an own DER parser; checking the host name (with
  wildcards), dates of validity and the chain of signatures up to a trusted
  authority; unknown critical extensions reject a certificate.
- **Trusted authorities on the disk**, not in the kernel:
  `/etc/trust/roots.bundle` (116 from Mozilla's list, refreshed by
  `tools/roots.py`) and any `*.der` files of one's own. The `trust` command.
- **HTTP/1.1 over TLS**, with `chunked` answers taken apart; `fetch` and `post`
  accept `https://`.
- **System call 48** - a whole HTTP/HTTPS request for user programs; in the
  library: `kairos::net::http` and `kairos::json`.
- **The `chat` program:** a conversation window, the history sent with every
  question, the Anthropic and OpenAI API formats, settings in `/etc/chat.conf`,
  wrapping, scrolling, readable messages for server errors.
- The `append` command; "Chat" in the menu; the state of the network in the
  system monitor.

### Checked in QEMU 8.2

Self-test: 24/24, including cryptography with published vectors (SHA-2, HMAC,
ChaCha20-Poly1305 from RFC 8439, X25519 from RFC 7748) and signatures made
independently with OpenSSL (ECDSA, RSA).

`tools/check.sh`: 48 scenarios. New: a server without a trusted authority refused;
3 MB fetched over TLS with the right CRC-32; 2 MB sent; a `chunked` answer;
a server with an RSA key; a wrong host name, an expired certificate and a server
without TLS refused; a wildcard name accepted; fetching with 1% of frames lost;
the chat in both API formats (the test server confirms the number and contents of
the messages it received).

Speed in the emulator: about 3.4 MB/s fetching over TLS; a handshake takes about
0.1 s. On a real Pentium it will be many times slower - not measured.

On the other side there was always OpenSSL 3.0 (through Python) on the same
machine, with certificates of a test authority. **This code had not met any real
server on the Internet or the real API of a model yet.**

### Known limitations

- One set of algorithms (TLS 1.3, X25519, ChaCha20-Poly1305). A server that
  insists on AES-GCM, another curve or TLS 1.2 is refused.
- No check for revoked certificates (OCSP/CRL) and no name constraints
  (a certificate with such a constraint marked critical is refused).
- TLS works in the kernel, not in a separate process: a bug in it is a bug in the
  kernel.
- The API key is in a file as plain text; without file permissions any program
  can read it.
- On a processor without RDRAND, right after the first start, random numbers rest
  on timing alone.
- The chat does not show answers as they come (no streaming), blocks its window
  while waiting and remembers about 48 KB of a conversation.
- One HTTP request per connection; an answer for a program is at most 1 MB.

## 0.7 - sound and a design of further work (2026-11-10)

### Done

- **Intel HD Audio driver** (`kernel/src/audio.rs`): starting the controller,
  command and response queues, recognizing codecs, walking a codec's graph from
  every output socket to a converter and opening that path (power, selectors,
  amplifiers), playing 16-bit stereo at 44.1 and 48 kHz from a buffer refilled one
  half at a time.
- Commands: `sound` (card and outputs), `sound nodes` (the codec's own description
  of itself - material for supporting new models), `sound raw` (a single command
  to the codec), `volume`, `beep`, `play <file.wav>`.
- Volume in software, 30% by default.
- `tools/test.py --sound file.wav` records what the emulated card played;
  `tools/wavcheck.py` measures the recording (length, pitch, level).
- Clock in the emulator: the QEMU script passes the local time.
- Documents: `docs/DESIGN-1.0.md`, `docs/HARDWARE-UX582ZW.md`;
  `list-hardware.bat`.

### Checked in QEMU 8.2

`tools/check.sh`: 53 scenarios. New: a 1 kHz tone measured in the recording
(pitch, length, full level), the default volume of 30% gives a level of 30%, the
end of a sound is not cut off, another model of controller and codec, a WAV file
fetched from the network and played from the disk has 2.0 s, 660 Hz and the level
of the file.

The emulated codec has one output and one converter. On a real codec (dozens of
elements, several paths) the driver was not checked.

### Known limitations

- Playback only; one source at a time; user programs have no access to sound yet.
- No knowledge of particular codecs: speaker amplifiers connected outside the
  codec (common in laptops) will not be switched on.
- No interrupts: the position is checked every 10 ms.
- Plugging in headphones is not noticed; all outputs found play.

### Review of the sound driver (same day, after the first release)

Found and fixed:

- **The end of a sound was cut off.** The stream was stopped at the very moment
  the last sample left the buffer; what was still on its way through the card was
  lost. A tone of 340 ms lasted 311 ms in the recording, one of 500 ms 482 ms. Now
  about 85 ms of silence follow the last sample. After the fix nine lengths from
  50 to 2345 ms agree to within 1 ms.
- **A message from the codec at the wrong moment.** When a message the codec sent
  on its own initiative (such as a plug going in) came between a command and its
  answer, the driver sent the command again, and answers no longer matched
  questions. Now it waits for the right answer and discards leftovers before every
  command. The emulator sends no such messages, so this was checked only by
  reading the code.
- **Start-up time.** Every wait for the card took at least 10 ms; on a real codec
  (hundreds of commands) that would be several seconds. Now there is a short busy
  wait first. A codec that stops answering is not asked forever.
- **Newer Intel chips:** a card that presents itself with a signal processor
  (class 4.1) is accepted too, the traffic class of the link is set, and clock
  gating is switched off during the reset, without which codecs are sometimes not
  found. Cannot be checked in the emulator.
- **A card above 4 GB** is now recognized and reported as such instead of "no card
  found".
- Longer pauses after resetting the controller and codec (they were at the edge of
  the specification).
- Default volume lowered from 50% to 30%.

Also checked: all three emulated codecs on both emulated controllers; no jumps in
a recording of a 2.3 s tone.

Left open: nothing stops the sound of a program interrupted while playing (today
only the kernel's shell plays, and it cannot be interrupted; this must be settled
before user programs get sound); the position is read from a register that is
unreliable on some real controllers; no check whether the converter supports the
format asked for.

## 0.8 - looking after data (2026-11-10)

The goal: the first ten of the twenty features in `docs/FEATURES.md` - those that
could be built on the existing file system, cryptography and network.

### Done

- **Snapshots in KFS.** A list of up to 15 snapshots in the superblock, with
  a checksum of its own; disks from before this version mount unchanged. A third
  bitmap ("fresh" blocks that no snapshot holds) decides what may be freed by
  a change; when mounting, the trees of snapshots are walked before the current
  one and shared subtrees skipped. Paths `/.snapshots/n/...` lead to snapshots,
  read-only.
- **Freezing.** Changes are written to free blocks, but the superblock is not
  updated; `thaw` writes it, a restart returns to the old one.
- **Disk check** (`scrub`): reads every block of the current state and of
  snapshots, and gives the paths of files with a wrong checksum.
- **PBKDF2-HMAC-SHA256** and the format of sealed data (`crypto/seal.rs`): 100,000
  rounds, 16 bytes of salt, pieces of 64 KB encrypted with ChaCha20-Poly1305, each
  bound to its number, the header and a mark of the end. Commands `seal`,
  `unseal`.
- **Vault** (`vault`): one sealed file, `/etc/vault.sealed`; a password generator
  without bias (surplus values are rejected).
- **Connection log** (`net log`) and **network switch** (`net off`).
- **Approval of programs:** a built-in program is started from the disk only when
  its SHA-256 agrees with the copy in the kernel; others when their fingerprint is
  in `/etc/approved`. System calls refuse programs writes to `/bin`,
  `/etc/approved`, `/etc/trust`, `/etc/vault.sealed` and `/etc/seed`.
- `hash`, `dupes`; typing a passphrase without showing it.

### Checked in QEMU 8.2

`tools/check.sh`: 73 scenarios (53 earlier and 20 new), among them: an old version
of a file readable from a snapshot; a return to a snapshot that survived
a restart; the space of a deleted file coming back only when the snapshot is
dropped; frozen changes gone after a restart and kept after `thaw`; a disk that
was frozen and restarted passing the check; a damaged byte in the image reported
with the name of the file; SHA-256 agreeing with one computed outside; a 1 MB file
sealed, deleted and opened with the same checksum; a wrong passphrase opening
nothing; a program not approved, or changed after approval, not starting.
Self-test: 25/25.

### Known limitations

- Up to 15 snapshots; none made automatically.
- With snapshots, a block pointed to twice within one tree is no longer noticed
  (shared blocks are then normal).
- Freezing only for the current session.
- Protection of system paths is fixed in the kernel; real permissions will come
  with user accounts.
- The kernel's shell can still write to `/bin` (it is part of the kernel and works
  without restrictions).
- Sealing does not wipe the original; on an old processor PBKDF2 takes clearly
  longer than in the emulator (not measured).

## 0.9 - starting through UEFI (2026-12-28)

The goal: the first step of `docs/INTERNET.md` - to start on computers without
a BIOS, such as the target laptop.

### Done

- **UEFI loader** (`uefi/`, Rust, no libraries; about 7 KB): the firmware's
  structures described by hand through their offsets; reading
  `\KAIROS\KERNEL.BIN` and `\KAIROS\SYSTEM.KFS` from a FAT partition; choosing
  a GOP picture mode (the largest up to 1920x1200, otherwise the current one); the
  memory map converted to the format the kernel knows; taking over the computer
  (ExitBootServices); copying the kernel to 1 MB; going down from 64-bit to 32-bit
  protected mode through a small trampoline in a page of its own below 4 GB;
  jumping to the kernel.
- **The size of the kernel in memory** is written at the beginning of its file (the
  "KEND" mark): the loader checks that the firmware holds nothing where the kernel
  is to stand, and refuses to start, with a message, if it does.
- **Start-up structure "KBI2":** the upper half of the screen's address, the place
  of the file system image in memory, the kind of firmware. The BIOS loader and
  its shorter structure work unchanged.
- **Built-in 8x16 font** (256 characters of code page 437) from `tools/font.py`,
  used when there is no BIOS font.
- **Disk in memory:** the disk driver handles an image left by the loader; KFS
  mounts it when it finds no real disk.
- A new kind of area in the memory map: the loader's data (not to be given out,
  but mapped).
- `tools/build.py` builds `kairos-uefi.img` (partition table with an EFI partition,
  FAT); `tools/test.py --uefi` runs it under OVMF on a q35 board.
- Moved to the Rust 1.100 compiler (one renamed field in the target description).

### Checked in QEMU 8.2 with the OVMF firmware

Starting from an emulated stick through the firmware's xHCI controller, 64-bit
processor: 1920x1200 desktop, self-test 25/25, network card and ping, editing and
saving in Notes, a snapshot of files in memory, starting with 4 GB of memory.
`tools/check.sh`: 79 scenarios (73 earlier and 6 through UEFI).

Not run on a real computer with UEFI.

### Known limitations (most of them lifted in 0.10)

- Files in memory: at power-off everything returns to the state of the image.
- A screen above 4 GB or larger than 1920x1200 is not shown; devices with
  registers above 4 GB are out of reach.
- No text mode under UEFI: without a GOP picture only the serial port remains.
- The system clock still depends on the PIT, the keyboard on PS/2.
- The loader is not signed: Secure Boot must be off.
- The built-in font is rough; lines of frames do not always meet.

## 0.10 - USB and newer hardware (2026-12-28)

The goal: steps 2, 3, 4 and 6 of `docs/INTERNET.md`, that is everything that can be
prepared before the first try on the laptop.

### Done

- **Paging in two formats** (classic and PAE), one code; a 64 MB window for the
  screen; combined writes to screen memory (PAT).
- **Console and desktop on dense screens:** enlarging by whole numbers; a screen
  above 4 GB appears once paging is on, with what was written before.
- **`apic.rs`:** a check whether the clock ticks, and three ways to the rescue.
- **UEFI loader:** modes up to 3840x2400, only of the shape of a real screen; the
  trampoline in memory meant for code; CET and PCID off before leaving 64-bit
  mode.
- **`usb/`:** xHCI (rings, contexts, slots, recovery after a refusal), enumerating
  devices, hubs (with speed translation), HID, network (RNDIS, ECM, NCM), storage
  (SCSI over the bulk-only transport).
- **Network:** a card can appear and disappear while running.
- **Files on a stick:** a partition of type 4B; the stick is told to empty its
  buffer before and after the file system's header is written.
- **Interrupt lines** can have several owners.
- **`tools/telephone.py`:** a pretend telephone (usbredir protocol).

### Bugs found on the way

- NCM: two fields of the parameters were read from the wrong place. A self-test on
  the system's own data did not notice; the pretend telephone did.
- Waiting for the result of a transfer in a field of a structure held exclusively:
  the compiler rightly assumed that nobody would change it. Results are now kept
  outside the structure, and the controller is passed explicitly.
- One initial value other than zero moved the 40 KB grid of the console from zeroed
  memory into the kernel file.
- Under OVMF the loader chose a 2048x2048 mode as "the largest".
- On a 486 the check of the clock ended too early (a false alarm).

### Known limitations

- None of this has worked on real hardware yet.
- No MSI interrupts: when the firmware gives no interrupt line, USB is polled
  every 10 ms.
- HID only in the simple protocol; mice and tablets without it do not work.
- One network card at a time.
- DMA protection (VT-d) left on by the firmware is not handled.

## 0.11 - windows, terminal, chat (2026-12-28)

The first version made after remarks from using the system, not from the plan.

### First meetings with the real Internet

From the emulator on Windows: `https://example.org/` (HTTP 200) and
`https://api.anthropic.com/` (HTTP 404, which means that the encrypted connection
works), and after the release of 0.11 the first conversation with a real model
(`claude-opus-5-6`) in the chat window.

### Done

- **Terminal:** a history of lines with a scroll bar, wheel and Page Up; a long line
  goes on in the next row, also while typing; after a change of width everything,
  the history included, is laid out afresh. Command lines up to 1000 characters
  (an API key did not fit the old limit).
- **Windows:** changing size with the mouse; F11, a button and a double click to
  fill the desktop. Programs say whether they can change size (system calls 21 and
  22); the others are enlarged as a whole.
- **Mouse:** the wheel (PS/2 and USB).
- **Chat:** settings in the window, remembered; a scroll bar.
- **Emulator:** a 1920x1080 picture with at least 120 MB of memory, the `screen`
  command; the user's own permanent disk and updating the system in place (the
  kernel itself refreshes the copies of programs in `/bin` when the version
  changes); `paste-into-kairos.bat`.

### Known limitations

- The terminal breaks lines at any character, not between words (the chat breaks
  between words).
- The USB wheel assumes that the fourth byte of a report is the wheel; the simple
  protocol does not guarantee it.
- Without memory for a history (less than about 3 MB free) the terminal has
  a fixed size.

## 0.12 - font and kept conversations (2026-12-28)

### Done

- **Font:** typographic and mathematical signs, frames, Czech, Slovak, Romanian,
  Hungarian and Scandinavian letters; 54 emoji of its own, two cells wide, in
  color (`tools/font_extra.py`). Characters that only change their neighbors (skin
  tones, variants) take no space. An unknown character is an empty box, not
  a question mark.
- **Polish letters** under Alt switched on by default; the left Alt works too.
- **Chat:** conversations in `/home/chats`, a list (F5), a new conversation (F6).
  The file is added to, so it holds everything even when the oldest messages have
  dropped out of the program's memory.

### Bugs found on the way

- Windows turns the right Alt into Ctrl and Alt together, so "ć" was taken for
  Ctrl+C.

### Known limitations

- Chinese, Arabic, Cyrillic and the remaining emoji: an empty box.
- The chat shows Markdown (`**`, `#`) as it arrives.
- Conversations are not encrypted.

## 0.13 - English and Polish (2027-01-01)

### Done

- **Language of the interface:** English or Polish, for the desktop, windows,
  programs, help, messages and errors. Chosen in the menu or with `language`;
  kept in `/etc/language`; open windows are drawn again at once. Commands,
  file names, the start-up log, the self-test and the failure screen stay in
  English.
- **In the code** both texts stand next to each other: `tr!("File" | "Plik")`, and
  the same form in `kprintln!` and its relatives. The compiler checks that both
  take the same values. Programs ask for the language with system call 9.
- All documents and scripts translated into English; files renamed.

### Checked in QEMU 8.2

`tools/check.sh`: 117 results, no failures; four scenarios are new (Polish messages,
a restart, back to English, the menu). Self-test: 27/27. An image of 0.12
upgraded in place to 0.13.

### Known limitations

- Programs that only test the kernel's protection (`poke`, `peek`, `priv`, `deep`,
  `spin`) and `counter` write in English.
- Text already in the terminal is not translated.
