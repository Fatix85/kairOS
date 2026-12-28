#!/usr/bin/env python3
"""Builds the KairOS disk image.

  1. compiles the user programs and strips each to a flat image,
  2. compiles the kernel (which embeds those programs) the same way,
  3. assembles boot stage 2, telling it the kernel size,
  4. assembles boot stage 1, telling it the image size,
  5. creates the file system with the programs and a few starter files,
  6. glues everything into one file that can be written to a disk or a
     USB stick, or handed to an emulator.

Usage:  tools/build.py [--text] [--debug] [--size MB] [--out FILE]
  --size   image size in megabytes (default 16)
  --text   the boot loader always stays in 80x25 text mode
  --debug  panic messages include the source file and line number
"""

import argparse
import os
import re
import struct
import shutil
import subprocess
import sys
import zlib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
BUILD = ROOT / "build"
SECTOR = 512
STAGE2_SECTORS = 63
KERNEL_LBA = 1 + STAGE2_SECTORS
IMAGE_SIZE = 16 * 1024 * 1024
FS_LBA = 4096  # the file system starts 2 MB into the disk
BLOCK = 4096

# Starter files copied into the file system.
WELCOME = """Welcome to KairOS.

This file lives on the KairOS file system. Edit it, press F5 to save,
restart the machine, and it will still be here.

Keys in this editor
  arrows       move the cursor
  F5           save
  Backspace    delete the character before the cursor

To type accented letters, run "keys pl" or "keys de" in the terminal and
hold the right Alt key.
"""


class FileSystem:
    """Writes a KFS image. The format is described in kernel/src/fs.rs."""

    def __init__(self, total_blocks):
        self.total = total_blocks
        self.blocks = {}
        self.next = 2  # blocks 0 and 1 are the superblock slots
        self.root = {}

    def add(self, path, data):
        parts = [p for p in path.split("/") if p]
        directory = self.root
        for name in parts[:-1]:
            directory = directory.setdefault(name, {})
        directory[parts[-1]] = data

    def _allocate(self, content):
        block = self.next
        self.next += 1
        assert block < self.total, "the file system is full"
        self.blocks[block] = content.ljust(BLOCK, b"\0")
        return block

    def _store(self, kind, data):
        chunks = [data[i:i + BLOCK] for i in range(0, len(data), BLOCK)]
        assert len(chunks) <= (BLOCK - 32 - 4) // 8, "file too large for the build tool"
        extents = b""
        for chunk in chunks:
            padded = chunk.ljust(BLOCK, b"\0")
            extents += struct.pack("<II", self._allocate(padded), zlib.crc32(padded))
        # Level 0: the node points straight at its data blocks.
        node = struct.pack("<4sIQII", b"KNOD", kind, len(data), 0, len(chunks)).ljust(32, b"\0") + extents
        node = node.ljust(BLOCK - 4, b"\0")
        return self._allocate(node + struct.pack("<I", zlib.crc32(node)))

    def _store_dir(self, directory):
        data = b""
        for name in sorted(directory):
            child = directory[name]
            if isinstance(child, dict):
                kind, node = 2, self._store_dir(child)
            else:
                kind, node = 1, self._store(1, child)
            raw = name.encode()
            assert len(raw) <= 56, f"name too long: {name}"
            data += (struct.pack("<IBBH", node, kind, len(raw), 0) + raw).ljust(64, b"\0")
        return self._store(2, data)

    def image(self):
        root = self._store_dir(self.root)
        head = struct.pack("<4sQII", b"KFS2", 1, self.total, root).ljust(60, b"\0")
        self.blocks[0] = (head + struct.pack("<I", zlib.crc32(head))).ljust(BLOCK, b"\0")
        out = bytearray(self.next * BLOCK)
        for block, content in self.blocks.items():
            out[block * BLOCK:(block + 1) * BLOCK] = content
        return bytes(out)


def run(cmd, **kwargs):
    print("  $", " ".join(str(c) for c in cmd))
    subprocess.run(cmd, check=True, **kwargs)


UEFI_IMAGE_SIZE = 64 * 1024 * 1024
UEFI_PART_LBA = 2048
UEFI_KFS_LBA = 32 * 1024 * 1024 // SECTOR  # second partition: the system's files


def build_uefi(env, kernel, files, out, features=()):
    """A disk image for computers that start through UEFI. A FAT partition
    holds the loader, the kernel and a copy of the file system, which the
    loader places in memory; a second partition is the file system itself,
    used when the kernel can reach the stick."""
    extra = ["--features", ",".join(features)] if features else []
    run(["cargo", "build", "--release", *extra], cwd=ROOT / "uefi", env=env)
    loader = ROOT / "uefi" / "target" / "x86_64-unknown-uefi" / "release" / "bootx64.efi"
    staging = BUILD / "uefi"
    staging.mkdir(exist_ok=True)
    (staging / "KERNEL.BIN").write_bytes(kernel)
    (staging / "SYSTEM.KFS").write_bytes(files)

    image = bytearray(UEFI_IMAGE_SIZE)
    # Partition table: EF is the EFI system partition, 4B a KairOS file system.
    sectors = UEFI_KFS_LBA
    parts = [(0xEF, UEFI_PART_LBA, sectors - UEFI_PART_LBA), (0x4B, UEFI_KFS_LBA, UEFI_IMAGE_SIZE // SECTOR - UEFI_KFS_LBA)]
    for i, (kind, start, length) in enumerate(parts):
        entry = bytes([0x00, 0xFE, 0xFF, 0xFF, kind, 0xFE, 0xFF, 0xFF])
        entry += start.to_bytes(4, "little") + length.to_bytes(4, "little")
        image[0x1BE + i * 16:0x1CE + i * 16] = entry
    image[UEFI_KFS_LBA * SECTOR:UEFI_KFS_LBA * SECTOR + len(files)] = files
    image[0x1FE:0x200] = b"\x55\xAA"
    out.write_bytes(image)

    part = f"{out}@@{UEFI_PART_LBA * SECTOR}"
    quiet = dict(stdout=subprocess.DEVNULL)
    subprocess.run(["mformat", "-i", part, "-T", str(sectors - UEFI_PART_LBA), "-v", "KAIROS", "::"], check=True, **quiet)
    subprocess.run(["mmd", "-i", part, "::/EFI", "::/EFI/BOOT", "::/KAIROS"], check=True, **quiet)
    subprocess.run(["mcopy", "-i", part, str(loader), "::/EFI/BOOT/BOOTX64.EFI"], check=True, **quiet)
    subprocess.run(["mcopy", "-i", part, str(staging / "KERNEL.BIN"), "::/KAIROS/KERNEL.BIN"], check=True, **quiet)
    subprocess.run(["mcopy", "-i", part, str(staging / "SYSTEM.KFS"), "::/KAIROS/SYSTEM.KFS"], check=True, **quiet)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--text", action="store_true")
    parser.add_argument("--high-screen", action="store_true", help="test build: UEFI loader puts the screen above 4 GB")
    parser.add_argument("--debug", action="store_true")
    parser.add_argument("--out", default=str(BUILD / "kairos.img"))
    parser.add_argument("--size", type=int, default=IMAGE_SIZE // (1024 * 1024),
                        help="image size in MB (the file system gets all but the first 2 MB)")
    args = parser.parse_args()
    image_size = args.size * 1024 * 1024

    BUILD.mkdir(exist_ok=True)

    env = dict(os.environ, RUSTC_BOOTSTRAP="1")
    flags = [
        # No paths from the build machine in the finished binary.
        f"--remap-path-prefix={ROOT}=kairos",
        f"--remap-path-prefix={Path.home()}=x",
    ]
    if not args.debug:
        flags.append("-Zlocation-detail=none")
    env["RUSTFLAGS"] = " ".join(flags)

    # --- user programs -------------------------------------------------------
    run(["cargo", "build", "--release", "--bins"], cwd=ROOT / "user", env=env)
    user_out = BUILD / "user"
    user_out.mkdir(exist_ok=True)
    programs = sorted(p.stem for p in (ROOT / "user" / "src" / "bin").glob("*.rs"))
    for name in programs:
        elf = ROOT / "user" / "target" / "i586-kairos" / "release" / name
        run(["objcopy", "-O", "binary", str(elf), str(user_out / f"{name}.kxp")])

    # --- kernel --------------------------------------------------------------
    run(["cargo", "build", "--release"], cwd=ROOT / "kernel", env=env)

    elf = ROOT / "kernel" / "target" / "i586-kairos" / "release" / "kairos"
    kernel_bin = BUILD / "kernel.bin"
    run(["objcopy", "-O", "binary", str(elf), str(kernel_bin)])
    kernel = kernel_bin.read_bytes()
    kernel_sectors = (len(kernel) + SECTOR - 1) // SECTOR

    # --- boot loader ---------------------------------------------------------
    stage2_bin = BUILD / "stage2.bin"
    run([
        "nasm", "-f", "bin",
        f"-DKERNEL_SECTORS={kernel_sectors}",
        f"-DFORCE_TEXT={1 if args.text else 0}",
        "-o", str(stage2_bin), str(ROOT / "boot" / "stage2.asm"),
    ])
    stage1_bin = BUILD / "stage1.bin"
    run([
        "nasm", "-f", "bin",
        f"-DIMAGE_SECTORS={image_size // SECTOR}",
        f"-DFS_LBA={FS_LBA}",
        "-o", str(stage1_bin), str(ROOT / "boot" / "stage1.asm"),
    ])

    stage1 = stage1_bin.read_bytes()
    stage2 = stage2_bin.read_bytes()
    assert len(stage1) == SECTOR, "stage 1 must be exactly 512 bytes"
    assert len(stage2) == STAGE2_SECTORS * SECTOR, "wrong stage 2 size"

    # --- image ---------------------------------------------------------------
    image = bytearray(image_size)
    image[0:SECTOR] = stage1
    image[SECTOR:SECTOR + len(stage2)] = stage2
    start = KERNEL_LBA * SECTOR
    assert start + len(kernel) <= FS_LBA * SECTOR, "the kernel does not fit in the boot area"
    image[start:start + len(kernel)] = kernel

    # --- file system ---------------------------------------------------------
    fs = FileSystem((image_size - FS_LBA * SECTOR) // BLOCK)
    for name in programs:
        fs.add(f"/bin/{name}.kxp", (user_out / f"{name}.kxp").read_bytes())
    fs.add("/home/welcome.txt", WELCOME.encode())
    fs.add("/etc/keys", b"us\n")
    version = re.search(r'VERSION: &str = "([^"]+)"', (ROOT / "kernel" / "src" / "main.rs").read_text())[1]
    fs.add("/etc/version", version.encode())
    # Certificate authorities trusted for encrypted connections.
    roots = sorted((ROOT / "trust").glob("*.der"))
    fs.add("/etc/trust/roots.bundle", b"".join(root.read_bytes() for root in roots))
    fs_image = fs.image()
    image[FS_LBA * SECTOR:FS_LBA * SECTOR + len(fs_image)] = fs_image

    out = Path(args.out)
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_bytes(image)

    uefi_out = None
    if shutil.which("mformat") and shutil.which("mcopy"):
        uefi_out = out.with_name(out.stem + "-uefi.img")
        build_uefi(env, kernel, bytes(image[FS_LBA * SECTOR:]), uefi_out, ["high-screen"] if args.high_screen else ())

    print()
    print(f"  programs: {', '.join(programs)}")
    print(f"  kernel:   {len(kernel)} bytes ({kernel_sectors} sectors)")
    print(f"  files:    {len(fs_image) // 1024} KB used of {fs.total * BLOCK // 1024} KB")
    print(f"  image:    {out} ({len(image) // 1024} KB)")
    if uefi_out:
        print(f"  UEFI:     {uefi_out} ({uefi_out.stat().st_size // 1024} KB)")
    else:
        print("  UEFI:     skipped (mtools not installed)")


if __name__ == "__main__":
    try:
        main()
    except subprocess.CalledProcessError as error:
        sys.exit(f"Build failed: {error}")
