# The first try on a laptop

For a computer with UEFI, such as the ASUS Zenbook Pro Duo (UX582ZW). The system
has not been run on any real computer yet, so every result is worth having -
a black screen too.

## What is needed

- a USB stick (any, from 128 MB; **it is overwritten completely**),
- an Android telephone and a USB data cable, for the Internet. An iPhone will
  not do: it uses a protocol of its own that KairOS does not know. A USB Ethernet
  adapter can take the telephone's place,
- a second telephone or a camera to photograph the screen.

## What the system does to the laptop's disk

Nothing. It has no driver for NVMe disks, so it does not see the internal one.
It writes only to a KairOS partition on a stick, and does not change other USB
sticks and disks (checked in `tools/check.sh`).

## Preparation

1. Write `images/kairos-0.12-frania-uefi.img` to the stick with balenaEtcher or
   Rufus ("DD image" mode).
2. In the laptop's UEFI settings (F2 at start-up) switch off **Secure Boot**. If
   the Windows disk is encrypted with BitLocker, write its recovery key down
   first: Windows may ask for it after this change.
3. Plug the stick in, switch the laptop on and choose the stick from the boot
   menu (on ASUS laptops usually Esc at start-up).

## What should be seen

1. A few lines from the loader: size of the kernel, files and screen, ending
   with `Starting the kernel.`
2. A list of `[ ok ]` lines, one for each part of the system.
3. The desktop with a terminal window.

Then, in the terminal, one after another:

| Command | What it tells |
|---|---|
| `system` | processor, screen, which clock is running |
| `usb` | USB controllers and devices |
| `pci` | every device on the board |
| `disk` | where the files are: it should say `on a USB stick` |
| `test` | self-test; it should end with `Result: 27/27` |

## Internet and chat

1. Connect the telephone with the cable and switch on USB tethering in it
   (Settings, Network, Hotspot and tethering, USB tethering).
2. After a few seconds `net` should show an address, and
   `fetch https://example.org/` should fetch the page.
3. API key and chat: see "Talking to a model" in the README. The key stays on the
   stick, unencrypted: whoever has the stick has the key. A separate key with
   a low limit is a good idea for this.

When the telephone is listed by `usb` but there is no network, `usb net rndis`,
`usb net ncm` or `usb net ecm` changes the way the system talks to it.

## When something does not work

| What is seen | What it most likely means |
|---|---|
| The laptop does not offer the stick in the menu | Secure Boot is still on, or the stick was not written as a disk image |
| `KairOS cannot start: ...` | the loader itself says what is missing |
| It stays at `Starting the kernel.`, or the screen is black | the kernel did not start, or there is no picture |
| The list of `[ ok ]` lines stops | the last line tells which part failed |
| The desktop is there, the keyboard is silent | the built-in keyboard does not look like PS/2; plug in a USB one |
| `Clock: nothing ticks` | no clock works |
| A red screen | the kernel failed; the numbers on it point to the place |

The most useful thing is a photograph of the whole screen at the moment the
system stands still. To switch off, hold the power button.
