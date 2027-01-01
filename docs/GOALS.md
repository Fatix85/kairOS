# KairOS - goals and decisions

First written down on 2026-11-09, when the project began; updated since.

## Goal

A hobby operating system for PCs that is entirely its own:

- written from scratch - not a Linux distribution and not a clone of an
  existing system,
- small and economical, working on old hardware too (PCs made after 2000),
- with a graphical interface,
- private and secure by construction,
- with a language model as part of the system: a conversation over an API,
  and in time the ability to make applications inside the running system.

## Name

- **KairOS** - the system (Greek *kairos*, "the right moment").
- **Frania** - the code name, after a Polish washing machine of the simplest
  kind: indestructible and without needless electronics.

## Decisions

| Subject | Decision |
|---|---|
| Browser | No Chromium and no browser at all. A native API client is enough to talk to a model. |
| Language models | Over an API: Claude, or any server that speaks the OpenAI format. No local engine in the first versions. |
| Architecture | One code base. A 32-bit kernel now, from the Pentium up; since 0.9 it also starts through UEFI. A 64-bit build is left for later. |
| Programming language | Rust plus as little assembly as possible. |
| Target hardware | The code is written for the architecture, not for one machine. The test machine is an ASUS Zenbook Pro Duo (`docs/HARDWARE-UX582ZW.md`). |
| Language of the system | Commands, program names and comments in the code are English. The interface is English or Polish (since 0.13); in the code both texts stand side by side. Keyboard layers for letters with accents: `keys us\|de\|pl`. |
| Language of the documents | English since January 2027 (Polish before). |
| Working without a mouse | As on UEFI screens: everything can be done with the keyboard alone (function keys, arrows, Enter, Esc), a legend of keys is always visible at the bottom, and F12 turns the arrows into a pointer with Space as its button. A mouse works alongside. |
| Openness | The code has been public since December 2026 (github.com/Fatix85/kairOS, MIT license). The formats remain the system's own: boot protocol, program format, file system, system calls. |

## Intended architecture

What exists today is a small monolithic kernel with user programs in ring 3.
The direction it is meant to take:

- **Kernel:** drivers moved out of the kernel, step by step.
- **Permissions:** an application gets only what it was given. One without
  permission to use the network has no way to send data. (The earlier idea of
  having no accounts at all has given way to simple accounts;
  see `docs/DESIGN-1.0.md`.)
- **Applications:** a small compiler or interpreter on board, so that a model
  can write and run programs on the spot.
- **Disk:** snapshots and checksums (done), encryption of everything, a core of
  the system that is read-only.
- **Network:** no listening ports, a log of connections and a switch (done),
  a list of permitted addresses per application.
- **Interface:** drawn in software on a framebuffer, without GPU drivers.
- **The model as a service of the system:** any application can ask for it;
  it works in transactions, and everything it does can be undone.
- **Encrypted connections:** at first a ready-made TLS library (BearSSL) was
  planned; since version 0.6 the system has had its own TLS 1.3 and its own
  cryptography.

## Targets in numbers

- a kernel below 1 MB (now about 520 KB, built-in programs included), the
  whole system without a model below 32 MB,
- from start to desktop in 3 seconds (not measured on real hardware),
- working in 64 MB of memory (now: 8 MB, comfortable from 32 MB).

## Out of scope

GPU acceleration and running programs made for other systems. Wi-Fi was on
this list at first; it is now the last step of `docs/INTERNET.md`.

## Limits of its security

- Code that few people know raises the cost of an attack but does not rule it
  out; protection has to come from construction.
- The board's firmware (and Intel ME) stays underneath, out of control.
- Everything given to a model over an API leaves the machine. Full privacy
  needs a server of one's own.
- An agent with access to files and to running code is the largest risk of
  all: it will have limits, and its actions will need approval.

## Versions

| Version | Scope |
|---|---|
| 0.1 "Frania" | boot loader, kernel, console, interrupts, keyboard, memory, shell |
| 0.2 | paging, threads and a scheduler, programs in ring 3, system calls, the first desktop |
| 0.3 | a desktop for mouse and keyboard, menu, task bar, windows of user programs, four windowed applications |
| 0.4 | ATA disks, the KFS file system, programs from the disk, text editor, file manager, remembered settings; 0.4.1: files up to about 500 GB, reading and writing in parts, `disk grow` |
| 0.5 | network: PCI, Intel e1000 and Realtek RTL8139 cards, ARP, IPv4, ICMP, UDP, DHCP, DNS, TCP, HTTP |
| 0.6 | own cryptography, TLS 1.3 with certificate checks, HTTPS, a network call for programs, a chat window for models |
| 0.7 | sound: Intel HD Audio, playing WAV files |
| 0.8 | snapshots, freezing, disk check, file encryption, password vault, connection log, approval of programs |
| 0.9 | start through UEFI: own loader, a font in the kernel, a file system in memory |
| 0.10 | PAE, 4K screens, the processor's clock; USB: keyboards, mice, hubs, sticks, network through a telephone |
| 0.11 | terminal with a history, windows of any size, chat settings, updates in place |
| 0.12 | a fuller font and emoji, Polish letters on the keyboard from the start, kept conversations |
| 0.13 | the interface in English or Polish |

What comes next: `docs/DESIGN-1.0.md` (order of versions) and
`docs/INTERNET.md` (the laptop).

Milestones: since 0.6 there has been a conversation with a model in the
system; after 1.0 the system is to be developed from inside itself.
