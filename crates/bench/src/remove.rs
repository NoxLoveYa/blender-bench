//! `Store::remove_experiment`: a benchmark and what belongs to it on this PC, outside its folder too. All that is to
//! go is listed and looked at first; the list is written to a journal; then the folder is renamed, which takes the
//! benchmark out of every list in one step; then the list is worked off, and the journal goes last. See
//! docs/ARCHITECTURE.md.

use std::fs::{self, File};
use std::os::windows::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::agent::Kept;
use crate::files::{
    at, entries, is_link, patiently, read_json, real_path, remove_empty, remove_whole, write_json,
};
use crate::places::state_dir;
use crate::runner::{self, check_removable, read_note, remove_work, work_root};
use crate::store::{check_id, published};
use crate::{Result, Store, claude, owned, worker};

/// The folder of a benchmark that is being removed has a name that starts so. No id starts with a dot.
pub const REMOVING: &str = ".removing-";
/// What whoever is at a benchmark holds, the runner's first.
const LOCKS: [&str; 5] = [
    worker::LOCK,
    worker::STARTING,
    worker::ALIVE,
    worker::STOP_LOCK,
    "judgement.lock",
];
/// Windows: the file is open in another program, or a part of it is locked.
const HELD: [i32; 2] = [32, 33];
/// Windows: the right to delete, and what it takes to open a folder.
const DELETE: u32 = 0x0001_0000;
const BACKUP_SEMANTICS: u32 = 0x0200_0000;

/// What a removal still has to do, written in the state folder before the benchmark leaves the list.
#[derive(Serialize, Deserialize)]
struct Journal {
    /// The store of the benchmark, as it really is.
    store: String,
    id: String,
    /// The folder in `experiments` that the benchmark is renamed to.
    staged: String,
    /// The programs' records of its sessions.
    outside: Kept,
    /// Its work folders.
    work: Vec<PathBuf>,
}

fn journals() -> PathBuf {
    state_dir().join("removals")
}

/// `Store::remove_experiment`. It waits for nothing that is at the benchmark: it refuses.
pub fn remove(store: &Store, id: &str) -> Result<()> {
    check_id(id)?;
    // What an earlier one could not finish; its errors are no news of this one.
    if let Err(e) = finish_all(store) {
        eprintln!("{e}");
    }
    let folder = store.experiment_dir(id);
    let there = || is_link(&folder) || published(&folder);
    let gone = || format!("there is no benchmark \"{id}\"");
    if !there() {
        return Err(gone());
    }
    // No start, stop, review request or save comes in until the folder is renamed and the journal worked off.
    let _alone = worker::hold_alone(store, id)?.ok_or_else(|| busy(id))?;
    // Another removal may have been first.
    if !there() {
        return Err(gone());
    }
    if is_link(&folder) {
        return remove_link(id, &folder);
    }
    check_idle(id, &folder)?;
    // Unranked, the folder of a run would tell its version: a file is then told by its name alone, or not at all.
    let blind = store.experiment(id).is_ok_and(|e| e.hides_names());
    let refused = |e: String| format!("\"{id}\" was not removed: {e}");
    let (outside, work) = plan(store, id, &folder, blind).map_err(refused)?;
    let unowned = unowned(&folder, &work, blind).map_err(refused)?;
    check_free(id, &folder, &outside, &work, blind)?;

    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let name = format!("{id}-{:x}", now.as_nanos());
    let journal = Journal {
        store: real_path(store.root()),
        id: id.into(),
        staged: format!("{REMOVING}{name}"),
        outside,
        work,
    };
    let all = journals();
    fs::create_dir_all(&all).map_err(at(&all))?;
    let file = all.join(format!("{name}.json"));
    write_json(&file, &journal).map_err(refused)?;
    let staged = folder.with_file_name(&journal.staged);
    if let Err(e) = patiently(|| fs::rename(&folder, &staged)) {
        let _ = fs::remove_file(&file);
        return Err(format!(
            "\"{id}\" was not removed, as something is using {}: close what has it open, such as a terminal or a file window, and try again. {e}",
            folder.display()
        ));
    }
    let left =
        |why: String| format!("\"{id}\" is removed, but not all that it left on this PC: {why}");
    finish(store, &file, &journal).map_err(|e| {
        left(format!(
            "{e}. The rest is tried again when Blender Bench starts and at the next removal."
        ))
    })?;
    if unowned.is_empty() {
        return Ok(());
    }
    let names: Vec<String> = unowned.iter().map(|w| w.display().to_string()).collect();
    Err(left(format!(
        "no record says that these work folders and their sessions are its own, as with those of Blender Bench 0.1.0, so they are left as they are: {}",
        names.join(", ")
    )))
}

/// Finishes the removals that a crash or an error cut short: those that have a journal, and nothing else.
pub fn finish_all(store: &Store) -> Result<()> {
    let ours = real_path(store.root());
    let mut failed = Ok(());
    for file in entries(&journals())? {
        if file.extension().is_none_or(|e| e != "json") {
            continue;
        }
        let journal: Journal = match read_json(&file) {
            Ok(journal) => journal,
            Err(e) => {
                failed = failed.and(Err(e));
                continue;
            }
        };
        if journal.store != ours {
            continue;
        }
        // One that is held is being worked off now.
        let Some(_alone) = worker::hold_alone(store, &journal.id)? else {
            continue;
        };
        if file.exists() {
            failed = failed.and(finish(store, &file, &journal));
        }
    }
    failed
}

pub fn being_removed(folder: &Path) -> bool {
    folder
        .file_name()
        .is_some_and(|name| name.to_string_lossy().starts_with(REMOVING))
}

fn busy(id: &str) -> String {
    format!(
        "\"{id}\" was not removed: a start, stop, review, ranking save or another removal is using it. Try again in a moment."
    )
}

/// A link in the place of a benchmark: the link goes, and what it leads to stays as it is.
fn remove_link(id: &str, folder: &Path) -> Result<()> {
    if worker::is_starting_or_at_work(folder) {
        return Err(runner::changing(id, runner::RUNNING));
    }
    fs::remove_dir(folder).map_err(at(folder))
}

/// Refuses while anything is at the benchmark. `hold_alone` keeps the requests of this program out; the locks also
/// show a runner, and what an older program does.
fn check_idle(id: &str, folder: &Path) -> Result<()> {
    // Held together, so that none is taken behind the look at it.
    let mut held = Vec::new();
    for name in LOCKS {
        held.push(runner::lock(&folder.join(name)).map_err(|e| match &*e {
            runner::RUNNING if name == worker::LOCK => runner::changing(id, &e),
            runner::RUNNING => busy(id),
            _ => e,
        })?);
    }
    Ok(())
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

/// An error of reading what a run left, which can name the folder of the run.
fn unread(blind: bool) -> impl Fn(String) -> String {
    move |e| match blind {
        true => "a file that its removal has to read cannot be read".into(),
        false => e,
    }
}

/// What goes beside the folder: the work folders that records give to this benchmark, whatever its notes say, and the
/// programs' records of sessions that are proven to be of one of them.
fn plan(store: &Store, id: &str, folder: &Path, blind: bool) -> Result<(Kept, Vec<PathBuf>)> {
    let mut outside = Kept::default();
    let mut work = Vec::new();
    for (found, of) in owned::of_benchmark(store.root(), id, owned::created(folder))? {
        check_removable(&work_root(), &found)?;
        outside.add(runner::session::kept(&folder.join(of), &found).map_err(unread(blind))?);
        // The project folder that Claude Code made for it may be left with nothing in it.
        outside
            .emptied
            .extend(claude::project_of(&found.to_string_lossy()));
        work.push(found);
    }
    Ok((outside, work))
}

/// The work folders that notes name and no record gives to this benchmark or another one, with something left of them.
fn unowned(folder: &Path, work: &[PathBuf], blind: bool) -> Result<Vec<PathBuf>> {
    let mut found = Vec::new();
    for dir in noted(folder)? {
        let Some(named) = read_note(&dir).map_err(unread(blind))? else {
            continue;
        };
        if work.contains(&named) || !owned::allows(&named, &dir).unwrap_or(true) {
            continue;
        }
        let kept = || runner::session::kept(&dir, &named).map_err(unread(blind));
        if named.parent().is_some_and(Path::exists) || !kept()?.files.is_empty() {
            found.push(named);
        }
    }
    Ok(found)
}

/// Opens all that is to go and holds it until the last is looked at, so that nothing is taken in between. An error
/// names the first that another program has.
fn check_free(
    id: &str,
    folder: &Path,
    outside: &Kept,
    work: &[PathBuf],
    blind: bool,
) -> Result<()> {
    let mut held = Vec::new();
    let all = [folder]
        .into_iter()
        .chain(outside.files.iter().map(PathBuf::as_path))
        .chain(work.iter().filter_map(|work| work.parent()));
    for path in all {
        hold(path, &mut held).map_err(|taken| {
            let name = match taken.file_name() {
                Some(name) if blind => name.to_string_lossy().into_owned(),
                _ => taken.display().to_string(),
            };
            format!(
                "\"{id}\" was not removed: another program has {name} open. Close it and try again."
            )
        })?;
    }
    Ok(())
}

/// A file is opened shared with nobody, so it fails while anyone else has it open; a folder for deleting it, so it
/// fails while anyone keeps it from that, as a terminal that stands in it does. What is wrong for another reason is for
/// the removal to say. No link is followed.
fn hold(path: &Path, held: &mut Vec<File>) -> std::result::Result<(), PathBuf> {
    if is_link(path) {
        return Ok(());
    }
    let is_dir = path.is_dir();
    // Before the folder is held: a listing may not share it with a handle that can delete it.
    let inside = match is_dir {
        true => entries(path).unwrap_or_default(),
        false => Vec::new(),
    };
    let opened = patiently(|| {
        let mut options = File::options();
        match is_dir {
            true => options.access_mode(DELETE).custom_flags(BACKUP_SEMANTICS),
            false => options.read(true).share_mode(0),
        };
        options.open(path)
    });
    match opened {
        Ok(file) => held.push(file),
        Err(e) if e.raw_os_error().is_some_and(|code| HELD.contains(&code)) => {
            return Err(path.into());
        }
        Err(_) => {}
    }
    inside.iter().try_for_each(|path| hold(path, held))
}

/// Works off the journal in `file`. It stays, with the renamed folder, while anything is left. With no renamed folder
/// there is nothing to do: the removal ended before the rename, or all of it is gone.
fn finish(store: &Store, file: &Path, journal: &Journal) -> Result<()> {
    let prefix = format!("{REMOVING}{}-", journal.id);
    if !journal.staged.starts_with(&prefix) || journal.staged.contains(['/', '\\']) {
        return Err(format!("{} names no folder of a removal", file.display()));
    }
    let benchmark = store.experiment_dir(&journal.id);
    let staged = benchmark.with_file_name(&journal.staged);
    if staged.try_exists().map_err(at(&staged))? {
        // Each is tried, whatever became of the others.
        let mut left = Ok(());
        for record in &journal.outside.files {
            left = left.and(remove_whole(record));
        }
        for folder in &journal.outside.emptied {
            left = left.and(remove_empty(folder));
        }
        for work in &journal.work {
            left = left.and(remove_work(work));
        }
        left?;
        journal.work.iter().for_each(|work| owned::clear(work));
        remove_whole(&staged)?;
    }
    remove_whole(file)?;
    // The benchmark is gone, so its lock is of no more use; who waits for it finds no folder.
    if !benchmark.exists() {
        let holds = store.experiment_dir(worker::HOLDS);
        let _ = fs::remove_file(holds.join(format!("{}.hold", journal.id)));
    }
    Ok(())
}
