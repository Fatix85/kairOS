//! Files.
//!
//! Small files can be read and written whole; large ones piece by piece
//! with `read_at` and `write_at`. Paths are absolute and use forward
//! slashes, for example `/home/notes.txt`.

use crate::syscall;

fn call(number: u32, path: &str, pointer: u32, length: u32) -> Option<u32> {
    let request = [path.as_ptr() as u32, path.len() as u32, pointer, length];
    let result = syscall(number, request.as_ptr() as u32, 0, 0);
    (result != u32::MAX).then_some(result)
}

/// Read a file into `buffer`. Returns the file's size, which may be more
/// than fitted in the buffer.
pub fn read(path: &str, buffer: &mut [u8]) -> Option<usize> {
    call(32, path, buffer.as_mut_ptr() as u32, buffer.len() as u32).map(|size| size as usize)
}

/// Create a file or replace its contents.
pub fn write(path: &str, data: &[u8]) -> bool {
    call(33, path, data.as_ptr() as u32, data.len() as u32).is_some()
}

fn call_at(number: u32, path: &str, pointer: u32, length: usize, offset: u64) -> Option<usize> {
    let request =
        [path.as_ptr() as u32, path.len() as u32, pointer, length as u32, offset as u32, (offset >> 32) as u32];
    let result = syscall(number, request.as_ptr() as u32, 0, 0);
    (result != u32::MAX).then_some(result as usize)
}

/// Read part of a file, starting at `offset`. Returns the number of bytes
/// read; fewer than the buffer holds means the end of the file. At most
/// 1 MB is moved per call.
pub fn read_at(path: &str, offset: u64, buffer: &mut [u8]) -> Option<usize> {
    call_at(40, path, buffer.as_mut_ptr() as u32, buffer.len(), offset)
}

/// Write part of a file, starting at `offset`, creating or extending the
/// file as needed. The rest of the file stays as it is. Returns the number
/// of bytes written (at most 1 MB per call).
pub fn write_at(path: &str, offset: u64, data: &[u8]) -> Option<usize> {
    call_at(41, path, data.as_ptr() as u32, data.len(), offset)
}

/// Size of a file in bytes.
pub fn size(path: &str) -> Option<u64> {
    let mut size = 0u64;
    let result = syscall(42, path.as_ptr() as u32, path.len() as u32, &raw mut size as u32);
    (result == 0).then_some(size)
}

/// List a directory into `buffer` as text, one entry per line: "D 0 name"
/// for a directory, "F <size> name" for a file. Returns the listing.
pub fn list<'a>(path: &str, buffer: &'a mut [u8]) -> Option<&'a str> {
    let length = call(34, path, buffer.as_mut_ptr() as u32, buffer.len() as u32)? as usize;
    core::str::from_utf8(&buffer[..length.min(buffer.len())]).ok()
}

/// Delete a file or an empty directory.
pub fn remove(path: &str) -> bool {
    syscall(35, path.as_ptr() as u32, path.len() as u32, 0) == 0
}

pub fn mkdir(path: &str) -> bool {
    syscall(36, path.as_ptr() as u32, path.len() as u32, 0) == 0
}

/// Free space on the disk in kilobytes.
pub fn free_kb() -> Option<u32> {
    let free = syscall(39, 0, 0, 0);
    (free != u32::MAX).then_some(free)
}
