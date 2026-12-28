#!/usr/bin/env python3
"""Makes kernel/src/font8x16.bin: the 256 glyphs of code page 437, 8x16
pixels each, drawn from the free font DejaVu Sans Mono.

The kernel normally copies its font from the BIOS. A computer started
through UEFI has no BIOS font to copy, so the kernel carries this one.
Run by hand when the font should change; the build only reads the result.
"""
import pathlib
import sys

from PIL import Image, ImageDraw, ImageFont

FONT = "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf"
out = pathlib.Path(__file__).resolve().parent.parent / "kernel/src/font8x16.bin"
font = ImageFont.truetype(FONT, 13)
ascent, descent = font.getmetrics()

data = bytearray()
for code in range(256):
    char = bytes([code]).decode("cp437")
    # The first 32 codes are pictures in code page 437 (faces, arrows...).
    if code < 32 or code == 127:
        char = "\u0000\u263a\u263b\u2665\u2666\u2663\u2660\u2022\u25d8\u25cb\u25d9\u2642\u2640\u266a\u266b\u263c\u25ba\u25c4\u2195\u203c\u00b6\u00a7\u25ac\u21a8\u2191\u2193\u2192\u2190\u221f\u2194\u25b2\u25bc"[code] if code < 32 else "\u2302"
    cell = Image.new("L", (8, 16), 0)
    if char != "\u0000":
        ImageDraw.Draw(cell).text((0, 12 - ascent), char, fill=255, font=font)
    for y in range(16):
        row = 0
        for x in range(8):
            if cell.getpixel((x, y)) >= 85:
                row |= 0x80 >> x
        data.append(row)
out.write_bytes(data)
print(f"{len(data)} bytes -> {out}")

if len(sys.argv) > 1:  # a picture of the whole font, for a look
    sheet = Image.new("L", (32 * 9 * 3, 8 * 17 * 3), 40)
    for code in range(256):
        for y in range(16):
            for x in range(8):
                if data[code * 16 + y] & (0x80 >> x):
                    px, py = (code % 32) * 27 + x * 3, (code // 32) * 51 + y * 3
                    for dx in range(3):
                        for dy in range(3):
                            sheet.putpixel((px + dx, py + dy), 255)
    sheet.save(sys.argv[1])
