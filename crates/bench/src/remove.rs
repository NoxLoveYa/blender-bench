//! `Store::remove_experiment`: a benchmark and what belongs to it on this PC, outside its folder too. All that is to go
//! is listed and looked at first, and the list written to a journal. Then each thing is renamed aside, which can be
//! undone, the benchmark folder last: that takes it out of every list in one step and decides the removal. After that
//! only deleting is left, which the journal can finish later. See docs/ARCHITECTURE.md.

use std::fs::{self, File};
use std::io;
use std::os::windows::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::agent::{self, Kept};
use crate::files::{
    FileId, at, entries, file_id, is_link, is_used, patiently, read_json, real_path, remove_empty,
    remove_whole, rename_new, within, write_durable_json,
};
use crate::places::state_dir;
use crate::runner::{self, check_links, read_note, work_root};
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
/// Windows: no right for this.
const DENIED: i32 = 5;
/// Windows: the rights to delete and to change attributes, and what it takes to open a folder or a link itself.
const DELETE: u32 = 0x0001_0000;
const WRITE_ATTRIBUTES: u32 = 0x0100;
const BACKUP_SEMANTICS: u32 = 0x0200_0000;
const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
/// Windows: others may read, write and delete.
const SHARED: u32 = 7;

/// What a removal still has to do, written in the state folder before anything is touched.
#[derive(Serialize, Deserialize)]
struct Journal {
    /// The store of the benchmark, as it really is.
    store: String,
    id: String,
    /// The name in `experiments` that the benchmark folder gets. The names that the targets get aside start with it.
    staged: String,
    /// The benchmark folder.
    folder: FileId,
    /// Its work folders, whose records go once all is gone.
    work: Vec<PathBuf>,
    /// The parents of its work folders, then the programs' records of its sessions, of each session the one that proves
    /// them last. Renamed aside and deleted in this order.
    targets: Vec<Target>,
    /// Project folders of Claude Code, which go after them, and only once empty.
    emptied: Vec<Target>,
}

impl Journal {
    /// The name of the `n`th target while it is aside, in its own folder: no program takes it for one of its own.
    fn aside(&self, n: usize) -> PathBuf {
        self.targets[n]
            .path
            .with_file_name(format!("{}-{n}", self.staged))
    }
}

#[derive(Serialize, Deserialize)]
struct Target {
    path: PathBuf,
    /// The folder of Blender Bench or of the program that it is in: no link from there down to it.
    root: PathBuf,
    id: FileId,
}

/// What is at a path of a journal now.
enum Found {
    Gone,
    Same,
    /// Something else, or a link leads to it: it is left.
    Other,
}

fn journals() -> PathBuf {
    state_dir().join("removals")
}

/// `Store::remove_experiment`. It waits for nothing that is at the benchmark: it refuses.
pub fn remove(store: &Store, id: &str) -> Result<()> {
    check_id(id)?;
    // What an earlier one could not finish; its errors are no news of this one.
    if let Err(e) = finish_all(store) {
        aside!("{e}");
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
    // Also of a damaged one, and of one whose files do not tell.
    let blind = store.hides_names(id);
    let refused = |e: String| format!("\"{id}\" was not removed: {e}");
    check_undone(store, id).map_err(refused)?;
    let number = file_id(&folder).map_err(|e| {
        refused(format!(
            "its drive gives folders no number of their own, as exFAT does not, so what belongs to it is not sure ({e}). Delete its folder by hand: {}",
            folder.display()
        ))
    })?;
    let (work, targets, emptied) = plan(&folder, blind).map_err(refused)?;
    let unowned = unowned(&folder, &work, blind).map_err(refused)?;

    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let name = format!("{id}-{:x}", now.as_nanos());
    let journal = Journal {
        store: real_path(store.root()),
        id: id.into(),
        staged: format!("{REMOVING}{name}"),
        folder: number,
        work,
        targets,
        emptied,
    };
    let all = journals();
    fs::create_dir_all(&all).map_err(at(&all))?;
    let file = all.join(format!("{name}.json"));
    write_durable_json(&file, &journal).map_err(refused)?;
    if let Err(why) = set_aside(&journal, &folder, blind) {
        // Nothing is decided yet, so this puts all back.
        return Err(refused(match finish(store, &file, &journal) {
            Ok(_) => why,
            Err(e) => format!("{why} Not all could be put back yet, which is tried again: {e}"),
        }));
    }
    let left =
        |why: String| format!("\"{id}\" is removed, but not all that it left on this PC: {why}");
    let others = finish(store, &file, &journal).map_err(|e| {
        left(format!(
            "{e}. The rest is tried again when Blender Bench starts and at the next removal."
        ))
    })?;
    let mut said = Vec::new();
    if !others.is_empty() {
        said.push(replaced(&others));
    }
    if !unowned.is_empty() {
        said.push(format!(
            "no record says that these work folders and their sessions are its own, as with those of Blender Bench 0.1.0, so they are left as they are: {}",
            listed(&unowned)
        ));
    }
    if said.is_empty() {
        return Ok(());
    }
    Err(left(said.join(" ")))
}

/// Finishes the removals that a crash or an error cut short: those that have a journal, and nothing else.
pub fn finish_all(store: &Store) -> Result<()> {
    let ours = real_path(store.root());
    // Another store's is for that one to work off, as only there is it held against its requests. One that was renamed
    // since still has the benchmark folder.
    work_off(store, |journal| {
        journal.store == ours || find(store, journal.folder).is_ok_and(|at| at.is_some())
    })
}

/// Puts back what an undecided removal of the benchmark `id` left set aside, and nothing else: a request, a stop above
/// all, must not wait for the deletion of another.
pub fn undo(store: &Store, id: &str) -> Result<()> {
    // Its folder has its name, so no removal of it is decided.
    let number = file_id(&store.experiment_dir(id)).ok();
    work_off(store, |journal| Some(journal.folder) == number)
}

fn work_off(store: &Store, wanted: impl Fn(&Journal) -> bool) -> Result<()> {
    let mut failed = Ok(());
    for file in journal_files()? {
        let journal: Journal = match read_json(&file) {
            Ok(journal) => journal,
            Err(e) => {
                failed = failed.and(Err(e));
                continue;
            }
        };
        if !wanted(&journal) {
            continue;
        }
        // One that is held is being worked off now.
        let Some(_alone) = worker::hold_alone(store, &journal.id)? else {
            continue;
        };
        if file.exists() {
            let done = finish(store, &file, &journal).and_then(|others| match others.is_empty() {
                true => Ok(()),
                false => Err(format!("\"{}\": {}", journal.id, replaced(&others))),
            });
            failed = failed.and(done);
        }
    }
    failed
}

fn journal_files() -> Result<Vec<PathBuf>> {
    let mut files = entries(&journals())?;
    files.retain(|file| file.extension().is_some_and(|e| e == "json"));
    Ok(files)
}

/// The folder in `experiments` that has this number, whatever its name.
fn find(store: &Store, folder: FileId) -> Result<Option<PathBuf>> {
    let mut all = entries(&store.experiment_dir(""))?.into_iter();
    Ok(all.find(|path| !is_link(path) && file_id(path).is_ok_and(|found| found == folder)))
}

/// Refuses while what a removal of this benchmark set aside is not all put back: a session that is not found would pass
/// for gone, and its run for lost.
pub fn check_undone(store: &Store, id: &str) -> Result<()> {
    let folder = store.experiment_dir(id);
    let number = file_id(&folder).ok();
    for file in journal_files()? {
        match read_json::<Journal>(&file) {
            // The benchmark folder has its name again, or still has it: that removal is not decided.
            Ok(journal) if Some(journal.folder) == number => {
                return Err(format!(
                    "what a removal set aside cannot be put back yet. Close what has a file of it open, and try again. {} lists it.",
                    file.display()
                ));
            }
            Ok(_) => {}
            // Whose it is cannot be told, but what it holds of this benchmark can be seen.
            Err(why) => {
                if let Some((aside, work)) = aside_of(&folder, &file)? {
                    let prefix = file.file_stem().unwrap_or_default().to_string_lossy();
                    return Err(format!(
                        "a journal of a removal cannot be read, and it set aside work of this benchmark: {} was {}. Mend the journal, {}. Without that, give their names back to this and to all else whose name starts with {REMOVING}{prefix}, also in the folders of Claude Code and Codex, and then delete the journal. {why}",
                        aside.display(),
                        work.display(),
                        file.display()
                    ));
                }
            }
        }
    }
    Ok(())
}

/// A folder around a work folder of the benchmark in `folder` that the removal of the journal in `file` set aside, as
/// it is named now and as it was: what it renames gets a name that starts with the journal's, and the work folder in one
/// of those keeps its own.
fn aside_of(folder: &Path, file: &Path) -> Result<Option<(PathBuf, PathBuf)>> {
    let name = file.file_stem().unwrap_or_default().to_string_lossy();
    let prefix = format!("{REMOVING}{name}-");
    let mut asides = entries(&work_root())?;
    asides.retain(|path| {
        path.file_name()
            .is_some_and(|name| name.to_string_lossy().starts_with(&prefix))
    });
    if asides.is_empty() {
        return Ok(None);
    }
    for dir in noted(folder)? {
        if let Some(work) = read_note(&dir).ok().flatten()
            && let (Some(name), Some(was)) = (work.file_name(), work.parent())
            && let Some(aside) = asides.iter().find(|a| a.join(name).exists())
        {
            return Ok(Some((aside.clone(), was.to_path_buf())));
        }
    }
    Ok(None)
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

fn listed(paths: &[PathBuf]) -> String {
    let names: Vec<String> = paths.iter().map(|p| p.display().to_string()).collect();
    names.join(", ")
}

fn replaced(paths: &[PathBuf]) -> String {
    format!(
        "these are no longer what the removal listed, or a link leads to them, so they are left as they are: {}",
        listed(paths)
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
        true => {
            aside!("{e}");
            "a file that its removal has to read cannot be read".into()
        }
        false => e,
    }
}

/// `path` as it is now, to be removed: none when nothing is there.
fn target(path: &Path, root: &Path) -> Result<Option<Target>> {
    match file_id(path) {
        Ok(id) => Ok(Some(Target {
            path: path.into(),
            root: root.into(),
            id,
        })),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(at(path)(e)),
    }
}

/// What goes beside the folder, as `Journal` lists it: the work folders that records give to this benchmark, whatever
/// its notes say, and the programs' records of sessions that are proven to be of one of them.
fn plan(folder: &Path, blind: bool) -> Result<(Vec<PathBuf>, Vec<Target>, Vec<Target>)> {
    let (mut work, mut targets, mut kept) = (Vec::new(), Vec::new(), Kept::default());
    for owned in owned::of_benchmark(folder, owned::created(folder))? {
        check_links(&owned.work)?;
        let dir = folder.join(&owned.of);
        kept.add(runner::session::kept(&dir, &owned.work, owned.sessions).map_err(unread(blind))?);
        // The project folder that Claude Code made for it may be left with nothing in it.
        kept.emptied
            .extend(claude::project_of(&owned.work.to_string_lossy()));
        if let Some(parent) = owned.work.parent() {
            targets.extend(target(parent, &work_root())?);
        }
        work.push(owned.work);
    }
    let of_program = |path: &PathBuf| match agent::root_of(path) {
        Some(root) => target(path, &root),
        None => Err(format!("{} is in no folder of a program", path.display())),
    };
    for file in &kept.files {
        targets.extend(of_program(file)?);
    }
    let mut emptied = Vec::new();
    for project in &kept.emptied {
        emptied.extend(of_program(project)?);
    }
    Ok((work, targets, emptied))
}

/// The work folders that notes name and no record gives to this benchmark or another one, with something left of them.
fn unowned(folder: &Path, work: &[PathBuf], blind: bool) -> Result<Vec<PathBuf>> {
    let mut found = Vec::new();
    for dir in noted(folder)? {
        let Some(named) = read_note(&dir).map_err(unread(blind))? else {
            continue;
        };
        if work.contains(&named) || matches!(owned::says(&named, &dir), Ok(Some(false))) {
            continue;
        }
        let kept = || runner::session::kept(&dir, &named, Vec::new()).map_err(unread(blind));
        if named.parent().is_some_and(Path::exists) || !kept()?.files.is_empty() {
            found.push(named);
        }
    }
    Ok(found)
}

/// Renames all that goes to its name aside, the benchmark folder last, which decides the removal: until then `finish`
/// renames all back. The error says what is in the way.
fn set_aside(journal: &Journal, folder: &Path, blind: bool) -> Result<()> {
    let in_the_way = |path: &Path, e: io::Error| {
        // What is told of a blind one names no run; the log has the whole path.
        if blind {
            aside!("{}: {e}", path.display());
        }
        let name = match path.file_name() {
            Some(_) if blind && path.parent().is_some_and(|p| p.ends_with("runs")) => {
                "a folder of a run".into()
            }
            Some(name) if blind => name.to_string_lossy().into_owned(),
            _ => path.display().to_string(),
        };
        match e.raw_os_error().is_some_and(|code| HELD.contains(&code)) {
            true => format!(
                "another program has {name} open or is running it. Close it, or a terminal or file window that stands in it, and try again. ({e})"
            ),
            false => format!(
                "Windows does not let {name} be listed or deleted. Close what uses it or put its permissions right, and try again. ({e})"
            ),
        }
    };
    // For the whole look, so that many held files do not add up.
    let mut patience = Duration::from_secs(2);
    let rename = |from: &Path, to: &Path, patience: &mut Duration| {
        match patiently(|| rename_new(from, to)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => {
                // What keeps a folder from a new name is most often a program that stands in it.
                let held = || (from.into(), io::Error::from_raw_os_error(HELD[0]));
                let (found, why) = taken(from, 0, patience).unwrap_or_else(held);
                Err(in_the_way(&found, why))
            }
            _ => Ok(()),
        }
    };
    for (n, target) in journal.targets.iter().enumerate() {
        rename(&target.path, &journal.aside(n), &mut patience)?;
    }
    // A program that runs from a folder does not keep it from a new name, and Windows deletes none that runs.
    let asides = journal.targets.iter().enumerate();
    let asides = asides.map(|(n, target)| (journal.aside(n), target.path.as_path()));
    for (now, was) in asides.chain([(folder.to_path_buf(), folder)]) {
        if let Some((found, why)) = taken(&now, SHARED, &mut patience) {
            let found = match found.strip_prefix(&now) {
                Ok(inside) if !inside.as_os_str().is_empty() => was.join(inside),
                _ => was.into(),
            };
            return Err(in_the_way(&found, why));
        }
    }
    // A project folder of Claude Code goes after the decision, once empty: one that will be is looked at before it.
    let ours = format!("{}-", journal.staged);
    for project in &journal.emptied {
        let others = fs::read_dir(&project.path).is_ok_and(|all| {
            all.flatten()
                .any(|entry| !entry.file_name().to_string_lossy().starts_with(&ours))
        });
        if !others && let Some((_, why)) = taken(&project.path, SHARED, &mut patience) {
            return Err(in_the_way(&project.path, why));
        }
    }
    rename(
        folder,
        &folder.with_file_name(&journal.staged),
        &mut patience,
    )
}

/// The first file or folder in `path`, itself too, that cannot be listed or that Windows would not let be deleted as it
/// is now, and why: it refuses the right to delete, as under its permissions or while a program holds it against
/// `share` or stands in it, or it is a program that runs. It changes nothing on disk. No link is followed.
fn taken(path: &Path, share: u32, patience: &mut Duration) -> Option<(PathBuf, io::Error)> {
    match look_at(path, share, patience) {
        Ok(found) => found,
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => Some((path.into(), e)),
    }
}

/// `taken`, with what is wrong with `path` itself as the error.
fn look_at(
    path: &Path,
    share: u32,
    patience: &mut Duration,
) -> io::Result<Option<(PathBuf, io::Error)>> {
    let found = fs::symlink_metadata(path)?;
    let link = is_link(path);
    if found.is_dir() && !link {
        let inside = within(patience, || {
            fs::read_dir(path)?
                .map(|entry| Ok(entry?.path()))
                .collect::<io::Result<Vec<_>>>()
        })?;
        for inside in inside {
            if let Some(found) = taken(&inside, share, patience) {
                return Ok(Some(found));
            }
        }
    }
    // To delete a read-only one, Windows also has to take that attribute off.
    let readonly = found.permissions().readonly();
    let rights = if readonly {
        DELETE | WRITE_ATTRIBUTES
    } else {
        DELETE
    };
    // A file is opened without these: where the account's rights to back up are on, as over ssh, they pass over the
    // permissions, which the deletion does not.
    let flags = match found.is_file() && !link {
        true => 0,
        false => BACKUP_SEMANTICS | OPEN_REPARSE_POINT,
    };
    within(patience, || {
        File::options()
            .access_mode(rights)
            .share_mode(share)
            .custom_flags(flags)
            .open(path)
    })?;
    if !found.is_file() || link {
        return Ok(None);
    }
    // Windows opens no program that runs for writing.
    if !readonly {
        let written = within(patience, || {
            File::options().write(true).share_mode(share).open(path)
        });
        match written {
            Err(e) if e.raw_os_error() == Some(DENIED) => {}
            written => return written.map(|_| None),
        }
    }
    // Where that open is refused for another reason, it says nothing: then who uses the file is asked.
    within(patience, || match is_used(path) {
        true => Err(io::Error::from_raw_os_error(HELD[0])),
        false => Ok(None),
    })
}

/// What is at `path` now, where the journal listed what had the number `id`.
fn look(root: &Path, path: &Path, id: FileId) -> Result<Found> {
    let mut way = path.ancestors().take_while(|part| part.starts_with(root));
    if way.any(is_link) {
        return Ok(Found::Other);
    }
    match file_id(path) {
        Ok(found) if found == id => Ok(Found::Same),
        Ok(_) => Ok(Found::Other),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Found::Gone),
        Err(e) => Err(at(path)(e)),
    }
}

/// Works off the journal in `file`. Where the benchmark folder is, told by its number, says how far the removal got:
/// with its own name nothing is decided, and all that was renamed aside is put back; with the new one all is deleted, of
/// each only what is still the very thing that was listed, and what is not is given. Nowhere, nothing is touched. The
/// journal stays while anything is left to do.
fn finish(store: &Store, file: &Path, journal: &Journal) -> Result<Vec<PathBuf>> {
    let prefix = format!("{REMOVING}{}-", journal.id);
    if !journal.staged.starts_with(&prefix) || journal.staged.contains(['/', '\\']) {
        return Err(format!("{} names no folder of a removal", file.display()));
    }
    let benchmark = store.experiment_dir(&journal.id);
    let staged = benchmark.with_file_name(&journal.staged);
    // A link with that name is not the folder, wherever it leads.
    let decided = !is_link(&staged)
        && match file_id(&staged) {
            Ok(found) => found == journal.folder,
            Err(e) if e.kind() == io::ErrorKind::NotFound => false,
            Err(e) => return Err(at(&staged)(e)),
        };
    let mut others = Vec::new();
    if decided {
        let mut delete = |root: &Path, path: &Path, id, how: fn(&Path) -> Result<()>| match look(
            root, path, id,
        )? {
            Found::Gone => Ok(()),
            Found::Same => how(path),
            Found::Other => {
                others.push(path.to_path_buf());
                Ok(())
            }
        };
        // It stops at the first that fails: the record that proves a session goes only after all else of it.
        for (n, target) in journal.targets.iter().enumerate() {
            delete(&target.root, &journal.aside(n), target.id, remove_whole)?;
        }
        for project in &journal.emptied {
            delete(&project.root, &project.path, project.id, remove_empty)?;
        }
        for work in &journal.work {
            owned::clear_of(work, journal.folder);
        }
        delete(&staged, &staged, journal.folder, remove_whole)?;
    } else if find(store, journal.folder)?.is_some() {
        // Also after the last step of a removal, when nothing is left to put back.
        for (n, target) in journal.targets.iter().enumerate().rev() {
            let aside = journal.aside(n);
            match look(&target.root, &aside, target.id)? {
                Found::Gone => {}
                Found::Same => {
                    patiently(|| rename_new(&aside, &target.path)).map_err(at(&target.path))?
                }
                Found::Other => others.push(aside),
            }
        }
    } else {
        let mut left = Vec::new();
        for (n, target) in journal.targets.iter().enumerate() {
            let aside = journal.aside(n);
            if matches!(look(&target.root, &aside, target.id)?, Found::Same) {
                left.push(format!("{} as {}", target.path.display(), aside.display()));
            }
        }
        if !left.is_empty() {
            return Err(format!(
                "\"{}\": its removal can be neither finished nor undone, as its folder is not found under its name or as {}. Nothing was touched. Give these their names back, or delete them, and then delete {}: {}",
                journal.id,
                journal.staged,
                file.display(),
                left.join(", ")
            ));
        }
    }
    remove_whole(file)?;
    // The benchmark is gone, so its lock is of no more use; who waits for it finds no folder.
    if !benchmark.exists() {
        let holds = store.experiment_dir(worker::HOLDS);
        let _ = fs::remove_file(holds.join(format!("{}.hold", journal.id)));
    }
    Ok(others)
}
