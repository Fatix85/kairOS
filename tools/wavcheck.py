#!/usr/bin/env python3
"""Describes the sounds in a WAV file recorded by the emulator: for each
stretch of sound its length, pitch (from zero crossings) and peak level.
Used by tools/check.sh to verify what KairOS actually played."""
import struct
import sys
import wave

w = wave.open(sys.argv[1])
rate, channels, frames = w.getframerate(), w.getnchannels(), w.getnframes()
data = struct.unpack("<%dh" % (frames * channels), w.readframes(frames))[::channels]
start, quiet = None, 0
for i, value in enumerate(data + (0,) * rate):
    if abs(value) > 200:
        if start is None:
            start = i
        quiet = 0
    elif start is not None:
        quiet += 1
        if quiet > rate // 50:  # 20 ms of silence ends a sound
            end = i - quiet
            piece = data[start:end]
            crossings = sum(1 for a, b in zip(piece, piece[1:]) if a < 0 <= b)
            print(f"sound: {(end - start) * 1000 // rate} ms, {crossings * rate // max(end - start, 1)} Hz, peak {max(map(abs, piece))}")
            start = None
