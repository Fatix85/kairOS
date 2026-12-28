#!/usr/bin/env python3
"""Refreshes trust/: the root certificates KairOS ships in /etc/trust.

Takes the Mozilla root list (as packaged in the Python module "certifi")
and keeps the roots KairOS can check: ECDSA keys on P-256 or P-384 and
RSA keys from 2048 to 4096 bits.
Run it by hand now and then; the build only copies what is in trust/.
"""
import base64
import hashlib
import pathlib
import re
import warnings

import certifi
from cryptography import x509
from cryptography.hazmat.primitives.asymmetric import ec, rsa

warnings.simplefilter("ignore")
out = pathlib.Path(__file__).resolve().parent.parent / "trust"
out.mkdir(exist_ok=True)
for old in out.glob("*.der"):
    old.unlink()
pem = open(certifi.where()).read()
count = 0
for block in re.findall(r"-----BEGIN CERTIFICATE-----(.*?)-----END CERTIFICATE-----", pem, re.S):
    der = base64.b64decode(block)
    key = x509.load_der_x509_certificate(der).public_key()
    usable = (isinstance(key, ec.EllipticCurvePublicKey) and key.curve.name in ("secp256r1", "secp384r1")) or (
        isinstance(key, rsa.RSAPublicKey) and 2048 <= key.key_size <= 4096
    )
    if usable:
        (out / (hashlib.sha256(der).hexdigest()[:16] + ".der")).write_bytes(der)
        count += 1
print(f"{count} roots written to {out} (source: certifi {certifi.__version__})")
