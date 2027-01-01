# The way to the Internet on a real laptop

As of version 0.12. The goal: KairOS running on an ASUS Zenbook Pro Duo
(UX582ZW) is connected to the Internet and the chat with a model works on it.

In the emulator this has worked since version 0.6: QEMU imitates a wired
network card and lets the system out through the host. The laptop has no
Ethernet socket, only UEFI and an Intel Wi-Fi card, so the way is longer. The
steps are arranged so that as much as possible can be checked in the emulator
before the hardware is tried.

| Step | What | Why | Can be checked in the emulator | State |
|---|---|---|---|---|
| 1 | Starting through UEFI from a stick: loader, picture from GOP, own font, files in memory | the laptop has no BIOS; nothing works without this | yes (OVMF) | **done (0.9)** |
| 2 | Devices and screen above 4 GB (PAE paging), pictures up to 3840x2400 with enlarging, a spare clock in the processor, working without the old interrupt controller | on this laptop the screen and USB controller most likely lie above 4 GB, the screen has 3840x2160 pixels, and the old clock may be off | yes | **done (0.10)** |
| 3 | USB: xHCI controller, hubs, keyboards and mice, plugging in while running | the mouse; a spare keyboard; needed for step 4 | yes | **done (0.10)** |
| 4 | A network card on USB: a telephone on a cable (RNDIS, NCM) or an Ethernet adapter (ECM, NCM) | Internet without a Wi-Fi driver; the telephone itself connects to Wi-Fi or LTE | yes (QEMU's card and a pretend telephone) | **done (0.10)** |
| 5 | A try on the laptop: start from the stick, network through a telephone, chat | the first meeting with real hardware, where differences from the emulator will show | no | **next** - see `docs/LAPTOP-TRIAL.md` |
| 6 | The stick as a disk | so that settings (the API key) and files survive a power-off | yes | **done (0.10)** |
| 7 | Wi-Fi, the part common to all cards: 802.11 networks, WPA2 login, encryption of frames | needed for any card | only with test vectors | - |
| 8 | Wi-Fi, a driver for the Intel AX211 card with its firmware | real Wi-Fi without a telephone | **no** - only on the laptop | - |

## Step 1 in detail

- `uefi/` is the UEFI loader (64-bit, no libraries): it reads the kernel and
  the file system image from a FAT partition, chooses a picture mode, gets the
  memory map, takes the computer over from the firmware, returns to 32-bit mode
  and jumps to the kernel.
- The kernel receives the same start-up structure as from the BIOS loader,
  a few fields longer.
- A font is built into the kernel (`tools/font.py`), as UEFI has no BIOS font to
  copy.
- A copy of the files is loaded into memory. Everything works as on a disk,
  snapshots included, but changes are gone at power-off. Since step 6 it is used
  only when the stick cannot be reached.
- `tools/build.py` also builds `kairos-uefi.img`, to be written to a stick;
  `tools/test.py --uefi` runs it under the OVMF firmware.

## Steps 2, 3, 4 and 6 in detail

- **PAE:** page tables in two formats, chosen at start-up. On processors since
  the Pentium Pro, devices and the screen may lie above 4 GB; Pentiums and older
  ones keep the classic format.
- **Picture:** up to 3840x2400; a dense screen is enlarged a whole number of
  times (4K twice, giving a 1920x1080 desktop). Writes to the screen are
  combined (PAT), so that 4K is not sluggish.
- **Clock:** if the old chip does not tick, the system opens its way through the
  local APIC; if that does not help, it uses the clock in the processor. Without
  the old interrupt controller the keyboard goes through the I/O APIC.
- **USB:** several xHCI controllers at once (the laptop has at least two), taken
  over from the firmware; hubs behind hubs; plugging in and out while running.
  Keyboards and mice use the simple ("boot") protocol.
- **Network over USB:** RNDIS, ECM and NCM. `usb net ...` forces one of them.
- **Stick:** the second partition of the image is an ordinary KFS file system.
  Pulled out and put back, it returns to work by itself.

The dress rehearsal in the emulator (in `tools/check.sh`): UEFI, a 3840x2160
screen, the old clock, old interrupt controller and PS/2 all off, files on the
stick, a network from a pretend telephone, a restart, and a conversation in the
chat window over TLS with a test server.

## What to expect in step 5

Things the emulator does not show and the laptop may:

- **Secure Boot** must be switched off: the loader is not signed.
- **The built-in keyboard** works if the laptop presents it as PS/2 (ASUS laptops
  usually do). If not, a USB keyboard is needed.
- **DMA protection** (VT-d): if the firmware leaves it on, USB controllers cannot
  reach memory and will not start. The system does not handle this yet; it can
  usually be switched off in the UEFI settings.
- **Thunderbolt controllers** may make it necessary to use another USB socket.
- **Real telephones and sticks** have quirks of their own; the pretend telephone
  knows only the documented ones.
- **The second screen** will not be used.

A few rounds of "try, photograph the screen, correct" should be expected.
