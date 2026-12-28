#!/usr/bin/env python3
"""Runs a KairOS image in the QEMU emulator and drives it over the serial
port: types commands, collects the replies and takes screenshots.

Usage:
  tools/test.py [--image FILE] [--cpu MODEL] [--mem MB] [--shot FILE.png]
                [--arch i386|x86_64] [command ...]

A command of the form "^C" sends Ctrl+C; "~N" waits N seconds; "@move DX DY",
"@click", "@down", "@up" and "@shot FILE" drive the mouse and take screenshots;
"!f1 down ret" presses keys, "!hold spc" / "!release spc" keep one down.
Exits with 0 when the system booted and answered every command.
"""

import argparse
import json
import os
import re
import select
import socket
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PROMPT = b"kairos> "


class Machine:
    def __init__(self, image, cpu, mem, arch, usb=False, allow_reboot=False, net="", sound="", uefi=False, machine="", extra="", telephone=""):
        self.dir = tempfile.mkdtemp(prefix="kairos-test-")
        self.qmp_path = os.path.join(self.dir, "qmp.sock")
        if uefi:
            # UEFI firmware (OVMF) instead of the BIOS, on a 64-bit machine
            # with a modern chipset; the image sits on a USB stick, as it
            # would on a real computer.
            arch = "x86_64"
            firmware = "/usr/share/OVMF/OVMF_CODE_4M.fd"
            variables = os.path.join(self.dir, "vars.fd")
            shutil.copy("/usr/share/OVMF/OVMF_VARS_4M.fd", variables)
            disk = ["-machine", "q35" + (f",{machine}" if machine else ""),
                    "-drive", f"if=pflash,format=raw,readonly=on,file={firmware}",
                    "-drive", f"if=pflash,format=raw,file={variables}",
                    "-drive", f"if=none,id=stick,format=raw,file={image},snapshot=on",
                    "-device", "qemu-xhci", "-device", "usb-storage,drive=stick,bootindex=0"]
        elif usb:
            disk = ["-drive", f"if=none,id=stick,format=raw,file={image},snapshot=on",
                    "-device", "usb-ehci", "-device", "usb-storage,drive=stick,bootindex=0"]
        else:
            disk = ["-drive", f"format=raw,file={image},snapshot=on"]
        cmd = [
            f"qemu-system-{arch}",
            *disk,
            "-m", str(mem),
            "-display", "none",
            "-serial", "stdio",
            "-qmp", f"unix:{self.qmp_path},server,nowait",
        ]
        # Network card model ("e1000", "rtl8139") on QEMU's built-in user
        # network, or no card at all.
        if net:
            cmd += ["-netdev", "user,id=n0", "-device", f"{net},netdev=n0"]
        else:
            cmd += ["-nic", "none"]
        # Sound card whose output is recorded into a WAV file.
        if sound:
            path, _, models = sound.partition(",")
            controller, _, codec = (models or "intel-hda,hda-duplex").partition(",")
            cmd += ["-audiodev", f"wav,id=a0,path={path}", "-device", controller, "-device", f"{codec},audiodev=a0"]
        if machine and not uefi:
            cmd += ["-machine", f"pc,{machine}"]
        cmd += extra.split()
        # A pretend telephone on USB (tools/telephone.py), on QEMU's network.
        self.telephone = None
        if telephone:
            path = os.path.join(self.dir, "usb.sock")
            ports = []
            for _ in range(2):
                probe = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
                probe.bind(("127.0.0.1", 0))
                ports.append(probe.getsockname()[1])
                probe.close()
            self.telephone = subprocess.Popen([sys.executable, str(ROOT / "tools" / "telephone.py"), telephone, path, *map(str, ports)])
            while not os.path.exists(path):
                time.sleep(0.05)
            cmd += ["-device", "qemu-xhci,id=usb", "-chardev", f"socket,id=phone,path={path}",
                    "-device", "usb-redir,chardev=phone,bus=usb.0,id=phone",
                    "-netdev", "user,id=net", "-netdev", f"socket,id=wire,udp=127.0.0.1:{ports[0]},localaddr=127.0.0.1:{ports[1]}",
                    "-netdev", "hubport,id=a,hubid=1,netdev=net", "-netdev", "hubport,id=b,hubid=1,netdev=wire"]
        if not allow_reboot:
            cmd.append("-no-reboot")
        if cpu:
            cmd += ["-cpu", cpu]
        self.proc = subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                     stderr=subprocess.STDOUT, bufsize=0)
        self.log = b""
        self.qmp = None

    def read_until(self, marker, timeout):
        """Read serial output until `marker` shows up."""
        deadline = time.time() + timeout
        start = len(self.log)
        while time.time() < deadline:
            if marker in self.log[start:]:
                return True
            ready, _, _ = select.select([self.proc.stdout], [], [], 0.1)
            if ready:
                chunk = os.read(self.proc.stdout.fileno(), 4096)
                if not chunk:
                    break
                self.log += chunk
        return marker in self.log[start:]

    def send(self, text):
        # One character at a time, so the 16-byte UART queue never overflows.
        for ch in text.encode() + b"\r":
            os.write(self.proc.stdin.fileno(), bytes([ch]))
            time.sleep(0.01)

    def _qmp(self, command, **arguments):
        if self.qmp is None:
            self.qmp = socket.socket(socket.AF_UNIX)
            self.qmp.connect(self.qmp_path)
            self.qmp_file = self.qmp.makefile("rw")
            self.qmp_file.readline()
            self._qmp("qmp_capabilities")
        message = {"execute": command}
        if arguments:
            message["arguments"] = arguments
        self.qmp_file.write(json.dumps(message) + "\n")
        self.qmp_file.flush()
        while True:
            reply = json.loads(self.qmp_file.readline())
            if "return" in reply or "error" in reply:
                return reply

    def high_screenshot(self, path):
        """Picture of a screen the test build of the UEFI loader put above
        4 GB, where no graphics card shows it: read from memory."""
        from PIL import Image
        log = self.log.decode("latin-1")
        page = int(re.search(r"moved to page (\d+)", log)[1])
        width, height = map(int, re.search(r"screen: (\d+) x (\d+)", log).groups())
        assert page << 12 >= 1 << 32, "the screen is not above 4 GB"
        raw = os.path.join(self.dir, "screen.raw")
        self._qmp("pmemsave", val=page << 12, size=width * height * 4, filename=raw)
        Image.frombytes("RGB", (width, height), Path(raw).read_bytes(), "raw", "BGRX").save(path)

    def screenshot(self, path):
        reply = self._qmp("screendump", filename=str(path), format="png")
        if "error" in reply:
            raise RuntimeError(reply["error"])

    def press(self, *keys):
        """Press keys on the emulated PS/2 keyboard (QEMU key names)."""
        self._qmp("send-key", keys=[{"type": "qcode", "data": k} for k in keys])
        time.sleep(0.15)

    def type_keys(self, text):
        """Type text on the keyboard. Accented letters go through right Alt."""
        layer = dict(zip("ąćęłńóśżźäöüß", "acelnoszxaous"))
        names = {" ": "spc", "\n": "ret", "-": "minus", ".": "dot", ",": "comma", "/": "slash"}
        for ch in text:
            keys = []
            base = ch.lower()
            if base in layer:
                keys.append("alt_r")
                base = layer[base]
            if ch != ch.lower():
                keys.append("shift")
            keys.append(names.get(base, base))
            self.press(*keys)

    def mouse_move(self, dx, dy):
        """Move the emulated mouse by (dx, dy) pixels, in small steps."""
        while dx or dy:
            sx = max(-12, min(12, dx))
            sy = max(-12, min(12, dy))
            events = []
            if sx:
                events.append({"type": "rel", "data": {"axis": "x", "value": sx}})
            if sy:
                events.append({"type": "rel", "data": {"axis": "y", "value": sy}})
            self._qmp("input-send-event", events=events)
            dx -= sx
            dy -= sy
            time.sleep(0.02)
        time.sleep(0.1)

    def mouse_button(self, down):
        self._qmp("input-send-event",
                  events=[{"type": "btn", "data": {"down": down, "button": "left"}}])
        time.sleep(0.15)

    def stop(self):
        try:
            self._qmp("quit")
        except Exception:
            pass
        try:
            self.proc.wait(timeout=5)
        except subprocess.TimeoutExpired:
            self.proc.kill()
        if self.telephone:
            self.telephone.wait(5)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--image", default=str(ROOT / "build" / "kairos.img"))
    parser.add_argument("--cpu", default="")
    parser.add_argument("--mem", type=int, default=64)
    parser.add_argument("--arch", default="i386")
    parser.add_argument("--shot", default="")
    parser.add_argument("--high-shot", default="", help="like --shot, for an image built with --high-screen")
    parser.add_argument("--boot-shot", default="", help="screenshot right after boot")
    parser.add_argument("--timeout", type=float, default=20)
    parser.add_argument("--quiet", action="store_true")
    parser.add_argument("--usb", action="store_true", help="boot from an emulated USB stick")
    parser.add_argument("--uefi", action="store_true", help="start through UEFI firmware (uses the -uefi image)")
    parser.add_argument("--sound", default="", help="add a sound card and record what it plays: FILE.wav[,CONTROLLER,CODEC]")
    parser.add_argument("--machine", default="", help="machine options, e.g. pit=off,pic=off")
    parser.add_argument("--extra", default="", help="more QEMU arguments, e.g. a different display")
    parser.add_argument("--telephone", default="", help="a pretend telephone sharing its connection: ncm or rndis")
    parser.add_argument("--net", default="", help="network card model: e1000 or rtl8139")
    parser.add_argument("--keys", action="append", default=[],
                        help="command typed on the PS/2 keyboard instead of the serial port")
    parser.add_argument("commands", nargs="*")
    args = parser.parse_args()

    machine = Machine(args.image, args.cpu, args.mem, args.arch, args.usb,
                      allow_reboot="reboot" in args.commands, net=args.net, sound=args.sound, uefi=args.uefi,
                      machine=args.machine, extra=args.extra, telephone=args.telephone)
    ok = True
    try:
        if not machine.read_until(PROMPT, args.timeout):
            ok = False
        if ok and args.boot_shot:
            time.sleep(0.3)
            machine.screenshot(args.boot_shot)
        for command in args.commands if ok else []:
            if command.startswith("~"):
                time.sleep(float(command[1:]))
                continue
            if command.startswith("!"):
                # Keyboard: "!f1", "!alt+tab" press a key or chord;
                # "!hold spc" and "!release spc" keep one down.
                parts = command[1:].split()
                if parts[0] in ("hold", "release"):
                    machine._qmp("input-send-event", events=[{
                        "type": "key",
                        "data": {"down": parts[0] == "hold", "key": {"type": "qcode", "data": parts[1]}},
                    }])
                    time.sleep(0.1)
                else:
                    for chord in parts:
                        machine.press(*chord.split("+"))
                continue
            if command.startswith("%"):
                # Emulator command: "%device_add driver=usb-kbd,id=k".
                name, _, rest = command[1:].partition(" ")
                reply = machine._qmp(name, **dict(pair.split("=", 1) for pair in rest.split(",") if pair))
                if "error" in reply:
                    print("emulator:", reply["error"]["desc"])
                continue
            if command.startswith("@"):
                # Mouse: "@move DX DY", "@click", "@down", "@up", "@shot FILE".
                parts = command[1:].split()
                if parts[0] == "move":
                    machine.mouse_move(int(parts[1]), int(parts[2]))
                elif parts[0] == "click":
                    machine.mouse_button(True)
                    machine.mouse_button(False)
                elif parts[0] in ("down", "up"):
                    machine.mouse_button(parts[0] == "down")
                elif parts[0] == "shot":
                    time.sleep(0.4)
                    machine.screenshot(parts[1])
                continue
            if command == "^C":
                os.write(machine.proc.stdin.fileno(), b"\x03")
                if not machine.read_until(PROMPT, args.timeout):
                    ok = False
                    break
                continue
            if command.endswith("&"):
                # Start a foreground program and return without waiting.
                machine.send(command[:-1].strip())
                continue
            machine.send(command)
            if command.startswith("panic"):
                machine.read_until(b"System halted", args.timeout)
                break
            if command == "reboot":
                ok = machine.read_until(PROMPT, args.timeout)
                continue
            if not machine.read_until(PROMPT, args.timeout):
                ok = False
                break
        for text in args.keys if ok else []:
            machine.type_keys(text + "\n")
            if not machine.read_until(PROMPT, args.timeout):
                ok = False
                break
        if args.high_shot:
            machine.high_screenshot(args.high_shot)
        if args.shot:
            time.sleep(0.3)
            machine.screenshot(args.shot)
    finally:
        machine.stop()

    if not args.quiet:
        sys.stdout.write(machine.log.decode("utf-8", "replace").replace("\r", ""))
        print()
    print("RESULT:", "booted and responsive" if ok else "FAILED - no response")
    sys.exit(0 if ok else 1)


if __name__ == "__main__":
    main()
