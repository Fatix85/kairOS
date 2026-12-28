#!/usr/bin/env python3
"""Test name server: answers every A query with one fixed address, except
names under "missing.", which do not exist. Used by tools/check.sh."""
import socket
import struct
import sys

address = sys.argv[1] if len(sys.argv) > 1 else "10.0.2.2"
sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
sock.bind(("127.0.0.1", 53))
while True:
    query, peer = sock.recvfrom(512)
    end = query.index(b"\x00", 12) + 5
    question = query[12:end]
    missing = question.startswith(b"\x07missing")
    flags = 0x8183 if missing else 0x8180
    reply = query[:2] + struct.pack(">HHHHH", flags, 1, 0 if missing else 1, 0, 0) + question
    if not missing:
        # Compressed name pointing at the question, type A, class IN, TTL 60.
        reply += b"\xc0\x0c" + struct.pack(">HHIH", 1, 1, 60, 4) + socket.inet_aton(address)
    sock.sendto(reply, peer)
