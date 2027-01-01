//! File manager. Mouse or keyboard: arrows select, Enter opens,
//! Backspace goes up, D deletes (asks first), N makes a folder.
#![no_std]
#![no_main]

use kairos::gui::*;
use kairos::*;

const W: i32 = 468;
const H: i32 = 404;
const PATH_H: i32 = 26;
const ROW_H: i32 = 20;
const STATUS_H: i32 = 22;
const HINT_H: i32 = 22;
const LIST_Y: i32 = PATH_H + 4;
const VISIBLE: usize = ((H - LIST_Y - STATUS_H - HINT_H) / ROW_H) as usize;

const BG: u32 = 0x0E1428;
const BAR: u32 = 0x1B2540;
const SELECTED: u32 = 0x2E3E6E;
const TEXT: u32 = 0xD7DCE6;
const DIM: u32 = 0x7A8499;
const AMBER: u32 = 0xF2A33A;
const CYAN: u32 = 0x5CC8FF;

const MAX_ITEMS: usize = 160;

#[derive(Clone, Copy)]
struct Item {
    dir: bool,
    size: u64,
    /// Byte range of the name in the listing; empty for the ".." row.
    name: (usize, usize),
}

static mut LISTING: [u8; 12 * 1024] = [0; 12 * 1024];

struct Files {
    listing: &'static mut [u8; 12 * 1024],
    items: [Item; MAX_ITEMS],
    count: usize,
    selected: usize,
    top: usize,
    path: Text<128>,
    message: Text<64>,
    /// Name awaiting a second D to be deleted.
    confirm: Option<usize>,
}

impl Files {
    fn name(&self, index: usize) -> &str {
        let (start, end) = self.items[index].name;
        if start == end {
            return "..";
        }
        core::str::from_utf8(&self.listing[start..end]).unwrap_or("?")
    }

    /// Full path of an item.
    fn full(&self, index: usize) -> Text<192> {
        let mut full = Text::new();
        full.push_str(self.path.as_str());
        if self.path.len() > 1 {
            full.push(b'/');
        }
        full.push_str(self.name(index));
        full
    }

    fn load(&mut self) {
        self.count = 0;
        if self.path.len() > 1 {
            self.items[0] = Item { dir: true, size: 0, name: (0, 0) };
            self.count = 1;
        }
        let length = fs::list(self.path.as_str(), &mut self.listing[..]).map_or(0, str::len);
        let mut at = 0;
        while at < length && self.count < MAX_ITEMS {
            let end = self.listing[at..length].iter().position(|&b| b == b'\n').map_or(length, |n| at + n);
            // "D 0 name" or "F 1234 name"
            let dir = self.listing[at] == b'D';
            let mut i = at + 2;
            let mut size = 0u64;
            while i < end && self.listing[i].is_ascii_digit() {
                size = size * 10 + (self.listing[i] - b'0') as u64;
                i += 1;
            }
            if i + 1 < end {
                self.items[self.count] = Item { dir, size, name: (i + 1, end) };
                self.count += 1;
            }
            at = end + 1;
        }
        self.selected = self.selected.min(self.count.saturating_sub(1));
    }

    fn enter(&mut self, name_start: Option<usize>) {
        self.selected = name_start.unwrap_or(0);
        self.top = 0;
        self.confirm = None;
        self.message.clear();
        self.load();
    }

    fn go_up(&mut self) {
        let cut = self.path.as_str().rfind('/').unwrap_or(0);
        self.path.truncate(cut.max(1));
        self.enter(None);
    }

    fn open(&mut self) {
        if self.count == 0 {
            return;
        }
        let item = self.items[self.selected];
        if item.name.0 == item.name.1 {
            self.go_up();
        } else if item.dir {
            let full = self.full(self.selected);
            self.path.clear();
            self.path.push_str(full.as_str());
            self.enter(None);
        } else {
            let full = self.full(self.selected);
            // Programs run; everything else opens in the editor.
            let started = if self.name(self.selected).ends_with(".kxp") {
                spawn(full.as_str(), "")
            } else {
                spawn("notes", full.as_str())
            };
            let mut message = Text::new();
            message.push_str(if started.is_some() { tr!("Opened " | "Otwarto ") } else { tr!("Could not open " | "Nie udało się otworzyć ") });
            message.push_str(self.name(self.selected));
            self.message = message;
        }
    }

    fn delete(&mut self) {
        if self.count == 0 || self.items[self.selected].name.0 == self.items[self.selected].name.1 {
            return;
        }
        let mut message = Text::new();
        if self.confirm == Some(self.selected) {
            let full = self.full(self.selected);
            let done = fs::remove(full.as_str());
            message.push_str(if done { tr!("Deleted." | "Usunięto.") } else { tr!("Could not delete (folder not empty?)" | "Nie udało się usunąć (folder niepusty?)") });
            self.confirm = None;
            self.load();
        } else {
            self.confirm = Some(self.selected);
            message.push_str(tr!("Press D again to delete " | "Naciśnij D jeszcze raz, by usunąć ")).push_str(self.name(self.selected));
        }
        self.message = message;
    }

    fn new_folder(&mut self) {
        self.message.clear();
        for number in 1..=20u64 {
            let mut full = Text::<192>::new();
            full.push_str(self.path.as_str());
            if self.path.len() > 1 {
                full.push(b'/');
            }
            full.push_str("folder");
            if number > 1 {
                full.push(b'-').push_num(number, 1);
            }
            if fs::mkdir(full.as_str()) {
                self.message.push_str(tr!("Folder created." | "Folder utworzony."));
                self.load();
                return;
            }
        }
        self.message.push_str(tr!("Could not create a folder." | "Nie udało się utworzyć folderu."));
    }

    fn select(&mut self, index: usize) {
        if index != self.selected {
            self.confirm = None;
            self.message.clear();
        }
        self.selected = index;
        if self.selected < self.top {
            self.top = self.selected;
        } else if self.selected >= self.top + VISIBLE {
            self.top = self.selected + 1 - VISIBLE;
        }
    }

    fn draw(&self, window: &mut Window) {
        window.fill(0, 0, W, H, BG);
        window.fill(0, 0, W, PATH_H, BAR);
        window.text(10, 5, self.path.as_str(), AMBER);

        for line in 0..VISIBLE.min(self.count.saturating_sub(self.top)) {
            let index = self.top + line;
            let item = self.items[index];
            let y = LIST_Y + line as i32 * ROW_H;
            if index == self.selected {
                window.fill(4, y, W - 8, ROW_H, SELECTED);
                window.fill(4, y, 3, ROW_H, AMBER);
            }
            let x = window.text(16, y + 2, self.name(index), if item.dir { CYAN } else { TEXT });
            if item.dir {
                window.text(x, y + 2, "/", CYAN);
            } else {
                let mut size = Text::<16>::new();
                if item.size >= 10 * 1024 * 1024 {
                    size.push_num(item.size / (1024 * 1024), 1).push_str(" MB");
                } else if item.size >= 10 * 1024 {
                    size.push_num(item.size / 1024, 1).push_str(" KB");
                } else {
                    size.push_num(item.size, 1).push_str(" B");
                }
                window.text(W - 16 - size.len() as i32 * GLYPH_W, y + 2, size.as_str(), DIM);
            }
        }
        if self.count == 0 {
            window.text(16, LIST_Y + 2, tr!("(empty)" | "(pusto)"), DIM);
        }

        let status_y = H - HINT_H - STATUS_H;
        let mut left = Text::<64>::new();
        if self.message.len() > 0 {
            left.push_str(self.message.as_str());
        } else {
            left.push_str(tr!("" | "Pozycji: ")).push_num(self.count as u64, 1).push_str(tr!(" items" | ""));
        }
        window.text(10, status_y + 3, left.as_str(), TEXT);
        if let Some(free) = fs::free_kb() {
            let mut right = Text::<32>::new();
            if free >= 10 * 1024 {
                right.push_num(free as u64 / 1024, 1).push_str(tr!(" MB free" | " MB wolne"));
            } else {
                right.push_num(free as u64, 1).push_str(tr!(" KB free" | " KB wolne"));
            }
            window.text(W - 10 - text_width(right.as_str()) as i32 * GLYPH_W, status_y + 3, right.as_str(), DIM);
        }

        window.fill(0, H - HINT_H, W, HINT_H, BAR);
        let mut x = 10;
        for (key, what) in [("Enter", tr!("Open" | "Otwórz")), ("Bksp", tr!("Up" | "W górę")), ("D", tr!("Delete" | "Usuń")), ("N", tr!("New folder" | "Nowy folder"))] {
            x = window.text(x, H - HINT_H + 3, key, AMBER) + GLYPH_W;
            x = window.text(x, H - HINT_H + 3, what, DIM) + 2 * GLYPH_W;
        }
        window.present();
    }
}

#[no_mangle]
fn main() {
    let Some(mut window) = Window::open(W, H, "Files") else {
        print(tr!("files needs the desktop.\n" | "files wymaga pulpitu.\n"));
        return;
    };
    let mut files = Files {
        listing: unsafe { &mut *(&raw mut LISTING) },
        items: [Item { dir: false, size: 0, name: (0, 0) }; MAX_ITEMS],
        count: 0,
        selected: 0,
        top: 0,
        path: Text::new(),
        message: Text::new(),
        confirm: None,
    };
    let mut given = [0u8; 96];
    let given = param(&mut given);
    files.path.push_str(if given.starts_with('/') { given } else { "/" });
    files.load();
    files.draw(&mut window);
    loop {
        match window.wait_event(1500) {
            Event::Key(key) => match key {
                KEY_UP => files.select(files.selected.saturating_sub(1)),
                KEY_DOWN => files.select((files.selected + 1).min(files.count.saturating_sub(1))),
                KEY_ENTER => files.open(),
                KEY_BACKSPACE if files.path.len() > 1 => files.go_up(),
                k if k == b'd' as u32 => files.delete(),
                k if k == b'n' as u32 => files.new_folder(),
                _ => continue,
            },
            Event::MouseDown { y, button: LEFT_BUTTON, .. } if y >= LIST_Y => {
                let index = files.top + ((y - LIST_Y) / ROW_H) as usize;
                if index >= files.count {
                    continue;
                }
                // A click on the selected row opens it.
                if index == files.selected {
                    files.open();
                } else {
                    files.select(index);
                }
            }
            // Nothing happened for a while: pick up changes made elsewhere.
            Event::None => files.load(),
            Event::Redraw => {}
            _ => continue,
        }
        files.draw(&mut window);
    }
}
