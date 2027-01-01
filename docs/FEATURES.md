# Twenty features KairOS is meant to have built in

Features that popular systems either lack by default, offer in dearer editions,
or leave to a separate program. The first ten were written in version 0.8 and
checked in the emulator; the other ten are designs.

The "elsewhere" column is a general orientation, not a comparison of prices.

## Done

| No. | Feature | How it is used | Elsewhere |
|---|---|---|---|
| 1 | **Snapshots of the whole disk.** The state of all files is fixed in a fraction of a second, without copying, and one command returns to it. The present state is kept before returning, so the return can be undone too. | `snapshot`, `snapshot list`, `snapshot restore 1`, `snapshot drop 1` | in file systems for servers; at home usually a separate backup program |
| 2 | **Old versions of files at hand.** Every snapshot is an ordinary read-only folder: an old version can be looked at or copied. | `cat /.snapshots/1/home/list.txt` | depends on the system; usually has to be switched on and needs a second disk |
| 3 | **Freezing.** From then on nothing that is written survives a restart - for trying an unknown program, or lending the computer. `thaw` keeps the changes, a restart discards them. | `freeze`, `thaw` | separate paid programs |
| 4 | **A checksum on every block and a disk check.** The system notices by itself that data on the disk has gone bad, and says which file. | `scrub` | file systems for servers |
| 5 | **Encrypting a file with a passphrase.** A modern cipher that also detects tampering; the passphrase is deliberately costly to guess. | `seal file`, `unseal file.sealed` | usually a separate program or a dearer edition |
| 6 | **A password vault with a generator.** One encrypted file, one main passphrase; strong passwords without characters that are easily confused. | `vault`, `vault new mail`, `vault add bank`, `vault show bank` | password managers, often by subscription |
| 7 | **A log of connections.** Every request sent to the network is noted: when, by whom, where to, how much, with what result. | `net log` | separate firewalls |
| 8 | **A network switch.** One command, and nothing goes out or in, whatever the programs do. | `net off`, `net on` | airplane mode switches off the radio but not the cable |
| 9 | **Approved programs only.** A program that did not come with the system runs only after approval, and only while its contents stay the same. A replaced system program does not run: the copy inside the kernel is used. Programs cannot change `/bin`, the list of approvals or the trusted authorities. | `approve file` | editions for companies |
| 10 | **Fingerprints and duplicates.** The SHA-256 fingerprint of any file; files with identical contents, and how much space the copies take. | `hash file`, `dupes [folder]` | fingerprint: a command for the initiated; duplicates: separate programs |

### Worth knowing about them

- There can be at most 15 snapshots. A snapshot holds the space of deleted and
  changed files until it is removed.
- A snapshot is not a backup: it is on the same disk. It protects from mistakes
  and bad programs, not from a broken disk.
- Freezing lasts until a restart or `thaw`; there is no permanent mode yet
  (number 15).
- After `seal` the original stays on the disk, and after deleting it the old
  blocks are not wiped (number 19).
- The passphrase of the vault and of sealed files cannot be recovered.
- The log covers everything that goes through the system's HTTP client (today:
  everything programs do), holds the last 64 entries and is gone after
  a restart. Pings and name lookups are not in it.
- Approval decides *what* runs. Nothing yet limits what an approved program does
  with the user's files - that is number 11.
- All of this was checked in the emulator; encryption with test vectors and in
  a full round (a file sealed, opened, with the same checksum).

## Designed, to be written

| No. | Feature | What it will rest on | Notes |
|---|---|---|---|
| 11 | **Permissions of programs:** network, files outside their own folder, sound - each separately, asked for at first use. A program without permission for the network sends nothing. | numbers 7 and 9, system calls | needs user accounts |
| 12 | **Encryption of the home folder and the whole disk** with a key from the login passphrase. | the cipher of number 5, at the level of KFS blocks | together with logging in |
| 13 | **Automatic snapshots and a timeline of files:** every hour and before every installation; in the file manager a slider, "show this folder as it was yesterday". | numbers 1 and 2 | the limit of 15 snapshots has to go |
| 14 | **A model with tools:** an assistant that, with permission, reads and writes files, runs programs and writes new ones - always after a snapshot, so that everything it does can be undone. | the chat, numbers 1, 9, 11 | the goal of the whole project |
| 15 | **Guest or kiosk mode:** permanent freezing, lifted with the administrator's passphrase. | number 3 | a small extension |
| 16 | **Differential backup:** only what changed between two snapshots is sent to another disk or server, encrypted by the sender. | numbers 1 and 5, network | the server need not be trusted |
| 17 | **One-time codes for two-step logins**, kept in the vault. | number 6 | needs SHA-1 and UTC (time zones) |
| 18 | **A built-in VPN (WireGuard).** | X25519 and ChaCha20-Poly1305 are in the kernel already; one hash function and UDP sockets for the tunnel are missing | |
| 19 | **Deleting beyond recovery:** every file encrypted with its own key, and deleting means destroying the key. | number 12 | the only honest way on SSDs |
| 20 | **A system in a pocket:** all of KairOS with its data on an encrypted stick, starting on any computer and leaving no trace on it. | start from USB (done), numbers 3 and 12 | |
