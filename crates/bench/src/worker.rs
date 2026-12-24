//! The background process of a benchmark. `Store::start` starts the same exe again as that process, which holds
//! the experiment's lock while it works; `Store::stop` asks it to end with a file in the experiment.

use std::env;
use std::ffi::{OsString, c_void};
use std::fs::{self, File, TryLockError};
use std::os::windows::io::AsRawHandle;
use std::path::Path;
use std::process;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::files::{at, write_text};
use crate::runner::{self, Start};
use crate::store::check_id;
use crate::{Result, Store, detach};

/// The first argument of a worker, then the root, the experiment and the name of its note.
const ARGUMENT: &str = "--bench-worker";
/// In its place for `Start::Review`.
const FOR_REVIEW: &str = "--bench-reviewer";
/// Held by a runner while it works.
pub const LOCK: &str = "lock";
/// Held by a worker until its process is gone.
const ALIVE: &str = "alive";
/// There: the runner stops. The next start removes it.
pub const STOP: &str = "stop";
/// What a worker writes to `stderr`.
const LOG: &str = "worker.log";

/// Whether another holds the lock of this file. A shared lock, so that two who look do not see each other.
fn held(path: &Path) -> bool {
    File::open(path)
        .is_ok_and(|file| matches!(file.try_lock_shared(), Err(TryLockError::WouldBlock)))
}

pub fn is_running(store: &Store, id: &str) -> bool {
    check_id(id).is_ok() && held(&store.experiment_dir(id).join(LOCK))
}

pub fn start(store: &Store, id: &str, why: Start) -> Result<()> {
    // Says what is wrong with an experiment that is not there or damaged.
    store.experiment(id)?;
    if is_running(store, id) {
        return Ok(());
    }
    let folder = store.experiment_dir(id);
    let exe = env::current_exe().map_err(|e| format!("where is this program: {e}"))?;
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let token = format!("start-{}-{nanos}", process::id());
    let root = store.root().to_string_lossy();
    let argument = match why {
        Start::Continue => ARGUMENT,
        Start::Review => FOR_REVIEW,
    };
    let pid = detach::launch(&exe, &[argument, &root, id, &token], &[])?;

    // The worker answers with this note: empty when it has the benchmark, else why not.
    let note = folder.join(&token);
    let end = Instant::now() + Duration::from_secs(60);
    loop {
        let gone = !alive(pid);
        if let Ok(answer) = fs::read_to_string(&note) {
            let _ = fs::remove_file(&note);
            return if answer.is_empty() {
                Ok(())
            } else {
                Err(answer)
            };
        }
        if gone {
            let log = fs::read_to_string(folder.join(LOG)).unwrap_or_default();
            return Err(format!(
                "the background process ended at once. {}",
                log.trim()
            ));
        }
        if Instant::now() >= end {
            return Err(format!(
                "the background process {pid} did not answer within 60 seconds"
            ));
        }
        thread::sleep(Duration::from_millis(50));
    }
}

pub fn stop(store: &Store, id: &str) -> Result<()> {
    store.experiment(id)?;
    let folder = store.experiment_dir(id);
    let stop = folder.join(STOP);
    let end = Instant::now() + Duration::from_secs(120);
    loop {
        let running = held(&folder.join(LOCK));
        if !running && !held(&folder.join(ALIVE)) {
            return Ok(());
        }
        // Again when a start at the same moment took it away.
        if running && !stop.exists() {
            write_text(&stop, "")?;
        }
        if Instant::now() >= end {
            return Err(format!("\"{id}\" did not stop within 2 minutes"));
        }
        thread::sleep(Duration::from_millis(50));
    }
}

/// Does the work when this process was started as a worker.
pub fn run_if_asked() -> bool {
    let args: Vec<OsString> = env::args_os().skip(1).collect();
    let [argument, root, id, token] = args.as_slice() else {
        return false;
    };
    let why = match argument {
        a if a == ARGUMENT => Start::Continue,
        a if a == FOR_REVIEW => Start::Review,
        _ => return false,
    };
    let (id, token) = (id.to_string_lossy(), token.to_string_lossy());
    if check_id(&id).is_err() || check_id(&token).is_err() {
        return true;
    }
    match Store::open(Path::new(root)) {
        Ok(store) => work(&store, &id, &token, why),
        Err(e) => eprintln!("{e}"),
    }
    true
}

fn work(store: &Store, id: &str, token: &str, why: Start) {
    let folder = store.experiment_dir(id);
    let log = folder.join(LOG);
    match File::create(&log) {
        Ok(file) => take_stderr(file),
        Err(e) => eprintln!("{}", at(&log)(e)),
    }
    let answer = |text: &str| {
        if let Err(e) = write_text(&folder.join(token), text) {
            eprintln!("{e}");
        }
    };
    match runner::start(store.clone(), id, Box::new(|| {}), why) {
        Ok(runner) => {
            keep_alive(&folder.join(ALIVE));
            answer("");
            runner.join();
        }
        // Another one has it: that is what was asked for.
        Err(_) if is_running(store, id) => answer(""),
        Err(e) => answer(&e),
    }
}

/// Holds a lock until the process is gone, so that `stop` can tell when it is.
fn keep_alive(path: &Path) {
    let locked = File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
        .and_then(|file| file.lock().map(|()| file));
    match locked {
        Ok(file) => std::mem::forget(file),
        Err(e) => eprintln!("{}", at(path)(e)),
    }
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn SetStdHandle(which: u32, handle: *mut c_void) -> i32;
    fn OpenProcess(access: u32, inherit: i32, id: u32) -> *mut c_void;
    fn WaitForSingleObject(handle: *mut c_void, milliseconds: u32) -> u32;
    fn CloseHandle(handle: *mut c_void) -> i32;
}

/// `STD_ERROR_HANDLE`.
const STDERR: u32 = -12_i32 as u32;
const SYNCHRONIZE: u32 = 0x0010_0000;
const WAIT_TIMEOUT: u32 = 258;

/// A worker has no console: what it would print goes into the file, panics too.
fn take_stderr(file: File) {
    // SAFETY: the handle stays open for the life of the process, as the file is never dropped.
    unsafe { SetStdHandle(STDERR, file.as_raw_handle()) };
    std::mem::forget(file);
}

fn alive(pid: u32) -> bool {
    // SAFETY: the handle is checked, used to look at the process only, and closed once.
    unsafe {
        let process = OpenProcess(SYNCHRONIZE, 0, pid);
        if process.is_null() {
            return false;
        }
        let waiting = WaitForSingleObject(process, 0) == WAIT_TIMEOUT;
        CloseHandle(process);
        waiting
    }
}
