#!/usr/bin/env python3
"""Records a short walkthrough of KairOS in the emulator as a video.

Boots the current build, types in the terminal, opens programs from the
menu and holds a conversation in Chat with a stand-in model server, taking
a screenshot after every step. Needs ffmpeg and root (for the test name
server on port 53).

  demo.py OUTPUT.mp4
"""
import pathlib
import subprocess
import sys
import tempfile
import time

sys.path.insert(0, str(pathlib.Path(__file__).parent))
import test as driver  # noqa: E402

ROOT = driver.ROOT
out = pathlib.Path(sys.argv[1]).resolve()
work = pathlib.Path(tempfile.mkdtemp(prefix="kairos-demo-"))
frames = work / "frames"
frames.mkdir()
www = work / "www"
www.mkdir()

subprocess.run(["sh", str(ROOT / "tools/testcerts.sh"), str(www / "certs")], check=True)
(www / "hello.txt").write_text("Hello from a web server, over an encrypted connection.\n")
(www / "root.der").write_bytes((www / "certs/root.der").read_bytes())
servers = [
    subprocess.Popen([sys.executable, str(ROOT / "tools/webserver.py"), str(www), "8199"]),
    subprocess.Popen([sys.executable, str(ROOT / "tools/webserver.py"), str(www), "8543",
                      str(www / "certs/good.pem"), str(www / "certs/good.key")]),
    subprocess.Popen([sys.executable, str(ROOT / "tools/fakedns.py"), "10.0.2.2"], stderr=subprocess.DEVNULL),
]
time.sleep(1)

machine = driver.Machine(str(ROOT / "build/kairos.img"), "pentium3", 64, "i386", net="e1000")
count = 0


def snap(times=1):
    """Take a frame; `times` repeats hold the picture for a moment."""
    global count
    for _ in range(times):
        machine.screenshot(frames / f"{count:05}.png")
        count += 1
        time.sleep(0.05)


def typed(text, hold=6):
    for i, ch in enumerate(text):
        if ch == ":":
            machine.press("shift", "semicolon")
        else:
            machine.type_keys(ch)
        if i % 2 == 1:
            snap()
    snap(hold)


def keys(*chords, hold=5):
    for chord in chords:
        machine.press(*chord.split("+"))
        snap(2)
    snap(hold)


try:
    machine.read_until(driver.PROMPT, 60)
    time.sleep(3)
    # Behind the scenes: point Chat at the stand-in server, then tidy up.
    for line in ("net dns 10.0.2.2", "fetch http://10.0.2.2:8199/root.der /etc/trust/test.der",
                 "write /etc/chat.conf url=https://kairos.test:8543/v1/messages",
                 "append /etc/chat.conf model=demo-model", "append /etc/chat.conf key=test-key", "clear"):
        machine.send(line)
        machine.read_until(driver.PROMPT, 30)
    snap(8)

    typed("system\n", 14)
    typed("ls /bin\n", 10)
    typed("net\n", 14)
    typed("ping 10.0.2.2 2\n", 4)
    time.sleep(1.2)
    snap(10)
    typed("fetch https://kairos.test:8543/hello.txt\n", 14)

    menu = lambda n: ["f1"] + ["down"] * n + ["ret"]
    keys(*menu(1), hold=12)            # Files
    keys("down", "down", "down", hold=8)
    keys(*menu(4), hold=10)            # Calculator
    keys(*menu(6), hold=10)            # Mines
    for _ in range(4):
        machine.mouse_move(-60, 25)
        snap(2)
    keys(*menu(7), hold=12)            # Clock
    keys(*menu(8), hold=10)            # Chat
    typed("hello from inside kairos\n", 4)
    time.sleep(1.5)
    snap(16)
    typed("can you hear me twice\n", 4)
    time.sleep(1.5)
    snap(20)
    keys("f2", "f2", "f2", hold=10)    # cycle through windows
finally:
    machine.stop()
    for server in servers:
        server.terminate()

subprocess.run(["ffmpeg", "-y", "-loglevel", "error", "-framerate", "8", "-i", str(frames / "%05d.png"),
                "-c:v", "libx264", "-pix_fmt", "yuv420p", "-crf", "20", str(out)], check=True)
print(f"{count} frames -> {out}")
