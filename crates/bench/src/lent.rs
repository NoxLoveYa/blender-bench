//! A file or folder of a build at work, open to be read and given back when the build needs it. A handle that only
//! shares all still stops Blender from saving over the file without a backup, and the folders above it from being
//! renamed. So it is opened with an opportunistic lock: Windows says when such a thing is about to happen, and holds
//! whoever does it until the handle is closed. All is done with one handle, opened as one that will be locked
//! (`FILE_OPEN_REQUIRING_OPLOCK`), so that nobody is refused before the lock is there and what is locked is what is
//! read. `CreateFileW` has a flag of that name, which it does not pass on: hence `NtCreateFile`. It also opens a name
//! from the handle of a folder and follows no link on the way, nor at its end (`OBJ_DONT_REPARSE`, of Windows 10).

use std::ffi::c_void;
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::windows::ffi::OsStrExt as _;
use std::os::windows::fs::OpenOptionsExt as _;
use std::os::windows::io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle};
use std::path::{Component, Path, Prefix};
use std::process;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::listing::{self, Entry};

/// Of one read at most: no longer than that takes does anyone wait for a file, or a stop for a copy.
const PIECE: usize = 1 << 20;
/// Lets a folder be opened too.
const BACKUP_SEMANTICS: u32 = 0x0200_0000;
const FSCTL_REQUEST_OPLOCK: u32 = 0x0009_0240;
/// What a lock caches, of which `WRITE` is not asked for here.
const READ_AND_HANDLE: u32 = 1 | 2;
/// `FILE_GENERIC_READ`
const READ_ACCESS: u32 = 0x0012_0089;
const SHARE_ALL: u32 = 7;
const FILE_OPEN: u32 = 1;
const FOR_BACKUP_INTENT: u32 = 0x4000;
const REQUIRING_OPLOCK: u32 = 0x0001_0000;
const ANY_CASE: u32 = 0x40;
const DONT_REPARSE: u32 = 0x1000;
const READ_ATTRIBUTES: u32 = 0x80;
const DRIVE_REMOTE: u32 = 4;
const ERROR_INVALID_FUNCTION: i32 = 1;
const ERROR_HANDLE_EOF: i32 = 38;
const ERROR_NOT_SUPPORTED: i32 = 50;
const ERROR_INVALID_PARAMETER: i32 = 87;
const ERROR_OPLOCK_NOT_GRANTED: i32 = 300;
const ERROR_IO_PENDING: i32 = 997;
const STATUS_PENDING: usize = 0x103;
const WAIT_TIMEOUT: u32 = 0x102;
const INFINITE: u32 = u32::MAX;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateEventW(
        security: *const c_void,
        manual: i32,
        set: i32,
        name: *const u16,
    ) -> *mut c_void;
    fn WaitForSingleObject(handle: *mut c_void, milliseconds: u32) -> u32;
    fn DeviceIoControl(
        file: *mut c_void,
        code: u32,
        input: *const c_void,
        input_size: u32,
        output: *mut c_void,
        output_size: u32,
        returned: *mut u32,
        overlapped: *mut Overlapped,
    ) -> i32;
    fn ReadFile(
        file: *mut c_void,
        into: *mut u8,
        room: u32,
        length: *mut u32,
        overlapped: *mut Overlapped,
    ) -> i32;
    fn GetOverlappedResult(
        file: *mut c_void,
        overlapped: *mut Overlapped,
        length: *mut u32,
        wait: i32,
    ) -> i32;
    fn GetDriveTypeW(root: *const u16) -> u32;
}

#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtCreateFile(
        file: *mut *mut c_void,
        access: u32,
        object: *const Object,
        status: *mut [usize; 2],
        size: *const i64,
        attributes: u32,
        share: u32,
        disposition: u32,
        options: u32,
        extended: *const c_void,
        extended_size: u32,
    ) -> i32;
    fn RtlNtStatusToDosError(status: i32) -> u32;
}

/// `UNICODE_STRING`
#[repr(C)]
struct Name {
    length: u16,
    room: u16,
    text: *const u16,
}

/// `OBJECT_ATTRIBUTES`
#[repr(C)]
struct Object {
    length: u32,
    root: *mut c_void,
    name: *const Name,
    attributes: u32,
    security: *const c_void,
    quality: *const c_void,
}

/// Reads and listings end once the build needs it.
pub struct Lent {
    // Dropped in this order: closing the handle ends the request of the lock, which `Lock` then waits for.
    file: File,
    lock: Option<Lock>,
    /// Set when a read or a listing is done.
    done: Event,
    /// Where the next read begins.
    at: u64,
}

impl Lent {
    /// What has the names `below` in the folder `above`, shared for all. No link is followed below `above`. None if one
    /// is there, or while someone is at work on it in a way that no lock is granted for. On a drive that grants none,
    /// as a share, it is read without one.
    pub fn open(above: &Path, below: &Path) -> Option<Self> {
        let done = Event::new().ok()?;
        let (file, lock) = match locked(above, below) {
            Ok((file, lock)) => (file, Some(lock)),
            Err(e) if has_no_locks(&e, above) => (open_below(above, below, 0).ok()?, None),
            Err(_) => return None,
        };
        Some(Self {
            file,
            lock,
            done,
            at: 0,
        })
    }

    /// The open handle, to ask about it. It is read with `read` and `list` only.
    pub fn handle(&self) -> &File {
        &self.file
    }

    fn is_needed(&self) -> bool {
        self.lock.as_ref().is_some_and(Lock::is_broken)
    }

    /// What the folder holds, `most` entries at most, and whether that is all of them or that many. It is cut short
    /// once the build needs the folder, which it also does when something in it changes; one batch is taken first.
    pub fn list(&mut self, most: usize) -> (Vec<Entry>, bool) {
        let mut found = Vec::new();
        let mut buffer = listing::buffer();
        while found.len() < most {
            let event = self.done.0.as_raw_handle();
            let batch = match listing::next(&self.file, event, &mut buffer) {
                Ok(Some(batch)) => batch,
                Ok(None) => break,
                Err(_) => return (found, false),
            };
            found.extend(batch.take(most - found.len()));
            if found.len() < most && self.is_needed() {
                return (found, false);
            }
        }
        (found, true)
    }
}

impl Read for Lent {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        if self.is_needed() {
            return Err(io::Error::other("the build needs the file"));
        }
        let room = into.len().min(PIECE) as u32;
        let handle = self.file.as_raw_handle();
        let mut overlapped = Overlapped::new(&self.done, self.at);
        let overlapped = &raw mut overlapped;
        let mut length = 0;
        // SAFETY: an open handle and room of the size that is said. The buffers stay until the read is over, which is
        // waited for right here.
        let started = unsafe {
            ReadFile(
                handle,
                into.as_mut_ptr(),
                room,
                std::ptr::null_mut(),
                overlapped,
            )
        };
        if started == 0 {
            let error = io::Error::last_os_error();
            match error.raw_os_error() {
                Some(ERROR_IO_PENDING) => {}
                Some(ERROR_HANDLE_EOF) => return Ok(0),
                _ => return Err(error),
            }
        }
        // SAFETY: the handle and the request of just now.
        if unsafe { GetOverlappedResult(handle, overlapped, &mut length, 1) } == 0 {
            let error = io::Error::last_os_error();
            // SAFETY: it is still there, and Windows may write it.
            if unsafe { (&raw const (*overlapped).internal).read_volatile() } == STATUS_PENDING {
                // The buffers must not be left to a read that goes on.
                process::abort();
            }
            return match error.raw_os_error() {
                Some(ERROR_HANDLE_EOF) => Ok(0),
                _ => Err(error),
            };
        }
        self.at += u64::from(length);
        Ok(length as usize)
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

fn locked(above: &Path, below: &Path) -> io::Result<(File, Lock)> {
    let file = open_below(above, below, REQUIRING_OPLOCK)?;
    // Nothing else is done with it first. Without the lock it is closed at once, as others would wait for it.
    let lock = Lock::new(&file, READ_AND_HANDLE)?;
    Ok((file, lock))
}

/// Shared for all and overlapped, with these further options.
fn open_below(above: &Path, below: &Path, options: u32) -> io::Result<File> {
    let path = nt_name(below).ok_or(io::ErrorKind::InvalidInput)?;
    // Nothing is asked of it, so that it is in nobody's way.
    let folder = File::options()
        .access_mode(READ_ATTRIBUTES)
        .custom_flags(BACKUP_SEMANTICS)
        .open(above)?;
    let length = u16::try_from(2 * path.len()).map_err(io::Error::other)?;
    let name = Name {
        length,
        room: length,
        text: path.as_ptr(),
    };
    let object = Object {
        length: size_of::<Object>() as u32,
        root: folder.as_raw_handle(),
        name: &name,
        attributes: ANY_CASE | DONT_REPARSE,
        security: std::ptr::null(),
        quality: std::ptr::null(),
    };
    let (mut handle, mut status) = (std::ptr::null_mut(), [0; 2]);
    // SAFETY: the structures have the layouts of those of Windows, and they, the name and the folder outlive the call,
    // which is over when it returns.
    let result = unsafe {
        NtCreateFile(
            &mut handle,
            READ_ACCESS,
            &object,
            &mut status,
            std::ptr::null(),
            0,
            SHARE_ALL,
            FILE_OPEN,
            FOR_BACKUP_INTENT | options,
            std::ptr::null(),
            0,
        )
    };
    if result < 0 {
        // SAFETY: it takes any status.
        let error = unsafe { RtlNtStatusToDosError(result) };
        return Err(io::Error::from_raw_os_error(error as i32));
    }
    // SAFETY: a new handle that nothing else owns.
    Ok(unsafe { File::from_raw_handle(handle) })
}

/// The names of `below` as `NtCreateFile` wants them; none if it is more than names that lead down, or names a stream
/// of a file.
fn nt_name(below: &Path) -> Option<Vec<u16>> {
    let mut names = Vec::new();
    for part in below.components() {
        let Component::Normal(part) = part else {
            return None;
        };
        if !names.is_empty() {
            names.push(u16::from(b'\\'));
        }
        names.extend(part.encode_wide());
    }
    (!names.is_empty() && !names.contains(&u16::from(b':'))).then_some(names)
}

/// Whether the lock failed because the drive grants none, not because someone is at work on the file.
fn has_no_locks(error: &io::Error, path: &Path) -> bool {
    match error.raw_os_error() {
        Some(ERROR_INVALID_FUNCTION | ERROR_NOT_SUPPORTED | ERROR_INVALID_PARAMETER) => true,
        // A share says this of all it has. A local drive says it of what someone writes through a mapping or has
        // locked bytes of.
        Some(ERROR_OPLOCK_NOT_GRANTED) => is_on_a_share(path),
        _ => false,
    }
}

fn is_on_a_share(path: &Path) -> bool {
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return false;
    };
    match prefix.kind() {
        Prefix::UNC(..) | Prefix::VerbatimUNC(..) => true,
        Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => {
            let root = [u16::from(letter), u16::from(b':'), u16::from(b'\\'), 0];
            // SAFETY: it ends with a 0.
            unsafe { GetDriveTypeW(root.as_ptr()) == DRIVE_REMOTE }
        }
        _ => false,
    }
}

/// Set by Windows when what was asked with it is done.
struct Event(OwnedHandle);

impl Event {
    fn new() -> io::Result<Self> {
        // SAFETY: no attributes and no name. It is set and reset by the requests alone.
        let event = unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) };
        if event.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: a new handle that nothing else owns.
        Ok(Self(unsafe { OwnedHandle::from_raw_handle(event) }))
    }

    fn wait(&self, milliseconds: u32) -> u32 {
        // SAFETY: an open event.
        unsafe { WaitForSingleObject(self.0.as_raw_handle(), milliseconds) }
    }
}

/// `OVERLAPPED`
#[repr(C)]
struct Overlapped {
    internal: usize,
    internal_high: usize,
    offset: [u32; 2],
    event: *mut c_void,
}

impl Overlapped {
    fn new(event: &Event, at: u64) -> Self {
        Self {
            internal: 0,
            internal_high: 0,
            offset: [at as u32, (at >> 32) as u32],
            event: event.0.as_raw_handle(),
        }
    }
}

/// An oplock on the handle of a `Lent`.
struct Lock {
    /// Windows writes into it until the request is over, which `drop` waits for.
    request: *mut Request,
    /// Set when the lock breaks.
    broken: Event,
}

#[repr(C)]
struct Request {
    overlapped: Overlapped,
    /// `REQUEST_OPLOCK_INPUT_BUFFER`: version 1 and its length of 12, what is cached, and that it asks.
    asked: [u32; 3],
    /// `REQUEST_OPLOCK_OUTPUT_BUFFER`
    answer: [u32; 6],
}

impl Lock {
    fn new(file: &File, caches: u32) -> io::Result<Self> {
        let broken = Event::new()?;
        let request = Box::into_raw(Box::new(Request {
            overlapped: Overlapped::new(&broken, 0),
            asked: [1 | 12 << 16, caches, 1],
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
                &raw mut (*request).overlapped,
            )
        };
        let error = io::Error::last_os_error();
        // It is granted when the request stays pending: its end says that the lock broke.
        if done == 0 && error.raw_os_error() == Some(ERROR_IO_PENDING) {
            return Ok(Self { request, broken });
        }
        // SAFETY: nothing is pending, so nothing else has it.
        drop(unsafe { Box::from_raw(request) });
        Err(error)
    }

    fn is_broken(&self) -> bool {
        self.broken.wait(0) != WAIT_TIMEOUT
    }
}

impl Drop for Lock {
    /// The handle is closed by now, which ends the request.
    fn drop(&mut self) {
        // One that cannot be waited for is left to Windows, with its buffers.
        if self.broken.wait(INFINITE) == 0 {
            // SAFETY: the request is over, so Windows is done with it.
            drop(unsafe { Box::from_raw(self.request) });
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;
    use std::thread::{self, JoinHandle};
    use std::time::{Duration, Instant};

    use super::*;

    unsafe extern "system" {
        fn MoveFileExW(from: *const u16, to: *const u16, flags: u32) -> i32;
    }

    /// As Blender and `os.replace` do it. `fs::rename` would go on to another way that they do not have.
    fn move_over(from: &Path, to: &Path) -> io::Result<()> {
        let wide =
            |path: &Path| -> Vec<u16> { path.as_os_str().encode_wide().chain([0]).collect() };
        const REPLACE_EXISTING: u32 = 1;
        // SAFETY: both end with a 0.
        match unsafe { MoveFileExW(wide(from).as_ptr(), wide(to).as_ptr(), REPLACE_EXISTING) } {
            0 => Err(io::Error::last_os_error()),
            _ => Ok(()),
        }
    }

    /// `work/out/textures/model.blend`, of a few pieces, and `new.blend` beside `work`.
    fn scratch(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("bench-lent-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(folder.join("work/out/textures")).unwrap();
        fs::write(folder.join(FILE), vec![1; 3 * PIECE]).unwrap();
        fs::write(folder.join("new.blend"), b"new").unwrap();
        folder
    }

    const FILE: &str = "work/out/textures/model.blend";

    /// Does `act`, which needs what `lent` holds: it must wait for that, not fail, and `lent` must be told.
    fn waits_for(lent: Lent, act: impl FnOnce() -> io::Result<()> + Send + 'static) {
        let waiting: JoinHandle<io::Result<()>> = thread::spawn(act);
        let end = Instant::now() + Duration::from_secs(30);
        while !lent.is_needed() {
            assert!(!waiting.is_finished(), "{:?}", waiting.join().unwrap());
            assert!(Instant::now() < end, "the lock did not break");
            thread::yield_now();
        }
        assert!(!waiting.is_finished(), "it did not wait");
        drop(lent);
        waiting.join().unwrap().unwrap();
    }

    fn lend(folder: &Path, below: &str) -> Lent {
        let lent = Lent::open(folder, Path::new(below)).unwrap();
        assert!(lent.lock.is_some(), "no lock was granted on NTFS");
        lent
    }

    #[test]
    fn a_save_over_the_file_waits_until_it_is_given_back() {
        let folder = scratch("save");
        let (file, new) = (folder.join(FILE), folder.join("new.blend"));
        // What the lock is for: shared for all is not enough.
        let plain = File::open(&file).unwrap();
        assert!(move_over(&new, &file).is_err());
        drop(plain);
        let mut lent = lend(&folder, FILE);
        let mut piece = vec![0; 2 * PIECE];
        assert_eq!(lent.read(&mut piece).unwrap(), PIECE);
        let (from, to) = (new.clone(), file.clone());
        let saving = thread::spawn(move || move_over(&from, &to));
        let end = Instant::now() + Duration::from_secs(30);
        while !lent.is_needed() {
            assert!(Instant::now() < end, "the lock did not break");
            thread::yield_now();
        }
        assert!(lent.read(&mut piece).is_err());
        assert!(!saving.is_finished(), "it did not wait");
        drop(lent);
        saving.join().unwrap().unwrap();
        assert_eq!(fs::read(&file).unwrap(), b"new");
        fs::remove_dir_all(&folder).unwrap();
    }

    /// Only then does Windows hold others off until the lock is there. What tells: such an open fails where it would
    /// break another's lock, while any other breaks it and waits.
    #[test]
    fn it_is_opened_as_one_that_will_be_locked() {
        const WRITE: u32 = 4;
        let folder = scratch("to-lock");
        let other = open_below(&folder, Path::new(FILE), REQUIRING_OPLOCK).unwrap();
        let lock = Lock::new(&other, READ_AND_HANDLE | WRITE).unwrap();
        let theirs = folder.clone();
        let opening = thread::spawn(move || Lent::open(&theirs, Path::new(FILE)).is_none());
        let end = Instant::now() + Duration::from_secs(30);
        while !opening.is_finished() {
            assert!(!lock.is_broken(), "it was opened as any other");
            assert!(Instant::now() < end);
            thread::yield_now();
        }
        assert!(opening.join().unwrap());
        assert!(!lock.is_broken());
        drop(other);
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_file_that_another_has_locked_bytes_of_is_left_alone() {
        let folder = scratch("locked-bytes");
        let file = folder.join(FILE);
        let writer = File::options().write(true).read(true).open(&file).unwrap();
        writer.lock().unwrap();
        assert!(Lent::open(&folder, Path::new(FILE)).is_none());
        drop(writer);
        assert!(Lent::open(&folder, Path::new(FILE)).is_some());
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_folder_above_a_file_that_is_read_can_be_renamed() {
        let folder = scratch("above-file");
        for above in ["work/out/textures", "work/out", "work"] {
            let (from, to) = (folder.join(above), folder.join("renamed"));
            let plain = File::open(folder.join(FILE)).unwrap();
            assert!(fs::rename(&from, &to).is_err(), "{above}");
            drop(plain);
            let lent = lend(&folder, FILE);
            let (a, b) = (from.clone(), to.clone());
            waits_for(lent, move || fs::rename(a, b));
            fs::rename(&to, &from).unwrap();
        }
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_folder_that_is_listed_is_let_go_for_a_rename() {
        let folder = scratch("above-folder");
        const LISTED: &str = "work/out/textures";
        let listed = folder.join(LISTED);
        // More than one batch of a listing.
        for number in 0..1500 {
            fs::write(listed.join(format!("{number:0>40}.png")), b"").unwrap();
        }
        let (all, whole) = lend(&folder, LISTED).list(usize::MAX);
        assert!(whole && all.len() == 1501);
        // A listing that fails, as that of a file does, is not a whole one.
        let (none, whole) = lend(&folder, FILE).list(usize::MAX);
        assert!(!whole && none.is_empty());
        for above in ["work/out/textures", "work/out", "work"] {
            let (from, to) = (folder.join(above), folder.join("renamed"));
            let mut lent = lend(&folder, LISTED);
            let (a, b) = (from.clone(), to.clone());
            let renaming = thread::spawn(move || fs::rename(a, b));
            let end = Instant::now() + Duration::from_secs(30);
            while !lent.is_needed() {
                assert!(Instant::now() < end, "the lock did not break: {above}");
                thread::yield_now();
            }
            // Cut short, after what one batch holds: something shows of a folder that never settles.
            let (found, whole) = lent.list(usize::MAX);
            assert!(!whole && !found.is_empty() && found.len() < 1501, "{above}");
            assert!(!renaming.is_finished(), "it did not wait: {above}");
            drop(lent);
            renaming.join().unwrap().unwrap();
            fs::rename(&to, &from).unwrap();
        }
        fs::remove_dir_all(&folder).unwrap();
    }
}
