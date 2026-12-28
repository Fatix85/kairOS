# Third-party material

KairOS is written from scratch. Three things in this repository come from
elsewhere:

- **`trust/*.der`** are root certificates of public certificate authorities,
  taken from the Mozilla CA Certificate List as packaged in the Python module
  `certifi` (Mozilla Public License 2.0). `tools/roots.py` refreshes them.
  They are data, not code, and are not covered by this project's MIT license.
- **`kernel/src/crypto/x25519.rs`** follows the structure of the public-domain
  TweetNaCl implementation of Curve25519 (Bernstein, van Gastel, Janssen,
  Lange, Schwabe, Smetsers), and the Poly1305 code in
  `kernel/src/crypto/chacha.rs` uses the well-known 26-bit-limb arrangement
  from Andrew Moon's public-domain poly1305-donna.

- **`kernel/src/font8x16.bin`**, the font used when the computer starts
  through UEFI, is a set of 8x16 bitmaps drawn by `tools/font.py` from
  DejaVu Sans Mono (Bitstream Vera and DejaVu licenses, which allow this).
  When started by a BIOS, the system copies the BIOS's own font instead.
  The typographic marks and emoji in `kernel/src/font_extra.rs` are not from
  any font: they were drawn for this system (`tools/font_extra.py`).

The algorithms themselves are implemented from their specifications:
RFC 8439 (ChaCha20-Poly1305), RFC 7748 (X25519), RFC 8446 (TLS 1.3),
RFC 8017 and 8018 (RSA signatures, PBKDF2), FIPS 180-4 (SHA-2) and
FIPS 186-4 (ECDSA).

The cryptography has been checked against published test vectors, but it has
not been reviewed by anyone else. Do not rely on it to protect anything that
matters.
