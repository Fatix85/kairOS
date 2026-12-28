//! Chat with a language model over its web API.
//!
//! Settings are made in the window (F3) and kept in /etc/chat.conf, lines
//! of the form name=value:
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

/// Columns and rows of the conversation that fit a window.
fn grid(window: &Window) -> (usize, usize) {
    let cols = (window.width - 2 * MARGIN - SCROLL_W) / GLYPH_W;
    let rows = (window.height - TEXT_Y - INPUT_H - 6) / GLYPH_H;
    (cols.max(8) as usize, rows.max(1) as usize)
}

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

/// Room for "F3 Settings" in the top bar.
const SETTINGS_W: i32 = 11 * GLYPH_W;
/// Longest name of a model shown over its answers.
const LABEL_ROOM: usize = 60;

/// Height of the scroll bar's track.
fn track(window: &Window) -> i32 {
    window.height - STATUS_H - INPUT_H - 4
}

/// Fixed labels live at the start of the history so rows can point at them.
const LABEL_YOU: &str = "You";
const LABEL_NOTE: &str = "KairOS";

const ANTHROPIC_URL: &str = "https://api.anthropic.com/v1/messages";

struct Settings {
    url: Text<256>,
    openai: bool,
    model: Text<96>,
    key: Text<300>,
    system: Text<1024>,
    max_tokens: Text<8>,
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
    /// Columns and rows of the conversation.
    cols: usize,
    lines: usize,
    /// The settings page, while it is open.
    form: Option<Form>,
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
    let text = core::str::from_utf8(&buffer[..size]).unwrap_or("");
    let mut settings = Settings {
        url: Text::new(),
        openai: false,
        model: Text::new(),
        key: Text::new(),
        system: Text::new(),
        max_tokens: Text::new(),
    };
    settings.url.push_str(ANTHROPIC_URL);
    settings.max_tokens.push_str("1024");
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('#') {
            continue;
        }
        let Some((name, value)) = line.split_once('=') else { continue };
        let value = value.trim();
        match name.trim() {
            "url" => replace(&mut settings.url, value),
            "format" => settings.openai = value == "openai",
            "model" => replace(&mut settings.model, value),
            "key" => replace(&mut settings.key, value),
            "system" => replace(&mut settings.system, value),
            "max_tokens" if !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit()) => {
                replace(&mut settings.max_tokens, value)
            }
            _ => {}
        }
    }
    settings
}

fn replace<const N: usize>(text: &mut Text<N>, value: &str) {
    text.clear();
    text.push_str(value);
}

fn save_settings(settings: &Settings) -> bool {
    let mut out = Text::<2048>::new();
    out.push_str("format=").push_str(if settings.openai { "openai" } else { "anthropic" });
    out.push_str("\nurl=").push_str(settings.url.as_str());
    out.push_str("\nmodel=").push_str(settings.model.as_str());
    out.push_str("\nkey=").push_str(settings.key.as_str());
    out.push_str("\nmax_tokens=").push_str(settings.max_tokens.as_str());
    if settings.system.len() > 0 {
        out.push_str("\nsystem=").push_str(settings.system.as_str());
    }
    out.push_str("\n");
    fs::write(CONFIG, out.as_str().as_bytes())
}

// --- the settings page ---------------------------------------------------------

/// Models to step through with the arrow keys; any other can be typed.
const MODELS: [&str; 4] = ["claude-haiku-5-5", "claude-sonnet-5-6", "claude-opus-5-6", "claude-fable-5-2"];

const FIELDS: [&str; 4] = ["Service", "Model", "API key", "Address"];
const FIELD_Y: i32 = 84;
const FIELD_STEP: i32 = 62;
const FIELD_H: i32 = 26;
const BUTTON_W: i32 = 96;

/// The settings while they are being edited.
struct Form {
    selected: usize,
    draft: Settings,
    message: &'static str,
}

enum Outcome {
    Editing,
    Save,
    Cancel,
}

impl Form {
    fn new() -> Form {
        let mut draft = load_settings();
        if draft.model.len() == 0 && !draft.openai {
            draft.model.push_str(MODELS[0]);
        }
        let selected = if draft.key.len() == 0 { 2 } else { 1 };
        Form { selected, draft, message: "" }
    }

    fn edit(&mut self, change: impl Fn(&mut dyn Edit)) {
        match self.selected {
            1 => change(&mut self.draft.model),
            2 => change(&mut self.draft.key),
            3 => change(&mut self.draft.url),
            _ => {}
        }
    }

    fn switch_service(&mut self) {
        self.draft.openai = !self.draft.openai;
        // An address that belongs to the other service is of no use.
        if self.draft.openai && self.draft.url.as_str() == ANTHROPIC_URL {
            replace(&mut self.draft.url, "https://");
        } else if !self.draft.openai {
            replace(&mut self.draft.url, ANTHROPIC_URL);
        }
    }

    fn key(&mut self, key: u32) -> Outcome {
        self.message = "";
        match key {
            KEY_TAB | KEY_DOWN => self.selected = (self.selected + 1) % FIELDS.len(),
            KEY_UP => self.selected = (self.selected + FIELDS.len() - 1) % FIELDS.len(),
            KEY_ESC | KEY_F3 => return Outcome::Cancel,
            KEY_ENTER => return self.finish(),
            KEY_LEFT | KEY_RIGHT if self.selected == 0 => self.switch_service(),
            KEY_LEFT | KEY_RIGHT if self.selected == 1 && !self.draft.openai => {
                let step = if key == KEY_RIGHT { 1 } else { MODELS.len() - 1 };
                let now = MODELS.iter().position(|m| *m == self.draft.model.as_str());
                let next = now.map_or(0, |at| (at + step) % MODELS.len());
                replace(&mut self.draft.model, MODELS[next]);
            }
            KEY_BACKSPACE => self.edit(|text| text.erase()),
            KEY_DELETE => self.edit(|text| text.wipe()),
            32 if self.selected == 0 => self.switch_service(),
            _ => {
                // None of these fields has spaces in it; one that slips in
                // while pasting would only do harm.
                if let Some(c) = char::from_u32(key).filter(|c| c.is_ascii_graphic()) {
                    self.edit(|text| text.add(c));
                }
            }
        }
        Outcome::Editing
    }

    fn finish(&mut self) -> Outcome {
        self.message = if self.draft.model.len() == 0 {
            self.selected = 1;
            "The model is missing."
        } else if self.draft.key.len() == 0 {
            self.selected = 2;
            "The key is missing."
        } else if !self.draft.url.as_str().starts_with("http") {
            self.selected = 3;
            "The address must start with https:// or http://."
        } else {
            return Outcome::Save;
        };
        Outcome::Editing
    }

    fn click(&mut self, x: i32, y: i32, width: i32) -> Outcome {
        for field in 0..FIELDS.len() {
            let top = FIELD_Y + field as i32 * FIELD_STEP;
            if (top..top + FIELD_H).contains(&y) && (MARGIN..width - MARGIN).contains(&x) {
                if field == 0 && self.selected == 0 {
                    self.switch_service();
                }
                self.selected = field;
            }
        }
        let buttons = FIELD_Y + FIELDS.len() as i32 * FIELD_STEP;
        if (buttons..buttons + FIELD_H).contains(&y) {
            if (MARGIN..MARGIN + BUTTON_W).contains(&x) {
                return self.finish();
            }
            if (MARGIN + BUTTON_W + 12..MARGIN + 2 * BUTTON_W + 12).contains(&x) {
                return Outcome::Cancel;
            }
        }
        Outcome::Editing
    }

    fn draw(&self, window: &mut Window) {
        let (width, height) = (window.width, window.height);
        window.fill(0, 0, width, height, BG);
        window.fill(0, 0, width, STATUS_H, BAR);
        window.text(MARGIN, 4, "Settings", TEXT);
        window.text(MARGIN, STATUS_H + 12, "These are remembered: they have to be entered only once.", DIM);
        for (field, label) in FIELDS.iter().enumerate() {
            let y = FIELD_Y + field as i32 * FIELD_STEP;
            let selected = field == self.selected;
            let x = window.text(MARGIN, y - 18, label, if selected { AMBER } else { TEXT });
            let hint = match field {
                0 => "Left/Right changes it",
                1 if self.draft.openai => "as the server calls it",
                1 => "Left/Right steps through the usual ones, or type another",
                2 => "type it or paste it; Delete clears the field",
                _ if self.draft.openai => "of the server, up to .../v1/chat/completions",
                _ => "usually stays as it is",
            };
            window.text(x + 2 * GLYPH_W, y - 18, hint, DIM);
            if selected {
                window.fill(MARGIN - 2, y - 2, width - 2 * MARGIN + 4, FIELD_H + 4, AMBER);
            }
            window.fill(MARGIN, y, width - 2 * MARGIN, FIELD_H, FIELD);
            let mut masked = Text::<64>::new();
            let shown = match field {
                0 if self.draft.openai => "Another server (OpenAI format)",
                0 => "Anthropic (Claude)",
                1 => self.draft.model.as_str(),
                2 => {
                    mask(self.draft.key.as_str(), &mut masked);
                    masked.as_str()
                }
                _ => self.draft.url.as_str(),
            };
            let room = ((width - 2 * MARGIN - 20) / GLYPH_W).max(1) as usize;
            let x = window.text(MARGIN + 8, y + 5, tail(shown, room), TEXT);
            if selected && field != 0 {
                window.fill(x + 1, y + 4, 2, GLYPH_H + 2, AMBER);
            }
        }
        let y = FIELD_Y + FIELDS.len() as i32 * FIELD_STEP;
        window.fill(MARGIN, y, BUTTON_W, FIELD_H, 0x2E3E6E);
        window.text_centered(MARGIN, y, BUTTON_W, FIELD_H, "Save", TEXT);
        window.fill(MARGIN + BUTTON_W + 12, y, BUTTON_W, FIELD_H, BAR);
        window.text_centered(MARGIN + BUTTON_W + 12, y, BUTTON_W, FIELD_H, "Cancel", TEXT);
        window.text(MARGIN + 2 * BUTTON_W + 30, y + 5, self.message, RED);
        let x = window.text(MARGIN, height - 22, "Enter", AMBER);
        let x = window.text(x + GLYPH_W, height - 22, "Save", DIM);
        let x = window.text(x + 3 * GLYPH_W, height - 22, "Tab", AMBER);
        let x = window.text(x + GLYPH_W, height - 22, "Next field", DIM);
        let x = window.text(x + 3 * GLYPH_W, height - 22, "Esc", AMBER);
        window.text(x + GLYPH_W, height - 22, "Cancel", DIM);
        window.present();
    }
}

/// A key as shown on the screen: enough to recognize it, not to use it.
fn mask(key: &str, out: &mut Text<64>) {
    if key.is_empty() {
        return;
    }
    if key.len() > 24 && key.is_ascii() {
        out.push_str(&key[..10]).push_str("......").push_str(&key[key.len() - 4..]);
    } else {
        out.push_str("......");
    }
    out.push_str("  (").push_num(key.len() as u64, 1).push_str(" characters)");
}

/// The end of a text, at most `room` characters.
fn tail(text: &str, room: usize) -> &str {
    let skip = text.chars().count().saturating_sub(room);
    text.char_indices().nth(skip).map_or("", |(at, _)| &text[at..])
}

/// What the form does to a field, whatever its length.
trait Edit {
    fn add(&mut self, c: char);
    fn erase(&mut self);
    fn wipe(&mut self);
}

impl<const N: usize> Edit for Text<N> {
    fn add(&mut self, c: char) {
        self.push(c as u8);
    }

    fn erase(&mut self) {
        self.pop();
    }

    fn wipe(&mut self) {
        self.clear();
    }
}

impl Chat {
    /// Act on what happened on the settings page.
    fn settle(&mut self, outcome: Outcome) {
        match outcome {
            Outcome::Editing => {}
            Outcome::Cancel => self.form = None,
            Outcome::Save => {
                let Some(form) = self.form.as_mut() else { return };
                if !save_settings(&form.draft) {
                    form.message = "Could not be saved.";
                    return;
                }
                self.form = None;
                self.settings = load_settings();
                self.label_model();
                (self.status, self.status_color) = ("ready", GREEN);
                self.note("Settings saved. Type a message and press Enter.");
            }
        }
    }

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
                if col == self.cols {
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

    fn ready(&self) -> bool {
        self.settings.key.len() > 0 && self.settings.model.len() > 0
    }

    /// Put the model's name over its answers. The label has a place of its
    /// own in front of the conversation, so it can change at any time.
    fn label_model(&mut self) {
        let name = if self.settings.model.len() == 0 { "Model" } else { self.settings.model.as_str() };
        let start = self.labels[1].0;
        let length = name.len().min(LABEL_ROOM);
        self.history[start..start + length].copy_from_slice(&name.as_bytes()[..length]);
        self.labels[1].1 = start + length;
    }

    fn draw(&mut self, window: &mut Window) {
        if let Some(form) = &self.form {
            form.draw(window);
            return;
        }
        (self.cols, self.lines) = grid(window);
        self.layout();
        let (width, height) = (window.width, window.height);
        window.fill(0, 0, width, height, BG);
        window.fill(0, 0, width, STATUS_H, BAR);
        let model = if self.settings.model.len() == 0 { "no model set" } else { self.settings.model.as_str() };
        window.text(MARGIN, 4, model, TEXT);
        let x = window.text(width - MARGIN - SETTINGS_W, 4, "F3", AMBER);
        window.text(x + GLYPH_W, 4, "Settings", DIM);
        let status_x = width - MARGIN - SETTINGS_W - (self.status.len() as i32 + 3) * GLYPH_W;
        window.text(status_x, 4, self.status, self.status_color);

        let max_scroll = self.row_count.saturating_sub(self.lines);
        self.scroll = self.scroll.min(max_scroll);
        let first = max_scroll - self.scroll;
        for line in 0..self.lines.min(self.row_count - first) {
            let Row { start, end, color } = self.rows[first + line];
            if end > start {
                let y = TEXT_Y + line as i32 * GLYPH_H;
                let text = core::str::from_utf8(&self.history[start..end]).unwrap_or("?");
                window.text(MARGIN, y, text, color);
            }
        }

        window.scroll_bar(width - SCROLL_W - 2, STATUS_H + 2, track(window), self.row_count, self.lines, first, DIM);

        // The line being typed: its end stays visible when it grows long.
        let y = height - INPUT_H;
        window.fill(0, y, width, INPUT_H, BAR);
        window.fill(MARGIN - 4, y + 4, width - 2 * MARGIN + 8, INPUT_H - 8, FIELD);
        let shown = tail(self.input.as_str(), self.cols - 3);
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
        json::write_string(s.model.as_str().as_bytes(), &mut push);
        for &b in b",\"max_tokens\":" {
            push(b);
        }
        for &b in s.max_tokens.as_str().as_bytes() {
            push(b);
        }
        if !s.openai && !s.system.len() == 0 {
            for &b in b",\"system\":" {
                push(b);
            }
            json::write_string(s.system.as_str().as_bytes(), &mut push);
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
        if s.openai && !s.system.len() == 0 {
            message("system", s.system.as_str().as_bytes(), &mut push);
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
        if !self.ready() {
            self.form = Some(Form::new());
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
            headers.push_str("Authorization: Bearer ").push_str(self.settings.key.as_str());
        } else {
            headers.push_str("x-api-key: ").push_str(self.settings.key.as_str());
            headers.push_str("\nanthropic-version: 2023-06-01");
        }
        headers.push_str("\nContent-Type: application/json");

        let started = uptime_ms();
        let outcome = net::http(self.settings.url.as_str(), headers.as_str(), &request[..length], &mut reply[..]);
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
            KEY_F3 => self.form = Some(Form::new()),
            KEY_PAGE_UP => self.scroll += self.lines.saturating_sub(1),
            KEY_PAGE_DOWN => self.scroll = self.scroll.saturating_sub(self.lines.saturating_sub(1)),
            KEY_HOME => self.scroll = MAX_ROWS,
            KEY_END => self.scroll = 0,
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
        cols: 8,
        lines: 1,
        form: None,
    };
    // Labels first, so they are never moved or forgotten.
    for (slot, label) in [LABEL_YOU, "", LABEL_NOTE].into_iter().enumerate() {
        let start = chat.used;
        chat.history[start..start + label.len()].copy_from_slice(label.as_bytes());
        chat.used += if slot == 1 { LABEL_ROOM } else { label.len() };
        chat.labels[slot] = (start, start + label.len());
    }
    chat.label_model();

    if chat.ready() {
        chat.note("Type a message and press Enter. Up and Down, Page Up and Page Down or the wheel scroll.");
    } else {
        (chat.status, chat.status_color) = ("not set up", AMBER);
        chat.note("Chat needs a model and an API key: press F3, or click Settings at the top.");
        chat.form = Some(Form::new());
    }

    window.allow_resize();
    chat.draw(&mut window);
    // While the scroll bar is held: pointer offset inside its thumb.
    let mut held = None;
    loop {
        let mut event = window.wait_event(60_000);
        let mut changed = false;
        // Deal with everything that is waiting before drawing: pasted text
        // arrives faster than windows can be drawn.
        while event != Event::None {
            changed |= chat.event(event, &mut held, &mut window);
            event = window.wait_event(0);
        }
        if changed {
            chat.draw(&mut window);
        }
    }
}

impl Chat {
    /// Returns whether the window has to be drawn again.
    fn event(&mut self, event: Event, held: &mut Option<i32>, window: &mut Window) -> bool {
        if let Event::Resize { width, height } = event {
            window.resize(width, height);
            return true;
        }
        if let Some(form) = self.form.as_mut() {
            let outcome = match event {
                Event::Key(key) => form.key(key),
                Event::MouseDown { x, y, button: LEFT_BUTTON } => form.click(x, y, window.width),
                _ => return false,
            };
            self.settle(outcome);
            return true;
        }
        let max_scroll = self.row_count.saturating_sub(self.lines);
        let drag_to = |chat: &mut Chat, y: i32, offset: i32| {
            let first = scroll_first(track(window), chat.row_count, chat.lines, y - STATUS_H - 2 - offset);
            chat.scroll = max_scroll - first.min(max_scroll);
        };
        match event {
            Event::Key(key) => self.key(key, window),
            Event::Wheel(clicks) => self.scroll = (self.scroll as i32 - clicks * 3).max(0) as usize,
            Event::MouseDown { x, y, button: LEFT_BUTTON } if y < STATUS_H => {
                if x < window.width - MARGIN - SETTINGS_W {
                    return false;
                }
                self.form = Some(Form::new());
            }
            Event::MouseDown { x, y, button: LEFT_BUTTON } if x >= window.width - SCROLL_W - 4 && max_scroll > 0 => {
                let (top, height) = scroll_thumb(track(window), self.row_count, self.lines, max_scroll - self.scroll);
                let inside = y - STATUS_H - 2 - top;
                let offset = if (0..height).contains(&inside) { inside } else { height / 2 };
                *held = Some(offset);
                drag_to(self, y, offset);
            }
            Event::MouseMove { y, buttons, .. } if buttons & LEFT_BUTTON != 0 => {
                let Some(offset) = *held else { return false };
                drag_to(self, y, offset);
            }
            Event::MouseUp { .. } => {
                *held = None;
                return false;
            }
            _ => return false,
        }
        true
    }
}
