//! Chat with a language model over its web API.
//!
//! Settings come from /etc/chat.conf, lines of the form name=value:
//!
//!   url=https://api.anthropic.com/v1/messages
//!   format=anthropic          (or "openai" for chat-completions servers)
//!   model=...
//!   key=...
//!   max_tokens=1024           (optional)
//!   system=...                (optional instructions for the model)
#![no_std]
#![no_main]

use kairos::gui::*;
use kairos::json::{self, Value};
use kairos::*;

const W: i32 = 656;
const H: i32 = 456;
const STATUS_H: i32 = 24;
const INPUT_H: i32 = 30;
const MARGIN: i32 = 10;
const TEXT_Y: i32 = STATUS_H + 6;
const COLS: usize = ((W - 2 * MARGIN) / GLYPH_W) as usize;
const ROWS: usize = ((H - TEXT_Y - INPUT_H - 6) / GLYPH_H) as usize;

const BG: u32 = 0x0E1428;
const BAR: u32 = 0x1B2540;
const FIELD: u32 = 0x141C36;
const TEXT: u32 = 0xD7DCE6;
const DIM: u32 = 0x7A8499;
const AMBER: u32 = 0xF2A33A;
const GREEN: u32 = 0x7BD88F;
const RED: u32 = 0xFF6B6B;

const CONFIG: &str = "/etc/chat.conf";
const HISTORY: usize = 48 * 1024;
const MAX_MESSAGES: usize = 96;
const MAX_ROWS: usize = 4096;
const REQUEST: usize = 64 * 1024;
const REPLY: usize = 128 * 1024;
const INPUT: usize = 1024;

#[derive(Clone, Copy, PartialEq)]
enum Role {
    User,
    Model,
    /// A note from the program itself; never sent to the model.
    Note,
}

#[derive(Clone, Copy)]
struct Message {
    role: Role,
    start: usize,
    end: usize,
}

#[derive(Clone, Copy)]
struct Row {
    /// Byte range in the history, or an empty range for a spacer.
    start: usize,
    end: usize,
    color: u32,
}

static mut HISTORY_BYTES: [u8; HISTORY] = [0; HISTORY];
static mut MESSAGES: [Message; MAX_MESSAGES] = [Message { role: Role::Note, start: 0, end: 0 }; MAX_MESSAGES];
static mut ROW_TABLE: [Row; MAX_ROWS] = [Row { start: 0, end: 0, color: 0 }; MAX_ROWS];
static mut REQUEST_BYTES: [u8; REQUEST] = [0; REQUEST];
static mut REPLY_BYTES: [u8; REPLY] = [0; REPLY];
static mut CONFIG_BYTES: [u8; 4096] = [0; 4096];
static mut ANSWER_BYTES: [u8; 16 * 1024] = [0; 16 * 1024];

/// Fixed labels live at the start of the history so rows can point at them.
const LABEL_YOU: &str = "You";
const LABEL_NOTE: &str = "KairOS";

struct Settings {
    url: &'static str,
    openai: bool,
    model: &'static str,
    key: &'static str,
    system: &'static str,
    max_tokens: &'static str,
}

struct Chat {
    history: &'static mut [u8; HISTORY],
    used: usize,
    messages: &'static mut [Message; MAX_MESSAGES],
    count: usize,
    rows: &'static mut [Row; MAX_ROWS],
    row_count: usize,
    /// Rows scrolled up from the end.
    scroll: usize,
    input: Text<INPUT>,
    status: &'static str,
    status_color: u32,
    settings: Settings,
    /// Where the fixed labels were stored in the history.
    labels: [(usize, usize); 3],
}

fn char_len(lead: u8) -> usize {
    match lead {
        0xF0..=0xFF => 4,
        0xE0..=0xEF => 3,
        0xC0..=0xDF => 2,
        _ => 1,
    }
}

fn load_settings() -> Settings {
    let buffer = unsafe { &mut *(&raw mut CONFIG_BYTES) };
    let size = fs::read(CONFIG, &mut buffer[..]).unwrap_or(0).min(buffer.len());
    let text: &'static str = core::str::from_utf8(&buffer[..size]).unwrap_or("");
    let mut settings = Settings {
        url: "https://api.anthropic.com/v1/messages",
        openai: false,
        model: "",
        key: "",
        system: "",
        max_tokens: "1024",
    };
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('#') {
            continue;
        }
        let Some((name, value)) = line.split_once('=') else { continue };
        let value = value.trim();
        match name.trim() {
            "url" => settings.url = value,
            "format" => settings.openai = value == "openai",
            "model" => settings.model = value,
            "key" => settings.key = value,
            "system" => settings.system = value,
            "max_tokens" if !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit()) => {
                settings.max_tokens = value
            }
            _ => {}
        }
    }
    settings
}

impl Chat {
    fn text(&self, start: usize, end: usize) -> &str {
        core::str::from_utf8(&self.history[start..end]).unwrap_or("?")
    }

    /// Make room by forgetting the oldest messages.
    fn forget_oldest(&mut self) {
        let drop = 2.min(self.count);
        if drop == 0 {
            return;
        }
        let cut = self.messages[drop - 1].end;
        let floor = self.labels[2].1; // labels stay
        self.history.copy_within(cut..self.used, floor);
        let shift = cut - floor;
        self.used -= shift;
        for i in drop..self.count {
            let message = self.messages[i];
            self.messages[i - drop] =
                Message { role: message.role, start: message.start - shift, end: message.end - shift };
        }
        self.count -= drop;
    }

    fn add(&mut self, role: Role, text: &[u8]) {
        let text = &text[..text.len().min(HISTORY / 2)];
        while self.count > 0 && (self.count == MAX_MESSAGES || self.used + text.len() > HISTORY) {
            self.forget_oldest();
        }
        let start = self.used;
        for &byte in text {
            // Tabs and stray control bytes would upset the layout.
            self.history[self.used] = if byte == b'\t' || byte == b'\r' { b' ' } else { byte };
            self.used += 1;
        }
        self.messages[self.count] = Message { role, start, end: self.used };
        self.count += 1;
        self.scroll = 0;
    }

    fn note(&mut self, text: &str) {
        self.add(Role::Note, text.as_bytes());
    }

    /// Split the conversation into screen rows, wrapping at word ends.
    fn layout(&mut self) {
        let mut count = 0;
        let mut push = |rows: &mut [Row; MAX_ROWS], row: Row| {
            if count < MAX_ROWS {
                rows[count] = row;
                count += 1;
            }
        };
        for index in 0..self.count {
            let message = self.messages[index];
            let (label, label_color, color) = match message.role {
                Role::User => (self.labels[0], AMBER, TEXT),
                Role::Model => (self.labels[1], GREEN, TEXT),
                Role::Note => (self.labels[2], DIM, DIM),
            };
            push(self.rows, Row { start: label.0, end: label.1, color: label_color });
            let (mut start, mut col, mut i) = (message.start, 0, message.start);
            let mut last_space = None;
            while i < message.end {
                let byte = self.history[i];
                if byte == b'\n' {
                    push(self.rows, Row { start, end: i, color });
                    i += 1;
                    (start, col, last_space) = (i, 0, None);
                    continue;
                }
                if col == COLS {
                    // Break at the last space on the row, if there was one.
                    let end = last_space.unwrap_or(i);
                    push(self.rows, Row { start, end, color });
                    start = if last_space.is_some() { end + 1 } else { end };
                    i = start;
                    (col, last_space) = (0, None);
                    continue;
                }
                if byte == b' ' {
                    last_space = Some(i);
                }
                col += 1;
                i += char_len(byte);
            }
            push(self.rows, Row { start, end: message.end.max(start), color });
            push(self.rows, Row { start: 0, end: 0, color: 0 });
        }
        self.row_count = count;
    }

    fn draw(&mut self, window: &mut Window) {
        self.layout();
        window.fill(0, 0, W, H, BG);
        window.fill(0, 0, W, STATUS_H, BAR);
        let model = if self.settings.model.is_empty() { "no model set" } else { self.settings.model };
        window.text(MARGIN, 4, model, TEXT);
        let status_x = W - MARGIN - self.status.len() as i32 * GLYPH_W;
        window.text(status_x, 4, self.status, self.status_color);

        let max_scroll = self.row_count.saturating_sub(ROWS);
        self.scroll = self.scroll.min(max_scroll);
        let first = max_scroll - self.scroll;
        for line in 0..ROWS.min(self.row_count - first) {
            let Row { start, end, color } = self.rows[first + line];
            if end > start {
                let y = TEXT_Y + line as i32 * GLYPH_H;
                let text = core::str::from_utf8(&self.history[start..end]).unwrap_or("?");
                window.text(MARGIN, y, text, color);
            }
        }

        // The line being typed: its end stays visible when it grows long.
        let y = H - INPUT_H;
        window.fill(0, y, W, INPUT_H, BAR);
        window.fill(MARGIN - 4, y + 4, W - 2 * MARGIN + 8, INPUT_H - 8, FIELD);
        let typed = self.input.as_str();
        let room = COLS - 3;
        let mut shown = typed;
        while shown.chars().count() > room {
            let skip = shown.chars().next().map_or(1, char::len_utf8);
            shown = &shown[skip..];
        }
        let x = window.text(MARGIN, y + 7, "> ", AMBER);
        let x = window.text(x, y + 7, shown, TEXT);
        window.fill(x + 1, y + 6, 2, GLYPH_H + 2, AMBER);
        window.present();
    }

    /// Build the request body; returns its length, or None if it did not fit.
    fn build_request(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        let mut full = false;
        let mut push = |byte: u8| {
            if at < out.len() {
                out[at] = byte;
                at += 1;
            } else {
                full = true;
            }
        };
        let s = &self.settings;
        for &b in b"{\"model\":" {
            push(b);
        }
        json::write_string(s.model.as_bytes(), &mut push);
        for &b in b",\"max_tokens\":" {
            push(b);
        }
        for &b in s.max_tokens.as_bytes() {
            push(b);
        }
        if !s.openai && !s.system.is_empty() {
            for &b in b",\"system\":" {
                push(b);
            }
            json::write_string(s.system.as_bytes(), &mut push);
        }
        for &b in b",\"messages\":[" {
            push(b);
        }
        let mut first = true;
        let mut message = |role: &str, text: &[u8], push: &mut dyn FnMut(u8)| {
            if !first {
                push(b',');
            }
            first = false;
            for &b in b"{\"role\":\"" {
                push(b);
            }
            for &b in role.as_bytes() {
                push(b);
            }
            for &b in b"\",\"content\":" {
                push(b);
            }
            json::write_string(text, &mut *push);
            push(b'}');
        };
        if s.openai && !s.system.is_empty() {
            message("system", s.system.as_bytes(), &mut push);
        }
        for m in &self.messages[..self.count] {
            let role = match m.role {
                Role::User => "user",
                Role::Model => "assistant",
                Role::Note => continue,
            };
            message(role, &self.history[m.start..m.end], &mut push);
        }
        push(b']');
        push(b'}');
        (!full).then_some(at)
    }

    /// Send the conversation and add the model's answer to it.
    fn send(&mut self, window: &mut Window) {
        let typed = self.input.as_str().trim();
        if typed.is_empty() {
            return;
        }
        if self.settings.key.is_empty() || self.settings.model.is_empty() {
            self.note("Set \"model\" and \"key\" in /etc/chat.conf first, then open Chat again.");
            return;
        }
        // The typed line moves into the conversation.
        let mut line = [0u8; INPUT];
        let length = typed.len();
        line[..length].copy_from_slice(typed.as_bytes());
        self.add(Role::User, &line[..length]);
        self.input.clear();
        self.status = "waiting for the model...";
        self.status_color = AMBER;
        self.draw(window);

        let request = unsafe { &mut *(&raw mut REQUEST_BYTES) };
        let reply = unsafe { &mut *(&raw mut REPLY_BYTES) };
        // Too long a conversation: forget from the start until it fits.
        let length = loop {
            match self.build_request(&mut request[..]) {
                Some(length) => break length,
                None => self.forget_oldest(),
            }
        };
        let mut headers = Text::<512>::new();
        if self.settings.openai {
            headers.push_str("Authorization: Bearer ").push_str(self.settings.key);
        } else {
            headers.push_str("x-api-key: ").push_str(self.settings.key);
            headers.push_str("\nanthropic-version: 2023-06-01");
        }
        headers.push_str("\nContent-Type: application/json");

        let started = uptime_ms();
        let outcome = net::http(self.settings.url, headers.as_str(), &request[..length], &mut reply[..]);
        let mut failed = true;
        match outcome {
            Err(reason) => {
                let mut note = Text::<200>::new();
                note.push_str("No answer: ").push_str(reason).push_str(".");
                self.note(note.as_str());
            }
            Ok(answer) => {
                let document = Value::parse(answer.body);
                let text = unsafe { &mut *(&raw mut ANSWER_BYTES) };
                let mut used = 0;
                let mut push = |byte: u8| {
                    if used < text.len() {
                        text[used] = byte;
                        used += 1;
                    }
                };
                if answer.status == 200 {
                    if self.settings.openai {
                        let content = document
                            .and_then(|d| d.get("choices"))
                            .and_then(|c| c.item(0))
                            .and_then(|c| c.get("message"))
                            .and_then(|m| m.get("content"));
                        if let Some(content) = content {
                            content.decode(&mut push);
                        }
                    } else if let Some(content) = document.and_then(|d| d.get("content")) {
                        let mut index = 0;
                        while let Some(block) = content.item(index) {
                            if block.get("type").is_some_and(|kind| kind.is("text")) {
                                if let Some(part) = block.get("text") {
                                    part.decode(&mut push);
                                }
                            }
                            index += 1;
                        }
                    }
                }
                if used != 0 {
                    self.add(Role::Model, &text[..used]);
                    failed = false;
                } else {
                    // Not an answer: show what the server said instead.
                    let mut note = Text::<400>::new();
                    note.push_str("The server answered with HTTP ").push_num(answer.status as u64, 1);
                    let message = document.and_then(|d| d.get("error")).and_then(|e| e.get("message").or(Some(e)));
                    if let Some(message) = message.filter(Value::is_string) {
                        note.push_str(": ");
                        message.decode(|byte| {
                            note.push(byte);
                        });
                    } else {
                        note.push_str(" and no text.");
                    }
                    self.note(note.as_str());
                }
            }
        }
        if failed {
            // Take the question back out so it can be sent again.
            if let Some(at) = (0..self.count).rev().find(|&i| self.messages[i].role == Role::User) {
                let question = self.messages[at];
                let text = self.text(question.start, question.end);
                let mut copy = Text::<INPUT>::new();
                copy.push_str(text);
                self.input = copy;
                // Remove it from the list; its bytes are simply left unused.
                for i in at..self.count - 1 {
                    self.messages[i] = self.messages[i + 1];
                }
                self.count -= 1;
            }
            self.status = "failed";
            self.status_color = RED;
        } else {
            let seconds = uptime_ms().wrapping_sub(started) / 1000;
            self.status = if seconds < 5 { "ready" } else { "ready (that took a while)" };
            self.status_color = GREEN;
        }
    }

    fn key(&mut self, key: u32, window: &mut Window) {
        match key {
            KEY_ENTER => self.send(window),
            KEY_BACKSPACE => {
                // Remove one whole character, however many bytes it has.
                let text = self.input.as_str();
                let keep = text.char_indices().last().map_or(0, |(at, _)| at);
                self.input.truncate(keep);
            }
            KEY_UP => self.scroll += 3,
            KEY_DOWN => self.scroll = self.scroll.saturating_sub(3),
            _ => {
                if let Some(c) = char::from_u32(key).filter(|c| !c.is_control() && key < 0x11_0000) {
                    let mut utf8 = [0u8; 4];
                    let encoded = c.encode_utf8(&mut utf8);
                    if self.input.len() + encoded.len() <= INPUT - 1 {
                        self.input.push_str(encoded);
                    }
                }
            }
        }
    }
}

#[no_mangle]
fn main() {
    let Some(mut window) = Window::open(W, H, "Chat") else {
        print("chat needs the desktop.\n");
        return;
    };
    let settings = load_settings();
    let mut chat = Chat {
        history: unsafe { &mut *(&raw mut HISTORY_BYTES) },
        used: 0,
        messages: unsafe { &mut *(&raw mut MESSAGES) },
        count: 0,
        rows: unsafe { &mut *(&raw mut ROW_TABLE) },
        row_count: 0,
        scroll: 0,
        input: Text::new(),
        status: "ready",
        status_color: GREEN,
        settings,
        labels: [(0, 0); 3],
    };
    // Labels first, so they are never moved or forgotten.
    let model_label = if chat.settings.model.is_empty() { "Model" } else { chat.settings.model };
    for (slot, label) in [LABEL_YOU, model_label, LABEL_NOTE].into_iter().enumerate() {
        let start = chat.used;
        let label = &label.as_bytes()[..label.len().min(COLS)];
        chat.history[start..start + label.len()].copy_from_slice(label);
        chat.used += label.len();
        chat.labels[slot] = (start, chat.used);
    }

    if chat.settings.key.is_empty() || chat.settings.model.is_empty() {
        chat.status = "not set up";
        chat.status_color = AMBER;
        chat.note(
            "Chat needs an API key. Put these lines in /etc/chat.conf (for example with Notes: \"notes /etc/chat.conf\"), then open Chat again:\n\n  model=<name of the model>\n  key=<your API key>\n\nFor a server that speaks the OpenAI chat format, add:\n\n  url=https://<server>/v1/chat/completions\n  format=openai",
        );
    } else {
        chat.note("Type a message and press Enter. Up and Down scroll.");
    }

    chat.draw(&mut window);
    loop {
        match window.wait_event(60_000) {
            Event::Key(key) => chat.key(key, &mut window),
            _ => continue,
        }
        chat.draw(&mut window);
    }
}
