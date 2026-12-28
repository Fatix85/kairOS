//! Just enough JSON: finding values inside a document without building a
//! tree, and writing strings with the right escapes.

/// A value inside a document: a slice of the original text.
#[derive(Clone, Copy)]
pub struct Value<'a>(pub &'a [u8]);

fn skip_space(text: &[u8], mut at: usize) -> usize {
    while at < text.len() && matches!(text[at], b' ' | b'\t' | b'\r' | b'\n') {
        at += 1;
    }
    at
}

/// Offset just past the string that starts at `at` (which is a quote).
fn string_end(text: &[u8], at: usize) -> Option<usize> {
    let mut i = at + 1;
    while i < text.len() {
        match text[i] {
            b'"' => return Some(i + 1),
            b'\\' => i += 2,
            _ => i += 1,
        }
    }
    None
}

/// Offset just past the value that starts at `at`.
fn value_end(text: &[u8], at: usize) -> Option<usize> {
    match *text.get(at)? {
        b'"' => string_end(text, at),
        b'{' | b'[' => {
            let mut depth = 0;
            let mut i = at;
            while i < text.len() {
                match text[i] {
                    b'"' => {
                        i = string_end(text, i)?;
                        continue;
                    }
                    b'{' | b'[' => depth += 1,
                    b'}' | b']' => {
                        depth -= 1;
                        if depth == 0 {
                            return Some(i + 1);
                        }
                    }
                    _ => {}
                }
                i += 1;
            }
            None
        }
        _ => {
            let mut i = at;
            while i < text.len() && !matches!(text[i], b',' | b'}' | b']' | b' ' | b'\t' | b'\r' | b'\n') {
                i += 1;
            }
            Some(i)
        }
    }
}

impl<'a> Value<'a> {
    pub fn parse(text: &'a [u8]) -> Option<Value<'a>> {
        let start = skip_space(text, 0);
        let end = value_end(text, start)?;
        Some(Value(&text[start..end]))
    }

    /// The member `key` of an object.
    pub fn get(&self, key: &str) -> Option<Value<'a>> {
        let text = self.0;
        if text.first() != Some(&b'{') {
            return None;
        }
        let mut at = skip_space(text, 1);
        while at < text.len() && text[at] == b'"' {
            let name_end = string_end(text, at)?;
            let name = &text[at + 1..name_end - 1];
            at = skip_space(text, name_end);
            if text.get(at) != Some(&b':') {
                return None;
            }
            at = skip_space(text, at + 1);
            let end = value_end(text, at)?;
            if name == key.as_bytes() {
                return Some(Value(&text[at..end]));
            }
            at = skip_space(text, end);
            if text.get(at) == Some(&b',') {
                at = skip_space(text, at + 1);
            }
        }
        None
    }

    /// Element `index` of an array.
    pub fn item(&self, index: usize) -> Option<Value<'a>> {
        let text = self.0;
        if text.first() != Some(&b'[') {
            return None;
        }
        let mut at = skip_space(text, 1);
        let mut count = 0;
        while at < text.len() && text[at] != b']' {
            let end = value_end(text, at)?;
            if count == index {
                return Some(Value(&text[at..end]));
            }
            count += 1;
            at = skip_space(text, end);
            if text.get(at) == Some(&b',') {
                at = skip_space(text, at + 1);
            }
        }
        None
    }

    pub fn is_string(&self) -> bool {
        self.0.first() == Some(&b'"')
    }

    /// A string value compared with plain text (no escapes expected).
    pub fn is(&self, text: &str) -> bool {
        self.is_string() && &self.0[1..self.0.len() - 1] == text.as_bytes()
    }

    /// Decode a string value, appending its UTF-8 bytes through `push`.
    pub fn decode(&self, mut push: impl FnMut(u8)) -> bool {
        if !self.is_string() {
            return false;
        }
        let text = &self.0[1..self.0.len() - 1];
        let hex4 = |at: usize| -> Option<u32> {
            let digits = text.get(at..at + 4)?;
            let mut value = 0;
            for &d in digits {
                value = value * 16 + (d as char).to_digit(16)?;
            }
            Some(value)
        };
        let mut i = 0;
        while i < text.len() {
            let byte = text[i];
            i += 1;
            if byte != b'\\' {
                push(byte);
                continue;
            }
            let Some(&escape) = text.get(i) else { break };
            i += 1;
            match escape {
                b'n' => push(b'\n'),
                b't' => push(b'\t'),
                b'r' => {}
                b'b' | b'f' => push(b' '),
                b'u' => {
                    let Some(mut code) = hex4(i) else { break };
                    i += 4;
                    // Two escapes in a row can form one character.
                    if (0xD800..0xDC00).contains(&code) && text.get(i..i + 2) == Some(b"\\u") {
                        if let Some(low) = hex4(i + 2).filter(|low| (0xDC00..0xE000).contains(low)) {
                            code = 0x10000 + ((code - 0xD800) << 10) + (low - 0xDC00);
                            i += 6;
                        }
                    }
                    let c = char::from_u32(code).unwrap_or('?');
                    let mut utf8 = [0u8; 4];
                    for &b in c.encode_utf8(&mut utf8).as_bytes() {
                        push(b);
                    }
                }
                other => push(other),
            }
        }
        true
    }
}

/// Write `text` as a JSON string, quotes included.
pub fn write_string(text: &[u8], mut push: impl FnMut(u8)) {
    push(b'"');
    for &byte in text {
        match byte {
            b'"' => {
                push(b'\\');
                push(b'"');
            }
            b'\\' => {
                push(b'\\');
                push(b'\\');
            }
            b'\n' => {
                push(b'\\');
                push(b'n');
            }
            b'\t' => {
                push(b'\\');
                push(b't');
            }
            0..=0x1F => {
                for &b in b"\\u00" {
                    push(b);
                }
                push(b"0123456789abcdef"[(byte >> 4) as usize]);
                push(b"0123456789abcdef"[(byte & 15) as usize]);
            }
            _ => push(byte),
        }
    }
    push(b'"');
}
