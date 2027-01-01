//! X.509 certificates: reading them and checking that a server's
//! certificate chain leads to a certificate this computer trusts.
//!
//! Supported: ECDSA on P-256 and P-384, and RSA from 2048 to 4096 bits,
//! each with SHA-256, SHA-384 or SHA-512. SHA-1 signatures are refused.

use crate::crypto::ecdsa::{self, CurveId};
use crate::crypto::rsa::{self, HashId};
use crate::crypto::sha2::{Digest, Hash, Sha256, Sha384, Sha512};
use alloc::vec::Vec;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Error {
    Malformed,
    /// A signature or key type outside the supported set.
    UnsupportedAlgorithm,
    UnsupportedExtension,
    WrongHost,
    NotYetValid,
    Expired,
    UnknownIssuer,
    BadSignature,
    NotAnAuthority,
    ChainTooLong,
    NoTrustedCertificates,
}

impl Error {
    pub fn text(self) -> &'static str {
        match self {
            Error::Malformed => tr!("the server's certificate is damaged" | "certyfikat serwera jest uszkodzony"),
            Error::UnsupportedAlgorithm => tr!("the server's certificate uses a key or signature type this version cannot check" | "certyfikat serwera używa klucza lub podpisu, którego ta wersja nie umie sprawdzić"),
            Error::UnsupportedExtension => tr!("the server's certificate has a restriction this version cannot check" | "certyfikat serwera ma ograniczenie, którego ta wersja nie umie sprawdzić"),
            Error::WrongHost => tr!("the server's certificate is for a different host name" | "certyfikat serwera wystawiono na inną nazwę"),
            Error::NotYetValid => tr!("the server's certificate is not valid yet (is the computer's clock right?)" | "certyfikat serwera nie jest jeszcze ważny (czy zegar komputera idzie dobrze?)"),
            Error::Expired => tr!("the server's certificate has expired (is the computer's clock right?)" | "certyfikat serwera stracił ważność (czy zegar komputera idzie dobrze?)"),
            Error::UnknownIssuer => tr!("the server's certificate does not lead to a trusted authority" | "certyfikat serwera nie prowadzi do zaufanego urzędu"),
            Error::BadSignature => tr!("a signature in the server's certificate chain is wrong" | "podpis w łańcuchu certyfikatów serwera jest błędny"),
            Error::NotAnAuthority => tr!("the server's certificate was issued by a certificate not allowed to issue any" | "certyfikat serwera wystawiono certyfikatem, który nie ma do tego prawa"),
            Error::ChainTooLong => tr!("the server's certificate chain is too long" | "łańcuch certyfikatów serwera jest za długi"),
            Error::NoTrustedCertificates => tr!("no trusted authorities are installed in /etc/trust" | "w /etc/trust nie ma zaufanych urzędów"),
        }
    }
}

// --- DER -------------------------------------------------------------------------

/// One element: its tag, its contents, and the whole encoding.
pub struct Element<'a> {
    pub tag: u8,
    pub body: &'a [u8],
    pub whole: &'a [u8],
}

pub struct Reader<'a>(pub &'a [u8]);

impl<'a> Reader<'a> {
    pub fn done(&self) -> bool {
        self.0.is_empty()
    }

    pub fn next(&mut self) -> Result<Element<'a>, Error> {
        let data = self.0;
        let (&tag, &first) = (data.first().ok_or(Error::Malformed)?, data.get(1).ok_or(Error::Malformed)?);
        let (header, length) = match first {
            0..=0x7F => (2, first as usize),
            0x81..=0x83 => {
                let count = (first & 0x7F) as usize;
                let bytes = data.get(2..2 + count).ok_or(Error::Malformed)?;
                (2 + count, bytes.iter().fold(0usize, |n, &b| n << 8 | b as usize))
            }
            _ => return Err(Error::Malformed),
        };
        let body = data.get(header..header + length).ok_or(Error::Malformed)?;
        self.0 = &data[header + length..];
        Ok(Element { tag, body, whole: &data[..header + length] })
    }

    pub fn expect(&mut self, tag: u8) -> Result<Element<'a>, Error> {
        let element = self.next()?;
        if element.tag == tag {
            Ok(element)
        } else {
            Err(Error::Malformed)
        }
    }
}

const SEQUENCE: u8 = 0x30;
const INTEGER: u8 = 0x02;
const BIT_STRING: u8 = 0x03;
const OCTET_STRING: u8 = 0x04;
const OID: u8 = 0x06;
const BOOLEAN: u8 = 0x01;

const OID_ECDSA_SHA256: &[u8] = &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x04, 0x03, 0x02];
const OID_ECDSA_SHA384: &[u8] = &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x04, 0x03, 0x03];
const OID_ECDSA_SHA512: &[u8] = &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x04, 0x03, 0x04];
const OID_RSA_SHA256: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x0B];
const OID_RSA_SHA384: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x0C];
const OID_RSA_SHA512: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x0D];
const OID_RSA_KEY: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x01];
const OID_EC_KEY: &[u8] = &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x02, 0x01];
const OID_P256: &[u8] = &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x03, 0x01, 0x07];
const OID_P384: &[u8] = &[0x2B, 0x81, 0x04, 0x00, 0x22];
const OID_KEY_USAGE: &[u8] = &[0x55, 0x1D, 0x0F];
const OID_ALT_NAME: &[u8] = &[0x55, 0x1D, 0x11];
const OID_BASIC: &[u8] = &[0x55, 0x1D, 0x13];
const OID_POLICIES: &[u8] = &[0x55, 0x1D, 0x20];
const OID_EXT_KEY_USAGE: &[u8] = &[0x55, 0x1D, 0x25];

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Signature {
    Ecdsa(HashId),
    Rsa(HashId),
    Unsupported,
}

#[derive(Clone, Copy)]
pub enum PublicKey<'a> {
    /// `point` is 04 || X || Y.
    Ec { curve: CurveId, point: &'a [u8] },
    /// Both numbers big-endian.
    Rsa { modulus: &'a [u8], exponent: &'a [u8] },
}

impl PublicKey<'_> {
    pub fn describe(&self) -> &'static str {
        match self {
            PublicKey::Ec { curve: CurveId::P256, .. } => "P-256",
            PublicKey::Ec { curve: CurveId::P384, .. } => "P-384",
            PublicKey::Rsa { modulus, .. } if modulus.len() > 400 => "RSA-4096",
            PublicKey::Rsa { modulus, .. } if modulus.len() > 300 => "RSA-3072",
            PublicKey::Rsa { .. } => "RSA-2048",
        }
    }
}

pub struct Certificate<'a> {
    pub raw: &'a [u8],
    tbs: &'a [u8],
    signature_kind: Signature,
    signature: &'a [u8],
    pub issuer: &'a [u8],
    pub subject: &'a [u8],
    /// Validity as numbers of the form YYYYMMDDHHMMSS.
    pub not_before: u64,
    pub not_after: u64,
    pub key: Option<PublicKey<'a>>,
    pub authority: bool,
    alt_names: &'a [u8],
}

fn time(element: &Element) -> Result<u64, Error> {
    let digits = element.body.strip_suffix(b"Z").ok_or(Error::Malformed)?;
    if !digits.iter().all(u8::is_ascii_digit) {
        return Err(Error::Malformed);
    }
    let number = digits.iter().fold(0u64, |n, &d| n * 10 + (d - b'0') as u64);
    match (element.tag, digits.len()) {
        // Two-digit years: 50-99 mean 19xx, 00-49 mean 20xx.
        (0x17, 12) if number >= 500_000_000_000 => Ok(19_000_000_000_000 + number),
        (0x17, 12) => Ok(20_000_000_000_000 + number),
        (0x18, 14) => Ok(number),
        _ => Err(Error::Malformed),
    }
}

impl<'a> Certificate<'a> {
    pub fn parse(raw: &'a [u8]) -> Result<Certificate<'a>, Error> {
        let mut outer = Reader(raw);
        let certificate = outer.expect(SEQUENCE)?;
        let mut parts = Reader(certificate.body);
        let tbs = parts.expect(SEQUENCE)?;
        let algorithm = parts.expect(SEQUENCE)?;
        let signature = parts.expect(BIT_STRING)?;
        let signature_kind = match Reader(algorithm.body).expect(OID)?.body {
            OID_ECDSA_SHA256 => Signature::Ecdsa(HashId::Sha256),
            OID_ECDSA_SHA384 => Signature::Ecdsa(HashId::Sha384),
            OID_ECDSA_SHA512 => Signature::Ecdsa(HashId::Sha512),
            OID_RSA_SHA256 => Signature::Rsa(HashId::Sha256),
            OID_RSA_SHA384 => Signature::Rsa(HashId::Sha384),
            OID_RSA_SHA512 => Signature::Rsa(HashId::Sha512),
            _ => Signature::Unsupported,
        };
        let signature = signature.body.strip_prefix(&[0]).ok_or(Error::Malformed)?;

        let mut fields = Reader(tbs.body);
        let mut field = fields.next()?;
        if field.tag == 0xA0 {
            field = fields.next()?; // version present; serial number follows
        }
        if field.tag != INTEGER {
            return Err(Error::Malformed);
        }
        fields.expect(SEQUENCE)?; // signature algorithm, repeated
        let issuer = fields.expect(SEQUENCE)?.whole;
        let mut validity = Reader(fields.expect(SEQUENCE)?.body);
        let not_before = time(&validity.next()?)?;
        let not_after = time(&validity.next()?)?;
        let subject = fields.expect(SEQUENCE)?.whole;

        let mut key_info = Reader(fields.expect(SEQUENCE)?.body);
        let mut key_algorithm = Reader(key_info.expect(SEQUENCE)?.body);
        let key_bits = key_info.expect(BIT_STRING)?;
        let key_bits = key_bits.body.strip_prefix(&[0]).ok_or(Error::Malformed)?;
        let key = match key_algorithm.expect(OID)?.body {
            OID_EC_KEY => match key_algorithm.expect(OID)?.body {
                OID_P256 => Some(PublicKey::Ec { curve: CurveId::P256, point: key_bits }),
                OID_P384 => Some(PublicKey::Ec { curve: CurveId::P384, point: key_bits }),
                _ => None,
            },
            OID_RSA_KEY => {
                let mut numbers = Reader(Reader(key_bits).expect(SEQUENCE)?.body);
                let modulus = numbers.expect(INTEGER)?.body;
                let exponent = numbers.expect(INTEGER)?.body;
                Some(PublicKey::Rsa { modulus, exponent })
            }
            _ => None,
        };

        let (mut authority, mut alt_names) = (false, &[][..]);
        while !fields.done() {
            let field = fields.next()?;
            if field.tag != 0xA3 {
                continue; // unique identifiers, never used in practice
            }
            let mut extensions = Reader(Reader(field.body).expect(SEQUENCE)?.body);
            while !extensions.done() {
                let mut extension = Reader(extensions.expect(SEQUENCE)?.body);
                let id = extension.expect(OID)?.body;
                let mut value = extension.next()?;
                let mut critical = false;
                if value.tag == BOOLEAN {
                    critical = value.body != [0];
                    value = extension.next()?;
                }
                if value.tag != OCTET_STRING {
                    return Err(Error::Malformed);
                }
                match id {
                    OID_BASIC => {
                        let mut basic = Reader(Reader(value.body).expect(SEQUENCE)?.body);
                        if !basic.done() {
                            let first = basic.next()?;
                            authority = first.tag == BOOLEAN && first.body != [0];
                        }
                    }
                    OID_ALT_NAME => alt_names = Reader(value.body).expect(SEQUENCE)?.body,
                    OID_KEY_USAGE | OID_POLICIES | OID_EXT_KEY_USAGE => {}
                    // A restriction we do not understand must not be ignored.
                    _ if critical => return Err(Error::UnsupportedExtension),
                    _ => {}
                }
            }
        }
        Ok(Certificate {
            raw,
            tbs: tbs.whole,
            signature_kind,
            signature,
            issuer,
            subject,
            not_before,
            not_after,
            key,
            authority,
            alt_names,
        })
    }

    /// A short name for display: the common name of the subject, or
    /// failing that its organization.
    pub fn name(&self) -> &'a str {
        let find = |attribute: u8| {
            let pattern = [0x06, 0x03, 0x55, 0x04, attribute];
            let at = self.subject.windows(5).position(|w| w == pattern)?;
            let value = Reader(&self.subject[at + 5..]).next().ok()?;
            core::str::from_utf8(value.body).ok()
        };
        find(3).or_else(|| find(10)).or_else(|| find(11)).unwrap_or(tr!("(unnamed)" | "(bez nazwy)"))
    }

    fn check_dates(&self, now: u64) -> Result<(), Error> {
        if now < self.not_before {
            Err(Error::NotYetValid)
        } else if now > self.not_after {
            Err(Error::Expired)
        } else {
            Ok(())
        }
    }

    /// Does the certificate name this host? Only the list of alternative
    /// names counts; "*.example.org" covers exactly one extra label.
    pub fn matches_host(&self, host: &str) -> bool {
        let host = host.strip_suffix('.').unwrap_or(host);
        let address = crate::net::Ip::parse(host);
        let mut names = Reader(self.alt_names);
        while let Ok(name) = names.next() {
            match (name.tag, address) {
                (0x87, Some(ip)) if name.body == ip.0 => return true,
                (0x82, None) => {
                    let Ok(pattern) = core::str::from_utf8(name.body) else { continue };
                    if pattern.eq_ignore_ascii_case(host) {
                        return true;
                    }
                    if let (Some(suffix), Some((_, rest))) = (pattern.strip_prefix("*."), host.split_once('.')) {
                        if suffix.contains('.') && suffix.eq_ignore_ascii_case(rest) {
                            return true;
                        }
                    }
                }
                _ => {}
            }
        }
        false
    }

    /// Was this certificate signed with the private half of `key`?
    fn signed_by(&self, key: &PublicKey) -> Result<(), Error> {
        let hash = match self.signature_kind {
            Signature::Ecdsa(hash) | Signature::Rsa(hash) => hash,
            Signature::Unsupported => return Err(Error::UnsupportedAlgorithm),
        };
        let digest: Digest = match hash {
            HashId::Sha256 => Sha256::digest(self.tbs),
            HashId::Sha384 => Sha384::digest(self.tbs),
            HashId::Sha512 => Sha512::digest(self.tbs),
        };
        let good = match (self.signature_kind, key) {
            (Signature::Ecdsa(_), PublicKey::Ec { .. }) => verify_ecdsa(key, digest.as_bytes(), self.signature),
            (Signature::Rsa(hash), PublicKey::Rsa { modulus, exponent }) => {
                rsa::verify_pkcs1(modulus, exponent, hash, digest.as_bytes(), self.signature)
            }
            _ => false,
        };
        if good {
            Ok(())
        } else {
            Err(Error::BadSignature)
        }
    }
}

/// Check an ECDSA signature given as DER: SEQUENCE { r, s }.
pub fn verify_ecdsa(key: &PublicKey, digest: &[u8], signature: &[u8]) -> bool {
    let PublicKey::Ec { curve, point } = key else {
        return false;
    };
    let parsed = (|| {
        let mut pair = Reader(Reader(signature).expect(SEQUENCE)?.body);
        Ok::<_, Error>((pair.expect(INTEGER)?.body, pair.expect(INTEGER)?.body))
    })();
    match parsed {
        Ok((r, s)) => ecdsa::verify(*curve, point, digest, r, s),
        Err(_) => false,
    }
}

const MAX_DEPTH: usize = 6;

/// Check the chain a server presented: the first certificate must name
/// `host`, every certificate must be within its dates, and signatures must
/// lead from the first certificate to one of the `trusted` ones.
pub fn verify_chain(chain: &[&[u8]], trusted: &[Vec<u8>], host: &str, now: u64) -> Result<(), Error> {
    if super::trust::certificates(trusted).next().is_none() {
        return Err(Error::NoTrustedCertificates);
    }
    let leaf = Certificate::parse(chain.first().ok_or(Error::Malformed)?)?;
    if !leaf.matches_host(host) {
        return Err(Error::WrongHost);
    }
    leaf.check_dates(now)?;
    leaf.key.ok_or(Error::UnsupportedAlgorithm)?;

    let mut current = leaf;
    let mut first_failure = Error::UnknownIssuer;
    for _ in 0..MAX_DEPTH {
        // Trusted directly, or issued by a trusted certificate?
        for anchor in super::trust::certificates(trusted) {
            if anchor == current.raw {
                return Ok(());
            }
            let Ok(anchor) = Certificate::parse(anchor) else { continue };
            if anchor.subject != current.issuer {
                continue;
            }
            let Some(key) = &anchor.key else {
                first_failure = Error::UnsupportedAlgorithm;
                continue;
            };
            match anchor.check_dates(now).and_then(|()| current.signed_by(key)) {
                Ok(()) => return Ok(()),
                Err(error) => first_failure = error,
            }
        }
        // Otherwise climb one step using a certificate the server sent.
        let mut next = None;
        for raw in chain.iter().skip(1) {
            let candidate = Certificate::parse(raw)?;
            if candidate.subject != current.issuer || candidate.raw == current.raw {
                continue;
            }
            if !candidate.authority {
                return Err(Error::NotAnAuthority);
            }
            candidate.check_dates(now)?;
            let key = candidate.key.as_ref().ok_or(Error::UnsupportedAlgorithm)?;
            current.signed_by(key)?;
            next = Some(candidate);
            break;
        }
        match next {
            Some(candidate) => current = candidate,
            None => {
                // Name the real reason when it is the kind of signature.
                if current.signature_kind == Signature::Unsupported {
                    return Err(Error::UnsupportedAlgorithm);
                }
                return Err(first_failure);
            }
        }
    }
    Err(Error::ChainTooLong)
}
