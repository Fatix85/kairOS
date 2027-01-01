# Design: the way to a comfortable system (KairOS 1.0)

First written on 2026-11-10, updated for version 0.12. This document describes
what KairOS lacks for everyday use and how the missing parts are meant to work.
It is a design: what has been done since is marked; the rest is not written yet.

## 1. Users and logging in

- **Accounts** in `/etc/users`: name, number, home folder, salt and hash of the
  passphrase. The hash is computed with PBKDF2-HMAC-SHA256 (already in the
  kernel) and many rounds, so that guessing is slow.
- **Two kinds of accounts:** an administrator, who may change the system, and an
  ordinary user. The installer creates the first one.
- **A login screen** instead of the desktop after start-up: list of accounts,
  passphrase, keyboard layer, clock. After three failures a growing pause.
- **Locking the screen** (by key and when idle) and logging out; logging out
  closes the user's programs.
- The text terminal (mode without graphics) asks for the same.

## 2. Permissions

The principle: simple and tight, without inheriting the history of Unix.

- **Every file has an owner** and one of three settings: private, readable by
  all, shared. They are stored in the KFS node.
- **Files of the system** (`/bin`, `/etc`, `/etc/trust`) belong to the system; only
  the administrator changes them, after giving the passphrase.
- **Every program runs as a particular user** and sees only what that user does.
- **Permissions of programs**, independent of the user: network, files outside
  their own data folder, sound, starting other programs. A program declares them
  in its header; the system asks at the first start and remembers the answer.
  A program without permission for the network sends nothing, even if it is
  faulty or ill-intentioned.
- **Secrets** (the API key): a separate store from which an entry is given only
  to the program the user names. No more keys in ordinary files.
- **Encryption of the home folder** with a key derived from the passphrase
  (ChaCha20-Poly1305 at the level of KFS blocks): a disk taken out of the computer
  reveals nothing.

## 3. Desktop

- Changing the size of windows and filling the desktop - done in 0.11. Snapping
  to edges.
- Several windows per program; dialogs (open or save a file, ask for permission).
- A clipboard, dragging files between windows.
- On the bar: date, network, volume, battery, keyboard layer.
- Notifications (a short message in the corner) instead of windows that interrupt.
- Wallpaper, a light and a dark theme. Enlarging on dense screens - done in 0.10.
- Fonts of variable width. A wider set of characters - done in 0.12.

## 4. Basic programs

- **Settings:** accounts, keyboard, language, date and time zone, network, sound,
  screen, trusted authorities, permissions of programs.
- **Files:** copying, moving, renaming, a waste bin, properties.
- **Text editor** with selection, clipboard, searching, undo.
- **Document editor** (bold, headings, lists) with its own format and export to
  plain text.
- **Picture viewer**, **sound player** (WAV; a compressed format later),
  **alarm clock**.
- **Web browser** in a basic form: HTML with text, links and pictures, no
  JavaScript.
- **Terminal** as an ordinary program, not part of the kernel.
- **System monitor** with a list of programs that can be closed.

## 5. Foundations for programs

- File handles (open, read, write, close) instead of operations on paths;
  input and output streams; joining programs together.
- Memory given to programs on demand (today: a fixed size).
- Network sockets for programs (today: whole HTTP requests only).
- Sound for programs, mixing several sources.
- All processor cores (today: one).
- A programmer's library with documentation - the basis for programs that a model
  will write inside the system.

## 6. Power, time, order

- Switching off and restarting through ACPI; sleep; battery; closing the lid.
- Time zones and daylight saving; setting the clock from the network.
- A system log (`/var/log`) with a viewer; reports of failed programs written to
  a file, not only to the screen.
- Automatic snapshots ("take the system back an hour").

## 7. Installation and updates

- **An installer** run from a stick: choice of disk or partition, creating KFS,
  copying the system, the first account, a UEFI boot entry. Next to Windows, on
  a separate partition; never without explicit confirmation.
- **Updates** as a signed image: the new kernel is placed next to the old one,
  which comes back when the start fails. (In the emulator `run-in-qemu.bat`
  already replaces the system on the user's disk, without signatures.)
- **Packages:** one file with a program, its description and the permissions it
  asks for, signed by its author.

## 8. The model in the system (the goal of it all)

- A chat with tools: reading and writing files in a chosen folder, running
  programs, looking at the result.
- A compiler or interpreter working inside KairOS, so that a program written by
  the model can be built and run without another computer.
- Anything the model does outside its working folder needs the user's consent;
  a full record of what it did.

## Order

Versions up to 0.12 are described in `docs/WORK-LOG.md`. After 0.10 the order was
changed by what using the system showed: the terminal, windows and chat came
before accounts.

| Stage | Scope |
|---|---|
| A | users, login screen, file permissions, permissions of programs, encryption of the home folder |
| B | file handles, memory on demand, sockets and sound for programs; the terminal as a program |
| C | desktop: clipboard, dialogs, status bar; the Settings program; timeline of files |
| D | ACPI: switching off, battery; time zones; system log |
| E | installer, signed updates, differential backup |
| 1.0 | tools for the model, an interpreter in the system |
| separately | the laptop: corrections after the first try, Wi-Fi, second screen, touchpad, Bluetooth; NVMe, all cores, 64-bit kernel, web browser, VPN |

The target hardware and the priorities it sets: `docs/HARDWARE-UX582ZW.md`.
