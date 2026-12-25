//! A file or folder of a build at work, open to be read and given back when the build needs it. A handle that only
//! shares all still stops Blender from saving over the file without a backup, and the folders above it from being
//! renamed. So Windows is asked for an opportunistic lock: it says when such a thing is about to happen, and holds
//! whoever does it until the lock is closed.

use std::ffi::c_void;
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::windows::fs::OpenOptionsExt as _;
use std::os::windows::io::AsRawHandle as _;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

/// Of one read at most: no longer than that takes does anyone wait for a file, or a stop for a copy.
const PIECE: usize = 1 << 20;
/// Lets a folder be opened too.
const BACKUP_SEMANTICS: u32 = 0x0200_0000;
const OVERLAPPED: u32 = 0x4000_0000;
const FSCTL_REQUEST_OPLOCK: u32 = 0x0009_0240;
const ERROR_IO_PENDING: i32 = 997;
const STATUS_PENDING: usize = 0x103;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn DeviceIoControl(
        file: *mut c_void,
        code: u32,
        input: *const c_void,
        input_size: u32,
        output: *mut c_void,
        output_size: u32,
        returned: *mut u32,
        overlapped: *mut c_void,
    ) -> i32;
    fn CancelIoEx(file: *mut c_void, overlapped: *mut c_void) -> i32;
    fn GetOverlappedResult(
        file: *mut c_void,
        overlapped: *mut c_void,
        length: *mut u32,
        wait: i32,
    ) -> i32;
}

/// Reads fail once the build needs it.
pub struct Lent {
    /// Before the lock: it must be closed when the one who waits goes on.
    pub file: File,
    lock: Option<Lock>,
}

impl Lent {
    /// Shared for all. Where no lock is granted, as on a drive without them, it is read without one.
    pub fn open(path: &Path) -> Option<Self> {
        let lock = Lock::new(path);
        let file = File::options()
            .read(true)
            .custom_flags(BACKUP_SEMANTICS)
            .open(path)
            .ok()?;
        Some(Self { file, lock })
    }
}

impl Read for Lent {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        if self.lock.as_ref().is_some_and(Lock::is_broken) {
            return Err(io::Error::other("the build needs the file"));
        }
        let most = into.len().min(PIECE);
        self.file.read(&mut into[..most])
    }
}

/// Copies `from` in pieces and looks at `stop` between them. Gives the bytes copied, none if not all were.
pub fn copy_until(stop: &AtomicBool, from: &mut impl Read, to: &mut impl Write) -> Option<u64> {
    let mut piece = vec![0; PIECE];
    let mut copied = 0;
    while !stop.load(Ordering::SeqCst) {
        let read = from.read(&mut piece).ok()?;
        if read == 0 {
            return Some(copied);
        }
        to.write_all(&piece[..read]).ok()?;
        copied += read as u64;
    }
    None
}

/// An oplock of level "read and handle". It has a handle of its own, as that one must be an overlapped one.
struct Lock {
    file: File,
    /// Windows writes into it until the request is over, which `drop` waits for.
    request: *mut Request,
}

#[repr(C)]
struct Request {
    /// `OVERLAPPED`, whose first word says whether the request is pending.
    overlapped: [usize; 4],
    /// `REQUEST_OPLOCK_INPUT_BUFFER`: version 1 and its length of 12, read and handle caching, and that it asks.
    asked: [u32; 3],
    /// `REQUEST_OPLOCK_OUTPUT_BUFFER`
    answer: [u32; 6],
}

impl Lock {
    fn new(path: &Path) -> Option<Self> {
        let file = File::options()
            .read(true)
            .custom_flags(BACKUP_SEMANTICS | OVERLAPPED)
            .open(path)
            .ok()?;
        let request = Box::into_raw(Box::new(Request {
            overlapped: [0; 4],
            asked: [1 | 12 << 16, 1 | 2, 1],
            answer: [0; 6],
        }));
        // SAFETY: an open overlapped handle, and buffers of the layouts and sizes said, which live until the request
        // is over.
        let done = unsafe {
            DeviceIoControl(
                file.as_raw_handle(),
                FSCTL_REQUEST_OPLOCK,
                (&raw const (*request).asked).cast(),
                size_of::<[u32; 3]>() as u32,
                (&raw mut (*request).answer).cast(),
                size_of::<[u32; 6]>() as u32,
                std::ptr::null_mut(),
                request.cast(),
            )
        };
        // It is granted when the request stays pending: its end says that the lock broke.
        if done == 0 && io::Error::last_os_error().raw_os_error() == Some(ERROR_IO_PENDING) {
            return Some(Self { file, request });
        }
        // SAFETY: nothing is pending, so nothing else has it.
        drop(unsafe { Box::from_raw(request) });
        None
    }

    fn is_broken(&self) -> bool {
        // SAFETY: it lives as long as `self`. Windows writes it at any time.
        let status = unsafe { (&raw const (*self.request).overlapped[0]).read_volatile() };
        status != STATUS_PENDING
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        let (handle, mut length) = (self.file.as_raw_handle(), 0);
        // SAFETY: the open handle and its one request. The wait returns once Windows is done with the buffers.
        unsafe {
            CancelIoEx(handle, self.request.cast());
            GetOverlappedResult(handle, self.request.cast(), &mut length, 1);
            drop(Box::from_raw(self.request));
        }
    }
}
