//! The background process of a benchmark. `Store::start` starts the same exe again as that process, which holds
//! the experiment's lock while it works; `Store::stop` asks it to end with a file in the experiment.

use std::env;
use std::ffi::{OsString, c_void};
use std::fs::{self, File, TryLockError};
use std::io::{self, Write as _};
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::process;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::figures::Counts;
use crate::files::{at, write_text};
use crate::runner::{self, Start};
use crate::store::check_id;
use crate::{Experiment, Result, Review, ReviewState, Store, detach};

/// The first argument of a worker, then the root, the experiment and the name of its note.
const ARGUMENT: &str = "--bench-worker";
/// In its place for `Start::Review`.
const FOR_REVIEW: &str = "--bench-reviewer";
/// Held by a runner while it works.
pub const LOCK: &str = "lock";
/// Held by a worker that works, until its process is gone.
const ALIVE: &str = "alive";
/// Held by a starter from before it launches a worker until that answers, so that `stop` sees a start under way.
const STARTING: &str = "starting";
/// There: the runner stops. It says when that was asked for, in nanoseconds since 1970, with `IDLE` behind when
/// nothing was at work. A start asked for later removes it.
pub const STOP: &str = "stop";
const IDLE: &str = "idle";
/// Held for a moment to write `STOP`, or to read it and then remove it, so that no newer one is lost in between.
const STOP_LOCK: &str = "stop.lock";
/// A stop this far ahead of the clock is from before the clock was set back: no start gives way to it.
const AHEAD: Duration = Duration::from_secs(60);
/// Why a start gives way to a stop.
pub const STOPPED_START: &str = "it was stopped while it started";
/// How long a stop may take to end what it stops.
const ENDING: Duration = Duration::from_secs(120);
/// What a worker writes to `stderr`.
const LOG: &str = "worker.log";

struct Stop {
    at: SystemTime,
    /// Something was at work or about to be, so that this stop is how the last work ended.
    ended: bool,
}

/// Whether another holds the lock of this file. A shared lock, so that two who look do not see each other.
fn held(path: &Path) -> bool {
    File::open(path)
        .is_ok_and(|file| matches!(file.try_lock_shared(), Err(TryLockError::WouldBlock)))
}

/// The file with its lock, once it is free.
fn lock(path: &Path) -> io::Result<File> {
    let file = File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)?;
    file.lock()?;
    Ok(file)
}

pub fn is_running(store: &Store, id: &str) -> bool {
    check_id(id).is_ok() && held(&store.experiment_dir(id).join(LOCK))
}

fn nanos(time: SystemTime) -> u128 {
    time.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos())
}

fn from_nanos(text: &str) -> Option<SystemTime> {
    Some(UNIX_EPOCH + Duration::from_nanos(text.parse().ok()?))
}

/// The stop that is there. An empty or unreadable one, as an older program wrote it, counts by when it was written.
fn read_stop(folder: &Path) -> Result<Option<Stop>> {
    let file = folder.join(STOP);
    let text = match fs::read_to_string(&file) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        text => text.unwrap_or_default(),
    };
    let mut words = text.split_whitespace();
    let time = match words.next().and_then(from_nanos) {
        Some(time) => time,
        None => match fs::metadata(&file).and_then(|m| m.modified()) {
            Ok(time) => time,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(at(&file)(e)),
        },
    };
    Ok(Some(Stop {
        at: time,
        ended: words.next() != Some(IDLE),
    }))
}

fn write_stop(folder: &Path, stop: &Stop) -> Result<()> {
    let idle = if stop.ended { "" } else { IDLE };
    write_text(&folder.join(STOP), &format!("{} {idle}", nanos(stop.at)))
}

/// Whether a stop wins over a start that was asked for at `asked`; at the same time it does.
fn wins(stop: SystemTime, asked: SystemTime, now: SystemTime) -> bool {
    stop >= asked && stop <= now + AHEAD
}

/// Removes a stop from before `asked`. To a later one the start gives way, and it is how the last work ended.
fn take_older_stop(folder: &Path, asked: SystemTime) -> Result<()> {
    let guard = folder.join(STOP_LOCK);
    let _guard = lock(&guard).map_err(at(&guard))?;
    let Some(mut stop) = read_stop(folder)? else {
        return Ok(());
    };
    if wins(stop.at, asked, SystemTime::now()) {
        stop.ended = true;
        write_stop(folder, &stop)?;
        return Err(STOPPED_START.into());
    }
    let file = folder.join(STOP);
    match fs::remove_file(&file) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(at(&file)(e)),
        _ => Ok(()),
    }
}

/// Whether all that is left of a benchmark is reviews that are spent, for which no worker can do anything.
fn only_spent_left(experiment: &Experiment) -> bool {
    let reviews = &experiment.reviews;
    Counts::of(experiment).is_finished()
        && reviews.iter().any(Review::is_spent)
        && reviews.iter().all(|r| {
            r.state == ReviewState::Done || r.state == ReviewState::Waiting && r.is_spent()
        })
}

pub fn start(store: &Store, id: &str, why: Start, asked: SystemTime) -> Result<()> {
    // Says what is wrong with an experiment that is not there or damaged.
    store.experiment(id)?;
    let folder = store.experiment_dir(id);
    let starting = folder.join(STARTING);
    let _starting = lock(&starting).map_err(at(&starting))?;
    // What an older stop ends may still be there. The stop stays until that is gone, for it and for who waits in
    // `stop`.
    let end = Instant::now() + ENDING;
    while read_stop(&folder)?.is_some_and(|stop| !wins(stop.at, asked, SystemTime::now()))
        && (is_running(store, id) || held(&folder.join(ALIVE)))
    {
        if Instant::now() >= end {
            return Err("what was stopped did not end within 2 minutes".into());
        }
        thread::sleep(Duration::from_millis(50));
    }
    take_older_stop(&folder, asked)?;
    // A worker at work holds both; one that has only the lock may still give up.
    if is_running(store, id) && held(&folder.join(ALIVE)) {
        return Ok(());
    }
    if only_spent_left(&store.experiment(id)?) {
        return Ok(());
    }
    let exe = env::current_exe().map_err(|e| format!("where is this program: {e}"))?;
    // The worker reads from it the process id of its starter and when the start was asked for.
    let token = format!("start-{}-{}", process::id(), nanos(asked));
    // The worker's answer goes through this note, so that only one of the two has the last word.
    let note = folder.join(&token);
    File::create(&note).map_err(at(&note))?;
    let root = store.root().to_string_lossy();
    let argument = match why {
        Start::Continue => ARGUMENT,
        Start::Review => FOR_REVIEW,
    };
    let pid = detach::launch(&exe, &[argument, &root, id, &token], &[]).inspect_err(|_| {
        let _ = fs::remove_file(&note);
    })?;
    answer_of(pid, &note, &folder.join(LOG))
}

/// Where the note goes once the worker has written its answer into it.
fn answered(note: &Path) -> PathBuf {
    note.with_extension("answer")
}

/// Waits for the answer of the worker: empty when it has the benchmark, else why not.
fn answer_of(pid: u32, note: &Path, log: &Path) -> Result<()> {
    let answered = answered(note);
    let end = Instant::now() + Duration::from_secs(60);
    loop {
        let gone = !alive(pid);
        if let Ok(answer) = fs::read_to_string(&answered) {
            let _ = fs::remove_file(&answered);
            return if answer.is_empty() {
                Ok(())
            } else {
                Err(answer)
            };
        }
        // Once the note is taken back the worker cannot answer, so it does not work. When it is not there, the
        // worker has answered this very moment, which the next round reads.
        if (gone || Instant::now() >= end)
            && (fs::remove_file(note).is_ok() || !note.exists() && !answered.exists())
        {
            return Err(if gone {
                let log = fs::read_to_string(log).unwrap_or_default();
                format!("the background process ended at once. {}", log.trim())
            } else {
                format!("the background process {pid} did not answer within 60 seconds")
            });
        }
        thread::sleep(Duration::from_millis(50));
    }
}

/// Answers the starter, once: fills its note and renames it. False when the starter has taken the note back, as it
/// then says that nothing started.
fn answer(note: &Path, text: &str) -> bool {
    for _ in 0..20 {
        // Never made anew here: only the starter makes it.
        let sent = File::options()
            .write(true)
            .truncate(true)
            .open(note)
            .and_then(|mut file| file.write_all(text.as_bytes()))
            .and_then(|()| fs::rename(note, answered(note)));
        match sent {
            Ok(()) => return true,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return false,
            // A virus scanner can hold the file for a moment.
            Err(e) => eprintln!("{}", at(note)(e)),
        }
        thread::sleep(Duration::from_millis(50));
    }
    false
}

/// Needs no file of the experiment to read: a damaged one stops too. It leaves its mark also when nothing is at work,
/// for a start that was asked for before it and has not got that far.
pub fn stop(store: &Store, id: &str) -> Result<()> {
    check_id(id)?;
    let folder = store.experiment_dir(id);
    if !folder.is_dir() {
        return Err(format!("there is no benchmark \"{id}\""));
    }
    // In this order: a starter lets go of its lock only once the worker has the other.
    let starting_or_at_work = || held(&folder.join(STARTING)) || held(&folder.join(LOCK));
    {
        let guard = folder.join(STOP_LOCK);
        let _guard = lock(&guard).map_err(at(&guard))?;
        let before = read_stop(&folder).ok().flatten();
        let ended = before.is_some_and(|stop| stop.ended)
            || starting_or_at_work()
            || held(&folder.join(ALIVE));
        // Read under the lock: of two stops, the one that writes last must not carry the older time.
        let at = SystemTime::now();
        write_stop(&folder, &Stop { at, ended })?;
    }
    let end = Instant::now() + ENDING;
    loop {
        if !starting_or_at_work() && !held(&folder.join(ALIVE)) {
            return Ok(());
        }
        // Only a start asked for after this stop takes it away, once what was there before is gone.
        if matches!(folder.join(STOP).try_exists(), Ok(false)) {
            return Ok(());
        }
        if Instant::now() >= end {
            return Err(format!("\"{id}\" did not stop within 2 minutes"));
        }
        thread::sleep(Duration::from_millis(50));
    }
}

/// Whether `stop` ended the last work, or kept it from starting.
pub fn was_stopped(store: &Store, id: &str) -> bool {
    check_id(id).is_ok()
        && read_stop(&store.experiment_dir(id))
            .ok()
            .flatten()
            .is_some_and(|stop| stop.ended)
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

/// Answers its starter first and works only once the answer is there.
fn work(store: &Store, id: &str, token: &str, why: Start) {
    let folder = store.experiment_dir(id);
    let log = folder.join(LOG);
    match File::create(&log) {
        Ok(file) => take_stderr(file),
        Err(e) => eprintln!("{}", at(&log)(e)),
    }
    let note = folder.join(token);
    let mut parts = token.split('-').skip(1);
    let starter = parts.next().and_then(|pid| pid.parse().ok());
    // Without it every stop wins.
    let asked = parts.next().and_then(from_nanos).unwrap_or(UNIX_EPOCH);
    // Called with `lock` held and all checked.
    let ready = || {
        // A starter that died no longer holds its lock, so a `stop` may have found nothing to do before this
        // worker had `lock`. Looked at only now, so that a stop cannot miss both.
        if !starter.is_some_and(alive) {
            let _ = fs::remove_file(&note);
            return Err("its starter is gone".into());
        }
        keep_alive(&folder.join(ALIVE));
        take_older_stop(&folder, asked)?;
        if !answer(&note, "") {
            return Err("its starter no longer waits for it".into());
        }
        Ok(())
    };
    match runner::start(store.clone(), id, Box::new(|| {}), why, ready) {
        Ok(runner) => {
            stay_awake();
            runner.join();
        }
        Err(e) => {
            eprintln!("{e}");
            // Another one is at work on it: that is what was asked for.
            let there = is_running(store, id) && held(&folder.join(ALIVE));
            answer(&note, if there { "" } else { &e });
        }
    }
}

/// Holds a lock until the process is gone, so that `stop` can tell when it is.
fn keep_alive(path: &Path) {
    match lock(path) {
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
    fn SetThreadExecutionState(flags: u32) -> u32;
}

/// `STD_ERROR_HANDLE`.
const STDERR: u32 = -12_i32 as u32;
const SYNCHRONIZE: u32 = 0x0010_0000;
const WAIT_TIMEOUT: u32 = 258;
const ES_CONTINUOUS: u32 = 0x8000_0000;
const ES_SYSTEM_REQUIRED: u32 = 0x0000_0001;

/// Keeps the PC from going to sleep by itself for as long as this thread lives; the screen may go dark.
fn stay_awake() {
    // SAFETY: only flags go in.
    unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED) };
}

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stop_wins_over_an_earlier_start_and_none_over_a_clock_set_back() {
        let asked = UNIX_EPOCH + Duration::from_secs(1_000_000);
        let tick = Duration::from_nanos(100);
        let now = asked + Duration::from_secs(1);
        assert!(wins(asked, asked, now));
        assert!(wins(asked + tick, asked, now));
        assert!(!wins(asked - tick, asked, now));
        assert!(!wins(now + AHEAD + tick, asked, now));

        // As an older program wrote it.
        let folder = env::temp_dir().join(format!("bench-stop-{}", process::id()));
        fs::create_dir_all(&folder).unwrap();
        let before = SystemTime::now() - Duration::from_secs(60);
        fs::write(folder.join(STOP), "").unwrap();
        let old = read_stop(&folder).unwrap().unwrap();
        assert!(old.ended && old.at > before);
        assert_eq!(
            take_older_stop(&folder, before),
            Err(STOPPED_START.to_string())
        );
        take_older_stop(&folder, SystemTime::now() + Duration::from_secs(60)).unwrap();
        assert!(!folder.join(STOP).exists());
        fs::remove_dir_all(&folder).unwrap();
    }
}
