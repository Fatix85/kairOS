//! USB: finds controllers and devices, and runs the drivers for keyboards,
//! mice, hubs and network adapters.
//!
//! One kernel thread does all the talking to devices. Drivers only queue
//! buffers and react to finished transfers, so whatever wants to send
//! (the network) can do so from any thread.

pub mod hid;
pub mod net;
pub mod storage;
mod xhci;

use crate::util::{self, FmtBuf, Racy};
use crate::{interrupts, pci, sched, timer};
use alloc::vec::Vec;
use core::fmt::Write;
use core::sync::atomic::{AtomicBool, Ordering};
use xhci::{Controller, EndpointInfo, Error, Pipe, Place, Result, Speed};

const DEVICE: u16 = 1;
const CONFIGURATION: u16 = 2;
const STRING: u16 = 3;

const HUB_CLASS: u8 = 9;
/// Hubs behind hubs; more is outside what USB allows.
const MAX_DEPTH: u8 = 5;

/// One interface of a device, in one of its alternate forms.
#[derive(Clone, Debug)]
pub struct Interface {
    pub number: u8,
    pub alternate: u8,
    pub class: u8,
    pub subclass: u8,
    pub protocol: u8,
    pub endpoints: Vec<EndpointInfo>,
    /// From the communication class: the interface that carries the data,
    /// and the number of the text holding the network address.
    pub data_interface: Option<u8>,
    pub address_text: u8,
}

struct Configuration {
    value: u8,
    interfaces: Vec<Interface>,
}

/// What drives a device.
enum Driver {
    None,
    Hub { ports: u8 },
    Input,
    Network,
    Storage,
}

struct Device {
    controller: usize,
    slot: u8,
    /// 0 for a device on the controller itself, else the hub's slot.
    parent: u8,
    parent_port: u8,
    place: Place,
    vendor: u16,
    product: u16,
    class: u8,
    name: FmtBuf<48>,
    driver: Driver,
}

struct Usb {
    controllers: Vec<Controller>,
    devices: Vec<Device>,
}

static USB: Racy<Usb> = Racy::new(Usb { controllers: Vec::new(), devices: Vec::new() });
/// Set by the shell: detach network adapters and look at them again.
static REOPEN_NETWORK: AtomicBool = AtomicBool::new(false);

/// Held while commands and control transfers are under way: a controller
/// takes them from one thread at a time.
static BUS: sched::Mutex = sched::Mutex::new();
/// A stick was plugged in; see whether the file system waits for one.
static NEW_STORAGE: AtomicBool = AtomicBool::new(false);

fn on_irq() {
    for controller in USB.get().controllers.iter() {
        controller.acknowledge();
    }
    sched::notify_all();
}

/// Pass finished transfers on to the drivers.
fn pump_into(controller: &mut Controller) {
    // One event at a time, taken and passed on without interruption: other
    // threads may be waiting for theirs in the same way.
    while util::without_interrupts(|| {
        let Some(event) = controller.next_event() else {
            return false;
        };
        let _ = hid::on_event(&event) || net::on_event(&event) || storage::on_event(&event);
        true
    }) {}
}

fn pump() {
    for controller in USB.get().controllers.iter_mut().filter(|c| !c.dead) {
        pump_into(controller);
    }
}

// --- start ---------------------------------------------------------------------

/// What was found, for the boot messages.
pub struct Summary {
    pub controllers: usize,
    pub failed: usize,
    pub ports: u32,
    pub devices: usize,
}

pub fn init() -> Summary {
    let mut failed = 0;
    let mut lines = Vec::new();
    for device in pci::devices().into_iter().filter(|d| (d.class, d.subclass, d.interface) == (0x0C, 0x03, 0x30)) {
        let number = USB.get().controllers.len();
        match Controller::start(number, &device) {
            Some(controller) => {
                util::without_interrupts(|| USB.get().controllers.push(controller));
                lines.push(device.irq);
            }
            None => failed += 1,
        }
    }
    for irq in lines {
        // Without a line of its own the thread looks every clock tick.
        interrupts::set_irq_handler(irq, on_irq);
    }
    let usb = USB.get();
    if !usb.controllers.is_empty() {
        // Devices need a moment after power-on before they show up.
        timer::sleep_ms(120);
        for index in 0..usb.controllers.len() {
            for port in 1..=usb.controllers[index].ports {
                usb.controllers[index].port_changed(port);
                if usb.controllers[index].port(port) & xhci::CONNECTED != 0 {
                    attach_root(index, port);
                }
            }
        }
        scan_hubs();
        NEW_STORAGE.store(false, Ordering::Relaxed); // the caller mounts
        sched::spawn_kernel("usb", thread, 0);
    }
    Summary {
        controllers: usb.controllers.len(),
        failed,
        ports: usb.controllers.iter().map(|c| c.ports as u32).sum(),
        devices: usb.devices.len(),
    }
}

fn thread(_: usize) {
    let mut ports_at = timer::ticks();
    loop {
        pump();
        hid::repeat_keys();
        BUS.with(recover);
        if REOPEN_NETWORK.swap(false, Ordering::Relaxed) {
            BUS.with(reopen_network);
        }
        if timer::ticks().wrapping_sub(ports_at) >= timer::ms_to_ticks(200) {
            ports_at = timer::ticks();
            BUS.with(|| {
                scan_ports();
                scan_hubs();
            });
        }
        if NEW_STORAGE.swap(false, Ordering::Relaxed) {
            crate::fs::on_new_storage();
        }
        let waiting = || USB.get().controllers.iter().any(|c| !c.dead && c.event_waiting()).then_some(());
        sched::wait_until_timeout(waiting, 1);
    }
}

/// Endpoints that refused a transfer are put back to work.
fn recover() {
    let revive = |pipe: &Pipe| USB.get().controllers[pipe.controller].revive_pipe(pipe).is_ok();
    hid::recover(revive);
    net::recover(revive);
}

// --- plugging in and out -----------------------------------------------------------

fn scan_ports() {
    let usb = USB.get();
    for index in 0..usb.controllers.len() {
        if usb.controllers[index].dead {
            continue;
        }
        for port in 1..=usb.controllers[index].ports {
            if !usb.controllers[index].port_changed(port) {
                continue;
            }
            detach_below(index, 0, port);
            // Contacts bounce while a plug goes in.
            timer::sleep_ms(100);
            usb.controllers[index].port_changed(port);
            if usb.controllers[index].port(port) & xhci::CONNECTED != 0 {
                attach_root(index, port);
            }
        }
    }
}

fn attach_root(index: usize, port: u8) {
    let Some(speed) = USB.get().controllers[index].reset_port(port) else {
        return;
    };
    let place = Place { root_port: port, route: 0, depth: 0, speed, translator: None };
    attach(index, place, 0, port);
}

/// Remove the device on a port, and everything behind it.
fn detach_below(controller: usize, parent: u8, port: u8) {
    let devices = &mut USB.get().devices;
    let Some(at) = devices.iter().position(|d| d.controller == controller && d.parent == parent && d.parent_port == port) else {
        return;
    };
    let device = util::without_interrupts(|| devices.remove(at));
    if let Driver::Hub { ports } = device.driver {
        for port in 1..=ports {
            detach_below(controller, device.slot, port);
        }
    }
    // First the controller lets go of the buffers, then they are freed.
    USB.get().controllers[controller].release(device.slot);
    hid::detach(controller, device.slot);
    net::detach(controller, device.slot);
    storage::detach(controller, device.slot);
}

fn attach(index: usize, place: Place, parent: u8, parent_port: u8) {
    let controller = &mut USB.get().controllers[index];
    // Some devices need a second try right after power-on.
    let Ok(slot) = controller.address(&place).or_else(|_| {
        timer::sleep_ms(100);
        controller.address(&place)
    }) else {
        return;
    };
    match identify(controller, index, slot, place, parent, parent_port) {
        Ok(device) => util::without_interrupts(|| USB.get().devices.push(device)),
        Err(_) => {
            controller.release(slot);
            hid::detach(index, slot);
            net::detach(index, slot);
            storage::detach(index, slot);
        }
    }
}

fn descriptor(controller: &mut Controller, slot: u8, kind: u16, number: u16, language: u16, data: &mut [u8]) -> Result<usize> {
    let mut result = Err(Error::Timeout);
    for _ in 0..3 {
        result = controller.control(slot, 0x80, 6, kind << 8 | number, language, data);
        if result.is_ok() {
            break;
        }
        timer::sleep_ms(20);
    }
    result
}

/// A text of the device, reduced to what the console can show.
pub fn text(controller: &mut Controller, slot: u8, number: u8, out: &mut dyn Write) -> bool {
    let mut data = [0u8; 255];
    if number == 0 {
        return false;
    }
    let Ok(length) = controller.control(slot, 0x80, 6, STRING << 8 | number as u16, 0x0409, &mut data) else {
        return false;
    };
    for pair in data[2.min(length)..length.min(data[0] as usize).max(2.min(length))].chunks_exact(2) {
        let c = char::from_u32(u16::from_le_bytes([pair[0], pair[1]]) as u32).filter(|c| !c.is_control()).unwrap_or('?');
        let _ = out.write_char(c);
    }
    length > 2
}

fn identify(controller: &mut Controller, index: usize, slot: u8, place: Place, parent: u8, parent_port: u8) -> Result<Device> {
    let mut d = [0u8; 18];
    if descriptor(controller, slot, DEVICE, 0, 0, &mut d[..8])? < 8 {
        return Err(Error::Malformed);
    }
    if place.speed == Speed::Full && matches!(d[7], 16 | 32 | 64) {
        controller.set_control_packet(slot, d[7] as u32)?;
    }
    if descriptor(controller, slot, DEVICE, 0, 0, &mut d)? < 18 {
        return Err(Error::Malformed);
    }
    let mut name = FmtBuf::<48>::new();
    text(controller, slot, d[15], &mut name);
    let mut device = Device {
        controller: index,
        slot,
        parent,
        parent_port,
        place,
        vendor: u16::from_le_bytes([d[8], d[9]]),
        product: u16::from_le_bytes([d[10], d[11]]),
        class: d[4],
        name,
        driver: Driver::None,
    };
    let mut configurations = Vec::new();
    for number in 0..d[17].min(8) {
        if let Ok(configuration) = configuration(controller, slot, number) {
            configurations.push(configuration);
        }
    }
    // A device without a driver stays listed, but is left alone.
    device.driver = choose(controller, &device, &configurations).unwrap_or(Driver::None);
    if device.class == 0 || device.class == 0xEF {
        if let Some(first) = configurations.first().and_then(|c| c.interfaces.first()) {
            device.class = first.class;
        }
    }
    Ok(device)
}

/// Read and take apart one configuration descriptor.
fn configuration(controller: &mut Controller, slot: u8, number: u8) -> Result<Configuration> {
    let mut head = [0u8; 9];
    if descriptor(controller, slot, CONFIGURATION, number as u16, 0, &mut head)? < 9 {
        return Err(Error::Malformed);
    }
    let total = u16::from_le_bytes([head[2], head[3]]) as usize;
    let mut data = alloc::vec![0u8; total.clamp(9, 4096)];
    let length = descriptor(controller, slot, CONFIGURATION, number as u16, 0, &mut data)?;
    parse_configuration(&data[..length]).ok_or(Error::Malformed)
}

fn parse_configuration(data: &[u8]) -> Option<Configuration> {
    let value = *data.get(5)?;
    let mut interfaces: Vec<Interface> = Vec::new();
    let mut rest = data;
    while rest.len() >= 2 {
        let length = rest[0] as usize;
        if length < 2 || length > rest.len() {
            break;
        }
        let (item, after) = rest.split_at(length);
        rest = after;
        match (item[1], interfaces.last_mut()) {
            (4, _) if length >= 9 => interfaces.push(Interface {
                number: item[2],
                alternate: item[3],
                class: item[5],
                subclass: item[6],
                protocol: item[7],
                endpoints: Vec::new(),
                data_interface: None,
                address_text: 0,
            }),
            (5, Some(interface)) if length >= 7 => interface.endpoints.push(EndpointInfo {
                address: item[2],
                kind: item[3] & 3,
                packet: u16::from_le_bytes([item[4], item[5]]),
                interval: item[6],
                burst: 0,
            }),
            // Companion of a USB 3 endpoint: packets per burst.
            (0x30, Some(interface)) if length >= 6 => {
                if let Some(endpoint) = interface.endpoints.last_mut() {
                    endpoint.burst = item[2].min(15);
                }
            }
            // Notes of the communication class.
            (0x24, Some(interface)) if length >= 5 => match item[2] {
                0x06 => interface.data_interface = Some(item[4]),
                0x0F => interface.address_text = item[3],
                _ => {}
            },
            _ => {}
        }
    }
    Some(Configuration { value, interfaces })
}

impl Interface {
    pub fn endpoint(&self, kind: u8, inward: bool) -> Option<EndpointInfo> {
        self.endpoints.iter().copied().find(|e| e.kind == kind && e.is_in() == inward)
    }
}

/// Pick the configuration there is a driver for, and start it.
fn choose(controller: &mut Controller, device: &Device, configurations: &[Configuration]) -> Result<Driver> {
    let (slot, speed) = (device.slot, device.place.speed);
    if device.class == HUB_CLASS {
        let configuration = configurations.first().ok_or(Error::Malformed)?;
        return start_hub(controller, device, configuration.value);
    }
    // Keyboards and mice, possibly several in one device (a receiver for
    // wireless ones usually has both).
    for configuration in configurations {
        let inputs: Vec<&Interface> = configuration.interfaces.iter().filter(|i| hid::supports(i)).collect();
        if inputs.is_empty() {
            continue;
        }
        let endpoints: Vec<EndpointInfo> = inputs.iter().filter_map(|i| i.endpoint(3, true)).collect();
        let pipes = controller.open(slot, speed, &endpoints, None)?;
        controller.control(slot, 0x00, 9, configuration.value as u16, 0, &mut [])?;
        for (interface, pipe) in inputs.into_iter().zip(pipes) {
            hid::attach(controller, interface, pipe)?;
        }
        return Ok(Driver::Input);
    }
    for configuration in configurations {
        if let Some(interface) = configuration.interfaces.iter().find(|i| storage::supports(i)) {
            storage::attach(controller, slot, speed, configuration.value, interface)?;
            NEW_STORAGE.store(true, Ordering::Relaxed);
            return Ok(Driver::Storage);
        }
    }
    // Network adapters and telephones. Several ways to talk may be on
    // offer; try them in order of preference.
    let mut offers: Vec<(u32, u8, net::Offer)> = configurations
        .iter()
        .flat_map(|c| net::offers(&c.interfaces).into_iter().map(|offer| (offer.rank(), c.value, offer)))
        .collect();
    offers.sort_by_key(|(rank, _, _)| *rank);
    if let Some((_, configuration, offer)) = offers.into_iter().next() {
        net::attach(controller, slot, speed, configuration, offer)?;
        return Ok(Driver::Network);
    }
    Ok(Driver::None)
}

// --- hubs ----------------------------------------------------------------------------

const PORT_POWER: u16 = 8;
const PORT_RESET: u16 = 4;
const CLEAR_CONNECT_CHANGE: u16 = 16;
const CLEAR_RESET_CHANGE: u16 = 20;

fn start_hub(controller: &mut Controller, device: &Device, configuration: u8) -> Result<Driver> {
    let slot = device.slot;
    let superspeed = device.place.speed.is_super();
    let mut d = [0u8; 12];
    controller.control(slot, 0xA0, 6, if superspeed { 0x2A00 } else { 0x2900 }, 0, &mut d)?;
    let ports = d[2].min(15);
    controller.open(slot, device.place.speed, &[], Some(ports))?;
    controller.control(slot, 0x00, 9, configuration as u16, 0, &mut [])?;
    if superspeed {
        // Tell the hub how deep it sits, so it can read its part of a route.
        controller.control(slot, 0x20, 12, device.place.depth as u16, 0, &mut [])?;
    }
    for port in 1..=ports {
        controller.control(slot, 0x23, 3, PORT_POWER, port as u16, &mut [])?;
    }
    timer::sleep_ms(d[5] as u32 * 2 + 100);
    Ok(Driver::Hub { ports })
}

fn hub_port(controller: &mut Controller, slot: u8, port: u8) -> Result<(u16, u16)> {
    let mut data = [0u8; 4];
    controller.control(slot, 0xA3, 0, 0, port as u16, &mut data)?;
    Ok((u16::from_le_bytes([data[0], data[1]]), u16::from_le_bytes([data[2], data[3]])))
}

/// Look at every hub port. Hubs found on the way are looked at as well.
fn scan_hubs() {
    let mut at = 0;
    loop {
        // The list changes along the way, so it is walked by position.
        let Some(hub) = USB.get().devices.get(at) else { return };
        at += 1;
        let Driver::Hub { ports } = hub.driver else { continue };
        let (index, slot, place) = (hub.controller, hub.slot, hub.place);
        for port in 1..=ports {
            let controller = &mut USB.get().controllers[index];
            let Ok((status, change)) = hub_port(controller, slot, port) else { break };
            if change & 1 == 0 {
                continue;
            }
            let _ = controller.control(slot, 0x23, 1, CLEAR_CONNECT_CHANGE, port as u16, &mut []);
            detach_below(index, slot, port);
            if status & 1 != 0 {
                timer::sleep_ms(100);
                let _ = attach_behind(index, slot, place, port);
            }
        }
    }
}

fn attach_behind(index: usize, hub: u8, above: Place, port: u8) -> Result<()> {
    if above.depth >= MAX_DEPTH {
        return Ok(());
    }
    let controller = &mut USB.get().controllers[index];
    let mut status = hub_port(controller, hub, port)?.0;
    if !above.speed.is_super() || status & 2 == 0 {
        controller.control(hub, 0x23, 3, PORT_RESET, port as u16, &mut [])?;
        for _ in 0..50 {
            timer::sleep_ms(10);
            let (now, change) = hub_port(controller, hub, port)?;
            status = now;
            if change & 0x10 != 0 {
                break;
            }
        }
        let _ = controller.control(hub, 0x23, 1, CLEAR_RESET_CHANGE, port as u16, &mut []);
        timer::sleep_ms(20);
    }
    if status & 3 != 3 {
        return Ok(()); // gone again, or it did not come up
    }
    let speed = if above.speed.is_super() {
        above.speed
    } else if status & 1 << 9 != 0 {
        Speed::Low
    } else if status & 1 << 10 != 0 {
        Speed::High
    } else {
        Speed::Full
    };
    let translator = match (above.translator, above.speed, speed) {
        (Some(known), _, _) => Some(known),
        (None, Speed::High, Speed::Low | Speed::Full) => Some((hub, port)),
        _ => None,
    };
    let place = Place {
        root_port: above.root_port,
        route: above.route | (port as u32) << (4 * above.depth),
        depth: above.depth + 1,
        speed,
        translator,
    };
    attach(index, place, hub, port);
    Ok(())
}

// --- for the shell ---------------------------------------------------------------------

/// Start network adapters over, after the preferred protocol changed.
pub fn request_network_restart() {
    REOPEN_NETWORK.store(true, Ordering::Relaxed);
    sched::notify_all();
}

fn reopen_network() {
    let found: Vec<(usize, u8, u8)> = USB
        .get()
        .devices
        .iter()
        .filter(|d| matches!(d.driver, Driver::Network))
        .map(|d| (d.controller, d.parent, d.parent_port))
        .collect();
    for (index, parent, port) in found {
        detach_below(index, parent, port);
        if parent == 0 {
            attach_root(index, port);
        } else if let Some(hub) = USB.get().devices.iter().find(|d| d.controller == index && d.slot == parent) {
            let place = hub.place;
            let _ = attach_behind(index, parent, place, port);
        }
    }
}

pub fn class_name(class: u8) -> &'static str {
    match class {
        0x01 => tr!("sound" | "dźwięk"),
        0x02 | 0x0A => tr!("communication" | "komunikacja"),
        0x03 => tr!("input" | "wejście"),
        0x06 => tr!("camera (pictures)" | "aparat (zdjęcia)"),
        0x07 => tr!("printer" | "drukarka"),
        0x08 => tr!("storage" | "pamięć masowa"),
        0x09 => tr!("hub" | "rozdzielacz"),
        0x0B => tr!("smart card" | "karta chipowa"),
        0x0E => tr!("video" | "obraz"),
        0xE0 => tr!("wireless" | "bezprzewodowe"),
        0xFE | 0xFF => tr!("vendor's own" | "własna producenta"),
        _ => tr!("other" | "inne"),
    }
}

/// Call `each` with (controller, "port" text, speed, ids, class, name, driver).
pub fn list(mut each: impl FnMut(usize, &str, &str, (u16, u16), &str, &str, &str)) {
    let usb = USB.get();
    for device in usb.devices.iter() {
        let mut port = FmtBuf::<24>::new();
        let _ = write!(port, "{}", device.place.root_port);
        for level in 0..device.place.depth {
            let _ = write!(port, ".{}", device.place.route >> (4 * level) & 0xF);
        }
        let driver = match device.driver {
            Driver::None => tr!("no driver" | "brak sterownika"),
            Driver::Hub { .. } => tr!("hub" | "rozdzielacz"),
            Driver::Input => tr!("keyboard/mouse" | "klawiatura/mysz"),
            Driver::Network => net::protocol_name(),
            Driver::Storage => tr!("storage" | "pamięć masowa"),
        };
        each(
            device.controller,
            port.as_str(),
            device.place.speed.text(),
            (device.vendor, device.product),
            class_name(device.class),
            device.name.as_str(),
            driver,
        );
    }
}

pub fn controllers(mut each: impl FnMut(usize, u16, u16, u8, bool)) {
    for (i, c) in USB.get().controllers.iter().enumerate() {
        each(i, c.vendor, c.device, c.ports, c.dead);
    }
}

/// Self-test of the descriptor parser, with the description an Android
/// telephone gives of itself while it shares its connection.
pub fn parser_works() -> bool {
    #[rustfmt::skip]
    const TELEPHONE: [u8; 75] = [
        9, 2, 75, 0, 2, 1, 0, 0x80, 250,
        8, 11, 0, 2, 0xE0, 1, 3, 5,
        9, 4, 0, 0, 1, 0xE0, 1, 3, 5,
        5, 0x24, 0, 0x10, 1,
        5, 0x24, 1, 0, 1,
        4, 0x24, 2, 0,
        5, 0x24, 6, 0, 1,
        7, 5, 0x82, 3, 8, 0, 9,
        9, 4, 1, 0, 2, 0x0A, 0, 0, 5,
        7, 5, 0x81, 2, 0, 2, 0,
        7, 5, 0x01, 2, 0, 2, 0,
    ];
    let Some(configuration) = parse_configuration(&TELEPHONE) else {
        return false;
    };
    let offers = net::offers(&configuration.interfaces);
    configuration.value == 1
        && configuration.interfaces.len() == 2
        && configuration.interfaces[0].data_interface == Some(1)
        && configuration.interfaces[1].endpoint(2, true).is_some_and(|e| e.address == 0x81 && e.packet == 512)
        && offers.len() == 1
        && offers[0].is_rndis()
        // Cut short anywhere, it must be refused or read in part, never crash.
        && (0..TELEPHONE.len()).all(|n| parse_configuration(&TELEPHONE[..n]).is_none_or(|c| c.interfaces.len() <= 2))
}
