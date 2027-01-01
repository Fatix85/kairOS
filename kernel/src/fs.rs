//! KFS, the KairOS file system.
//!
//! The disk area is a sequence of 4 KB blocks. Everything is a tree:
//!
//!   superblock -> root directory node -> entries -> nodes -> data blocks
//!
//! A *node* block describes one file or directory: its size and a list of
//! pointers. In a small file the pointers lead straight to data blocks.
//! A larger file has a *level*: its pointers lead to index blocks, which
//! hold 512 pointers each and lead to data blocks or to further index
//! blocks. Two levels are enough for files of about 500 GB.
//!
//! Every pointer carries the CRC-32 of the block it points to, so each
//! block is checked by its parent on the way down, and silent corruption
//! is reported instead of being passed on. A zero pointer is a hole: a
//! part of the file that was never written and reads as zeros.
//!
//! Nothing is ever overwritten in place. Changing part of a file writes
//! new data blocks, new versions of the index blocks above them, a new
//! node, then new versions of every directory on the way up to the root,
//! and finally a new superblock pointing at the new root. That last write
//! is a single sector, so a change either happens completely or not at
//! all, even if the power fails halfway. Two superblock slots are written
//! in turn; the valid one with the higher generation number wins at mount
//! time.
//!
//! Which blocks are free is not stored on disk at all: it is worked out at
//! mount time by walking the tree, so it can never disagree with it.

use crate::ata::{self, Drive};
use crate::memory;
use crate::sched::Mutex;
use crate::util::Racy;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::cell::RefCell;

pub const BLOCK: usize = 4096;
const SECTORS_PER_BLOCK: u32 = (BLOCK / ata::SECTOR) as u32;

/// First disk sector of the file system area (2 MB into the disk).
pub const FS_LBA: u32 = 4096;

const SUPER_MAGIC: u32 = 0x3253_464B; // "KFS2"
const NODE_MAGIC: u32 = 0x444F_4E4B; // "KNOD"
const NODE_HEADER: usize = 32;
/// Pointers in a node block and in an index block.
const NODE_PTRS: usize = (BLOCK - NODE_HEADER - 4) / 8;
const PTRS: usize = BLOCK / 8;
const MAX_LEVEL: u32 = 2;
const ENTRY_SIZE: usize = 64;
pub const NAME_MAX: usize = 56;

/// Largest file the kernel will load into its own memory in one piece.
const WHOLE_FILE_MAX: u64 = 512 * 1024;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Error {
    NoDisk,
    NotFound,
    NotADirectory,
    IsADirectory,
    Exists,
    NotEmpty,
    NoSpace,
    NoMemory,
    TooLarge,
    BadName,
    Corrupt,
    Io,
    Frozen,
    ReadOnly,
    TooMany,
}

impl Error {
    pub fn text(self) -> &'static str {
        match self {
            Error::NoDisk => tr!("no disk with a file system" | "brak dysku z systemem plików"),
            Error::NotFound => tr!("no such file or directory" | "nie ma takiego pliku ani folderu"),
            Error::NotADirectory => tr!("not a directory" | "to nie jest folder"),
            Error::IsADirectory => tr!("is a directory" | "to jest folder"),
            Error::Exists => tr!("already exists" | "już istnieje"),
            Error::NotEmpty => tr!("directory not empty" | "folder nie jest pusty"),
            Error::NoSpace => tr!("disk full" | "dysk pełny"),
            Error::NoMemory => tr!("not enough memory" | "za mało pamięci"),
            Error::TooLarge => tr!("file too large" | "plik za duży"),
            Error::BadName => tr!("invalid name" | "niedozwolona nazwa"),
            Error::Corrupt => tr!("data on disk is damaged (checksum mismatch)" | "dane na dysku są uszkodzone (niezgodna suma kontrolna)"),
            Error::Io => tr!("disk read or write failed" | "błąd odczytu lub zapisu dysku"),
            Error::Frozen => tr!("not possible while the disk is frozen" | "niemożliwe, gdy dysk jest zamrożony"),
            Error::ReadOnly => tr!("snapshots cannot be changed" | "migawek nie można zmieniać"),
            Error::TooMany => tr!("no room for another snapshot (drop one first)" | "nie ma miejsca na kolejną migawkę (najpierw usuń którąś)"),
        }
    }
}

type Result<T> = core::result::Result<T, Error>;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    File = 1,
    Dir = 2,
}

/// What `list` reports about one directory entry.
pub struct Entry {
    pub name: String,
    pub kind: Kind,
    pub size: u64,
}

/// (block number, CRC-32 of that block). Block 0 means a hole.
type Ptr = (u32, u32);
const HOLE: Ptr = (0, 0);

struct Node {
    kind: Kind,
    size: u64,
    /// 0: pointers lead to data blocks; n: through n layers of index blocks.
    level: u32,
    ptrs: Vec<Ptr>,
}

impl Node {
    fn empty(kind: Kind) -> Node {
        Node { kind, size: 0, level: 0, ptrs: Vec::new() }
    }
}

#[derive(Clone)]
struct DirEntry {
    node: u32,
    kind: Kind,
    name: String,
}

enum Change<'a> {
    /// Create an entry or point an existing one at a new node.
    Put { kind: Kind, node: u32, must_be_new: bool },
    /// Write bytes into a file at an offset, creating the file if needed.
    WriteAt { offset: u64, data: &'a [u8] },
    Remove,
}

/// File blocks covered by one pointer at the given level.
fn span(level: u32) -> u64 {
    (PTRS as u64).pow(level)
}

// --- CRC-32 (the common reflected polynomial 0xEDB88320) ---------------------

const fn crc_table() -> [u32; 256] {
    let mut table = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut value = i as u32;
        let mut bit = 0;
        while bit < 8 {
            value = if value & 1 != 0 { (value >> 1) ^ 0xEDB8_8320 } else { value >> 1 };
            bit += 1;
        }
        table[i] = value;
        i += 1;
    }
    table
}

static CRC_TABLE: [u32; 256] = crc_table();

/// Continue a CRC-32 over more data. Start with 0.
pub fn crc32_update(crc: u32, data: &[u8]) -> u32 {
    !data.iter().fold(!crc, |crc, &byte| CRC_TABLE[((crc ^ byte as u32) & 0xFF) as usize] ^ (crc >> 8))
}

pub fn crc32(data: &[u8]) -> u32 {
    crc32_update(0, data)
}

fn get_u32(buffer: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([buffer[at], buffer[at + 1], buffer[at + 2], buffer[at + 3]])
}

fn put_u32(buffer: &mut [u8], at: usize, value: u32) {
    buffer[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

fn get_ptr(table: &[u8], index: usize) -> Ptr {
    (get_u32(table, index * 8), get_u32(table, index * 8 + 4))
}

fn put_ptr(table: &mut [u8], index: usize, ptr: Ptr) {
    put_u32(table, index * 8, ptr.0);
    put_u32(table, index * 8 + 4, ptr.1);
}

// --- one bit per block -------------------------------------------------------

/// A bitmap kept in its own page frames, outside the kernel heap, so that
/// large disks do not depend on the heap's size.
struct Bitmap {
    words: *mut u32,
    len: usize,
}

impl Bitmap {
    fn new(bits: u32) -> Option<Bitmap> {
        let len = (bits as usize).div_ceil(32).max(1);
        let frames = (len * 4).div_ceil(memory::FRAME_SIZE as usize);
        let words = memory::alloc_contiguous(frames)? as *mut u32;
        let mut map = Bitmap { words, len };
        map.clear();
        Some(map)
    }

    fn clear(&mut self) {
        unsafe { core::ptr::write_bytes(self.words, 0, self.len) };
    }

    /// Give the memory back (bitmaps live in whole frames, outside the heap).
    fn release(self) {
        let frames = (self.len * 4).div_ceil(memory::FRAME_SIZE as usize);
        for index in 0..frames {
            memory::free_frame(self.words as u32 + index as u32 * memory::FRAME_SIZE);
        }
    }

    fn word(&self, index: usize) -> u32 {
        unsafe { self.words.add(index).read() }
    }

    fn set_word(&mut self, index: usize, value: u32) {
        unsafe { self.words.add(index).write(value) };
    }

    fn get(&self, bit: u32) -> bool {
        self.word((bit / 32) as usize) & (1 << (bit % 32)) != 0
    }

    fn set(&mut self, bit: u32, value: bool) {
        let index = (bit / 32) as usize;
        let mask = 1 << (bit % 32);
        self.set_word(index, if value { self.word(index) | mask } else { self.word(index) & !mask });
    }
}

// --- snapshots ---------------------------------------------------------------

/// Where the list of snapshots sits in the superblock, and how many fit.
const SNAPSHOT_TABLE: usize = 64;
const SNAPSHOT_ENTRY: usize = 32;
pub const MAX_SNAPSHOTS: usize = 15;
const SNAPSHOT_TABLE_END: usize = SNAPSHOT_TABLE + MAX_SNAPSHOTS * SNAPSHOT_ENTRY;
/// Paths under this name show the snapshots, read-only.
pub const SNAPSHOT_DIR: &str = ".snapshots";

/// A kept earlier state of the whole file system. Costs nothing when
/// taken; afterwards it holds on to the blocks that later changes replace.
#[derive(Clone)]
pub struct Snapshot {
    pub id: u32,
    root: u32,
    pub generation: u64,
    /// When it was taken, as YYYYMMDDHHMMSS.
    pub time: u64,
    pub label: String,
}

// --- the mounted file system -------------------------------------------------

struct Fs {
    drive: Drive,
    /// Blocks in the file system.
    total: u32,
    /// Blocks the drive has room for.
    capacity: u32,
    root: u32,
    generation: u64,
    /// Superblock slot (0 or 1) holding the current state.
    slot: u32,
    /// Set = block in use.
    used: Bitmap,
    free: u32,
    /// Where the search for a free block starts.
    next: u32,
    /// Blocks the pending change replaces; released once it is committed.
    doomed: Bitmap,
    /// Range of bitmap words with doomed blocks: (first, last).
    doomed_range: Option<(usize, usize)>,
    /// Blocks no snapshot holds: only these are released when replaced.
    fresh: Bitmap,
    snapshots: Vec<Snapshot>,
    /// While frozen, changes are made but never committed to the
    /// superblock: a restart brings back the state held here.
    frozen: Option<u32>,
    /// A few recently used index blocks, so that reading a file in order
    /// does not fetch the same index block for every data block.
    cache: RefCell<Vec<(u32, Vec<u8>)>>,
}

impl Fs {
    fn read_block(&self, block: u32, buffer: &mut [u8]) -> Result<()> {
        if block >= self.total || !self.drive.read(FS_LBA + block * SECTORS_PER_BLOCK, buffer) {
            return Err(Error::Io);
        }
        Ok(())
    }

    fn write_block(&self, block: u32, buffer: &[u8]) -> Result<()> {
        self.cache.borrow_mut().retain(|(cached, _)| *cached != block);
        if block >= self.total || !self.drive.write(FS_LBA + block * SECTORS_PER_BLOCK, buffer) {
            return Err(Error::Io);
        }
        Ok(())
    }

    /// Read the block a pointer leads to and check it against the CRC the
    /// pointer carries.
    fn read_checked(&self, ptr: Ptr) -> Result<Vec<u8>> {
        let mut buffer = vec![0u8; BLOCK];
        self.read_block(ptr.0, &mut buffer)?;
        if crc32(&buffer) != ptr.1 {
            return Err(Error::Corrupt);
        }
        Ok(buffer)
    }

    /// One pointer out of an index block, through the cache.
    fn index_entry(&self, ptr: Ptr, index: usize) -> Result<Ptr> {
        let mut cache = self.cache.borrow_mut();
        let position = match cache.iter().position(|(block, _)| *block == ptr.0) {
            Some(position) => position,
            None => {
                let table = self.read_checked(ptr)?;
                if cache.len() == 4 {
                    cache.remove(0);
                }
                cache.push((ptr.0, table));
                cache.len() - 1
            }
        };
        Ok(get_ptr(&cache[position].1, index))
    }

    // --- block allocation ----------------------------------------------------

    fn mark(&mut self, block: u32, used: bool) {
        if block >= self.total || self.used.get(block) == used {
            return;
        }
        self.used.set(block, used);
        if used {
            self.free -= 1;
        } else {
            self.free += 1;
        }
    }

    fn allocate(&mut self) -> Result<u32> {
        if self.free == 0 {
            return Err(Error::NoSpace);
        }
        let mut block = self.next.max(2);
        // From the hint to the end, then from the start.
        for _ in 0..2 {
            while block < self.total {
                if block % 32 == 0 && block + 32 <= self.total && self.used.word((block / 32) as usize) == !0 {
                    block += 32;
                    continue;
                }
                if !self.used.get(block) {
                    self.mark(block, true);
                    self.fresh.set(block, true);
                    self.next = block + 1;
                    return Ok(block);
                }
                block += 1;
            }
            block = 2;
        }
        Err(Error::NoSpace)
    }

    /// Note that a block will be free once the pending change is committed.
    fn doom(&mut self, block: u32) {
        if block == 0 || block >= self.total {
            return;
        }
        self.doomed.set(block, true);
        let word = (block / 32) as usize;
        self.doomed_range = Some(match self.doomed_range {
            Some((first, last)) => (first.min(word), last.max(word)),
            None => (word, word),
        });
    }

    /// The change went through: free the blocks it replaced.
    fn release_doomed(&mut self) {
        let Some((first, last)) = self.doomed_range.take() else {
            return;
        };
        for index in first..=last {
            let doomed = self.doomed.word(index);
            if doomed != 0 {
                // Blocks a snapshot still refers to stay in use.
                let fresh = self.fresh.word(index);
                let release = doomed & fresh;
                let used = self.used.word(index);
                self.free += (used & release).count_ones();
                self.used.set_word(index, used & !release);
                self.fresh.set_word(index, fresh & !release);
                self.doomed.set_word(index, 0);
            }
        }
    }

    /// Work out which blocks are in use by walking the current tree and
    /// every snapshot. Blocks only the current tree uses are "fresh".
    fn rebuild_usage(&mut self) -> Result<()> {
        self.used.clear();
        self.doomed.clear();
        self.fresh.clear();
        self.doomed_range = None;
        self.free = self.total;
        self.next = 2;
        self.mark(0, true);
        self.mark(1, true);
        let held: Vec<u32> = self.snapshots.iter().map(|s| s.root).chain(self.frozen).collect();
        for &root in &held {
            self.claim_tree(root, true, false)?;
        }
        self.claim_tree(self.root, !held.is_empty(), true)
    }

    /// Mark a block as in use. With `shared`, a block that is already in
    /// use belongs to a tree walked earlier, and so does everything below
    /// it: the answer false says "skip this subtree". Without `shared`, a
    /// block referenced twice means damage.
    fn claim(&mut self, block: u32, shared: bool, fresh: bool) -> Result<bool> {
        if block >= self.total {
            return Err(Error::Corrupt);
        }
        if self.used.get(block) {
            return if shared { Ok(false) } else { Err(Error::Corrupt) };
        }
        self.mark(block, true);
        if fresh {
            self.fresh.set(block, true);
        }
        Ok(true)
    }

    fn claim_ptr(&mut self, ptr: Ptr, level: u32, shared: bool, fresh: bool) -> Result<()> {
        if ptr == HOLE || !self.claim(ptr.0, shared, fresh)? {
            return Ok(());
        }
        if level > 0 {
            let table = self.read_checked(ptr)?;
            for index in 0..PTRS {
                self.claim_ptr(get_ptr(&table, index), level - 1, shared, fresh)?;
            }
        }
        Ok(())
    }

    fn claim_tree(&mut self, node_block: u32, shared: bool, fresh: bool) -> Result<()> {
        if !self.claim(node_block, shared, fresh)? {
            return Ok(());
        }
        let node = self.read_node(node_block)?;
        for &ptr in &node.ptrs {
            self.claim_ptr(ptr, node.level, shared, fresh)?;
        }
        if node.kind == Kind::Dir {
            for entry in self.parse_dir(&node)? {
                self.claim_tree(entry.node, shared, fresh)?;
            }
        }
        Ok(())
    }

    fn doom_ptr(&mut self, ptr: Ptr, level: u32) -> Result<()> {
        if ptr == HOLE {
            return Ok(());
        }
        if level > 0 {
            let table = self.read_checked(ptr)?;
            for index in 0..PTRS {
                self.doom_ptr(get_ptr(&table, index), level - 1)?;
            }
        }
        self.doom(ptr.0);
        Ok(())
    }

    /// Queue a node block and everything its pointers lead to for release.
    fn doom_node(&mut self, node_block: u32, node: &Node) -> Result<()> {
        for &ptr in &node.ptrs {
            self.doom_ptr(ptr, node.level)?;
        }
        self.doom(node_block);
        Ok(())
    }

    /// The same for a whole subtree of directories and files.
    fn doom_tree(&mut self, node_block: u32) -> Result<()> {
        let node = self.read_node(node_block)?;
        if node.kind == Kind::Dir {
            for entry in self.parse_dir(&node)? {
                self.doom_tree(entry.node)?;
            }
        }
        self.doom_node(node_block, &node)
    }

    // --- nodes ---------------------------------------------------------------

    fn read_node(&self, block: u32) -> Result<Node> {
        let mut buffer = vec![0u8; BLOCK];
        self.read_block(block, &mut buffer)?;
        if get_u32(&buffer, 0) != NODE_MAGIC || get_u32(&buffer, BLOCK - 4) != crc32(&buffer[..BLOCK - 4]) {
            return Err(Error::Corrupt);
        }
        let kind = match get_u32(&buffer, 4) {
            1 => Kind::File,
            2 => Kind::Dir,
            _ => return Err(Error::Corrupt),
        };
        let size = get_u32(&buffer, 8) as u64 | (get_u32(&buffer, 12) as u64) << 32;
        let level = get_u32(&buffer, 16);
        let count = get_u32(&buffer, 20) as usize;
        if count > NODE_PTRS || level > MAX_LEVEL || size > count as u64 * span(level) * BLOCK as u64 {
            return Err(Error::Corrupt);
        }
        let ptrs = (0..count).map(|i| get_ptr(&buffer[NODE_HEADER..], i)).collect();
        Ok(Node { kind, size, level, ptrs })
    }

    /// Write a node to a fresh block. Nothing refers to it until a commit.
    fn write_node(&mut self, node: &Node) -> Result<u32> {
        let mut buffer = vec![0u8; BLOCK];
        put_u32(&mut buffer, 0, NODE_MAGIC);
        put_u32(&mut buffer, 4, node.kind as u32);
        put_u32(&mut buffer, 8, node.size as u32);
        put_u32(&mut buffer, 12, (node.size >> 32) as u32);
        put_u32(&mut buffer, 16, node.level);
        put_u32(&mut buffer, 20, node.ptrs.len() as u32);
        for (index, &ptr) in node.ptrs.iter().enumerate() {
            put_ptr(&mut buffer[NODE_HEADER..], index, ptr);
        }
        let crc = crc32(&buffer[..BLOCK - 4]);
        put_u32(&mut buffer, BLOCK - 4, crc);
        let block = self.allocate()?;
        self.write_block(block, &buffer)?;
        Ok(block)
    }

    // --- file contents -------------------------------------------------------

    /// Pointer to data block number `number` of a file, or None for a hole.
    fn data_ptr(&self, node: &Node, number: u64) -> Result<Option<Ptr>> {
        let mut level = node.level;
        let mut covers = span(level);
        let Some(&top) = node.ptrs.get((number / covers) as usize) else {
            return Ok(None);
        };
        let (mut ptr, mut rest) = (top, number % covers);
        while level > 0 {
            if ptr == HOLE {
                return Ok(None);
            }
            covers /= PTRS as u64;
            ptr = self.index_entry(ptr, (rest / covers) as usize)?;
            rest %= covers;
            level -= 1;
        }
        Ok((ptr != HOLE).then_some(ptr))
    }

    /// Copy part of a file into `out`. Returns how many bytes were there.
    fn read_at(&self, node: &Node, offset: u64, out: &mut [u8]) -> Result<usize> {
        if offset >= node.size {
            return Ok(0);
        }
        let length = (out.len() as u64).min(node.size - offset) as usize;
        let mut buffer = vec![0u8; BLOCK];
        let mut done = 0;
        while done < length {
            let position = offset + done as u64;
            let within = (position % BLOCK as u64) as usize;
            let count = (BLOCK - within).min(length - done);
            match self.data_ptr(node, position / BLOCK as u64)? {
                Some(ptr) => {
                    self.read_block(ptr.0, &mut buffer)?;
                    if crc32(&buffer) != ptr.1 {
                        return Err(Error::Corrupt);
                    }
                    out[done..done + count].copy_from_slice(&buffer[within..within + count]);
                }
                None => out[done..done + count].fill(0),
            }
            done += count;
        }
        Ok(length)
    }

    fn read_all(&self, node: &Node) -> Result<Vec<u8>> {
        if node.size > WHOLE_FILE_MAX {
            return Err(Error::TooLarge);
        }
        let mut data = vec![0u8; node.size as usize];
        self.read_at(node, 0, &mut data)?;
        Ok(data)
    }

    /// Write new versions of the blocks under `ptr` that `data` (placed at
    /// byte `offset` of the file) touches. `first` is the number of the
    /// first file block the pointer covers. Returns the new pointer.
    fn update(&mut self, ptr: Ptr, level: u32, first: u64, offset: u64, data: &[u8]) -> Result<Ptr> {
        let end = offset + data.len() as u64;
        let buffer = if level == 0 {
            // A data block: keep what the write does not cover.
            let start = first * BLOCK as u64;
            let (from, to) = (offset.max(start), end.min(start + BLOCK as u64));
            let whole = from == start && to == start + BLOCK as u64;
            let mut buffer = if ptr != HOLE && !whole { self.read_checked(ptr)? } else { vec![0u8; BLOCK] };
            buffer[(from - start) as usize..(to - start) as usize]
                .copy_from_slice(&data[(from - offset) as usize..(to - offset) as usize]);
            buffer
        } else {
            // An index block: recurse into the children the write touches.
            let mut table = if ptr != HOLE { self.read_checked(ptr)? } else { vec![0u8; BLOCK] };
            let covers = span(level - 1);
            let first_child = (offset / BLOCK as u64).saturating_sub(first) / covers;
            let last_child = (((end - 1) / BLOCK as u64 - first) / covers).min(PTRS as u64 - 1);
            for child in first_child..=last_child {
                let old = get_ptr(&table, child as usize);
                let new = self.update(old, level - 1, first + child * covers, offset, data)?;
                put_ptr(&mut table, child as usize, new);
            }
            table
        };
        self.doom(ptr.0);
        let block = self.allocate()?;
        self.write_block(block, &buffer)?;
        Ok((block, crc32(&buffer)))
    }

    /// Write `data` at `offset` into the file `node` describes, updating
    /// the node in memory.
    fn write_into(&mut self, node: &mut Node, offset: u64, data: &[u8]) -> Result<()> {
        if data.is_empty() {
            return Ok(());
        }
        let end = offset.checked_add(data.len() as u64).ok_or(Error::TooLarge)?;
        let blocks = end.div_ceil(BLOCK as u64);
        // Too big for the current shape: add a layer of index blocks, with
        // the pointers so far becoming the first index block.
        while blocks > NODE_PTRS as u64 * span(node.level) {
            if node.level == MAX_LEVEL {
                return Err(Error::TooLarge);
            }
            if !node.ptrs.is_empty() {
                let mut table = vec![0u8; BLOCK];
                for (index, &ptr) in node.ptrs.iter().enumerate() {
                    put_ptr(&mut table, index, ptr);
                }
                let block = self.allocate()?;
                self.write_block(block, &table)?;
                node.ptrs = vec![(block, crc32(&table))];
            }
            node.level += 1;
        }
        let covers = span(node.level);
        let first = (offset / BLOCK as u64 / covers) as usize;
        let last = ((end - 1) / BLOCK as u64 / covers) as usize;
        if node.ptrs.len() <= last {
            node.ptrs.resize(last + 1, HOLE);
        }
        for index in first..=last {
            node.ptrs[index] = self.update(node.ptrs[index], node.level, index as u64 * covers, offset, data)?;
        }
        node.size = node.size.max(end);
        Ok(())
    }

    /// Write data and a node describing it to fresh blocks. Returns the
    /// node's block number.
    fn store(&mut self, kind: Kind, data: &[u8]) -> Result<u32> {
        let mut node = Node::empty(kind);
        self.write_into(&mut node, 0, data)?;
        self.write_node(&node)
    }

    // --- directories ---------------------------------------------------------

    fn parse_dir(&self, node: &Node) -> Result<Vec<DirEntry>> {
        let data = self.read_all(node).map_err(|error| match error {
            Error::TooLarge => Error::Corrupt,
            other => other,
        })?;
        let mut entries = Vec::new();
        for raw in data.chunks_exact(ENTRY_SIZE) {
            let kind = match raw[4] {
                1 => Kind::File,
                2 => Kind::Dir,
                _ => return Err(Error::Corrupt),
            };
            let length = raw[5] as usize;
            let name = raw.get(8..8 + length).and_then(|b| core::str::from_utf8(b).ok()).ok_or(Error::Corrupt)?;
            entries.push(DirEntry { node: get_u32(raw, 0), kind, name: String::from(name) });
        }
        Ok(entries)
    }

    fn read_dir(&self, node_block: u32) -> Result<Vec<DirEntry>> {
        let node = self.read_node(node_block)?;
        if node.kind != Kind::Dir {
            return Err(Error::NotADirectory);
        }
        self.parse_dir(&node)
    }

    fn store_dir(&mut self, entries: &mut [DirEntry]) -> Result<u32> {
        entries.sort_by(|a, b| a.name.cmp(&b.name));
        let mut data = vec![0u8; entries.len() * ENTRY_SIZE];
        for (raw, entry) in data.chunks_exact_mut(ENTRY_SIZE).zip(entries.iter()) {
            put_u32(raw, 0, entry.node);
            raw[4] = entry.kind as u8;
            raw[5] = entry.name.len() as u8;
            raw[8..8 + entry.name.len()].copy_from_slice(entry.name.as_bytes());
        }
        self.store(Kind::Dir, &data)
    }

    /// Find the node a path leads to.
    /// The root a path starts from, and the rest of the path. Paths of the
    /// form /.snapshots/<number>/... lead into a snapshot.
    fn start_of<'a>(&self, path: &'a str) -> Result<(u32, &'a str)> {
        let trimmed = path.trim_start_matches('/');
        let Some(rest) = trimmed.strip_prefix(SNAPSHOT_DIR) else {
            return Ok((self.root, path));
        };
        let rest = rest.strip_prefix('/').ok_or(if rest.is_empty() { Error::IsADirectory } else { Error::NotFound })?;
        let (number, rest) = rest.split_once('/').unwrap_or((rest, ""));
        let id: u32 = number.parse().map_err(|_| Error::NotFound)?;
        let snapshot = self.snapshots.iter().find(|s| s.id == id).ok_or(Error::NotFound)?;
        Ok((snapshot.root, rest))
    }

    fn resolve(&self, path: &str) -> Result<(u32, Kind)> {
        let (root, path) = self.start_of(path)?;
        let mut current = (root, Kind::Dir);
        for name in path.split('/').filter(|part| !part.is_empty()) {
            if current.1 != Kind::Dir {
                return Err(Error::NotADirectory);
            }
            let entries = self.read_dir(current.0)?;
            let entry = entries.iter().find(|e| e.name == name).ok_or(Error::NotFound)?;
            current = (entry.node, entry.kind);
        }
        Ok(current)
    }

    fn file_node(&self, path: &str) -> Result<Node> {
        let (block, kind) = self.resolve(path)?;
        if kind != Kind::File {
            return Err(Error::IsADirectory);
        }
        self.read_node(block)
    }

    /// Apply a change at `path` and write new versions of every directory
    /// from there up to the root. Returns the new root.
    fn rewrite(&mut self, dir_block: u32, path: &[&str], change: &Change) -> Result<u32> {
        let old = self.read_node(dir_block)?;
        if old.kind != Kind::Dir {
            return Err(Error::NotADirectory);
        }
        let mut entries = self.parse_dir(&old)?;
        let name = path[0];
        let position = entries.iter().position(|e| e.name == name);
        let valid_name = !name.is_empty() && name.len() <= NAME_MAX && name != "." && name != "..";

        if path.len() > 1 {
            let entry = &mut entries[position.ok_or(Error::NotFound)?];
            if entry.kind != Kind::Dir {
                return Err(Error::NotADirectory);
            }
            entry.node = self.rewrite(entry.node, &path[1..], change)?;
        } else {
            match (change, position) {
                (Change::Put { must_be_new: true, .. }, Some(_)) => return Err(Error::Exists),
                (Change::Put { kind, node, .. }, Some(i)) => {
                    if entries[i].kind != *kind {
                        return Err(if *kind == Kind::File { Error::IsADirectory } else { Error::NotADirectory });
                    }
                    self.doom_tree(entries[i].node)?;
                    entries[i].node = *node;
                }
                (Change::Put { kind, node, .. }, None) => {
                    if !valid_name {
                        return Err(Error::BadName);
                    }
                    entries.push(DirEntry { node: *node, kind: *kind, name: String::from(name) });
                }
                (Change::WriteAt { offset, data }, Some(i)) => {
                    if entries[i].kind != Kind::File {
                        return Err(Error::IsADirectory);
                    }
                    // Only the blocks the write touches are replaced; the
                    // rest of the file is shared with the old version.
                    let mut node = self.read_node(entries[i].node)?;
                    self.write_into(&mut node, *offset, data)?;
                    self.doom(entries[i].node);
                    entries[i].node = self.write_node(&node)?;
                }
                (Change::WriteAt { offset, data }, None) => {
                    if !valid_name {
                        return Err(Error::BadName);
                    }
                    let mut node = Node::empty(Kind::File);
                    self.write_into(&mut node, *offset, data)?;
                    let node = self.write_node(&node)?;
                    entries.push(DirEntry { node, kind: Kind::File, name: String::from(name) });
                }
                (Change::Remove, Some(i)) => {
                    if entries[i].kind == Kind::Dir && !self.read_dir(entries[i].node)?.is_empty() {
                        return Err(Error::NotEmpty);
                    }
                    self.doom_tree(entries[i].node)?;
                    entries.remove(i);
                }
                (Change::Remove, None) => return Err(Error::NotFound),
            }
        }
        let new_block = self.store_dir(&mut entries)?;
        self.doom_node(dir_block, &old)?;
        Ok(new_block)
    }

    fn write_super(&self, slot: u32, root: u32, generation: u64, total: u32) -> Result<()> {
        let mut buffer = vec![0u8; BLOCK];
        put_u32(&mut buffer, 0, SUPER_MAGIC);
        buffer[4..12].copy_from_slice(&generation.to_le_bytes());
        put_u32(&mut buffer, 12, total);
        put_u32(&mut buffer, 16, root);
        let crc = crc32(&buffer[..60]);
        put_u32(&mut buffer, 60, crc);
        for (index, snapshot) in self.snapshots.iter().enumerate() {
            let at = SNAPSHOT_TABLE + index * SNAPSHOT_ENTRY;
            put_u32(&mut buffer, at, snapshot.root);
            put_u32(&mut buffer, at + 4, snapshot.id);
            buffer[at + 8..at + 16].copy_from_slice(&snapshot.generation.to_le_bytes());
            buffer[at + 16..at + 24].copy_from_slice(&snapshot.time.to_le_bytes());
            let label = snapshot.label.as_bytes();
            buffer[at + 24..at + 24 + label.len().min(8)].copy_from_slice(&label[..label.len().min(8)]);
        }
        let crc = crc32(&buffer[SNAPSHOT_TABLE..SNAPSHOT_TABLE_END]);
        put_u32(&mut buffer, SNAPSHOT_TABLE_END, crc);
        self.write_block(slot, &buffer)
    }

    /// Write the current state to the other superblock slot and switch to it.
    fn commit(&mut self) -> Result<()> {
        self.write_super(self.slot ^ 1, self.root, self.generation + 1, self.total)?;
        self.slot ^= 1;
        self.generation += 1;
        Ok(())
    }

    /// Make a change permanent: point the other superblock slot at the new
    /// root. Only then are the replaced blocks released.
    fn change(&mut self, path: &str, change: Change) -> Result<()> {
        let parts: Vec<&str> = path.split('/').filter(|part| !part.is_empty()).collect();
        if parts.is_empty() {
            return Err(Error::BadName);
        }
        if parts[0] == SNAPSHOT_DIR {
            return Err(Error::ReadOnly);
        }
        // Frozen: the new tree exists on disk, but no superblock points at
        // it, so a restart will not find it.
        let frozen = self.frozen.is_some();
        let result = self.rewrite(self.root, &parts, &change).and_then(|root| {
            if !frozen {
                self.write_super(self.slot ^ 1, root, self.generation + 1, self.total)?;
            }
            Ok(root)
        });
        match result {
            Ok(root) => {
                self.root = root;
                if !frozen {
                    self.slot ^= 1;
                    self.generation += 1;
                }
                self.release_doomed();
                Ok(())
            }
            Err(error) => {
                // Blocks written for the failed change are unreferenced;
                // recompute usage from the tree that is still current.
                let _ = self.rebuild_usage();
                Err(error)
            }
        }
    }
}

fn read_super(drive: &Drive, slot: u32) -> Option<(u64, u32, u32, Vec<Snapshot>)> {
    let mut buffer = vec![0u8; BLOCK];
    if !drive.read(FS_LBA + slot * SECTORS_PER_BLOCK, &mut buffer) {
        return None;
    }
    if get_u32(&buffer, 0) != SUPER_MAGIC || get_u32(&buffer, 60) != crc32(&buffer[..60]) {
        return None;
    }
    let generation = u64::from_le_bytes(buffer[4..12].try_into().ok()?);
    // The snapshot list has a checksum of its own; a disk made before
    // snapshots existed has none and therefore no snapshots.
    let mut snapshots = Vec::new();
    if get_u32(&buffer, SNAPSHOT_TABLE_END) == crc32(&buffer[SNAPSHOT_TABLE..SNAPSHOT_TABLE_END]) {
        for index in 0..MAX_SNAPSHOTS {
            let entry = &buffer[SNAPSHOT_TABLE + index * SNAPSHOT_ENTRY..][..SNAPSHOT_ENTRY];
            let root = get_u32(entry, 0);
            if root == 0 {
                continue;
            }
            let label = entry[24..32].split(|&b| b == 0).next().unwrap_or(&[]);
            snapshots.push(Snapshot {
                id: get_u32(entry, 4),
                root,
                generation: u64::from_le_bytes(entry[8..16].try_into().ok()?),
                time: u64::from_le_bytes(entry[16..24].try_into().ok()?),
                label: String::from(core::str::from_utf8(label).unwrap_or("")),
            });
        }
    }
    Some((generation, get_u32(&buffer, 12), get_u32(&buffer, 16), snapshots))
}

static FS: Racy<Option<Fs>> = Racy::new(None);
static LOCK: Mutex = Mutex::new();

fn with_fs<T>(f: impl FnOnce(&mut Fs) -> Result<T>) -> Result<T> {
    LOCK.with(|| f(FS.get().as_mut().ok_or(Error::NoDisk)?))
}

// --- public interface --------------------------------------------------------

/// Look for a disk holding a KairOS file system and mount it.
pub fn mount() -> Result<()> {
    LOCK.with(|| {
        // The image in memory (if the loader left one) comes last. Started
        // by UEFI, the system came from a stick, so sticks go first then.
        let (disks, sticks) = (ata::probe(), ata::usb_drives(FS_LBA));
        let (first, second) = if crate::boot::uefi() { (sticks, disks) } else { (disks, sticks) };
        for drive in first.into_iter().chain(second).chain(ata::memory_drive(FS_LBA)) {
            if drive.sectors <= FS_LBA {
                continue;
            }
            let slots = [read_super(&drive, 0), read_super(&drive, 1)];
            let newest = slots.into_iter().enumerate().filter_map(|(i, s)| s.map(|s| (i as u32, s))).max_by_key(|(_, s)| s.0);
            let Some((slot, (generation, total, root, snapshots))) = newest else {
                continue;
            };
            let room = (drive.sectors - FS_LBA) / SECTORS_PER_BLOCK;
            if total < 3 || total > room {
                continue;
            }
            // Bitmaps sized for the whole drive, so the file system can
            // grow later; if memory is short, for its current size only.
            let maps = |bits| Some((Bitmap::new(bits)?, Bitmap::new(bits)?, Bitmap::new(bits)?));
            let (capacity, (used, doomed, fresh)) = match maps(room) {
                Some(maps) => (room, maps),
                None => (total, maps(total).ok_or(Error::NoMemory)?),
            };
            let mut fs = Fs {
                drive,
                total,
                capacity,
                root,
                generation,
                slot,
                used,
                free: 0,
                next: 2,
                doomed,
                doomed_range: None,
                fresh,
                snapshots,
                frozen: None,
                cache: RefCell::new(Vec::new()),
            };
            fs.rebuild_usage()?;
            *FS.get() = Some(fs);
            return Ok(());
        }
        Err(Error::NoDisk)
    })
}

/// Read a whole file into kernel memory. For small files only.
pub fn read(path: &str) -> Result<Vec<u8>> {
    with_fs(|fs| {
        let node = fs.file_node(path)?;
        fs.read_all(&node)
    })
}

/// Read part of a file. Returns how many bytes were read; fewer than
/// asked for means the end of the file was reached.
pub fn read_at(path: &str, offset: u64, out: &mut [u8]) -> Result<usize> {
    with_fs(|fs| {
        let node = fs.file_node(path)?;
        fs.read_at(&node, offset, out)
    })
}

pub fn size(path: &str) -> Result<u64> {
    with_fs(|fs| Ok(fs.file_node(path)?.size))
}

/// Create a file or replace its contents.
pub fn write(path: &str, data: &[u8]) -> Result<()> {
    with_fs(|fs| {
        let node = match fs.store(Kind::File, data) {
            Ok(node) => node,
            Err(error) => {
                let _ = fs.rebuild_usage();
                return Err(error);
            }
        };
        fs.change(path, Change::Put { kind: Kind::File, node, must_be_new: false })
    })
}

/// Write bytes into a file at an offset, creating or extending the file
/// as needed. The rest of the file is left as it is.
pub fn write_at(path: &str, offset: u64, data: &[u8]) -> Result<()> {
    with_fs(|fs| fs.change(path, Change::WriteAt { offset, data }))
}

pub fn mkdir(path: &str) -> Result<()> {
    with_fs(|fs| {
        let node = fs.store(Kind::Dir, &[])?;
        fs.change(path, Change::Put { kind: Kind::Dir, node, must_be_new: true })
    })
}

/// Delete a file or an empty directory.
pub fn remove(path: &str) -> Result<()> {
    with_fs(|fs| fs.change(path, Change::Remove))
}

/// Contents of a directory, sorted by name.
pub fn list(path: &str) -> Result<Vec<Entry>> {
    with_fs(|fs| {
        // The directory of snapshots itself: one entry per snapshot.
        if path.trim_matches('/') == SNAPSHOT_DIR {
            let entry = |s: &Snapshot| Entry { name: alloc::format!("{}", s.id), kind: Kind::Dir, size: 0 };
            return Ok(fs.snapshots.iter().map(entry).collect());
        }
        let (block, kind) = fs.resolve(path)?;
        if kind != Kind::Dir {
            return Err(Error::NotADirectory);
        }
        let mut entries = Vec::new();
        for entry in fs.read_dir(block)? {
            let size = fs.read_node(entry.node)?.size;
            entries.push(Entry { name: entry.name, kind: entry.kind, size });
        }
        Ok(entries)
    })
}

pub struct Usage {
    pub total_kb: u32,
    pub free_kb: u32,
    /// What the file system could grow to on this drive.
    pub capacity_kb: u32,
    pub generation: u64,
    pub frozen: bool,
    pub snapshots: usize,
}

pub fn usage() -> Result<Usage> {
    with_fs(|fs| {
        let kb = (BLOCK / 1024) as u32;
        Ok(Usage {
            total_kb: fs.total * kb,
            free_kb: fs.free * kb,
            capacity_kb: fs.capacity * kb,
            generation: fs.generation,
            frozen: fs.frozen.is_some(),
            snapshots: fs.snapshots.len(),
        })
    })
}

/// Extend the file system over the rest of the drive. Returns how many
/// kilobytes were added.
pub fn grow() -> Result<u32> {
    with_fs(|fs| {
        if fs.frozen.is_some() {
            return Err(Error::Frozen);
        }
        let added = fs.capacity.saturating_sub(fs.total);
        if added == 0 {
            return Ok(0);
        }
        // The new superblock must go to a block inside the new size, which
        // slots 0 and 1 always are; the tree itself does not change.
        let (total, generation) = (fs.capacity, fs.generation + 1);
        fs.write_super(fs.slot ^ 1, fs.root, generation, total)?;
        fs.slot ^= 1;
        fs.generation = generation;
        fs.total = total;
        fs.free += added;
        Ok(added * (BLOCK / 1024) as u32)
    })
}

// --- snapshots, freezing, checking ---------------------------------------------

/// Keep the present state of the whole file system. Returns its number.
pub fn snapshot_create(label: &str, time: u64) -> Result<u32> {
    with_fs(|fs| {
        if fs.frozen.is_some() {
            return Err(Error::Frozen);
        }
        if fs.snapshots.len() >= MAX_SNAPSHOTS {
            return Err(Error::TooMany);
        }
        let id = fs.snapshots.iter().map(|s| s.id).max().unwrap_or(0) + 1;
        let label: String = label.chars().filter(|c| c.is_ascii_graphic()).take(8).collect();
        fs.snapshots.push(Snapshot { id, root: fs.root, generation: fs.generation, time, label });
        if let Err(error) = fs.commit() {
            fs.snapshots.pop();
            return Err(error);
        }
        // Everything that exists now belongs to the snapshot as well.
        fs.fresh.clear();
        Ok(id)
    })
}

pub fn snapshots() -> Result<Vec<Snapshot>> {
    with_fs(|fs| Ok(fs.snapshots.clone()))
}

/// Forget a snapshot and release the blocks only it was holding.
pub fn snapshot_drop(id: u32) -> Result<()> {
    with_fs(|fs| {
        if fs.frozen.is_some() {
            return Err(Error::Frozen);
        }
        let index = fs.snapshots.iter().position(|s| s.id == id).ok_or(Error::NotFound)?;
        let removed = fs.snapshots.remove(index);
        if let Err(error) = fs.commit() {
            fs.snapshots.insert(index, removed);
            return Err(error);
        }
        fs.rebuild_usage()
    })
}

/// Make a snapshot the current state again. What was current is lost
/// unless it was snapshotted first.
pub fn snapshot_restore(id: u32) -> Result<()> {
    with_fs(|fs| {
        if fs.frozen.is_some() {
            return Err(Error::Frozen);
        }
        let root = fs.snapshots.iter().find(|s| s.id == id).ok_or(Error::NotFound)?.root;
        let previous = core::mem::replace(&mut fs.root, root);
        if let Err(error) = fs.commit() {
            fs.root = previous;
            return Err(error);
        }
        fs.cache.borrow_mut().clear();
        fs.rebuild_usage()
    })
}

/// From now until `thaw` or a restart, nothing written becomes permanent.
pub fn freeze() -> Result<()> {
    with_fs(|fs| {
        if fs.frozen.is_none() {
            fs.frozen = Some(fs.root);
            // Nothing that exists now may be overwritten.
            fs.fresh.clear();
        }
        Ok(())
    })
}

/// End the freeze and keep everything written during it.
pub fn thaw() -> Result<()> {
    with_fs(|fs| {
        if fs.frozen.is_none() {
            return Ok(());
        }
        fs.commit()?;
        fs.frozen = None;
        fs.rebuild_usage()
    })
}

pub struct Scrub {
    pub files: u32,
    pub blocks: u32,
    /// Paths of files with a block that fails its checksum.
    pub damaged: Vec<String>,
}

impl Fs {
    /// Read everything `ptr` leads to; returns false if any block is bad.
    fn verify_ptr(&self, ptr: Ptr, level: u32, seen: &mut Bitmap, report: &mut Scrub) -> bool {
        if ptr == HOLE || ptr.0 >= self.total || seen.get(ptr.0) {
            return ptr.0 < self.total;
        }
        seen.set(ptr.0, true);
        report.blocks += 1;
        let Ok(table) = self.read_checked(ptr) else {
            return false;
        };
        let mut good = true;
        if level > 0 {
            for index in 0..PTRS {
                good &= self.verify_ptr(get_ptr(&table, index), level - 1, seen, report);
            }
        }
        good
    }

    fn verify_tree(&self, node_block: u32, path: &str, seen: &mut Bitmap, report: &mut Scrub) {
        if node_block >= self.total || seen.get(node_block) {
            return; // checked already, as part of another snapshot
        }
        seen.set(node_block, true);
        report.blocks += 1;
        let Ok(node) = self.read_node(node_block) else {
            report.damaged.push(String::from(path));
            return;
        };
        let mut good = true;
        for &ptr in &node.ptrs {
            good &= self.verify_ptr(ptr, node.level, seen, report);
        }
        if node.kind == Kind::File {
            report.files += 1;
        }
        if !good {
            report.damaged.push(String::from(path));
            return;
        }
        if node.kind == Kind::Dir {
            if let Ok(entries) = self.parse_dir(&node) {
                for entry in entries {
                    let child = alloc::format!("{}/{}", path.trim_end_matches('/'), entry.name);
                    self.verify_tree(entry.node, &child, seen, report);
                }
            }
        }
    }
}

/// Read every block of every file, in the current state and in all
/// snapshots, and compare it with its recorded checksum.
pub fn scrub() -> Result<Scrub> {
    with_fs(|fs| {
        let mut seen = Bitmap::new(fs.total).ok_or(Error::NoMemory)?;
        let mut report = Scrub { files: 0, blocks: 0, damaged: Vec::new() };
        fs.verify_tree(fs.root, "/", &mut seen, &mut report);
        for snapshot in &fs.snapshots {
            let path = alloc::format!("/{}/{}", SNAPSHOT_DIR, snapshot.id);
            fs.verify_tree(snapshot.root, &path, &mut seen, &mut report);
        }
        seen.release();
        Ok(report)
    })
}

/// Is the mounted file system an image in memory rather than a disk?
/// A stick was plugged in. If the one with the files had been pulled out,
/// or there were no files at all, look for them again.
pub fn on_new_storage() {
    let waiting = LOCK.with(|| FS.get().as_ref().is_none_or(|fs| fs.drive.gone()));
    if waiting {
        let _ = mount();
    }
}

/// Where the files are, in a few words.
pub fn place() -> &'static str {
    match FS.get() {
        Some(fs) if fs.drive.gone() => tr!("on a USB stick that has been pulled out" | "na pendrivie, który został wyjęty"),
        Some(fs) if fs.drive.on_usb() => tr!("on a USB stick" | "na pendrivie"),
        Some(fs) if fs.drive.in_memory() => tr!("in memory only: changes are lost at power-off" | "tylko w pamięci: zmiany znikną po wyłączeniu"),
        Some(_) => tr!("on the hard disk" | "na dysku twardym"),
        None => tr!("nowhere" | "nigdzie"),
    }
}

pub fn in_memory() -> bool {
    FS.get().as_ref().is_some_and(|fs| fs.drive.in_memory())
}
