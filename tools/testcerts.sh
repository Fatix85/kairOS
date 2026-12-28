#!/bin/sh
# Makes a throw-away certificate authority and server certificates for the
# TLS scenarios in tools/check.sh. Usage: testcerts.sh DIRECTORY
set -e
d="$1"
mkdir -p "$d"
cd "$d"
q() { "$@" 2>/dev/null; }

# Root (P-384) and an intermediate authority (P-256), like real chains.
q openssl ecparam -name secp384r1 -genkey -noout -out root.key
q openssl req -x509 -new -key root.key -sha384 -days 30 -subj "/O=KairOS Test/CN=Test Root" \
    -addext "basicConstraints=critical,CA:TRUE" -addext "keyUsage=critical,keyCertSign,cRLSign" -out root.pem
q openssl x509 -in root.pem -outform DER -out root.der

q openssl ecparam -name prime256v1 -genkey -noout -out mid.key
q openssl req -new -key mid.key -subj "/O=KairOS Test/CN=Test Intermediate" -out mid.csr
printf 'basicConstraints=critical,CA:TRUE\nkeyUsage=critical,keyCertSign,cRLSign\n' > mid.ext
q openssl x509 -req -in mid.csr -CA root.pem -CAkey root.key -CAcreateserial -sha384 -days 30 -extfile mid.ext -out mid.pem

# leaf NAME KEYTYPE DAYS-OR-DATES SAN
leaf() {
    name="$1"
    if [ "$2" = rsa ]; then
        q openssl genrsa -out "$name.key" 2048
    else
        q openssl ecparam -name prime256v1 -genkey -noout -out "$name.key"
    fi
    q openssl req -new -key "$name.key" -subj "/CN=$name" -out "$name.csr"
    printf 'subjectAltName=%s\nbasicConstraints=CA:FALSE\n' "$4" > "$name.ext"
    q openssl x509 -req -in "$name.csr" -CA mid.pem -CAkey mid.key -CAcreateserial -sha256 $3 -extfile "$name.ext" -out "$name.crt"
    cat "$name.crt" mid.pem > "$name.pem"
}
leaf good ec "-days 30" "DNS:kairos.test,DNS:*.wild.test"
# A certificate that ran out years ago (this OpenSSL cannot backdate one).
python3 - <<'PY'
import datetime
from cryptography import x509
from cryptography.hazmat.primitives import hashes, serialization
from cryptography.hazmat.primitives.asymmetric import ec
from cryptography.x509.oid import NameOID

mid = x509.load_pem_x509_certificate(open("mid.pem", "rb").read())
mid_key = serialization.load_pem_private_key(open("mid.key", "rb").read(), None)
key = ec.generate_private_key(ec.SECP256R1())
cert = (
    x509.CertificateBuilder()
    .subject_name(x509.Name([x509.NameAttribute(NameOID.COMMON_NAME, "expired")]))
    .issuer_name(mid.subject)
    .public_key(key.public_key())
    .serial_number(x509.random_serial_number())
    .not_valid_before(datetime.datetime(2020, 1, 1))
    .not_valid_after(datetime.datetime(2020, 2, 1))
    .add_extension(x509.SubjectAlternativeName([x509.DNSName("kairos.test")]), False)
    .sign(mid_key, hashes.SHA256())
)
open("expired.key", "wb").write(key.private_bytes(
    serialization.Encoding.PEM, serialization.PrivateFormat.TraditionalOpenSSL, serialization.NoEncryption()))
open("expired.pem", "wb").write(cert.public_bytes(serialization.Encoding.PEM) + open("mid.pem", "rb").read())
PY
leaf rsa rsa "-days 30" "DNS:kairos.test"
