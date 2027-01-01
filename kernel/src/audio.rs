//! Sound: Intel High Definition Audio.
//!
//! The controller is a PCI device that talks to one or more codecs (the
//! chips with the actual converters and sockets) over a serial link.
//! Codecs describe themselves as a graph of "widgets"; this driver walks
//! the graph from each output socket back to a digital-to-analog converter,
//! switches that path on, and plays 16-bit stereo sound through it.
//!
//! No codec-specific knowledge: laptops whose speakers sit behind a
//! separate amplifier chip need more than this driver does.

use crate::util::{self, Racy};
use crate::{memory, paging, pci, sched, timer};
use alloc::vec::Vec;
use core::ptr::{read_volatile, write_volatile};

// Controller registers.
const GCAP: u32 = 0x00;
const GCTL: u32 = 0x08;
const STATESTS: u32 = 0x0E;
const INTCTL: u32 = 0x20;
const CORBLBASE: u32 = 0x40;
const CORBUBASE: u32 = 0x44;
const CORBWP: u32 = 0x48;
const CORBRP: u32 = 0x4A;
const CORBCTL: u32 = 0x4C;
const CORBSIZE: u32 = 0x4E;
const RIRBLBASE: u32 = 0x50;
const RIRBUBASE: u32 = 0x54;
const RIRBWP: u32 = 0x58;
const RINTCNT: u32 = 0x5A;
const RIRBCTL: u32 = 0x5C;
const RIRBSTS: u32 = 0x5D;
const RIRBSIZE: u32 = 0x5E;
const STREAMS: u32 = 0x80;
// Per stream.
const SD_CTL: u32 = 0x00;
const SD_STS: u32 = 0x03;
const SD_LPIB: u32 = 0x04;
const SD_CBL: u32 = 0x08;
const SD_LVI: u32 = 0x0C;
const SD_FMT: u32 = 0x12;
const SD_BDPL: u32 = 0x18;
const SD_BDPU: u32 = 0x1C;

// Codec verbs.
const GET_PARAMETER: u32 = 0xF00;
const GET_CONNECTION: u32 = 0xF02;
const SET_SELECT: u32 = 0x701;
const SET_POWER: u32 = 0x705;
const SET_STREAM: u32 = 0x706;
const SET_PIN_CONTROL: u32 = 0x707;
const SET_EAPD: u32 = 0x70C;
const GET_CONFIG: u32 = 0xF1C;
const SET_FORMAT: u32 = 0x200;
const SET_AMP: u32 = 0x300;
const RESET: u32 = 0x7FF;
// Parameters.
const P_VENDOR: u32 = 0x00;
const P_NODES: u32 = 0x04;
const P_GROUP_TYPE: u32 = 0x05;
const P_WIDGET: u32 = 0x09;
const P_PIN: u32 = 0x0C;
const P_IN_AMP: u32 = 0x0D;
const P_CONNECTIONS: u32 = 0x0E;
const P_OUT_AMP: u32 = 0x12;

const W_OUTPUT: u32 = 0;
const W_PIN: u32 = 4;

/// Sound buffer: two halves refilled in turn while the other one plays.
const HALF: usize = 32 * 1024;
const STREAM_TAG: u32 = 1;
/// Silence played after the last sample before the stream is stopped
/// (bytes; about 85 ms).
const TAIL: usize = HALF / 2;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Error {
    NoCard,
    NoOutput,
    Busy,
    Timeout,
    BadFile,
    UnsupportedFormat,
}

impl Error {
    pub fn text(self) -> &'static str {
        match self {
            Error::NoCard => tr!("no sound card found (Intel HD Audio is the one supported)" | "nie ma karty dźwiękowej (obsługiwana jest Intel HD Audio)"),
            Error::NoOutput => tr!("the sound chip has no output this driver can switch on" | "układ dźwiękowy nie ma wyjścia, które ten sterownik umie włączyć"),
            Error::Busy => tr!("something else is playing" | "coś innego właśnie gra"),
            Error::Timeout => tr!("the sound card stopped answering" | "karta dźwiękowa przestała odpowiadać"),
            Error::BadFile => tr!("not a WAV file" | "to nie jest plik WAV"),
            Error::UnsupportedFormat => tr!("only 16-bit WAV at 44100 or 48000 Hz, mono or stereo, can be played" | "odtwarzane są tylko pliki WAV: 16 bitów, 44100 lub 48000 Hz, mono lub stereo"),
        }
    }
}

/// One way out of the codec: a socket or speaker and the converter behind it.
#[derive(Clone, Copy)]
pub struct Output {
    pub codec: u8,
    pub pin: u8,
    pub dac: u8,
    /// 0 line out, 1 speaker, 2 headphones (from the pin's description).
    pub kind: u8,
}

struct Card {
    regs: u32,
    corb: *mut u32,
    rirb: *const u64,
    corb_entries: u32,
    rirb_entries: u32,
    rirb_read: u32,
    bdl: *mut u32,
    buffer: u32,
    /// Offset of the first output stream's registers.
    stream: u32,
    outputs: Vec<Output>,
    vendor: u32,
    volume: u32,
    playing: bool,
    /// Amplifier defaults (input, output) of the function group being
    /// explored; widgets without their own description inherit them.
    group_amp: (u32, u32),
    /// Bit mask of the codec addresses that answered at start.
    codecs: u16,
    /// Commands in a row that got no answer.
    silent: u32,
}

static CARD: Racy<Option<Card>> = Racy::new(None);

impl Card {
    fn r8(&self, reg: u32) -> u8 {
        unsafe { read_volatile((self.regs + reg) as *const u8) }
    }
    fn r16(&self, reg: u32) -> u16 {
        unsafe { read_volatile((self.regs + reg) as *const u16) }
    }
    fn r32(&self, reg: u32) -> u32 {
        unsafe { read_volatile((self.regs + reg) as *const u32) }
    }
    fn w8(&self, reg: u32, value: u8) {
        unsafe { write_volatile((self.regs + reg) as *mut u8, value) }
    }
    fn w16(&self, reg: u32, value: u16) {
        unsafe { write_volatile((self.regs + reg) as *mut u16, value) }
    }
    fn w32(&self, reg: u32, value: u32) {
        unsafe { write_volatile((self.regs + reg) as *mut u32, value) }
    }

    /// Wait for a register condition: first a brief spin (hardware usually
    /// answers within microseconds), then up to about a second of sleeping.
    fn wait(&self, condition: impl Fn(&Card) -> bool) -> bool {
        for _ in 0..20_000 {
            if condition(self) {
                return true;
            }
            core::hint::spin_loop();
        }
        for _ in 0..100 {
            timer::sleep_ms(10);
            if condition(self) {
                return true;
            }
        }
        false
    }

    fn response_pending(&self) -> bool {
        self.r16(RIRBWP) as u32 % self.rirb_entries != self.rirb_read
    }

    /// Take the next entry from the response ring.
    fn take_response(&mut self) -> u64 {
        self.rirb_read = (self.rirb_read + 1) % self.rirb_entries;
        let response = unsafe { read_volatile(self.rirb.add(self.rirb_read as usize)) };
        // Acknowledge, or the controller holds back further responses.
        self.w8(RIRBSTS, 0x05);
        response
    }

    /// Send one command to a codec and wait for its answer.
    fn command(&mut self, codec: u8, node: u8, verb: u32, payload: u32) -> Option<u32> {
        // A codec that stopped answering is not asked again: every further
        // command would cost a second of waiting.
        if self.silent >= 3 {
            return None;
        }
        // Anything still in the ring is not the answer to this command.
        while self.response_pending() {
            self.take_response();
        }
        // 12-bit verbs carry 8 bits of data, 4-bit verbs carry 16.
        let body = if verb & 0xF00 == verb && verb < 0x700 { verb << 8 | payload & 0xFFFF } else { verb << 8 | payload & 0xFF };
        let word = (codec as u32) << 28 | (node as u32) << 20 | body & 0xF_FFFF;
        let slot = (self.r16(CORBWP) as u32 + 1) % self.corb_entries;
        unsafe { write_volatile(self.corb.add(slot as usize), word) };
        self.w16(CORBWP, slot as u16);
        loop {
            if !self.wait(Card::response_pending) {
                self.silent += 1;
                return None;
            }
            let response = self.take_response();
            // Bit 36 marks a message the codec sent on its own (a plug was
            // inserted, say): not our answer, which is still to come.
            if response >> 36 & 1 == 0 {
                self.silent = 0;
                return Some(response as u32);
            }
        }
    }

    fn parameter(&mut self, codec: u8, node: u8, parameter: u32) -> u32 {
        self.command(codec, node, GET_PARAMETER, parameter).unwrap_or(0)
    }

    /// The nodes whose output can feed `node`.
    fn connections(&mut self, codec: u8, node: u8) -> Vec<u8> {
        let info = self.parameter(codec, node, P_CONNECTIONS);
        let (long, count) = (info & 0x80 != 0, info & 0x7F);
        let mut list: Vec<u8> = Vec::new();
        let per_answer = if long { 2 } else { 4 };
        let mut index = 0;
        while index < count {
            let Some(answer) = self.command(codec, node, GET_CONNECTION, index) else { break };
            for i in 0..per_answer {
                if index + i >= count {
                    break;
                }
                let entry = if long { answer >> (16 * i) & 0xFFFF } else { answer >> (8 * i) & 0xFF };
                let range = entry & if long { 0x8000 } else { 0x80 } != 0;
                let id = (entry & if long { 0x7FFF } else { 0x7F }) as u8;
                // A range entry means "every node from the previous one to this".
                match (range, list.last().copied()) {
                    (true, Some(previous)) => list.extend(previous + 1..=id),
                    _ => list.push(id),
                }
            }
            index += per_answer;
        }
        list
    }

    /// Open the amplifiers of a node fully (gain at its 0 dB mark).
    fn unmute(&mut self, codec: u8, node: u8, input_index: Option<u8>) {
        let caps = self.parameter(codec, node, P_WIDGET);
        if caps & (1 << 2) != 0 {
            let amp = self.parameter(codec, node, P_OUT_AMP);
            let gain = if amp != 0 { amp & 0x7F } else { self.group_amp.1 & 0x7F };
            self.command(codec, node, SET_AMP, 0xB000 | gain);
        }
        if let (true, Some(index)) = (caps & (1 << 1) != 0, input_index) {
            let amp = self.parameter(codec, node, P_IN_AMP);
            let gain = if amp != 0 { amp & 0x7F } else { self.group_amp.0 & 0x7F };
            self.command(codec, node, SET_AMP, 0x7000 | (index as u32) << 8 | gain);
        }
    }

    /// Follow connections from `node` towards a converter, switching each
    /// step on. Returns the converter reached.
    fn open_path(&mut self, codec: u8, node: u8, depth: u32) -> Option<u8> {
        let kind = self.parameter(codec, node, P_WIDGET) >> 20 & 0xF;
        if kind == W_OUTPUT {
            self.command(codec, node, SET_POWER, 0);
            self.unmute(codec, node, None);
            return Some(node);
        }
        if depth > 8 {
            return None;
        }
        let inputs = self.connections(codec, node);
        for (index, &input) in inputs.iter().enumerate() {
            if let Some(dac) = self.open_path(codec, input, depth + 1) {
                self.command(codec, node, SET_POWER, 0);
                if inputs.len() > 1 {
                    self.command(codec, node, SET_SELECT, index as u32);
                }
                self.unmute(codec, node, Some(index as u8));
                return Some(dac);
            }
        }
        None
    }

    /// Find every usable output of one codec.
    fn explore(&mut self, codec: u8) {
        let vendor = self.parameter(codec, 0, P_VENDOR);
        if vendor == 0 || vendor == u32::MAX {
            return;
        }
        if self.vendor == 0 {
            self.vendor = vendor;
        }
        let groups = self.parameter(codec, 0, P_NODES);
        for group in (groups >> 16 & 0xFF)..(groups >> 16 & 0xFF) + (groups & 0xFF) {
            let group = group as u8;
            if self.parameter(codec, group, P_GROUP_TYPE) & 0xFF != 1 {
                continue; // not an audio function (a modem, say)
            }
            self.command(codec, group, RESET, 0);
            timer::sleep_ms(30);
            self.command(codec, group, SET_POWER, 0);
            timer::sleep_ms(30);
            self.group_amp = (self.parameter(codec, group, P_IN_AMP), self.parameter(codec, group, P_OUT_AMP));
            let nodes = self.parameter(codec, group, P_NODES);
            for node in (nodes >> 16 & 0xFF)..(nodes >> 16 & 0xFF) + (nodes & 0xFF) {
                let node = node as u8;
                let caps = self.parameter(codec, node, P_WIDGET);
                if caps >> 20 & 0xF != W_PIN {
                    continue;
                }
                let config = self.command(codec, node, GET_CONFIG, 0).unwrap_or(0);
                let device = config >> 20 & 0xF;
                let connected = config >> 30 != 1; // 1 = nothing wired to this pin
                let can_output = self.parameter(codec, node, P_PIN) & (1 << 4) != 0;
                if !connected || !can_output || device > 2 {
                    continue;
                }
                let Some(dac) = self.open_path(codec, node, 0) else { continue };
                // Drive the pin as an output; headphone pins get their amplifier.
                let pin_caps = self.parameter(codec, node, P_PIN);
                let headphone = if pin_caps & (1 << 3) != 0 && device == 2 { 0x80 } else { 0 };
                self.command(codec, node, SET_PIN_CONTROL, 0x40 | headphone);
                if pin_caps & (1 << 16) != 0 {
                    self.command(codec, node, SET_EAPD, 0x02); // external amplifier on
                }
                self.outputs.push(Output { codec, pin: node, dac, kind: device as u8 });
            }
        }
    }

    fn sd(&self, reg: u32) -> u32 {
        self.stream + reg
    }

    fn stop_stream(&mut self) {
        self.w8(self.sd(SD_CTL), self.r8(self.sd(SD_CTL)) & !0x02);
        self.wait(|card| card.r8(card.sd(SD_CTL)) & 0x02 == 0);
        self.w8(self.sd(SD_STS), 0x1C);
    }

    fn start_stream(&mut self, format: u16) -> bool {
        self.stop_stream();
        // Reset the stream, then describe the buffer: two halves.
        self.w8(self.sd(SD_CTL), 0x01);
        if !self.wait(|card| card.r8(card.sd(SD_CTL)) & 0x01 != 0) {
            return false;
        }
        self.w8(self.sd(SD_CTL), 0x00);
        if !self.wait(|card| card.r8(card.sd(SD_CTL)) & 0x01 == 0) {
            return false;
        }
        for half in 0..2 {
            unsafe {
                write_volatile(self.bdl.add(half * 4), self.buffer + (half * HALF) as u32);
                write_volatile(self.bdl.add(half * 4 + 1), 0);
                write_volatile(self.bdl.add(half * 4 + 2), HALF as u32);
                write_volatile(self.bdl.add(half * 4 + 3), 0);
            }
        }
        self.w32(self.sd(SD_BDPL), self.bdl as u32);
        self.w32(self.sd(SD_BDPU), 0);
        self.w32(self.sd(SD_CBL), 2 * HALF as u32);
        self.w16(self.sd(SD_LVI), 1);
        self.w16(self.sd(SD_FMT), format);
        self.w8(self.sd(SD_CTL + 2), (STREAM_TAG << 4) as u8);
        for output in self.outputs.clone() {
            self.command(output.codec, output.dac, SET_FORMAT, format as u32);
            self.command(output.codec, output.dac, SET_STREAM, STREAM_TAG << 4);
        }
        self.w8(self.sd(SD_CTL), 0x02);
        true
    }
}

/// Why no sound card could be started.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum InitError {
    NotFound,
    /// The card's registers lie above 4 GB, out of reach of a 32-bit kernel.
    OutOfReach,
    NoMemory,
    NoResponse,
}

impl InitError {
    pub fn text(self) -> &'static str {
        match self {
            InitError::NotFound => "no supported card found",
            InitError::OutOfReach => "card found, but its registers have no address this processor can reach",
            InitError::NoMemory => "card found, but there is no memory for its buffers",
            InitError::NoResponse => "card found, but it does not come out of reset",
        }
    }
}

/// Find the sound card and switch its outputs on. Returns a description.
pub fn init() -> Result<&'static str, InitError> {
    // Class 4.3 is HD Audio. Newer Intel chipsets with a signal processor
    // announce 4.1 instead, yet still work as plain HD Audio.
    let device = pci::devices()
        .into_iter()
        .find(|d| d.class == 0x04 && (d.subclass == 0x03 || d.subclass == 0x01 && d.vendor == 0x8086 && d.bar(0) & 1 == 0))
        .ok_or(InitError::NotFound)?;
    let bar = device.memory_bar(0).ok_or(InitError::OutOfReach)?;
    device.enable();
    let intel = device.vendor == 0x8086;
    if intel {
        // Traffic class 0 for the audio link, as the chipset expects.
        device.write(0x44, device.read(0x44) & !0x7);
    }
    let regs = paging::map_device(bar, 0x4000).ok_or(InitError::NoMemory)?;
    let tables = memory::alloc_zeroed_frame().ok_or(InitError::NoMemory)?;
    let buffer = memory::alloc_contiguous(2 * HALF / 4096).ok_or(InitError::NoMemory)?;
    let mut card = Card {
        regs,
        corb: tables as *mut u32,
        rirb: (tables + 1024) as *const u64,
        corb_entries: 256,
        rirb_entries: 256,
        rirb_read: 0,
        bdl: (tables + 3072) as *mut u32,
        buffer,
        stream: 0,
        outputs: Vec::new(),
        vendor: 0,
        volume: 30,
        playing: false,
        group_amp: (0, 0),
        codecs: 0,
        silent: 0,
    };

    // Reset the controller and wait for the codecs to report in. Recent
    // Intel chipsets gate a clock that codec detection needs; the gate is
    // held open for the duration of the reset.
    let gating = device.read(0x48);
    if intel {
        device.write(0x48, gating & !(1 << 6));
    }
    card.w8(CORBCTL, 0);
    card.w8(RIRBCTL, 0);
    card.w32(GCTL, card.r32(GCTL) & !1);
    card.wait(|card| card.r32(GCTL) & 1 == 0);
    timer::sleep_ms(20);
    card.w32(GCTL, card.r32(GCTL) | 1);
    let alive = card.wait(|card| card.r32(GCTL) & 1 != 0);
    if intel {
        device.write(0x48, gating);
    }
    if !alive {
        return Err(InitError::NoResponse);
    }
    // Codecs announce themselves within a millisecond; allow far more.
    timer::sleep_ms(30);
    card.w32(INTCTL, 0); // everything is polled

    // Command and response rings, at the largest size the controller has.
    let ring = |capability: u8| match capability >> 4 {
        c if c & 4 != 0 => (2u8, 256u32),
        c if c & 2 != 0 => (1, 16),
        _ => (0, 2),
    };
    let (code, entries) = ring(card.r8(CORBSIZE));
    card.w8(CORBSIZE, code);
    card.corb_entries = entries;
    let (code, entries) = ring(card.r8(RIRBSIZE));
    card.w8(RIRBSIZE, code);
    card.rirb_entries = entries;
    card.w32(CORBLBASE, tables);
    card.w32(CORBUBASE, 0);
    card.w32(RIRBLBASE, tables + 1024);
    card.w32(RIRBUBASE, 0);
    card.w16(CORBWP, 0);
    card.w16(CORBRP, 0x8000);
    card.wait(|card| card.r16(CORBRP) & 0x8000 != 0);
    card.w16(CORBRP, 0);
    card.wait(|card| card.r16(CORBRP) & 0x8000 == 0);
    card.w16(RIRBWP, 0x8000);
    card.w16(RINTCNT, 1);
    card.w8(CORBCTL, 0x02);
    // Response interrupts are enabled at the ring (not globally): the
    // status bit they set is how each response gets acknowledged.
    card.w8(RIRBCTL, 0x03);

    // Output streams come after the input streams.
    let capabilities = card.r16(GCAP);
    let (inputs, outputs) = ((capabilities >> 8 & 0xF) as u32, (capabilities >> 12 & 0xF) as u32);
    if outputs == 0 {
        return Err(InitError::NotFound);
    }
    card.stream = STREAMS + inputs * 0x20;

    let present = card.r16(STATESTS);
    card.codecs = present;
    for codec in 0..15 {
        if present & (1 << codec) != 0 {
            card.explore(codec);
        }
    }
    card.silent = 0;
    *CARD.get() = Some(card);
    Ok("Intel HD Audio")
}

pub struct Status {
    /// Vendor and device number of the first codec, as it reports them.
    pub codec: u32,
    pub outputs: Vec<Output>,
    pub volume: u32,
}

pub fn status() -> Option<Status> {
    let card = CARD.get().as_ref()?;
    Some(Status { codec: card.vendor, outputs: card.outputs.clone(), volume: card.volume })
}

/// One widget of a codec, as it describes itself (for diagnostics).
pub struct Widget {
    pub codec: u8,
    pub node: u8,
    pub capabilities: u32,
    pub pin_capabilities: u32,
    pub config: u32,
    pub inputs: Vec<u8>,
}

/// Every widget of every codec: the raw material for supporting a new chip.
pub fn widgets() -> Vec<Widget> {
    let mut list = Vec::new();
    let Some(card) = CARD.get().as_mut() else {
        return list;
    };
    if card.playing {
        return list;
    }
    let present = card.r16(STATESTS) | card.codecs;
    for codec in 0..15u8 {
        if present & (1 << codec) == 0 {
            continue;
        }
        let groups = card.parameter(codec, 0, P_NODES);
        for group in (groups >> 16 & 0xFF)..(groups >> 16 & 0xFF) + (groups & 0xFF) {
            let nodes = card.parameter(codec, group as u8, P_NODES);
            for node in (nodes >> 16 & 0xFF)..(nodes >> 16 & 0xFF) + (nodes & 0xFF) {
                let node = node as u8;
                let capabilities = card.parameter(codec, node, P_WIDGET);
                let is_pin = capabilities >> 20 & 0xF == W_PIN;
                list.push(Widget {
                    codec,
                    node,
                    capabilities,
                    pin_capabilities: if is_pin { card.parameter(codec, node, P_PIN) } else { 0 },
                    config: if is_pin { card.command(codec, node, GET_CONFIG, 0).unwrap_or(0) } else { 0 },
                    inputs: if capabilities & (1 << 8) != 0 { card.connections(codec, node) } else { Vec::new() },
                });
            }
        }
    }
    list
}

/// Send one raw command to a codec (for diagnostics).
pub fn raw(codec: u8, node: u8, verb: u32, payload: u32) -> Option<u32> {
    let card = CARD.get().as_mut()?;
    if card.playing {
        return None;
    }
    card.command(codec, node, verb, payload)
}

/// Loudness, 0 to 100. Applied to the samples, not to the hardware, so it
/// can never exceed what the hardware's 0 dB setting gives.
pub fn set_volume(percent: u32) {
    if let Some(card) = CARD.get().as_mut() {
        card.volume = percent.min(100);
    }
}

/// Play 16-bit sound. `next` fills a buffer with interleaved stereo
/// samples and returns how many it wrote; 0 ends the sound. Returns when
/// everything has been played.
pub fn play(rate: u32, mut next: impl FnMut(&mut [i16]) -> usize) -> Result<(), Error> {
    // Base rate 48000 or 44100 Hz, 16 bits, two channels.
    let format: u16 = match rate {
        48000 => 0x0011,
        44100 => 0x4011,
        _ => return Err(Error::UnsupportedFormat),
    };
    let card = util::without_interrupts(|| {
        let card = CARD.get().as_mut().ok_or(Error::NoCard)?;
        if card.outputs.is_empty() {
            return Err(Error::NoOutput);
        }
        if card.playing {
            return Err(Error::Busy);
        }
        card.playing = true;
        Ok(card)
    })?;

    let volume = card.volume as i32;
    let buffer = card.buffer as usize;
    let samples = HALF / 2;
    // Fill one half; returns false once the source has run dry.
    let mut fill = |half: usize| -> bool {
        let target = unsafe { core::slice::from_raw_parts_mut((buffer + half * HALF) as *mut i16, samples) };
        let mut filled = 0;
        while filled < samples {
            let count = next(&mut target[filled..]);
            if count == 0 {
                break;
            }
            filled += count;
        }
        for sample in &mut target[..filled] {
            *sample = (*sample as i32 * volume / 100) as i16;
        }
        target[filled..].fill(0);
        filled == samples
    };

    let mut more = fill(0);
    if more {
        more = fill(1);
    } else {
        unsafe { core::ptr::write_bytes((buffer + HALF) as *mut u8, 0, HALF) };
    }
    let result = (|| {
        if !card.start_stream(format) {
            return Err(Error::Timeout);
        }
        // Whenever the play position leaves a half, refill that half. After
        // the source ends, one more full turn plays out what is queued.
        let mut playing_half = 0;
        let mut turns_left = if more { u32::MAX } else { 2 };
        let mut stalled = 0;
        let mut last = 0;
        loop {
            sched::sleep_ticks(1);
            let position = card.r32(card.sd(SD_LPIB)) as usize;
            stalled = if position == last { stalled + 1 } else { 0 };
            last = position;
            if stalled > 100 {
                return Err(Error::Timeout);
            }
            // All sound has left the buffer; let some of the silence that
            // follows it play too, so that stopping cannot clip what is
            // still on its way through the card.
            if turns_left == 0 {
                if position % HALF >= TAIL {
                    break;
                }
                continue;
            }
            let half = (position / HALF).min(1);
            if half != playing_half {
                if turns_left != u32::MAX {
                    turns_left -= 1;
                    unsafe { core::ptr::write_bytes((buffer + playing_half * HALF) as *mut u8, 0, HALF) };
                } else if !fill(playing_half) {
                    turns_left = 2;
                }
                playing_half = half;
            }
        }
        Ok(())
    })();
    card.stop_stream();
    card.playing = false;
    result
}
