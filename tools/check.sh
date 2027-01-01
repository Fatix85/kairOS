#!/bin/sh
# Full check: builds the image and boots it on a range of configurations.
# Every line should end with "booted and responsive".
set -e
cd "$(dirname "$0")/.."
python3 tools/build.py --text --out build/kairos-text.img > /dev/null
python3 tools/build.py > /dev/null

t() { printf '%-44s' "$1"; shift; python3 tools/test.py --quiet "$@" | tail -1; }
# Like t, but also requires the self-test to pass completely.
full() {
    printf '%-44s' "$1"; shift
    out=$(python3 tools/test.py "$@" test)
    if echo "$out" | grep -qE "Result: ([0-9]+)/\1$"; then echo "$out" | tail -1; else echo "SELF-TEST FAILED"; fi
}

full "Pentium, 8 MB"                 --cpu pentium  --mem 8
full "Pentium without 4 MB pages"    --cpu pentium,-pse --mem 16
full "Pentium II, 32 MB"             --cpu pentium2 --mem 32
full "Pentium III, 64 MB"            --cpu pentium3 --mem 64
full "Athlon, 128 MB"                --cpu athlon   --mem 128
full "64-bit CPU, 512 MB"            --arch x86_64  --mem 512
full "64-bit CPU, 6 GB"              --arch x86_64  --mem 6000
full "boot from USB stick"           --usb --timeout 40
full "text mode 80x25"               --image build/kairos-text.img
t "PS/2 keyboard, accented letters"  "keys pl" --keys "echo żółć"
t "user programs"                    hello peek priv deep counter
t "background program and kill"      "bg spin" "kill 5" threads
t "Ctrl+C stops a program"           "spin &" "~1" "^C" threads
t "reboot"                           reboot test
t "kernel exception"                 panic
t "kernel panic"                     "panic rust"
t "kernel stack overflow"            "panic stack"
t "desktop: menu and programs by keyboard" "!f1 down down down down ret" "~1" "!7 asterisk 6 ret" "!f2" "!f4" "!f1 down down down down down down ret" "~1" "!spc f" hello
t "desktop: keyboard pointer"            "!f1 down down down down down ret" "~1" "!f12" "!hold spc" "!hold left" "~0.4" "!release left" "!release spc" "!f12" hello
t "desktop: mouse drags and closes"      "@move -400 -150" "@down" "@move 200 -60" "@up" "@move 458 -180" "@click" hello

# Files: the last command of each run must print the expected text.
expect() {
    printf '%-44s' "$1"; want="$2"; shift 2
    if python3 tools/test.py "$@" | tail -4 | grep -qF "$want"; then echo "RESULT: as expected"; else echo "UNEXPECTED OUTPUT"; fi
}
expect "disk: files and directories"     "second file" "mkdir /home/docs" "write /home/docs/b.txt second file" "cat /home/docs/b.txt"
expect "disk: a file survives a reboot"  "still here"  "write /home/keep.txt still here" reboot "cat /home/keep.txt"
long=$(printf 'x%.0s' $(seq 1 300))
expect "terminal: a line of 300 characters"    "(301 bytes" "write /home/l.txt $long" "hash /home/l.txt"
expect "disk: settings survive a reboot" "layer: de"   "keys de" reboot keys
expect "disk: edit and save in Notes"    "abc"         "!f1 down down ret" "~1.5" "!a b c ret" "!f5" "~0.8" "cat /home/notes.txt"
expect "no disk (USB boot): still works" "Hello from ring 3" --usb --timeout 40 hello
expect "disk: 10 MB file intact after reboot" "475d1373" --timeout 90 "mkfile /home/big.bin 10" reboot "sum /home/big.bin"
# The same image on a larger drive: the file system grows to fill it.
cp build/kairos.img build/large.img && truncate -s 200M build/large.img
expect "disk: grow to fill a 200 MB drive"  "20976d1b" --image build/large.img --timeout 120 "disk grow" "mkfile /home/big.bin 100" reboot "sum /home/big.bin"
rm -f build/large.img

# Network: a web server and a name server on this machine stand in for the
# outside world (the emulator's gateway 10.0.2.2 leads to them). The name
# server needs port 53, hence root.
www=$(mktemp -d)
python3 -c "import os,sys; sys.stdout.buffer.write(os.urandom(3 << 20))" > "$www/big.bin"
crc=$(python3 -c "import sys,zlib; print('%08x' % zlib.crc32(open(sys.argv[1],'rb').read()))" "$www/big.bin")
sh tools/testcerts.sh "$www/certs"
cp "$www/certs/root.der" "$www/root.der"
python3 tools/webserver.py "$www" 8099 & web=$!
python3 tools/webserver.py "$www" 8443 "$www/certs/good.pem" "$www/certs/good.key" & tls=$!
python3 tools/webserver.py "$www" 8444 "$www/certs/expired.pem" "$www/certs/expired.key" & old=$!
python3 tools/webserver.py "$www" 8445 "$www/certs/rsa.pem" "$www/certs/rsa.key" & rsa=$!
python3 tools/fakedns.py 10.0.2.2 & dns=$!
sleep 1
for card in e1000 rtl8139; do
    expect "network ($card): address and ping"  "1 of 1 answered" --net $card "~3" "ping 10.0.2.2 1"
    expect "network ($card): 3 MB download"     "$crc" --net $card --timeout 60 "~3" "fetch http://10.0.2.2:8099/big.bin /home/big.bin" "sum /home/big.bin"
done
expect "network: host names"                "kairos.test is 10.0.2.2" --net e1000 "~3" "net dns 10.0.2.2" "resolve kairos.test"
expect "network: download with 1% loss"     "$crc" --net e1000 --timeout 90 "~3" "net loss 100" "fetch http://10.0.2.2:8099/big.bin /home/big.bin" "sum /home/big.bin"
expect "network: 2 MB upload with 3% loss"  "crc da9b794a" --net rtl8139 --timeout 90 "~3" "mkfile /home/up.bin 2" "net loss 30" "post http://10.0.2.2:8099/up /home/up.bin"
expect "network: refused connection"        "connection refused" --net e1000 "~3" "fetch http://10.0.2.2:81/"
full "network card present, self-test"      --net e1000

# Encrypted connections. The test authority is fetched over plain HTTP
# first; before that, the same server must be refused.
secure() { name="$1"; want="$2"; shift 2; expect "$name" "$want" --net e1000 --timeout 90 "~3" "net dns 10.0.2.2" "$@"; }
trust="fetch http://10.0.2.2:8099/root.der /etc/trust/test.der"
secure "TLS: unknown authority refused"        "does not lead to a trusted authority" "fetch https://kairos.test:8443/big.bin"
secure "TLS: 3 MB download, verified chain"    "$crc" "$trust" "fetch https://kairos.test:8443/big.bin /home/big.bin" "sum /home/big.bin"
secure "TLS: 2 MB upload"                      "crc da9b794a" "$trust" "mkfile /home/up.bin 2" "post https://kairos.test:8443/up /home/up.bin"
secure "TLS: chunked reply"                    "line 199 of a chunked reply" "$trust" "fetch https://kairos.test:8443/chunked /home/c.txt" "cat /home/c.txt"
secure "TLS: server with an RSA key"           "(encrypted): 3145728 bytes" "$trust" "fetch https://kairos.test:8445/big.bin /home/big.bin"
secure "TLS: wrong host name refused"          "for a different host name" "$trust" "fetch https://other.test:8443/big.bin"
secure "TLS: wildcard name accepted"           "(encrypted): 3145728 bytes" "$trust" "fetch https://a.wild.test:8443/big.bin /home/big.bin"
secure "TLS: expired certificate refused"      "has expired" "$trust" "fetch https://kairos.test:8444/big.bin"
secure "TLS: plain server is not mistaken"     "invalid TLS message" "$trust" "fetch https://kairos.test:8099/big.bin"
secure "TLS: download with 1% loss"            "$crc" "$trust" "net loss 100" "fetch https://kairos.test:8443/big.bin /home/big.bin" "sum /home/big.bin"
chat="!f1 down down down down down down down down ret"
secure "chat: two questions, Anthropic format" "turns=3 last=second" "$trust" "write /etc/chat.conf url=https://kairos.test:8443/v1/messages" "append /etc/chat.conf model=test" "append /etc/chat.conf key=test-key" "$chat" "~1.5" "!f i r s t ret" "~2" "!s e c o n d ret" "~2" "fetch http://10.0.2.2:8099/last.txt"
secure "chat: OpenAI format"                   "turns=1 last=hello" "$trust" "write /etc/chat.conf url=https://kairos.test:8443/v1/chat/completions" "append /etc/chat.conf format=openai" "append /etc/chat.conf model=test" "append /etc/chat.conf key=test-key" "$chat" "~1.5" "!h e l l o ret" "~2" "fetch http://10.0.2.2:8099/last.txt"

# USB: input devices on a machine without PS/2, hubs, network adapters and
# (pretend) telephones that share their connection.
xhci="-device qemu-xhci,id=x"
expect "USB: keyboard, no PS/2 at all"       "letter layer set to pl" --machine i8042=off --extra "$xhci -device usb-kbd" --keys "keys pl"
expect "USB: keyboard behind two hubs"       "letter layer set to pl" --machine i8042=off --extra "$xhci -device usb-hub,port=1 -device usb-hub,port=1.3 -device usb-kbd,port=1.3.2" --keys "keys pl"
expect "USB: keyboard plugged in while running" "layer: pl" --machine i8042=off --extra "$xhci" "%device_add driver=usb-kbd,id=k" "~2" "!k e y s spc p l ret" "~0.5" keys
expect "USB: menu and window by mouse"       "calc" --machine i8042=off --extra "$xhci -device usb-mouse" "run calc" "~1" threads
for way in ecm rndis; do
    expect "USB network adapter ($way): 3 MB"    "$crc" --timeout 60 --extra "$xhci -netdev user,id=u -device usb-net,netdev=u" "usb net $way" "~6" "fetch http://10.0.2.2:8099/big.bin /home/big.bin" "sum /home/big.bin"
done
for way in ncm rndis; do
    expect "USB telephone ($way): 3 MB"          "$crc" --timeout 60 --telephone $way "~5" "fetch http://10.0.2.2:8099/big.bin /home/big.bin" "sum /home/big.bin"
done
expect "USB telephone: 3 MB, no interrupts"  "$crc" --timeout 60 --machine pit=off,pic=off --telephone ncm "~5" "fetch http://10.0.2.2:8099/big.bin /home/big.bin" "sum /home/big.bin"
expect "USB network: pulled out and back in" "1 of 1 answered" --timeout 60 --extra "$xhci -netdev user,id=u -device usb-net,netdev=u,id=n" "~5" "%device_del id=n" "~1.5" "%device_add driver=usb-net,netdev=u,id=m" "~6" "ping 10.0.2.2 1"
expect "USB: nothing lost by plugging"       "Result: 27/27" --timeout 60 --extra "$xhci" "%device_add driver=usb-mouse,id=m" "%device_add driver=usb-kbd,id=k" "~2" "%device_del id=m" "%device_del id=k" "~2" test

# The whole way at once, as on a computer of 2022: UEFI, dense screen, no
# old timer, controller or PS/2, files on the stick, a telephone for a
# network, and the chat over an encrypted connection.
printf '%-44s' "UEFI rehearsal: chat over a telephone"
if python3 tools/test.py --uefi --image build/kairos-uefi.img --mem 512 --timeout 150 --machine pit=off,pic=off,i8042=off --telephone ncm --shot build/rehearsal.png \
    --extra "-vga none -device VGA,vgamem_mb=64,xres=3840,yres=2160 -device usb-kbd,bus=usb.0 -device usb-mouse,bus=usb.0" \
    "~5" "net dns 10.0.2.2" "$trust" "write /etc/chat.conf url=https://kairos.test:8443/v1/messages" "append /etc/chat.conf model=test" "append /etc/chat.conf key=test-key" \
    reboot "~5" "net dns 10.0.2.2" "$chat" "~1.5" "!f i r s t ret" "~2" "!s e c o n d ret" "~2" "fetch http://10.0.2.2:8099/last.txt" | tail -4 | grep -qF "turns=3 last=second"
then echo "RESULT: as expected"; else echo "UNEXPECTED OUTPUT"; fi

secure "chat: set up in its window"            "turns=1 last=hi" "$trust" "$chat" "~1.5" "!t e s t minus k e y" "!tab delete" "!h t t p s shift+semicolon slash slash k a i r o s dot t e s t shift+semicolon 8 4 4 3 slash v 1 slash m e s s a g e s ret" "~1" "!h i ret" "~2" "fetch http://10.0.2.2:8099/last.txt"
secure "chat: settings remembered"             "key=test" "$chat" "~1.5" "!t e s t ret" "~1" reboot "cat /etc/chat.conf"

conf='write /etc/chat.conf url=https://kairos.test:8443/v1/messages'
secure "chat: conversation kept and continued" "turns=3 last=second" "$trust" "$conf" "append /etc/chat.conf model=test" "append /etc/chat.conf key=test-key" "$chat" "~1.5" "!f i r s t ret" "~2" reboot "~3" "net dns 10.0.2.2" "$chat" "~1.5" "!f5 ret" "~0.5" "!s e c o n d ret" "~2" "fetch http://10.0.2.2:8099/last.txt"

# Sound: the emulator records what the sound card plays; the recording
# is then measured.
python3 - "$www/tone.wav" <<'PY'
import math, struct, sys, wave
w = wave.open(sys.argv[1], "wb")
w.setnchannels(1); w.setsampwidth(2); w.setframerate(44100)
w.writeframes(b"".join(struct.pack("<h", int(12000 * math.sin(2 * math.pi * 660 * i / 44100))) for i in range(88200)))
PY
card=""
heard() {
    name="$1"; want="$2"; shift 2
    printf '%-44s' "$name"
    rm -f "$www/out.wav"
    python3 tools/test.py --sound "$www/out.wav$card" "$@" > /dev/null
    if python3 tools/wavcheck.py "$www/out.wav" | grep -qE "$want"; then echo "RESULT: as expected"; else echo "UNEXPECTED OUTPUT"; fi
}
heard "sound: 1 kHz tone at full volume"      "sound: (499|50.) ms, (99.|100.) Hz, peak 327" "volume 100" "beep 1000 500"
heard "sound: ending is not clipped"           "sound: (339|34.) ms" "volume 100" "beep 1000 340"
card=",ich9-intel-hda,hda-micro"
heard "sound: other controller and codec"     "sound: (299|30.) ms, (99.|100.) Hz" "volume 100" "beep 1000 300"
card=""
heard "sound: default volume is 30%"           "peak 98[0-9][0-9]$" "beep 440 400"
heard "sound: WAV file from disk"             "sound: (199.|200.) ms, (659|660) Hz, peak 1(19|20)" --net e1000 --timeout 60 "~3" "fetch http://10.0.2.2:8099/tone.wav /home/tone.wav" "volume 100" "play /home/tone.wav"
kill $web $tls $old $rsa $dns
rm -rf "$www"

# The interface in Polish; commands stay English. The choice is kept.
expect "language: Polish messages"             "Nieznane polecenie: nic" "language pl" nic
expect "language: survives a restart"          "Wolne         13 MB" "language pl" reboot disk
expect "language: back to English"             "Unknown command: nic" "language pl" "language en" nic
expect "language: from the menu"               "Interfejs jest po polsku" "!f1 up up ret" "~1" language

# Looking after data: snapshots, freezing, checking, sealing, approval.
expect "snapshot: old version stays readable"   "one" "write /home/a one" "snapshot" "write /home/a two" "cat /.snapshots/1/home/a"
expect "snapshot: restore, survives a restart"  "one" "write /home/a one" "snapshot" "write /home/a two" "snapshot restore 1" "reboot" "cat /home/a"
expect "snapshot: holds space until dropped"    "Free          13 MB" "mkfile /home/big 3" "snapshot" "rm /home/big" "snapshot drop 1" "disk"
expect "snapshot: cannot be written to"         "snapshots cannot be changed" "snapshot" "write /.snapshots/1/home/x y"
expect "freeze: a restart discards changes"     "no such file" "freeze" "write /home/f gone" "mkfile /home/big 2" "reboot" "cat /home/f"
expect "freeze: thaw keeps changes"             "kept" "freeze" "write /home/k kept" "thaw" "reboot" "cat /home/k"
expect "freeze: disk is sound afterwards"       "Every block matches" "freeze" "mkfile /home/big 2" "rm /home/welcome.txt" "reboot" "scrub"
python3 - <<'PY'
image = bytearray(open("build/kairos.img", "rb").read())
at = image.find(b"Welcome")
image[at + 10] ^= 0x04
open("build/damaged.img", "wb").write(image)
PY
expect "scrub: names the damaged file"          "/home/welcome.txt" --image build/damaged.img scrub
expect "hash: SHA-256 of a file"                "$(python3 -c "
import hashlib
image = open('build/kairos.img', 'rb').read()
at = image.find(b'Welcome')
print(hashlib.sha256(image[at:at + 362]).hexdigest())")" "hash /home/welcome.txt"
expect "dupes: finds identical files"           "1 sets of duplicates" "cp /home/welcome.txt /home/copy.txt" "dupes /home"
expect "seal: round trip keeps the contents"    "7bcf3834" "mkfile /home/data 1" "seal /home/data &" "~0.5" "correct horse &" "~0.5" "correct horse" "rm /home/data" "unseal /home/data.sealed &" "~0.5" "correct horse" "sum /home/data"
expect "seal: wrong passphrase opens nothing"   "wrong passphrase" "seal /home/welcome.txt &" "~0.5" "correct horse &" "~0.5" "correct horse" "rm /home/welcome.txt" "unseal /home/welcome.txt.sealed &" "~0.5" "incorrect horse"
expect "vault: stores and returns a secret"     "s3cret-value" "vault add bank &" "~0.5" "vault master pw &" "~0.5" "vault master pw &" "~1.5" "s3cret-value" "vault show bank &" "~0.5" "vault master pw"
expect "vault: wrong passphrase shows nothing"  "wrong passphrase" "vault add bank &" "~0.5" "vault master pw &" "~0.5" "vault master pw &" "~1.5" "s3cret-value" "vault show bank &" "~0.5" "another password"
expect "programs: unapproved copy is refused"   "has not been approved" "cp /bin/hello.kxp /home/h.kxp" "/home/h.kxp"
expect "programs: approved copy runs"           "Hello from ring 3" "cp /bin/hello.kxp /home/h.kxp" "approve /home/h.kxp" "/home/h.kxp"
expect "programs: approval ends when changed"   "has not been approved" "cp /bin/hello.kxp /home/h.kxp" "approve /home/h.kxp" "append /home/h.kxp x" "/home/h.kxp"
expect "programs: tampered system program"      "running the system's copy" "append /bin/clock.kxp x" "bg clock"
python3 tools/webserver.py "$(dirname "$0")" 8099 & web=$!
sleep 1
expect "net off: nothing leaves"                "the network is switched off" --net e1000 "~3" "net off" "fetch http://10.0.2.2:8099/check.sh"
expect "net log: lists what was requested"      "shell         http://10.0.2.2:8099" --net e1000 "~3" "fetch http://10.0.2.2:8099/check.sh /home/c" "net log"
kill $web

# Start through UEFI firmware (OVMF) instead of the BIOS: 64-bit processor,
# modern chipset, image on a USB stick, files kept in memory.
uefi() { name="$1"; want="$2"; shift 2; expect "$name" "$want" --uefi --image build/kairos-uefi.img --mem 256 --timeout 120 "$@"; }
uefi "UEFI: starts, self-test passes"         "Result: 27/27" test
uefi "UEFI: programs from the image"   "spin.kxp" "ls /bin"
uefi "UEFI: snapshot"  "one" "write /home/a one" "snapshot" "write /home/a two" "cat /.snapshots/1/home/a"
uefi "UEFI: network card and ping"            "1 of 1 answered" --net e1000 "~3" "ping 10.0.2.2 1"
uefi "UEFI: edit and save in Notes"           "abc" "!f1 down down ret" "~1.5" "!a b c ret" "!f5" "~0.8" "cat /home/notes.txt"
uefi "UEFI: with 4 GB of memory"              "Result: 27/27" --mem 4096 test

# Newer hardware: old timer and interrupt controller switched off, dense
# screen, screen memory above 4 GB.
expect "no old timer: processor's own clock"  "Result: 27/27" --machine pit=off --timeout 60 test
expect "no old timer or controller: keyboard" "letter layer set to de" --machine pit=off,pic=off --timeout 60 --keys "keys de"
expect "no old timer or controller: programs" "Result: 27/27" --machine pit=off,pic=off --timeout 60 test
uefi "UEFI: no old timer or controller"       "Result: 27/27" --machine pit=off,pic=off test
uefi "UEFI: 4K screen, enlarged"              "Result: 27/27" --extra "-vga none -device VGA,vgamem_mb=64,xres=3840,yres=2160" test
python3 tools/build.py --high-screen --out build/high.img > /dev/null 2>&1
printf '%-44s' "UEFI: screen above 4 GB"
if python3 tools/test.py --uefi --image build/high-uefi.img --mem 6144 --timeout 120 --high-shot build/high.png --extra "-vga none -device VGA,vgamem_mb=64,xres=3840,yres=2160" test | grep -q "Result: 27/27" \
    && python3 -c "import sys; from PIL import Image; i = Image.open('build/high.png'); sys.exit(not (i.size == (3840, 2160) and len(i.getcolors(1 << 24)) > 40))"
then echo "RESULT: as expected"; else echo "UNEXPECTED OUTPUT"; fi
python3 tools/build.py > /dev/null 2>&1

# Files on the USB stick the computer started from.
uefi "UEFI: files on the stick survive restart" "still here" "write /home/keep.txt still here" reboot "cat /home/keep.txt"
uefi "UEFI: 5 MB on the stick, every block"     "Every block matches" "mkfile /home/big.bin 5" reboot scrub
cp build/kairos-uefi.img build/stick.img
second="-blockdev driver=raw,node-name=d,file.driver=file,file.filename=build/stick.img -device usb-storage,drive=d,bus=x.0,id=s"
expect "stick: pulled out and put back"         "second" --usb --timeout 60 --extra "-device qemu-xhci,id=x $second" "write /home/c.txt second" "%device_del id=s" "~1.5" "cat /home/c.txt" "%device_add driver=usb-storage,drive=d,bus=x.0,id=t" "~3" "cat /home/c.txt"
head -c 20000000 /dev/urandom > build/foreign.img; before=$(sha256sum build/foreign.img)
uefi "stick: someone else's next to it"         "Result: 27/27" --extra "-device qemu-xhci,id=x -drive if=none,id=f,format=raw,file=build/foreign.img -device usb-storage,drive=f,bus=x.0" test
printf '%-44s' "stick: someone else's left untouched"
if [ "$before" = "$(sha256sum build/foreign.img)" ]; then echo "RESULT: as expected"; else echo "UNEXPECTED OUTPUT"; fi

# Windows and the terminal.
expect "terminal: narrow, wide, narrow again"   "Result: 27/27" "help" "!f11" "~0.3" "!f11" "~0.3" "!pgup pgup f11" "~0.3" test
expect "terminal: 3000 lines scroll by"         "Result: 27/27" --timeout 60 help help help help help help help help help help help help "!f11 pgup" "~0.3" "!f11" test
expect "windows: programs at full size and back" "Result: 27/27" --mem 256 "bg notes" "~1" "!a b c f11" "~0.5" "!d ret f11" "~0.5" "!f11 f4" "~0.5" "bg calc" "~1" "!f11" "~0.5" "!f11 f4" "~0.5" test
expect "screen: another size"                   "1280x800, 32 bits" --mem 256 "screen 1280x800" reboot screen
# A disk of an older version, with only the system on it replaced.
cp build/kairos.img build/old.img; printf '\377' | dd of=build/old.img bs=1 seek=1000000 conv=notrunc 2>/dev/null
dd if=build/kairos.img of=build/old.img bs=1M count=2 conv=notrunc 2>/dev/null
version=$(sed -n 's/.*VERSION: &str = "\(.*\)";/\1/p' kernel/src/main.rs)
expect "update: the user's disk goes on"        "$version" --image build/old.img "write /etc/version 0.1" reboot "cat /etc/version"
expect "keyboard: Alt letters as Windows sends them" "ćłŻ" "!w r i t e spc slash k spc ctrl+alt_r+c alt+l alt_r+shift+z ret" "~0.5" "cat /k"
expect "font: marks and emoji, wrapped and erased" "Result: 27/27" "echo „a” — 🎉🚀 × ≠ ✓ żółć 漢" "!f11" "~0.3" "!f11" test
