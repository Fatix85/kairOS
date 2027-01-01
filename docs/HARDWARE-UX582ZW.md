# KairOS on the ASUS Zenbook Pro Duo 15 OLED (UX582ZW)

Written on 2026-11-10, updated for version 0.12. The hardware data comes from
Windows (processor, graphics, Wi-Fi, disk, memory) and from public descriptions
of the model. Items marked "to be confirmed" need the list of devices of this
very machine, which `list-hardware.bat` writes to `hardware.txt`.

## What is in it and what it needs

| Part | What it is | What KairOS needs | Can be checked in the emulator | State |
|---|---|---|---|---|
| Start | UEFI, no Legacy/CSM mode | UEFI loader, picture from GOP instead of VBE, memory map from UEFI, a font of its own | yes (OVMF) | there since 0.9; not tried on the laptop |
| Processor | Core i9-12900H, 14 cores | works in 32-bit mode on one core; the others need SMP support | yes | one core: there |
| Memory | 32 GB | the kernel uses up to 1 GB | yes | in part |
| Disk | Micron 3400, NVMe, 953 GB | an NVMe driver; starting from a stick leaves Windows alone | yes | missing, on purpose for now |
| Main screen | 15.6" OLED, 3840x2160 by specification, through Intel Iris Xe | the picture set by UEFI (GOP) is enough; changing the resolution needs an Iris Xe driver | GOP: yes | there since 0.10; not tried on the laptop |
| Second screen (ScreenPad Plus) | 14", 3840x1100 by specification, also through Iris Xe | an Intel graphics driver that switches on the second output; UEFI usually gives one picture | **no** | missing; the hardest item after Wi-Fi |
| NVIDIA RTX 3070 Ti | separate chip | nothing: the Intel chip drives the screens | - | not needed |
| Keyboard | built-in; ASUS laptops usually present it as PS/2 | the present PS/2 driver if so, otherwise I2C-HID | PS/2: yes | to be confirmed |
| Touchpad | usually I2C-HID | ACPI, a driver for Intel's I2C, HID | no | missing |
| Mouse with a USB receiver | USB HID | xHCI and HID | yes | there since 0.10; not tried on the laptop |
| Sound | Intel HD Audio with a Realtek codec (ALC294 by descriptions) | the HD Audio driver; built-in speakers may need an amplifier switched on in a way specific to the model | controller: yes; this codec: no | general driver: there; speakers: to be confirmed |
| Wi-Fi | Intel AX211 | a driver with Intel's firmware, WPA2/WPA3 | no | missing; a telephone or Ethernet adapter on USB instead (since 0.10) |
| Bluetooth | part of the AX211 | USB and a Bluetooth stack | no | missing |
| Ethernet | no socket | - | - | - |
| USB | xHCI, two Thunderbolt 4 ports, one USB-A | xHCI driver | yes | there since 0.10; not tried on the laptop |
| Battery, function keys, brightness | embedded controller through ACPI | an ACPI interpreter | in part | missing |
| Camera, card reader | - | - | - | not planned |

## Resolution

- **Main screen:** the system uses the largest mode the firmware offers, up to
  3840x2400. On a 4K screen everything is enlarged twice, which gives the
  working area of a 1920x1080 screen with readable letters.
- **Speed:** a full 4K picture is 33 MB, drawn without acceleration. Only the
  parts that changed are copied, with writes combined. How fast this is on the
  laptop has not been measured.
- **Second screen:** only with an Iris Xe driver. UEFI gives one picture; what
  the ScreenPad shows meanwhile will be seen at the first try.

## A 32-bit kernel on a 64-bit machine

UEFI hands the computer over in 64-bit mode, and the registers of some devices lie
above 4 GB. The first plan was a 64-bit build of the kernel. A shorter way was
taken instead: the loader switches the processor back to 32-bit mode and starts
the usual kernel, which reaches devices above 4 GB through extended paging (PAE).
That is enough for the Internet and the chat. A 64-bit kernel remains for later;
it is needed for more than 1 GB of memory and makes sense together with using all
cores.

## Order of work for this machine

1. Start through UEFI, screen and devices above 4 GB, enlarging - done.
2. xHCI and HID: mouse, spare keyboard - done.
3. The stick as a disk - done.
4. Network through a telephone or Ethernet adapter on USB - done.
5. The first try on the laptop, with corrections - next.
6. Sound on this codec: the headphone socket first, then the speakers.
7. NVMe - only once there is a partition for KairOS and an installer.
8. Second screen (Iris Xe), touchpad (I2C), battery (ACPI).
9. Wi-Fi.

Items 6, 8 and 9 can be finished only on the laptop itself: try, look at the
result (`pci`, `sound nodes`), correct.

## Safety of trying it on real hardware

- KairOS starts from a stick and has no NVMe driver, so it has no way to reach
  the disk with Windows. When that driver is written, it will write only to
  a partition marked for KairOS.
- The kernel does not write UEFI settings or the firmware of any chip.
- Volume is limited in software (30% by default), and the first tries of sound
  are to be made with headphones, not speakers.
- Before the first try: a copy of important data. On a computer with BitLocker
  switched on, changing the order of start-up may make Windows ask for the
  recovery key.
