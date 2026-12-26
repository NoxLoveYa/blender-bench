//! What a folder holds, listed through an open handle of it: the folder that is listed is the one that was checked and
//! locked, and no second handle is in the way of a rename.

use std::ffi::{OsString, c_void};
use std::fs::File;
use std::io;
use std::os::windows::ffi::OsStringExt as _;
use std::os::windows::io::AsRawHandle as _;
use std::process;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const FILE_DIRECTORY_INFORMATION: i32 = 1;
const STATUS_PENDING: i32 = 0x103;
/// What Windows says at the end of a folder; the second of an empty root of a drive.
const NO_MORE_FILES: i32 = 0x8000_0006_u32 as i32;
const NO_SUCH_FILE: i32 = 0xC000_000F_u32 as i32;
const INFINITE: u32 = u32::MAX;
const DIRECTORY: u32 = 0x10;
const REPARSE_POINT: u32 = 0x400;
/// Where the name begins in a `FILE_DIRECTORY_INFORMATION`.
const NAME: usize = 64;
/// From 1601, as Windows counts, to 1970, in steps of 100 ns.
const TO_1970: i64 = 116_444_736_000_000_000;

#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtQueryDirectoryFile(
        file: *mut c_void,
        event: *mut c_void,
        routine: *const c_void,
        context: *const c_void,
        status: *mut [usize; 2],
        information: *mut c_void,
        size: u32,
        class: i32,
        single: u8,
        name: *const c_void,
        restart: u8,
    ) -> i32;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn WaitForSingleObject(handle: *mut c_void, milliseconds: u32) -> u32;
}

/// A file or folder, as the listing of its folder says it: nothing is opened for it.
pub struct Entry {
    pub name: OsString,
    attributes: u32,
    pub written: SystemTime,
    pub length: u64,
}

impl Entry {
    pub fn is_folder(&self) -> bool {
        self.attributes & DIRECTORY != 0
    }

    pub fn is_link(&self) -> bool {
        self.attributes & REPARSE_POINT != 0
    }
}

/// Room for one batch, aligned as Windows wants it.
pub fn buffer() -> Vec<u64> {
    vec![0; 8 << 10]
}

/// The next batch of the folder that `file` has open, none at its end, an error when it could not be listed. `event` is
/// one for this request alone.
pub fn next<'a>(
    file: &File,
    event: *mut c_void,
    buffer: &'a mut [u64],
) -> io::Result<Option<impl Iterator<Item = Entry> + 'a>> {
    let mut status = [0usize; 2];
    let size = size_of_val(buffer) as u32;
    // SAFETY: an open handle and event, and room of the size that is said, which stays until the request is over: that
    // is waited for right here.
    let mut result = unsafe {
        NtQueryDirectoryFile(
            file.as_raw_handle(),
            event,
            std::ptr::null(),
            std::ptr::null(),
            &mut status,
            buffer.as_mut_ptr().cast(),
            size,
            FILE_DIRECTORY_INFORMATION,
            0,
            std::ptr::null(),
            0,
        )
    };
    if result == STATUS_PENDING {
        // SAFETY: an open event.
        if unsafe { WaitForSingleObject(event, INFINITE) } != 0 {
            // The buffers must not be left to a request that goes on.
            process::abort();
        }
        // SAFETY: the request is over. Windows wrote its result there.
        result = unsafe { status.as_ptr().read_volatile() } as i32;
    }
    if result == NO_MORE_FILES || result == NO_SUCH_FILE {
        return Ok(None);
    }
    let length = status[1].min(size as usize);
    if result < 0 || length == 0 {
        return Err(io::Error::other("the folder could not be listed"));
    }
    // SAFETY: the bytes of the buffer, which hold `length` of them at least.
    let bytes = unsafe { std::slice::from_raw_parts(buffer.as_ptr().cast::<u8>(), length) };
    Ok(Some(entries(bytes)))
}

/// The entries of one batch, without `.` and `..`.
fn entries(batch: &[u8]) -> impl Iterator<Item = Entry> {
    let mut rest = Some(batch);
    std::iter::from_fn(move || {
        let here = rest?;
        let word = |at: usize| Some(u32::from_le_bytes(*here.get(at..)?.first_chunk()?));
        let long = |at: usize| Some(i64::from_le_bytes(*here.get(at..)?.first_chunk()?));
        let next = word(0)? as usize;
        rest = (next > 0).then(|| here.get(next..)).flatten();
        let name = here.get(NAME..NAME + word(60)? as usize)?;
        let name: Vec<u16> = name
            .as_chunks()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .collect();
        Some(Entry {
            name: OsString::from_wide(&name),
            attributes: word(56)?,
            written: time(long(24)?),
            length: long(40)?.try_into().ok()?,
        })
    })
    .filter(|entry| entry.name != "." && entry.name != "..")
}

/// The time as `fs::Metadata` gives it.
fn time(windows: i64) -> SystemTime {
    let since = windows.saturating_sub(TO_1970);
    let steps = since.unsigned_abs();
    let span = Duration::new(steps / 10_000_000, (steps % 10_000_000) as u32 * 100);
    let time = match since >= 0 {
        true => UNIX_EPOCH.checked_add(span),
        false => UNIX_EPOCH.checked_sub(span),
    };
    time.unwrap_or(UNIX_EPOCH)
}
