//! The places for jobs on this PC: at most `limit` builds and picture jobs at once, over all benchmarks and
//! processes, and only one picture job. A place is a locked file, so Windows frees it when its process dies.

use std::env;
use std::fs::{self, File, TryLockError};
use std::path::PathBuf;

use crate::Result;
use crate::files::{at, write_text};

/// The limit until `set_limit` changes it.
pub const DEFAULT_LIMIT: u32 = 4;
pub const MOST_PLACES: u32 = 8;

/// Where the places, the limit, the work folders and the window's choices of this PC are:
/// `%LOCALAPPDATA%\blender-bench`. `BENCH_STATE_DIR` moves it, for tests: another folder is another set of places.
pub fn state_dir() -> PathBuf {
    env::var_os("BENCH_STATE_DIR").map_or_else(
        || {
            env::var_os("LOCALAPPDATA")
                .map_or_else(env::temp_dir, PathBuf::from)
                .join("blender-bench")
        },
        PathBuf::from,
    )
}

/// The user's own folder.
pub fn home() -> PathBuf {
    env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .unwrap_or_default()
}

/// Whether this is a test: `BENCH_STATE_DIR` is set. It starts no real agent and leaves the owner's things alone.
pub fn testing() -> bool {
    env::var_os("BENCH_STATE_DIR").is_some()
}

fn open(name: &str) -> Result<File> {
    let folder = state_dir();
    fs::create_dir_all(&folder).map_err(at(&folder))?;
    let path = folder.join(name);
    File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
        .map_err(at(&path))
}

/// The file with its lock, or none when another holds it.
fn locked(name: &str) -> Result<Option<File>> {
    let file = open(name)?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(e)) => Err(at(&state_dir().join(name))(e)),
    }
}

/// How many jobs may run at once on this PC.
pub fn limit() -> u32 {
    fs::read_to_string(state_dir().join("limit"))
        .ok()
        .and_then(|text| text.trim().parse().ok())
        .filter(|n| (1..=MOST_PLACES).contains(n))
        .unwrap_or(DEFAULT_LIMIT)
}

/// Jobs that run now keep their places.
pub fn set_limit(limit: u32) -> Result<()> {
    if !(1..=MOST_PLACES).contains(&limit) {
        return Err(format!("the limit is 1 to {MOST_PLACES}"));
    }
    let folder = state_dir();
    fs::create_dir_all(&folder).map_err(at(&folder))?;
    write_text(&folder.join("limit"), &limit.to_string())
}

/// The places that are taken now.
pub fn jobs_at_work() -> Result<u32> {
    let gate = open("places.gate")?;
    gate.lock().map_err(at(&state_dir()))?;
    let mut held = 0;
    for n in 1..=MOST_PLACES {
        held += u32::from(locked(&format!("place-{n}.lock"))?.is_none());
    }
    Ok(held)
}

/// A place, free again when dropped.
pub struct Place {
    _locks: Vec<File>,
}

/// A place for a build, if one is free.
pub fn take() -> Result<Option<Place>> {
    // Only one process counts and takes at a time, so that two cannot take the last place.
    let gate = open("places.gate")?;
    gate.lock().map_err(at(&state_dir()))?;
    let (mut held, mut free) = (0, None);
    for n in 1..=MOST_PLACES {
        match locked(&format!("place-{n}.lock"))? {
            Some(file) => free = free.or(Some(file)),
            None => held += 1,
        }
    }
    Ok(free
        .filter(|_| held < limit())
        .map(|file| Place { _locks: vec![file] }))
}

/// A place for a picture job, if one is free and no other picture job runs on this PC.
pub fn take_picture() -> Result<Option<Place>> {
    let Some(picture) = locked("picture.lock")? else {
        return Ok(None);
    };
    Ok(take()?.map(|mut place| {
        place._locks.push(picture);
        place
    }))
}
