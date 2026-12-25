//! `Store::remove_experiment`: a benchmark and what belongs to it on this PC, outside its folder too. Its folder is
//! first renamed, which takes it out of every list in one step; then its notes say what else there is, and they go
//! last. See docs/ARCHITECTURE.md.

use std::fs::{self, File};
use std::io;
use std::os::windows::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::files::{at, entries, is_link, patiently};
use crate::runner::{self, noted_work, remove_work};
use crate::store::{check_id, published};
use crate::{Result, Store, claude, worker};

/// The folder of a benchmark that is being removed has a name that starts so. No id starts with a dot.
pub const REMOVING: &str = ".removing-";
/// Whoever cannot open a file at all, as when this is its own lock, is not looked at.
const LOCKS: [&str; 5] = [
    worker::LOCK,
    worker::STARTING,
    worker::ALIVE,
    worker::STOP_LOCK,
    "judgement.lock",
];
/// Windows: the file is open in another program, or a part of it is locked.
const HELD: [i32; 2] = [32, 33];

/// `Store::remove_experiment`.
pub fn remove(store: &Store, id: &str) -> Result<()> {
    check_id(id)?;
    // What an earlier one could not finish; its errors are no news of this one.
    if let Err(e) = finish_all(store) {
        eprintln!("{e}");
    }
    let folder = store.experiment_dir(id);
    if is_link(&folder) {
        return remove_link(id, &folder);
    }
    if !published(&folder) {
        return Err(format!("there is no benchmark \"{id}\""));
    }
    // Unranked, the folder of a run would tell its version: a file is then told by its name alone.
    let blind = store.experiment(id).is_ok_and(|e| e.hides_names());
    {
        let _no_start = worker::hold_starts(store, id)?;
        let _held =
            runner::lock(&folder.join(worker::LOCK)).map_err(|e| runner::changing(id, &e))?;
        // Before anything is removed: a benchmark stays whole, or leaves the list.
        check_free(id, &folder, blind)?;
        for dir in noted(&folder)? {
            let parent = noted_work(&dir)?.and_then(|work| Some(work.parent()?.to_path_buf()));
            if let Some(parent) = parent {
                check_free(id, &parent, blind)?;
            }
        }
    }
    // The locks are let go of for this, as Windows renames no folder with an open file in it. So it also fails when
    // a start or anything else has taken the benchmark meanwhile.
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let gone = folder.with_file_name(format!("{REMOVING}{id}-{:x}", now.as_nanos()));
    if let Err(e) = patiently(|| fs::rename(&folder, &gone)) {
        // Another removal of it was first.
        if !folder.exists() {
            return Ok(());
        }
        return Err(format!(
            "\"{id}\" was not removed, as something is using {}: close what has it open, such as a terminal or a file window, and try again. {e}",
            folder.display()
        ));
    }
    finish(&gone).map_err(|e| {
        format!(
            "\"{id}\" is removed, but not all that it left on this PC: {e}. The rest of it is kept in {} and tried again at the next removal.",
            gone.display()
        )
    })
}

/// Finishes the removals that a crash or an error cut short. No listed benchmark is touched.
pub fn finish_all(store: &Store) -> Result<()> {
    let mut failed = Ok(());
    for folder in entries(&store.root().join("experiments"))? {
        if being_removed(&folder) {
            failed = failed.and(finish(&folder));
        }
    }
    failed
}

pub fn being_removed(folder: &Path) -> bool {
    folder
        .file_name()
        .is_some_and(|name| name.to_string_lossy().starts_with(REMOVING))
}

/// A link in the place of a benchmark: the link goes, and what it leads to stays as it is.
fn remove_link(id: &str, folder: &Path) -> Result<()> {
    if worker::is_starting_or_at_work(folder) {
        return Err(runner::changing(id, runner::RUNNING));
    }
    fs::remove_dir(folder).map_err(at(folder))
}

/// The folders of the runs and reviews of the benchmark in `folder`: each may note a work folder. No link is followed.
fn noted(folder: &Path) -> Result<Vec<PathBuf>> {
    let mut found = Vec::new();
    for kind in ["runs", "reviews"] {
        let all = folder.join(kind);
        if !is_link(&all) && all.is_dir() {
            found.extend(entries(&all)?);
        }
    }
    found.retain(|dir| !is_link(dir) && dir.is_dir());
    Ok(found)
}

/// An error that names the first file under `folder` that another program has open. What is wrong with a file for
/// another reason is for the removal to say.
fn check_free(id: &str, folder: &Path, blind: bool) -> Result<()> {
    if is_link(folder) || !folder.is_dir() {
        return Ok(());
    }
    for path in entries(folder)? {
        let ours = path
            .file_name()
            .is_some_and(|name| LOCKS.iter().any(|lock| name == *lock));
        if is_link(&path) || ours {
            continue;
        }
        if path.is_dir() {
            check_free(id, &path, blind)?;
            continue;
        }
        // Shared with nobody, so it fails while anyone else has it open.
        let alone = patiently(|| File::options().read(true).share_mode(0).open(&path));
        if let Err(e) = alone
            && e.raw_os_error().is_some_and(|code| HELD.contains(&code))
        {
            let file = match path.file_name() {
                Some(name) if blind => name.to_string_lossy().into_owned(),
                _ => path.display().to_string(),
            };
            return Err(format!(
                "\"{id}\" was not removed: another program has {file} open. Close it and try again."
            ));
        }
    }
    Ok(())
}

/// Removes what a renamed benchmark left outside its folder, then the folder. It stays while anything else is left,
/// as its notes are the only way to it.
fn finish(folder: &Path) -> Result<()> {
    if is_link(folder) {
        return fs::remove_dir(folder).map_err(at(folder));
    }
    // One at a time, in whatever process.
    let lock = folder.join(worker::LOCK);
    let held = match File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .open(&lock)
    {
        Ok(file) => file,
        // Another one has finished it.
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(at(&lock)(e)),
    };
    if held.try_lock().is_err() {
        return Ok(());
    }
    let mut left = Ok(());
    for dir in noted(folder)? {
        left = left.and(forget(&dir));
    }
    left?;
    drop(held);
    patiently(|| fs::remove_dir_all(folder)).map_err(at(folder))
}

/// Of the run or review in `dir`: the program's records of its sessions, which are proven by its work folder, then
/// that folder, then what Claude Code kept for it and has left empty.
fn forget(dir: &Path) -> Result<()> {
    let Some(work) = noted_work(dir)? else {
        return Ok(());
    };
    runner::session::forget_all(dir, &work)?;
    let Some(parent) = work.parent() else {
        return Ok(());
    };
    // A link in the place of either: the link goes, not what it leads to.
    for link in [parent, &work] {
        if is_link(link) {
            fs::remove_dir(link).map_err(at(link))?;
        }
    }
    remove_work(&work);
    if parent.exists() {
        return Err(format!("{} cannot be removed", parent.display()));
    }
    claude::forget_empty(&work);
    Ok(())
}
