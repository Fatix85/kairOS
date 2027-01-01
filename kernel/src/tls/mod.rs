//! TLS 1.3 client (RFC 8446): encrypted, authenticated connections.
//!
//! One combination only: X25519 key agreement and ChaCha20-Poly1305 with
//! SHA-256; server certificates with ECDSA or RSA keys. No older protocol
//! versions, no session resumption, no early data.

pub mod trust;
pub mod x509;

use crate::crypto::sha2::{hkdf_expand, hkdf_extract, hmac, Hash, Sha256, Sha384, Sha512};
use crate::crypto::{chacha, equal, random, x25519};
use crate::net::tcp::Stream;
use crate::net::{self, Ip};
use alloc::vec::Vec;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Error {
    Net(net::Error),
    Certificate(x509::Error),
    /// The server ended the handshake with this alert number.
    Alert(u8),
    /// The server offers nothing this client implements.
    Unsupported,
    /// The server broke the rules of the protocol.
    Protocol,
    /// A record failed its authenticity check.
    BadRecord,
    BadServerSignature,
}

impl Error {
    pub fn text(self) -> &'static str {
        match self {
            Error::Net(error) => error.text(),
            Error::Certificate(error) => error.text(),
            Error::Alert(40) => tr!("the server refused the secure connection (no common cipher or key type)" | "serwer odmówił bezpiecznego połączenia (brak wspólnego szyfru lub rodzaju klucza)"),
            Error::Alert(70) => tr!("the server does not speak TLS 1.3" | "serwer nie zna TLS 1.3"),
            Error::Alert(112) => tr!("the server does not know this host name" | "serwer nie zna tej nazwy"),
            Error::Alert(_) => tr!("the server aborted the secure connection" | "serwer przerwał bezpieczne połączenie"),
            Error::Unsupported => tr!("the server needs a cipher or key exchange this version does not have" | "serwer wymaga szyfru lub wymiany kluczy, których ta wersja nie ma"),
            Error::Protocol => tr!("the server sent an invalid TLS message" | "serwer przysłał niepoprawny komunikat TLS"),
            Error::BadRecord => tr!("encrypted data was damaged or tampered with" | "zaszyfrowane dane zostały uszkodzone albo podmienione"),
            Error::BadServerSignature => tr!("the server could not prove it owns its certificate" | "serwer nie dowiódł, że certyfikat należy do niego"),
        }
    }
}

impl From<net::Error> for Error {
    fn from(error: net::Error) -> Error {
        Error::Net(error)
    }
}

impl From<x509::Error> for Error {
    fn from(error: x509::Error) -> Error {
        Error::Certificate(error)
    }
}

type Result<T> = core::result::Result<T, Error>;

const RECORD_HANDSHAKE: u8 = 22;
const RECORD_DATA: u8 = 23;
const RECORD_ALERT: u8 = 21;
const RECORD_CHANGE_CIPHER: u8 = 20;
const MAX_FRAGMENT: usize = 16384;

/// Keys for one direction.
struct Keys {
    secret: [u8; 32],
    key: [u8; 32],
    iv: [u8; 12],
    sequence: u64,
}

fn expand_label(secret: &[u8], label: &str, context: &[u8], out: &mut [u8]) {
    let mut info = [0u8; 96];
    let length = 4 + 6 + label.len() + context.len();
    info[..2].copy_from_slice(&(out.len() as u16).to_be_bytes());
    info[2] = (6 + label.len()) as u8;
    info[3..9].copy_from_slice(b"tls13 ");
    info[9..9 + label.len()].copy_from_slice(label.as_bytes());
    info[9 + label.len()] = context.len() as u8;
    info[10 + label.len()..length].copy_from_slice(context);
    hkdf_expand::<Sha256>(secret, &info[..length], out);
}

fn derive(secret: &[u8], label: &str, transcript: &[u8]) -> [u8; 32] {
    let mut out = [0u8; 32];
    expand_label(secret, label, transcript, &mut out);
    out
}

impl Keys {
    fn new(secret: [u8; 32]) -> Keys {
        let mut keys = Keys { secret, key: [0; 32], iv: [0; 12], sequence: 0 };
        expand_label(&secret, "key", &[], &mut keys.key);
        expand_label(&secret, "iv", &[], &mut keys.iv);
        keys
    }

    /// The next generation of keys (after a KeyUpdate message).
    fn update(&mut self) {
        *self = Keys::new(derive(&self.secret, "traffic upd", &[]));
    }

    fn nonce(&mut self) -> [u8; 12] {
        let mut nonce = self.iv;
        for (n, s) in nonce[4..].iter_mut().zip(self.sequence.to_be_bytes()) {
            *n ^= s;
        }
        self.sequence += 1;
        nonce
    }
}

pub struct TlsStream {
    tcp: Stream,
    /// Bytes from the network not yet made into a record.
    incoming: Vec<u8>,
    /// Decrypted application data not yet read by the owner.
    plain: Vec<u8>,
    plain_at: usize,
    /// Handshake bytes not yet made into a message.
    handshake: Vec<u8>,
    rx: Option<Keys>,
    tx: Option<Keys>,
    finished: bool,
}

impl TlsStream {
    // --- records -------------------------------------------------------------------

    fn send_record(&mut self, kind: u8, data: &[u8]) -> Result<()> {
        for piece in data.chunks(MAX_FRAGMENT).chain(data.is_empty().then_some(&[][..])) {
            let mut record = Vec::with_capacity(piece.len() + 22);
            match &mut self.tx {
                None => {
                    record.extend_from_slice(&[kind, 3, 3]);
                    record.extend_from_slice(&(piece.len() as u16).to_be_bytes());
                    record.extend_from_slice(piece);
                }
                Some(keys) => {
                    let length = piece.len() + 17;
                    record.extend_from_slice(&[RECORD_DATA, 3, 3]);
                    record.extend_from_slice(&(length as u16).to_be_bytes());
                    record.extend_from_slice(piece);
                    record.push(kind);
                    let nonce = keys.nonce();
                    let (header, body) = record.split_at_mut(5);
                    let tag = chacha::seal(&keys.key, &nonce, header, body);
                    record.extend_from_slice(&tag);
                }
            }
            self.tcp.write_all(&record)?;
        }
        Ok(())
    }

    /// The next record, decrypted: (content type, contents). None means
    /// the server closed the connection.
    fn read_record(&mut self) -> Result<Option<(u8, Vec<u8>)>> {
        loop {
            let mut buffer = [0u8; 2048];
            let needed = match self.incoming.get(..5) {
                Some(header) => 5 + u16::from_be_bytes([header[3], header[4]]) as usize,
                None => 5,
            };
            if needed > 5 + MAX_FRAGMENT + 256 {
                return Err(Error::Protocol);
            }
            if self.incoming.len() < needed || self.incoming.len() < 5 {
                let count = self.tcp.read(&mut buffer, 30_000)?;
                if count == 0 {
                    // Without a proper goodbye the data may have been cut short.
                    return if self.incoming.is_empty() { Ok(None) } else { Err(Error::Protocol) };
                }
                self.incoming.extend_from_slice(&buffer[..count]);
                continue;
            }
            let mut record: Vec<u8> = self.incoming.drain(..needed).collect();
            let kind = record[0];
            match &mut self.rx {
                // Compatibility filler that carries no meaning in TLS 1.3.
                _ if kind == RECORD_CHANGE_CIPHER => continue,
                None => {
                    record.drain(..5);
                    return self.screen(kind, record);
                }
                Some(keys) => {
                    if kind != RECORD_DATA || record.len() < 5 + 17 {
                        return Err(Error::Protocol);
                    }
                    let nonce = keys.nonce();
                    let (header, rest) = record.split_at_mut(5);
                    let (body, tag) = rest.split_at_mut(rest.len() - 16);
                    if !chacha::open(&keys.key, &nonce, header, body, tag) {
                        return Err(Error::BadRecord);
                    }
                    // The real type is the last non-zero byte.
                    let end = body.iter().rposition(|&b| b != 0).ok_or(Error::Protocol)?;
                    let real = body[end];
                    record.truncate(5 + end);
                    record.drain(..5);
                    return self.screen(real, record);
                }
            }
        }
    }

    fn screen(&mut self, kind: u8, data: Vec<u8>) -> Result<Option<(u8, Vec<u8>)>> {
        if kind == RECORD_ALERT {
            return match data.get(1) {
                Some(0) => Ok(None), // close_notify: an orderly end
                Some(&code) => Err(Error::Alert(code)),
                None => Err(Error::Protocol),
            };
        }
        Ok(Some((kind, data)))
    }

    /// The next whole handshake message, header included.
    fn read_handshake(&mut self) -> Result<Vec<u8>> {
        loop {
            if let Some(header) = self.handshake.get(..4) {
                let length = 4 + u32::from_be_bytes([0, header[1], header[2], header[3]]) as usize;
                if length > 128 * 1024 {
                    return Err(Error::Protocol);
                }
                if self.handshake.len() >= length {
                    return Ok(self.handshake.drain(..length).collect());
                }
            }
            match self.read_record()? {
                Some((RECORD_HANDSHAKE, data)) => self.handshake.extend_from_slice(&data),
                Some(_) => return Err(Error::Protocol),
                None => return Err(Error::Net(net::Error::Closed)),
            }
        }
    }

    // --- handshake -----------------------------------------------------------------

    /// Open an encrypted connection to `host` and verify who answers.
    pub fn connect(host: &str, address: Ip, port: u16, timeout_ms: u32) -> Result<TlsStream> {
        // Load the trusted authorities first: without them there is no
        // point in talking to the server at all.
        let trusted = trust::load();
        if trust::certificates(&trusted).next().is_none() {
            return Err(Error::Certificate(x509::Error::NoTrustedCertificates));
        }
        let tcp = Stream::connect(address, port, timeout_ms)?;
        let mut tls = TlsStream {
            tcp,
            incoming: Vec::new(),
            plain: Vec::new(),
            plain_at: 0,
            handshake: Vec::new(),
            rx: None,
            tx: None,
            finished: false,
        };

        let mut secrets = [0u8; 64];
        random::fill(&mut secrets);
        let private: [u8; 32] = secrets[..32].try_into().unwrap();
        let public = x25519::public_key(&private);

        // ClientHello.
        let mut hello = Vec::with_capacity(200 + host.len());
        hello.extend_from_slice(&[1, 0, 0, 0, 3, 3]);
        hello.extend_from_slice(&secrets[32..]); // random
        hello.push(0); // no session to resume
        hello.extend_from_slice(&[0, 2, 0x13, 0x03]); // TLS_CHACHA20_POLY1305_SHA256
        hello.extend_from_slice(&[1, 0]); // no compression
        let extensions_at = hello.len();
        hello.extend_from_slice(&[0, 0]);
        let extension = |hello: &mut Vec<u8>, kind: u16, body: &[u8]| {
            hello.extend_from_slice(&kind.to_be_bytes());
            hello.extend_from_slice(&(body.len() as u16).to_be_bytes());
            hello.extend_from_slice(body);
        };
        if Ip::parse(host).is_none() {
            let mut name = Vec::with_capacity(host.len() + 5);
            name.extend_from_slice(&(host.len() as u16 + 3).to_be_bytes());
            name.push(0);
            name.extend_from_slice(&(host.len() as u16).to_be_bytes());
            name.extend_from_slice(host.as_bytes());
            extension(&mut hello, 0, &name);
        }
        extension(&mut hello, 43, &[2, 3, 4]); // TLS 1.3
        extension(&mut hello, 10, &[0, 2, 0, 0x1D]); // x25519
        // Signatures: ECDSA P-256 and P-384, RSA-PSS, and RSA PKCS #1 (the
        // last only inside certificates).
        extension(&mut hello, 13, &[0, 16, 4, 3, 5, 3, 8, 4, 8, 5, 8, 6, 4, 1, 5, 1, 6, 1]);
        extension(&mut hello, 16, &[0, 9, 8, b'h', b't', b't', b'p', b'/', b'1', b'.', b'1']);
        let mut share = [0u8; 38];
        share[..6].copy_from_slice(&[0, 36, 0, 0x1D, 0, 32]);
        share[6..].copy_from_slice(&public);
        extension(&mut hello, 51, &share);
        let extensions = (hello.len() - extensions_at - 2) as u16;
        hello[extensions_at..extensions_at + 2].copy_from_slice(&extensions.to_be_bytes());
        let body = (hello.len() - 4) as u32;
        hello[1..4].copy_from_slice(&body.to_be_bytes()[1..]);

        let mut transcript = Sha256::new();
        transcript.update(&hello);
        tls.send_record(RECORD_HANDSHAKE, &hello)?;

        // ServerHello.
        let message = tls.read_handshake()?;
        let server_public = parse_server_hello(&message)?;
        transcript.update(&message);

        let shared = x25519::scalar_mult(&private, &server_public);
        if shared == [0; 32] {
            return Err(Error::Protocol);
        }
        let zeros = [0u8; 32];
        let empty = Sha256::digest(&[]);
        let early = hkdf_extract::<Sha256>(&zeros, &zeros);
        let handshake_secret =
            hkdf_extract::<Sha256>(&derive(early.as_bytes(), "derived", empty.as_bytes()), &shared);
        let hello_hash = transcript.clone().finish();
        let client_secret = derive(handshake_secret.as_bytes(), "c hs traffic", hello_hash.as_bytes());
        let server_secret = derive(handshake_secret.as_bytes(), "s hs traffic", hello_hash.as_bytes());
        tls.rx = Some(Keys::new(server_secret));

        // The server's encrypted part: who it is, and proof.
        let now = trust::now();
        let mut certificates: Vec<u8> = Vec::new();
        let mut proven = false;
        let mut wants_certificate = false;
        loop {
            let message = tls.read_handshake()?;
            let body = &message[4..];
            let before = transcript.clone().finish();
            match message[0] {
                8 => {} // EncryptedExtensions: nothing we must act on
                13 => wants_certificate = true,
                11 if certificates.is_empty() => {
                    certificates = body.to_vec();
                    let chain = parse_certificates(&certificates)?;
                    x509::verify_chain(&chain, &trusted, host, now)?;
                }
                15 if !certificates.is_empty() => {
                    let chain = parse_certificates(&certificates)?;
                    let leaf = x509::Certificate::parse(chain[0])?;
                    let key = leaf.key.ok_or(Error::Protocol)?;
                    verify_proof(&key, body, before.as_bytes())?;
                    proven = true;
                }
                20 => {
                    if !proven {
                        return Err(Error::Protocol);
                    }
                    let key = derive(&server_secret, "finished", &[]);
                    let expected = hmac::<Sha256>(&key, &[before.as_bytes()]);
                    if !equal(expected.as_bytes(), body) {
                        return Err(Error::BadRecord);
                    }
                    transcript.update(&message);
                    break;
                }
                _ => return Err(Error::Protocol),
            }
            transcript.update(&message);
        }

        // Application secrets come from the transcript up to here.
        let server_done = transcript.clone().finish();
        let master = hkdf_extract::<Sha256>(
            &derive(handshake_secret.as_bytes(), "derived", empty.as_bytes()),
            &zeros,
        );
        let client_data = derive(master.as_bytes(), "c ap traffic", server_done.as_bytes());
        let server_data = derive(master.as_bytes(), "s ap traffic", server_done.as_bytes());

        // Our closing part, still under the handshake keys.
        tls.tx = Some(Keys::new(client_secret));
        if wants_certificate {
            // Asked to identify ourselves: we have no certificate.
            let none = [11, 0, 0, 4, 0, 0, 0, 0];
            transcript.update(&none);
            tls.send_record(RECORD_HANDSHAKE, &none)?;
        }
        let key = derive(&client_secret, "finished", &[]);
        let verify = hmac::<Sha256>(&key, &[transcript.clone().finish().as_bytes()]);
        let mut finished = Vec::with_capacity(36);
        finished.extend_from_slice(&[20, 0, 0, 32]);
        finished.extend_from_slice(verify.as_bytes());
        tls.send_record(RECORD_HANDSHAKE, &finished)?;

        tls.rx = Some(Keys::new(server_data));
        tls.tx = Some(Keys::new(client_data));
        tls.finished = true;
        Ok(tls)
    }

    // --- application data ------------------------------------------------------------

    pub fn write_all(&mut self, data: &[u8]) -> Result<()> {
        self.send_record(RECORD_DATA, data)
    }

    /// Read decrypted data; 0 means the server has finished sending.
    pub fn read(&mut self, out: &mut [u8]) -> Result<usize> {
        while self.plain_at == self.plain.len() {
            let Some((kind, data)) = self.read_record()? else {
                return Ok(0);
            };
            match kind {
                RECORD_DATA => {
                    self.plain = data;
                    self.plain_at = 0;
                }
                RECORD_HANDSHAKE => self.after_handshake(&data)?,
                _ => return Err(Error::Protocol),
            }
        }
        let count = out.len().min(self.plain.len() - self.plain_at);
        out[..count].copy_from_slice(&self.plain[self.plain_at..self.plain_at + count]);
        self.plain_at += count;
        Ok(count)
    }

    /// Messages the server may send at any time after the handshake.
    fn after_handshake(&mut self, data: &[u8]) -> Result<()> {
        self.handshake.extend_from_slice(data);
        while let Some(header) = self.handshake.get(..4) {
            let length = 4 + u32::from_be_bytes([0, header[1], header[2], header[3]]) as usize;
            if self.handshake.len() < length {
                break;
            }
            let message: Vec<u8> = self.handshake.drain(..length).collect();
            match message[0] {
                4 => {} // a ticket for resuming later: not used
                24 => {
                    // The server moves to fresh keys, and may ask us to.
                    self.rx.as_mut().ok_or(Error::Protocol)?.update();
                    if message.get(4) == Some(&1) {
                        self.send_record(RECORD_HANDSHAKE, &[24, 0, 0, 1, 0])?;
                        self.tx.as_mut().ok_or(Error::Protocol)?.update();
                    }
                }
                _ => return Err(Error::Protocol),
            }
        }
        Ok(())
    }
}

impl Drop for TlsStream {
    fn drop(&mut self) {
        if self.finished {
            // Say goodbye, so the server knows nothing was cut off.
            let _ = self.send_record(RECORD_ALERT, &[1, 0]);
        }
    }
}

/// Check the ServerHello and return the server's key share.
fn parse_server_hello(message: &[u8]) -> Result<[u8; 32]> {
    // A fixed "random" value marks a request to start over with other
    // parameters; we have no others to offer.
    const RETRY: [u8; 8] = [0xCF, 0x21, 0xAD, 0x74, 0xE5, 0x9A, 0x61, 0x11];
    if message[0] != 2 {
        return Err(Error::Protocol);
    }
    let body = &message[4..];
    let random = body.get(2..34).ok_or(Error::Protocol)?;
    if random[..8] == RETRY {
        return Err(Error::Unsupported);
    }
    let session = *body.get(34).ok_or(Error::Protocol)? as usize;
    let rest = body.get(35 + session..).ok_or(Error::Protocol)?;
    if rest.len() < 5 {
        return Err(Error::Protocol);
    }
    if rest[..2] != [0x13, 0x03] || rest[2] != 0 {
        return Err(Error::Unsupported);
    }
    let length = u16::from_be_bytes([rest[3], rest[4]]) as usize;
    let mut extensions = rest.get(5..5 + length).ok_or(Error::Protocol)?;
    let (mut version_ok, mut share) = (false, None);
    while extensions.len() >= 4 {
        let kind = u16::from_be_bytes([extensions[0], extensions[1]]);
        let length = u16::from_be_bytes([extensions[2], extensions[3]]) as usize;
        let data = extensions.get(4..4 + length).ok_or(Error::Protocol)?;
        match kind {
            43 => version_ok = data == [3, 4],
            51 => {
                if data.len() != 36 || data[..4] != [0, 0x1D, 0, 32] {
                    return Err(Error::Unsupported);
                }
                share = Some(data[4..].try_into().unwrap());
            }
            _ => {}
        }
        extensions = &extensions[4 + length..];
    }
    match (version_ok, share) {
        (true, Some(share)) => Ok(share),
        // No version extension: the server answered with TLS 1.2.
        (false, _) => Err(Error::Alert(70)),
        _ => Err(Error::Protocol),
    }
}

/// Split a Certificate message into the certificates it carries.
fn parse_certificates(body: &[u8]) -> Result<Vec<&[u8]>> {
    let context = *body.first().ok_or(Error::Protocol)? as usize;
    let rest = body.get(1 + context..).ok_or(Error::Protocol)?;
    let total = rest.get(..3).ok_or(Error::Protocol)?;
    let total = u32::from_be_bytes([0, total[0], total[1], total[2]]) as usize;
    let mut list = rest.get(3..3 + total).ok_or(Error::Protocol)?;
    let mut chain = Vec::new();
    while !list.is_empty() {
        let length = list.get(..3).ok_or(Error::Protocol)?;
        let length = u32::from_be_bytes([0, length[0], length[1], length[2]]) as usize;
        chain.push(list.get(3..3 + length).ok_or(Error::Protocol)?);
        let after = list.get(3 + length..).ok_or(Error::Protocol)?;
        let extensions = after.get(..2).ok_or(Error::Protocol)?;
        let extensions = u16::from_be_bytes([extensions[0], extensions[1]]) as usize;
        list = after.get(2 + extensions..).ok_or(Error::Protocol)?;
    }
    if chain.is_empty() {
        return Err(Error::Protocol);
    }
    Ok(chain)
}

/// CertificateVerify: the server signs the conversation so far with the
/// key from its certificate.
fn verify_proof(key: &x509::PublicKey, body: &[u8], transcript: &[u8]) -> Result<()> {
    use crate::crypto::ecdsa::CurveId;
    if body.len() < 4 {
        return Err(Error::Protocol);
    }
    let scheme = u16::from_be_bytes([body[0], body[1]]);
    let length = u16::from_be_bytes([body[2], body[3]]) as usize;
    let signature = body.get(4..4 + length).ok_or(Error::Protocol)?;

    let mut signed = [0x20u8; 64 + 33 + 1 + 32];
    signed[64..97].copy_from_slice(b"TLS 1.3, server CertificateVerify");
    signed[97] = 0;
    signed[98..].copy_from_slice(transcript);
    use crate::crypto::rsa::{self, HashId};
    let good = match (scheme, key) {
        (0x0403, x509::PublicKey::Ec { curve: CurveId::P256, .. }) => {
            x509::verify_ecdsa(key, Sha256::digest(&signed).as_bytes(), signature)
        }
        (0x0503, x509::PublicKey::Ec { curve: CurveId::P384, .. }) => {
            x509::verify_ecdsa(key, Sha384::digest(&signed).as_bytes(), signature)
        }
        (0x0804..=0x0806, x509::PublicKey::Rsa { modulus, exponent }) => {
            let (hash, digest) = match scheme {
                0x0804 => (HashId::Sha256, Sha256::digest(&signed)),
                0x0805 => (HashId::Sha384, Sha384::digest(&signed)),
                _ => (HashId::Sha512, Sha512::digest(&signed)),
            };
            rsa::verify_pss(modulus, exponent, hash, digest.as_bytes(), signature)
        }
        _ => return Err(Error::Unsupported),
    };
    if good {
        Ok(())
    } else {
        Err(Error::BadServerSignature)
    }
}
