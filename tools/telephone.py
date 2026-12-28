#!/usr/bin/env python3
"""A pretend telephone that shares its connection over USB, for tests.

QEMU has a USB network adapter, but only a simple one. This program plays a
high-speed device with the habits of real telephones: NCM or RNDIS, several
Ethernet frames packed into one transfer, answers that are not ready at
once. It joins an emulated computer through QEMU's usb-redir device (the
usbredir protocol) and passes the frames on to QEMU's network in UDP
packets.

Usage: telephone.py ncm|rndis SOCKET UDP_LISTEN UDP_SEND
       tools/test.py --telephone ncm ...    does all of the wiring
"""
import os
import select
import socket
import struct
import sys

HELLO, CONNECT, INTERFACES, ENDPOINTS = 0, 1, 4, 5
RESET, SET_CONFIGURATION, GET_CONFIGURATION, CONFIGURATION_STATUS = 3, 6, 7, 8
SET_ALTERNATE, GET_ALTERNATE, ALTERNATE_STATUS = 9, 10, 11
START_INTERRUPT, STOP_INTERRUPT, INTERRUPT_STATUS, CANCEL = 15, 16, 17, 21
CONTROL, BULK, INTERRUPT = 100, 101, 103
OK, CANCELLED, STALL = 0, 1, 4
CAPABILITIES = 1 << 1 | 1 << 4 | 1 << 5 | 1 << 6  # version, packet sizes, long ids, long bulk

BULK_IN, BULK_OUT, NOTICE = 0x81, 0x02, 0x83
HOST_ADDRESS = "02AA00BB1234"


def text(s):
    data = s.encode("utf-16-le")
    return bytes([len(data) + 2, 3]) + data


def endpoint(address, kind, packet, interval):
    return struct.pack("<BBBBHB", 7, 5, address, kind, packet, interval)


class Telephone:
    def __init__(self, kind, path, listen, send):
        self.kind = kind
        self.udp = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        self.udp.bind(("127.0.0.1", listen))
        self.udp_to = ("127.0.0.1", send)
        server = socket.socket(socket.AF_UNIX)
        server.bind(path)
        server.listen(1)
        self.link, _ = server.accept()
        self.input = b""
        self.waiting = []    # bulk-in requests: (id, length)
        self.frames = []     # frames for the computer
        self.answers = []    # RNDIS answers not yet fetched
        self.delay = 0       # how often to say "not ready" first
        self.alternate = 0
        self.sequence = 0
        self.largest = 1     # most frames packed into one transfer

    # --- description --------------------------------------------------------

    def device(self):
        return struct.pack("<BBHBBBBHHHBBBB", 18, 1, 0x200, 0, 0, 0, 64, 0x18D1, 0x4EE3, 0x100, 1, 2, 0, 1)

    def configuration(self):
        if self.kind == "ncm":
            body = struct.pack("<BBBBBBBBB", 9, 4, 0, 0, 1, 2, 0x0D, 0, 0)
            body += bytes([5, 0x24, 0, 0x10, 1, 5, 0x24, 6, 0, 1])
            body += struct.pack("<BBBBIHHB", 13, 0x24, 0x0F, 5, 0, 1514, 0, 0)
            body += struct.pack("<BBBHB", 6, 0x24, 0x1A, 0x100, 0)
            body += endpoint(NOTICE, 3, 16, 9)
            body += struct.pack("<BBBBBBBBB", 9, 4, 1, 0, 0, 0x0A, 0, 1, 0)
            body += struct.pack("<BBBBBBBBB", 9, 4, 1, 1, 2, 0x0A, 0, 1, 0)
        else:
            body = struct.pack("<BBBBBBBBB", 9, 4, 0, 0, 1, 0xE0, 1, 3, 0)
            body += bytes([5, 0x24, 0, 0x10, 1, 5, 0x24, 1, 0, 1, 4, 0x24, 2, 0, 5, 0x24, 6, 0, 1])
            body += endpoint(NOTICE, 3, 8, 9)
            body += struct.pack("<BBBBBBBBB", 9, 4, 1, 0, 2, 0x0A, 0, 0, 0)
        body += endpoint(BULK_IN, 2, 512, 0) + endpoint(BULK_OUT, 2, 512, 0)
        return struct.pack("<BBHBBBBB", 9, 2, 9 + len(body), 2, 1, 0, 0x80, 250) + body

    # --- usbredir --------------------------------------------------------------

    def send(self, kind, number, header, data=b""):
        body = header + data
        long_ids = kind != HELLO
        self.link.sendall(struct.pack("<IIQ" if long_ids else "<III", kind, len(body), number) + body)

    def introduce(self):
        self.send(HELLO, 0, b"pretend telephone".ljust(64, b"\0"), struct.pack("<I", CAPABILITIES))

    def connect(self):
        pad = lambda values, fill: bytes(values) + bytes([fill]) * (32 - len(values))
        first = (2, 0x0D, 0) if self.kind == "ncm" else (0xE0, 1, 3)
        second = (0x0A, 0, 1) if self.kind == "ncm" else (0x0A, 0, 0)
        self.send(INTERFACES, 0, struct.pack("<I", 2) + pad([0, 1], 0) + b"".join(pad(pair, 0) for pair in zip(first, second)))
        kinds, interval, interface, packet = [255] * 32, [0] * 32, [0] * 32, [0] * 32
        kinds[0] = kinds[16] = 0
        packet[0] = packet[16] = 64
        for address, kind, owner, size in ((BULK_IN, 2, 1, 512), (BULK_OUT, 2, 1, 512), (NOTICE, 3, 0, 16)):
            at = (address & 0x80) >> 3 | address & 15
            kinds[at], interval[at], interface[at], packet[at] = kind, 9 if kind == 3 else 0, owner, size
        self.send(ENDPOINTS, 0, bytes(kinds) + bytes(interval) + bytes(interface) + struct.pack("<32H", *packet))
        self.send(CONNECT, 0, struct.pack("<BBBBHHH", 2, 0, 0, 0, 0x18D1, 0x4EE3, 0x100))

    def on_message(self, kind, number, body):
        if kind == HELLO:
            self.connect()
        elif kind == SET_CONFIGURATION:
            self.send(CONFIGURATION_STATUS, number, bytes([OK, body[0]]))
        elif kind == GET_CONFIGURATION:
            self.send(CONFIGURATION_STATUS, number, bytes([OK, 1]))
        elif kind == SET_ALTERNATE:
            self.alternate = body[1]
            self.send(ALTERNATE_STATUS, number, bytes([OK, body[0], body[1]]))
        elif kind == START_INTERRUPT:
            self.send(INTERRUPT_STATUS, number, bytes([OK, body[0]]))
            if self.kind == "ncm":  # NETWORK_CONNECTION: connected
                self.send(INTERRUPT, 0, struct.pack("<BBH", NOTICE, OK, 8), bytes([0xA1, 0, 1, 0, 0, 0, 0, 0]))
        elif kind == CONTROL:
            self.on_control(number, body)
        elif kind == BULK:
            address, status, length, stream, high = struct.unpack_from("<BBHIH", body)
            if address == BULK_IN:
                self.waiting.append((number, length | high << 16))
                self.deliver()
            else:
                self.send(BULK, number, struct.pack("<BBHIH", address, OK, length, stream, high))
                self.take(body[10:])
        elif kind == CANCEL:
            self.waiting = [w for w in self.waiting if w[0] != number]
            self.send(BULK, number, struct.pack("<BBHIH", BULK_IN, CANCELLED, 0, 0, 0))

    def on_control(self, number, body):
        address, request, kind, _, value, index, length = struct.unpack_from("<BBBBHHH", body)
        data = body[10:]
        answer = None
        if kind == 0x80 and request == 6:
            answer = {
                1: self.device,
                2: self.configuration,
                3: lambda: {0: bytes([4, 3, 9, 4]), 1: text("Kairphone"), 2: text("Pretend phone"), 5: text(HOST_ADDRESS)}.get(value & 255),
            }.get(value >> 8, lambda: None)()
        elif self.kind == "ncm" and (kind, request) == (0xA1, 0x80):
            answer = struct.pack("<HHIHHHHIHHHH", 28, 1, 16384, 4, 0, 4, 0, 16384, 32, 14, 4, 0)
        elif self.kind == "ncm" and (kind, request) in ((0x21, 0x86), (0x21, 0x43)):
            answer = b""
        elif self.kind == "rndis" and (kind, request) == (0x21, 0):
            self.on_rndis(data)
            answer = b""
        elif self.kind == "rndis" and (kind, request) == (0xA1, 1):
            if self.delay:
                self.delay -= 1  # not ready: refuse
            elif self.answers:
                answer = self.answers.pop(0)
        elif request == 1 and kind == 2:
            answer = b""
        status = STALL if answer is None else OK
        answer = (answer or b"")[:length] if kind & 0x80 else b""
        done = len(answer) if kind & 0x80 else length
        self.send(CONTROL, number, struct.pack("<BBBBHHH", address, request, kind, status, value, index, done), answer)

    def on_rndis(self, m):
        kind, _, number = struct.unpack_from("<III", m)
        self.delay = 3
        if kind == 2:
            self.answers.append(struct.pack("<13I", 0x80000002, 52, number, 0, 1, 0, 1, 0, 8, 16384, 5, 0, 0))
        elif kind == 4:
            address = bytes.fromhex(HOST_ADDRESS)
            self.answers.append(struct.pack("<6I", 0x80000004, 24 + 6, number, 0, 6, 16) + address)
        elif kind == 5:
            # A status message first: the computer must read past it.
            self.answers.append(struct.pack("<5I", 7, 20, 0x4001000B, 0, 0))
            self.answers.append(struct.pack("<4I", 0x80000005, 16, number, 0))

    # --- frames ---------------------------------------------------------------------

    def take(self, data):
        """A transfer from the computer: unpack and pass on."""
        if self.kind == "ncm":
            assert data[:4] == b"NCMH" and struct.unpack_from("<H", data, 8)[0] == len(data), "bad NCM header"
            table, = struct.unpack_from("<H", data, 10)
            at = table + 8
            while True:
                offset, length = struct.unpack_from("<HH", data, at)
                if not offset:
                    break
                assert offset % 32 == 14, "frame in a place not permitted"
                self.udp.sendto(data[offset:offset + length], self.udp_to)
                at += 4
        else:
            kind, size, offset, length = struct.unpack_from("<4I", data)
            assert kind == 1 and size <= len(data)
            self.udp.sendto(data[8 + offset:8 + offset + length], self.udp_to)

    def deliver(self):
        """Pack what has gathered into the waiting requests."""
        while self.waiting and self.frames:
            number, room = self.waiting.pop(0)
            batch, used = [], 1024
            while self.frames and len(batch) < 32 and used + len(self.frames[0]) + 48 < min(room, 16384):
                batch.append(self.frames.pop(0))
                used += len(batch[-1]) + 48
            self.largest = max(self.largest, len(batch))
            data = self.pack_ncm(batch) if self.kind == "ncm" else self.pack_rndis(batch)
            self.send(BULK, number, struct.pack("<BBHIH", BULK_IN, OK, len(data) & 0xFFFF, 0, len(data) >> 16), data)

    def pack_ncm(self, batch):
        # The table at the end, as Linux gadgets do.
        body, places = bytearray(12), []
        for frame in batch:
            body += bytes(-len(body) % 4)
            places.append((len(body), len(frame)))
            body += frame
        body += bytes(-len(body) % 4)
        table = len(body)
        entries = b"".join(struct.pack("<HH", *place) for place in places) + bytes(4)
        body += struct.pack("<4sHH", b"NCM0", 8 + len(entries), 0) + entries
        body[:12] = struct.pack("<4sHHHH", b"NCMH", 12, self.sequence & 0xFFFF, len(body), table)
        self.sequence += 1
        return bytes(body)

    def pack_rndis(self, batch):
        data = b""
        for frame in batch:
            padding = -len(frame) % 4
            data += struct.pack("<11I", 1, 44 + len(frame) + padding, 36, len(frame), 0, 0, 0, 0, 0, 0, 0) + frame + bytes(padding)
        return data

    def run(self):
        self.introduce()
        first = True
        while True:
            ready, _, _ = select.select([self.link, self.udp], [], [])
            if self.udp in ready:
                self.frames.append(self.udp.recv(2048))
                # Gather what is there already, so that transfers fill up.
                while select.select([self.udp], [], [], 0)[0]:
                    self.frames.append(self.udp.recv(2048))
                self.deliver()
            if self.link in ready:
                data = self.link.recv(65536)
                if not data:
                    print(f"telephone: up to {self.largest} frames in one transfer", file=sys.stderr)
                    return
                self.input += data
                while True:
                    size = 12 if first else 16
                    if len(self.input) < size:
                        break
                    kind, length, number = struct.unpack_from("<III" if first else "<IIQ", self.input)
                    if len(self.input) < size + length:
                        break
                    body, self.input = self.input[size:size + length], self.input[size + length:]
                    first = False
                    self.on_message(kind, number, body)


if __name__ == "__main__":
    kind, path, listen, send = sys.argv[1:]
    if os.path.exists(path):
        os.unlink(path)
    Telephone(kind, path, int(listen), int(send)).run()
