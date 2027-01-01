//! A small HTTP/1.1 client: one request per connection, plain or over TLS.

use super::tcp::Stream;
use super::{resolve, Ip};
use crate::tls::{self, TlsStream};
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::Write;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Error {
    Net(super::Error),
    Tls(tls::Error),
    BadUrl,
    BadResponse,
    /// The receiver of the data asked to stop (disk full, for example).
    Stopped,
}

impl Error {
    pub fn text(self) -> &'static str {
        match self {
            Error::Net(error) => error.text(),
            Error::Tls(error) => error.text(),
            Error::BadUrl => tr!("not a valid address (expected http://host/path or https://host/path)" | "niepoprawny adres (ma być http://komputer/ścieżka albo https://komputer/ścieżka)"),
            Error::BadResponse => tr!("the server sent something that is not HTTP" | "serwer przysłał coś, co nie jest HTTP"),
            Error::Stopped => tr!("stopped" | "przerwano"),
        }
    }
}

impl From<super::Error> for Error {
    fn from(error: super::Error) -> Error {
        Error::Net(error)
    }
}

impl From<tls::Error> for Error {
    fn from(error: tls::Error) -> Error {
        match error {
            tls::Error::Net(error) => Error::Net(error),
            other => Error::Tls(other),
        }
    }
}

pub struct Response {
    pub status: u32,
    pub server: Ip,
    pub encrypted: bool,
    /// Body bytes received.
    pub length: u64,
}

struct Url<'a> {
    secure: bool,
    host: &'a str,
    port: u16,
    path: &'a str,
}

fn parse(url: &str) -> Result<Url<'_>, Error> {
    let (secure, rest) = match (url.strip_prefix("https://"), url.strip_prefix("http://")) {
        (Some(rest), _) => (true, rest),
        (_, Some(rest)) => (false, rest),
        _ => (false, url),
    };
    let (authority, path) = match rest.find('/') {
        Some(at) => (&rest[..at], &rest[at..]),
        None => (rest, "/"),
    };
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port)) => (host, port.parse().map_err(|_| Error::BadUrl)?),
        None => (authority, if secure { 443 } else { 80 }),
    };
    let clean = |text: &str| text.bytes().all(|b| b.is_ascii_graphic());
    if host.is_empty() || !clean(host) || !clean(path) {
        return Err(Error::BadUrl);
    }
    Ok(Url { secure, host, port, path })
}

enum Connection {
    Plain(Stream),
    Secure(TlsStream),
}

impl Connection {
    fn write_all(&mut self, data: &[u8]) -> Result<(), Error> {
        match self {
            Connection::Plain(stream) => Ok(stream.write_all(data)?),
            Connection::Secure(stream) => Ok(stream.write_all(data)?),
        }
    }

    fn read(&mut self, out: &mut [u8]) -> Result<usize, Error> {
        match self {
            Connection::Plain(stream) => Ok(stream.read(out, 60_000)?),
            Connection::Secure(stream) => Ok(stream.read(out)?),
        }
    }
}

/// Data to send along with a request: its total size and a function that
/// fills a buffer with the next piece (returning 0 ends it early).
pub struct Upload<'a> {
    pub length: u64,
    pub next: &'a mut dyn FnMut(&mut [u8]) -> usize,
}

/// Undoes "chunked" transfer encoding: the body arrives as pieces, each
/// preceded by its size in hexadecimal.
enum Chunked {
    Size(u64, bool),
    Data(u64),
    DataEnd,
    Trailer(bool),
    Done,
}

impl Chunked {
    /// Feed received bytes; decoded body bytes go to `out`. False on a
    /// malformed stream.
    fn feed(&mut self, mut data: &[u8], out: &mut dyn FnMut(&[u8]) -> bool) -> Result<(), Error> {
        while let Some(&byte) = data.first() {
            match self {
                // The size line: hex digits, optional extension, newline.
                Chunked::Size(size, in_extension) => {
                    data = &data[1..];
                    match byte {
                        b'\n' => {
                            *self = if *size == 0 { Chunked::Trailer(true) } else { Chunked::Data(*size) };
                        }
                        b'\r' => {}
                        b';' | b' ' | b'\t' => *in_extension = true,
                        _ if *in_extension => {}
                        _ => {
                            let digit = (byte as char).to_digit(16).ok_or(Error::BadResponse)?;
                            *size = size.checked_mul(16).ok_or(Error::BadResponse)? + digit as u64;
                        }
                    }
                }
                Chunked::Data(left) => {
                    let take = (*left).min(data.len() as u64) as usize;
                    if !out(&data[..take]) {
                        return Err(Error::Stopped);
                    }
                    data = &data[take..];
                    *left -= take as u64;
                    if *left == 0 {
                        *self = Chunked::DataEnd;
                    }
                }
                Chunked::DataEnd => {
                    data = &data[1..];
                    if byte == b'\n' {
                        *self = Chunked::Size(0, false);
                    }
                }
                // After the last piece: optional header lines, then an empty one.
                Chunked::Trailer(line_empty) => {
                    data = &data[1..];
                    match byte {
                        b'\n' if *line_empty => *self = Chunked::Done,
                        b'\n' => *line_empty = true,
                        b'\r' => {}
                        _ => *line_empty = false,
                    }
                }
                Chunked::Done => return Ok(()),
            }
        }
        Ok(())
    }
}

pub struct Request<'a> {
    pub url: &'a str,
    /// Extra header lines: (name, value).
    pub headers: &'a [(&'a str, &'a str)],
    /// With data the request is a POST, without a GET.
    pub upload: Option<Upload<'a>>,
}

pub fn get(url: &str, sink: impl FnMut(&[u8]) -> bool) -> Result<Response, Error> {
    request(Request { url, headers: &[], upload: None }, sink)
}

/// Send the request and hand the reply body to `sink` piece by piece. The
/// sink returns false to stop the transfer.
pub fn request(request: Request, sink: impl FnMut(&[u8]) -> bool) -> Result<Response, Error> {
    let url = parse(request.url)?;
    let sent = request.upload.as_ref().map_or(0, |upload| upload.length);
    let (host, port, encrypted) = (alloc::string::String::from(url.host), url.port, url.secure);
    let result = perform(request, url, sink);
    // Every request is written down, whether it worked or not.
    let (h, m, s) = crate::status::clock();
    super::record(super::Contact {
        at: h * 3600 + m * 60 + s,
        who: crate::sched::current_summary().map(|(_, name)| alloc::string::String::from(name.as_str())).unwrap_or_default(),
        host,
        port,
        encrypted,
        sent,
        received: result.as_ref().map_or(0, |response| response.length),
        status: result.as_ref().map_or(0, |response| response.status),
    });
    result
}

fn perform(request: Request, url: Url, mut sink: impl FnMut(&[u8]) -> bool) -> Result<Response, Error> {
    let server = resolve(url.host)?;
    let mut connection = if url.secure {
        Connection::Secure(TlsStream::connect(url.host, server, url.port, 10_000)?)
    } else {
        Connection::Plain(Stream::connect(server, url.port, 10_000)?)
    };

    let mut head = String::new();
    let default_port = if url.secure { 443 } else { 80 };
    let _ = write!(head, "{} {} HTTP/1.1\r\nHost: {}", if request.upload.is_some() { "POST" } else { "GET" }, url.path, url.host);
    if url.port != default_port {
        let _ = write!(head, ":{}", url.port);
    }
    let _ = write!(head, "\r\nUser-Agent: KairOS/{}\r\nAccept: */*\r\nConnection: close\r\n", crate::VERSION);
    for (name, value) in request.headers {
        let _ = write!(head, "{}: {}\r\n", name, value);
    }
    if let Some(upload) = &request.upload {
        if !request.headers.iter().any(|(name, _)| name.eq_ignore_ascii_case("content-type")) {
            head += "Content-Type: application/octet-stream\r\n";
        }
        let _ = write!(head, "Content-Length: {}\r\n", upload.length);
    }
    head += "\r\n";
    connection.write_all(head.as_bytes())?;
    if let Some(upload) = request.upload {
        let mut piece = alloc::vec![0u8; 8 * 1024];
        let mut left = upload.length;
        while left > 0 {
            let want = piece.len().min(left.min(usize::MAX as u64) as usize);
            let count = (upload.next)(&mut piece[..want]);
            if count == 0 {
                return Err(Error::Stopped);
            }
            connection.write_all(&piece[..count])?;
            left -= count as u64;
        }
    }

    let mut buffer = [0u8; 2048];
    let mut head: Vec<u8> = Vec::new();
    let mut status = 0;
    let mut expected: Option<u64> = None;
    let mut chunked: Option<Chunked> = None;
    let mut length = 0u64;
    let mut in_body = false;
    let mut count_bytes = |data: &[u8]| {
        length += data.len() as u64;
        sink(data)
    };
    let mut received = 0u64;
    loop {
        let count = connection.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        let mut chunk = &buffer[..count];
        if !in_body {
            head.extend_from_slice(chunk);
            let Some(end) = head.windows(4).position(|w| w == b"\r\n\r\n") else {
                if head.len() > 16 * 1024 {
                    return Err(Error::BadResponse);
                }
                continue;
            };
            let text = core::str::from_utf8(&head[..end]).map_err(|_| Error::BadResponse)?;
            let mut lines = text.split("\r\n");
            let first = lines.next().unwrap_or("");
            if !first.starts_with("HTTP/") {
                return Err(Error::BadResponse);
            }
            status = first.split(' ').nth(1).and_then(|code| code.parse().ok()).ok_or(Error::BadResponse)?;
            for line in lines {
                let Some((name, value)) = line.split_once(':') else { continue };
                if name.eq_ignore_ascii_case("content-length") {
                    expected = value.trim().parse().ok();
                } else if name.eq_ignore_ascii_case("transfer-encoding")
                    && value.to_ascii_lowercase().contains("chunked")
                {
                    chunked = Some(Chunked::Size(0, false));
                }
            }
            in_body = true;
            // What followed the header in the same read is body already.
            let already = head.len() - (end + 4);
            chunk = &buffer[count - already..count];
        }
        received += chunk.len() as u64;
        match &mut chunked {
            Some(decoder) => {
                decoder.feed(chunk, &mut count_bytes)?;
                if matches!(decoder, Chunked::Done) {
                    break;
                }
            }
            None => {
                if !chunk.is_empty() && !count_bytes(chunk) {
                    return Err(Error::Stopped);
                }
                if expected.is_some_and(|total| received >= total) {
                    break;
                }
            }
        }
    }
    if !in_body {
        return Err(Error::BadResponse);
    }
    let cut_short = match &chunked {
        Some(decoder) => !matches!(decoder, Chunked::Done),
        None => expected.is_some_and(|total| received < total),
    };
    if cut_short {
        return Err(Error::Net(super::Error::Closed));
    }
    Ok(Response { status, server, encrypted: url.secure, length })
}
