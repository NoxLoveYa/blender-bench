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
use crate::files::{at, patiently, write_text};
use crate::runner::{self, RUNNING, Start};
use crate::store::check_id;
use crate::{Experiment, Result, Review, ReviewState, Reviewer, Store, detach, reviews};

/// The first argument of a worker, then the root, the experiment and the name of its note.
const ARGUMENT: &str = "--bench-worker";
/// In its place for `Start::Review` and `Start::Again`, then with the review or the run behind.
const FOR_REVIEW: &str = "--bench-reviewer";
const FOR_AGAIN: &str = "--bench-again";
/// Held by a runner while it works.
pub const LOCK: &str = "lock";
/// Held by a worker that works, until its process is gone.
pub const ALIVE: &str = "alive";
/// Held by one request at a time, from before it looks at the stop until its worker has answered: `stop` sees a start
/// under way, and no other request comes in between.
pub const STARTING: &str = "starting";
/// There: the runner stops. It says when that was asked for, in nanoseconds since 1970, with `IDLE` behind when
/// nothing was at work. A start asked for later removes it.
pub const STOP: &str = "stop";
const IDLE: &str = "idle";
/// When the latest stop that a later start removed was asked for, so that a start asked for before it still gives
/// way.
const STOPPED_AT: &str = "stopped-at";
/// Held for a moment to write `STOP`, or to read it and then remove it, so that no newer one is lost in between; also
/// while a session is started, and while the note of a start is claimed or taken back.
pub const STOP_LOCK: &str = "stop.lock";
/// A stop this far ahead of the clock is from before the clock was set back: no start gives way to it.
const AHEAD: Duration = Duration::from_secs(60);
/// The folder in `experiments` of the files that `hold` locks: not in the folder of a benchmark, which a removal
/// renames.
pub const HOLDS: &str = ".holds";
/// Why a start gives way to a stop.
pub const STOPPED_START: &str = "it was stopped while it started";
/// How long a stop may take to end what it stops.
const ENDING: Duration = Duration::from_secs(120);
/// How long a worker may take to answer.
const ANSWER: Duration = Duration::from_secs(60);
/// How much longer an answer that is there and does not read is tried: a virus scanner can hold it for a moment.
const UNREADABLE: Duration = Duration::from_secs(5);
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

fn hold_file(store: &Store, id: &str) -> Result<(File, PathBuf)> {
    check_id(id)?;
    let holds = store.experiment_dir(HOLDS);
    fs::create_dir_all(&holds).map_err(at(&holds))?;
    let path = holds.join(format!("{id}.hold"));
    let file = File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
        .map_err(at(&path))?;
    Ok((file, path))
}

/// Held by every start, stop, review request and save of a benchmark, shared among them, so that no removal comes in
/// between. It waits for a removal that is under way, and so says when the benchmark is gone.
pub fn hold(store: &Store, id: &str) -> Result<File> {
    let (file, path) = hold_file(store, id)?;
    // What a crash in a removal of this one left set aside is put back before anything here looks for it. What other
    // removals left is for the window and the next removal: a stop must not wait for a deletion.
    let undone = crate::remove::undo(store, id);
    file.lock_shared().map_err(at(&path))?;
    if !store.experiment_dir(id).is_dir() {
        return Err(format!("there is no benchmark \"{id}\""));
    }
    crate::remove::check_undone(store, id).map_err(|e| match undone {
        Err(why) => format!("\"{id}\": {e} ({why})"),
        Ok(()) => format!("\"{id}\": {e}"),
    })?;
    Ok(file)
}

/// For a removal, alone: none while any of those holds it. It never waits.
pub fn hold_alone(store: &Store, id: &str) -> Result<Option<File>> {
    let (file, path) = hold_file(store, id)?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(e)) => Err(at(&path)(e)),
    }
}

pub fn is_running(store: &Store, id: &str) -> bool {
    check_id(id).is_ok() && held(&store.experiment_dir(id).join(LOCK))
}

/// Whether a request is under way for the benchmark in this folder, or a runner works on it.
pub fn is_starting_or_at_work(folder: &Path) -> bool {
    // In this order: a starter lets go of its lock only once the worker has the other.
    held(&folder.join(STARTING)) || held(&folder.join(LOCK))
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

fn read_time(file: &Path) -> Result<Option<SystemTime>> {
    match fs::read_to_string(file) {
        Ok(text) => Ok(from_nanos(text.trim())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(at(file)(e)),
    }
}

fn remove(file: &Path) -> Result<()> {
    match fs::remove_file(file) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(at(file)(e)),
        _ => Ok(()),
    }
}

pub fn lock_stop(folder: &Path) -> Result<File> {
    let guard = folder.join(STOP_LOCK);
    lock(&guard).map_err(at(&guard))
}

/// A start that a stop came after gives way to it, and that stop is then how the last work ended. With `admit`, for a
/// start that goes ahead, an older stop is removed; when it was asked for stays.
fn check_stop(folder: &Path, asked: SystemTime, admit: bool) -> Result<()> {
    let _guard = lock_stop(folder)?;
    let now = SystemTime::now();
    let there = read_stop(folder)?;
    let record = folder.join(STOPPED_AT);
    // Of both, as an older program writes only `STOP`. One from before the clock was set back counts for nothing.
    let latest = [there.as_ref().map(|stop| stop.at), read_time(&record)?]
        .into_iter()
        .flatten()
        .filter(|&stop| stop <= now + AHEAD)
        .max();
    if latest.is_some_and(|stop| wins(stop, asked, now)) {
        if let Some(mut stop) = there.filter(|stop| wins(stop.at, asked, now)) {
            stop.ended = true;
            write_stop(folder, &stop)?;
        }
        return Err(STOPPED_START.into());
    }
    if admit {
        match latest {
            Some(stop) => write_text(&record, &nanos(stop).to_string())?,
            None => remove(&record)?,
        }
        remove(&folder.join(STOP))?;
    }
    Ok(())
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

fn lock_starting(folder: &Path) -> Result<File> {
    let file = folder.join(STARTING);
    lock(&file).map_err(at(&file))
}

/// Why a start gave an error.
#[derive(Debug, PartialEq)]
struct NoStart {
    why: String,
    /// Nothing says that it did not start: a worker that is only slow may still take the request.
    unresolved: bool,
}

impl From<String> for NoStart {
    fn from(why: String) -> Self {
        Self {
            why,
            unresolved: false,
        }
    }
}

pub fn start(store: &Store, id: &str, why: Start, asked: SystemTime) -> Result<()> {
    // Says what is wrong with an experiment that is not there or damaged.
    store.experiment(id)?;
    let _hold = hold(store, id)?;
    let _starting = lock_starting(&store.experiment_dir(id))?;
    begin(store, id, why, asked).map_err(|e| match e.unresolved {
        true => format!("it is unknown whether it started: {}", e.why),
        false => e.why,
    })
}

/// `Store::review`.
pub fn review(
    store: &Store,
    id: &str,
    reviewer: &Reviewer,
    by: &str,
    asked: SystemTime,
) -> Result<String> {
    store.experiment(id)?;
    let folder = store.experiment_dir(id);
    let _hold = hold(store, id)?;
    let _starting = lock_starting(&folder)?;
    // Before anything is written.
    check_stop(&folder, asked, false).map_err(|e| refused(id, &e))?;
    let review = reviews::ask(store, id, reviewer, by)?;
    if let Err(e) = begin(store, id, Start::Review(&review), asked) {
        let withdrawn = reviews::withdraw(&folder, &review);
        return Err(review_error(id, &review, e, withdrawn));
    }
    Ok(review)
}

fn refused(id: &str, why: &str) -> String {
    format!("No review of \"{id}\" was started: {why}. Ask for it again.")
}

/// What to say of a review whose start gave an error, by what `reviews::withdraw` found.
fn review_error(id: &str, review: &str, error: NoStart, withdrawn: Result<Option<bool>>) -> String {
    let NoStart { why: e, unresolved } = error;
    let unknown = |more: String| {
        format!(
            "It is unknown whether {review} of \"{id}\" is asked for: its start gave an error: {e}.{more} Look at the benchmark before you ask again."
        )
    };
    match withdrawn {
        // One that stays is done only by a worker that still takes up the request.
        Ok(Some(gone)) if gone || !unresolved => refused(id, &e),
        Ok(Some(_)) => unknown(String::new()),
        Ok(None) => format!(
            "{review} of \"{id}\" is asked for, but its start gave an error: {e}. Continuing the benchmark tries again."
        ),
        Err(why) => unknown(format!(" Its state cannot be read: {why}.")),
    }
}

/// Holds back every start and removal, so that the caller can change the benchmark, once the process of a worker that
/// ends is gone: it may take the lock once more.
pub fn hold_starts(store: &Store, id: &str) -> Result<[File; 2]> {
    let folder = store.experiment_dir(id);
    let hold = hold(store, id)?;
    let starting = lock_starting(&folder)?;
    let end = Instant::now() + ENDING;
    while !is_running(store, id) && held(&folder.join(ALIVE)) {
        if Instant::now() >= end {
            return Err("its background process did not end within 2 minutes".into());
        }
        thread::sleep(Duration::from_millis(50));
    }
    Ok([hold, starting])
}

/// Called with `STARTING` held. Nothing that the request asks for is changed while a stop may still win over it.
fn begin(
    store: &Store,
    id: &str,
    why: Start,
    asked: SystemTime,
) -> std::result::Result<(), NoStart> {
    let folder = store.experiment_dir(id);
    // What an older stop ends may still be there. The stop stays until that is gone, for it and for who waits in
    // `stop`.
    let end = Instant::now() + ENDING;
    while read_stop(&folder)?.is_some_and(|stop| !wins(stop.at, asked, SystemTime::now()))
        && (is_running(store, id) || held(&folder.join(ALIVE)))
    {
        if Instant::now() >= end {
            return Err(String::from("what was stopped did not end within 2 minutes").into());
        }
        thread::sleep(Duration::from_millis(50));
    }
    // A worker at work holds both; one that has only the lock may still give up.
    let at_work = || is_running(store, id) && held(&folder.join(ALIVE));
    loop {
        check_stop(&folder, asked, false)?;
        if at_work() {
            match why {
                Start::Continue => return Ok(()),
                Start::Again(_) => return Err(runner::changing(id, RUNNING).into()),
                Start::Review(review) => reviews::admit(&folder, review)?,
            }
            // Looked at again: one that ends does not look for reviews once more.
            if at_work() {
                return Ok(());
            }
        }
        if matches!(why, Start::Continue) && only_spent_left(&store.experiment(id)?) {
            return Ok(check_stop(&folder, asked, true)?);
        }
        launch(store, id, why, asked)?;
        match why {
            // Another worker was at work when this one came, so the review is still held back.
            Start::Review(review) if reviews::held_back(&folder, review)? => {}
            _ => return Ok(()),
        }
    }
}

/// Starts a worker and waits until it has the benchmark.
fn launch(
    store: &Store,
    id: &str,
    why: Start,
    asked: SystemTime,
) -> std::result::Result<(), NoStart> {
    let folder = store.experiment_dir(id);
    let exe = env::current_exe().map_err(|e| format!("where is this program: {e}"))?;
    // The worker reads from it the process id of its starter and when the start was asked for.
    let token = format!("start-{}-{}", process::id(), nanos(asked));
    // The worker's answer goes through this note, so that only one of the two has the last word.
    let note = folder.join(&token);
    File::create(&note).map_err(at(&note))?;
    let root = store.root().to_string_lossy();
    let (argument, of) = match why {
        Start::Continue => (ARGUMENT, None),
        Start::Again(run) => (FOR_AGAIN, Some(run)),
        Start::Review(review) => (FOR_REVIEW, Some(review)),
    };
    let mut args = vec![argument, &root, id, &token];
    args.extend(of);
    let pid = detach::launch(&exe, &args, &[]).inspect_err(|_| {
        let _ = fs::remove_file(&note);
    })?;
    answer_of(pid, &note, &folder.join(LOG), ANSWER)
}

/// Where the note goes once the worker has written its answer into it.
fn answered(note: &Path) -> PathBuf {
    note.with_extension("answer")
}

/// Where the note goes when the worker takes the request: from then on the starter cannot take it back.
fn claimed(note: &Path) -> PathBuf {
    note.with_extension("claim")
}

/// The worker's side of the note, before it changes anything. Under the lock under which the starter takes the note
/// back, as a removal and a renaming of one file could else both succeed.
fn claim(folder: &Path, note: &Path) -> Result<()> {
    let _guard = lock_stop(folder)?;
    // The starter gives up only later than this, also on a note that it cannot take back.
    let made = fs::metadata(note).and_then(|m| m.modified());
    if made.is_ok_and(|at| at.elapsed().is_ok_and(|age| age > ANSWER)) {
        return Err("its starter no longer waits for it".into());
    }
    patiently(|| fs::rename(note, claimed(note)))
        .map_err(|e| format!("its starter no longer waits for it: {}", at(note)(e)))
}

/// Waits for the answer of the worker: empty when it has the benchmark, else why not.
fn answer_of(
    pid: u32,
    note: &Path,
    log: &Path,
    patience: Duration,
) -> std::result::Result<(), NoStart> {
    let answered = answered(note);
    let claim = claimed(note);
    let folder = note.parent().unwrap_or(note);
    let take_back = || lock_stop(folder).is_ok_and(|_guard| fs::remove_file(note).is_ok());
    let end = Instant::now() + patience;
    loop {
        let gone = !alive(pid);
        let unread = match fs::read_to_string(&answered) {
            Ok(answer) => {
                let _ = fs::remove_file(&answered);
                return if answer.is_empty() {
                    Ok(())
                } else {
                    Err(answer.into())
                };
            }
            Err(e) => e,
        };
        let said = || fs::read_to_string(log).unwrap_or_default();
        // Once the note is taken back the worker cannot claim it, so it changes nothing. When it is not there, the
        // worker has claimed it or has answered this very moment, which the next round sees. One that is gone does
        // neither any more.
        if (gone || Instant::now() >= end)
            && !claim.exists()
            && (take_back() || !answered.exists() && (gone || !note.exists() && !claim.exists()))
        {
            return Err(if gone {
                format!("the background process ended at once. {}", said().trim())
            } else {
                format!("the background process {pid} did not answer within 60 seconds")
            }
            .into());
        }
        // One that claimed the request may be changing things: it is waited for as long as it lives.
        let taken = claim.exists();
        if taken && gone {
            return Err(format!(
                "the background process ended while it prepared the work, which may be half done; continuing the \
                 benchmark goes on with it. {}",
                said().trim()
            )
            .into());
        }
        // Not for ever, while the caller holds back every other start. It may well be at work.
        if !taken && Instant::now() >= end + UNREADABLE {
            return Err(NoStart {
                why: format!(
                    "the answer of the background process {pid} cannot be read: {}",
                    at(&answered)(unread)
                ),
                unresolved: true,
            });
        }
        thread::sleep(Duration::from_millis(50));
    }
}

/// Answers the starter, once: fills its note and renames it. False when the starter has taken the note back, as it
/// then says that nothing started.
fn answer(note: &Path, text: &str) -> bool {
    // Only this worker claims it, so it does not move in between.
    let claim = claimed(note);
    let from = if claim.exists() { &claim } else { note };
    for _ in 0..20 {
        // Never made anew here: only the starter makes it.
        let sent = File::options()
            .write(true)
            .truncate(true)
            .open(from)
            .and_then(|mut file| file.write_all(text.as_bytes()))
            .and_then(|()| fs::rename(from, answered(note)));
        match sent {
            Ok(()) => return true,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return false,
            // A virus scanner can hold the file for a moment.
            Err(e) => aside!("{}", at(from)(e)),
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
    let _hold = hold(store, id)?;
    {
        let _guard = lock_stop(&folder)?;
        let before = read_stop(&folder).ok().flatten();
        let ended = before.is_some_and(|stop| stop.ended)
            || is_starting_or_at_work(&folder)
            || held(&folder.join(ALIVE));
        // Read under the lock: of two stops, the one that writes last must not carry the older time.
        let at = SystemTime::now();
        write_stop(&folder, &Stop { at, ended })?;
    }
    let end = Instant::now() + ENDING;
    loop {
        if !is_starting_or_at_work(&folder) && !held(&folder.join(ALIVE)) {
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
    let [argument, root, id, token, of @ ..] = args.as_slice() else {
        return false;
    };
    let of = of
        .first()
        .map(|of| of.to_string_lossy())
        .unwrap_or_default();
    let why = match argument {
        a if a == ARGUMENT => Start::Continue,
        a if a == FOR_AGAIN => Start::Again(&of),
        a if a == FOR_REVIEW => Start::Review(&of),
        _ => return false,
    };
    let (id, token) = (id.to_string_lossy(), token.to_string_lossy());
    if check_id(&id).is_err() || check_id(&token).is_err() {
        return true;
    }
    match Store::open(Path::new(root)) {
        Ok(store) => work(&store, &id, &token, why),
        Err(e) => aside!("{e}"),
    }
    true
}

/// Answers its starter first and works only once the answer is there.
fn work(store: &Store, id: &str, token: &str, why: Start) {
    let folder = store.experiment_dir(id);
    let log = folder.join(LOG);
    match File::create(&log) {
        Ok(file) => take_stderr(file),
        Err(e) => aside!("{}", at(&log)(e)),
    }
    let note = folder.join(token);
    let mut parts = token.split('-').skip(1);
    let starter = parts.next().and_then(|pid| pid.parse().ok());
    // Without it every stop wins.
    let asked = parts.next().and_then(from_nanos).unwrap_or(UNIX_EPOCH);
    // Called with `lock` held and all checked.
    let admit = || {
        // A starter that died no longer holds its lock, so a `stop` may have found nothing to do before this
        // worker had `lock`. Looked at only now, so that a stop cannot miss both.
        if !starter.is_some_and(alive) {
            let _ = fs::remove_file(&note);
            return Err("its starter is gone".into());
        }
        keep_alive(&folder.join(ALIVE));
        // Before anything is changed: a starter that gave up has said that nothing started.
        claim(&folder, &note)?;
        check_stop(&folder, asked, true)
    };
    let ready = || {
        if !answer(&note, "") {
            return Err("its starter no longer waits for it".into());
        }
        Ok(())
    };
    match runner::start(store.clone(), id, Box::new(|| {}), why, admit, ready) {
        Ok(runner) => {
            stay_awake();
            runner.join();
        }
        Err(e) => {
            aside!("{e}");
            // Another one is at work on it: that is what was asked for, but not by who wants to change a run.
            let there = !matches!(why, Start::Again(_))
                && is_running(store, id)
                && held(&folder.join(ALIVE));
            answer(&note, if there { "" } else { &e });
        }
    }
}

/// Holds a lock until the process is gone, so that `stop` can tell when it is.
fn keep_alive(path: &Path) {
    match lock(path) {
        Ok(file) => std::mem::forget(file),
        Err(e) => aside!("{}", at(path)(e)),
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
    use std::os::windows::fs::OpenOptionsExt;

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
        let stopped = Err(STOPPED_START.to_string());
        assert_eq!(check_stop(&folder, before, true), stopped);
        let later = SystemTime::now() + Duration::from_secs(60);
        check_stop(&folder, later, true).unwrap();
        assert!(!folder.join(STOP).exists());
        assert_eq!(check_stop(&folder, before, true), stopped);
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_claimed_start_is_never_said_to_have_not_started() {
        let folder = env::temp_dir().join(format!("bench-claim-{}", process::id()));
        fs::create_dir_all(&folder).unwrap();
        let note = folder.join("start-1-1");
        fs::write(&note, "").unwrap();
        claim(&folder, &note).unwrap();
        let (send, said) = std::sync::mpsc::channel();
        let waiting = note.clone();
        thread::spawn(move || {
            let log = waiting.with_file_name(LOG);
            send.send(answer_of(process::id(), &waiting, &log, Duration::ZERO))
        });
        // Far past its patience, and it still waits.
        assert!(said.recv_timeout(Duration::from_millis(500)).is_err());
        assert!(answer(&note, ""));
        assert_eq!(said.recv_timeout(Duration::from_secs(30)), Ok(Ok(())));
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_review_that_may_still_start_is_not_called_refused() {
        let said = |unresolved, withdrawn| {
            let why = "why".to_string();
            review_error("x", "review-1", NoStart { why, unresolved }, withdrawn)
        };
        assert!(said(true, Ok(Some(false))).starts_with("It is unknown whether review-1"));
        for (unresolved, gone) in [(true, true), (false, false), (false, true)] {
            let said = said(unresolved, Ok(Some(gone)));
            assert!(said.starts_with("No review"), "{said}");
        }
    }

    #[test]
    fn a_worker_that_comes_too_late_claims_nothing() {
        let folder = env::temp_dir().join(format!("bench-late-{}", process::id()));
        fs::create_dir_all(&folder).unwrap();
        let note = folder.join("start-1-1");
        let made = |ago| {
            let file = File::create(&note).unwrap();
            file.set_modified(SystemTime::now() - ago).unwrap();
        };
        made(ANSWER + UNREADABLE);
        assert!(claim(&folder, &note).is_err() && !claimed(&note).exists());
        made(ANSWER / 2);
        claim(&folder, &note).unwrap();
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_worker_that_is_gone_started_nothing_even_with_its_note_held() {
        let folder = env::temp_dir().join(format!("bench-gone-{}", process::id()));
        fs::create_dir_all(&folder).unwrap();
        let note = folder.join("start-1-1");
        // Shared with no one, so that it cannot be taken back.
        let held = File::options()
            .write(true)
            .create(true)
            .truncate(true)
            .share_mode(0)
            .open(&note)
            .unwrap();
        // No process has the id 0.
        let said = answer_of(0, &note, &folder.join(LOG), Duration::ZERO).unwrap_err();
        drop(held);
        fs::remove_dir_all(&folder).unwrap();
        assert!(!said.unresolved, "{}", said.why);
    }

    #[test]
    fn an_answer_that_never_reads_is_not_waited_for_for_ever() {
        let folder = env::temp_dir().join(format!("bench-answer-{}", process::id()));
        let note = folder.join("start-1-1");
        // A folder in its place: there, and no read of it works.
        fs::create_dir_all(answered(&note)).unwrap();
        let said = answer_of(process::id(), &note, &folder.join(LOG), Duration::ZERO);
        fs::remove_dir_all(&folder).unwrap();
        assert!(said.unwrap_err().unresolved);
    }
}
