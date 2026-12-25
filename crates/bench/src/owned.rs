//! Whose a work folder is: one record for each in `owners` of the state folder, not near the work folder, where a
//! session would come across the name of its run. It is there from before the folder is made until the folder and the
//! program's record of its session are gone.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::Result;
use crate::files::{
    FileId, at, entries, file_id, patiently, read_json, real_path, write_durable_json,
};
use crate::places::state_dir;
use crate::runner::{named, work_root};
use crate::store::ExperimentFile;

#[derive(Serialize, Deserialize)]
struct Owner {
    /// The two random names of the work folder, as in the name of the record: one that says others is the record of no
    /// folder. Empty, and `folder` none, where the drive gives folders no number, as exFAT: that record says `store` and
    /// `id` instead, which is enough to go on with a build, and not to remove anything.
    #[serde(default)]
    work: String,
    /// The folder of the benchmark: a rename of it or of its store keeps its number, a copy has another one.
    folder: Option<FileId>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    store: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    id: String,
    /// When the benchmark was made.
    created: u64,
    /// Its run or review: `runs/<run>` or `reviews/<review>`.
    of: String,
    /// The sessions of the work in this folder, kept here before the note and the logs that name them go.
    #[serde(default)]
    sessions: Vec<String>,
}

/// A work folder that a record gives to a benchmark.
pub struct Owned {
    pub work: PathBuf,
    /// Its run or review, from the folder of the benchmark.
    pub of: String,
    pub sessions: Vec<String>,
}

fn records() -> PathBuf {
    state_dir().join("owners")
}

/// `<a>\<b>` of the work folder `…\<a>\<b>`.
fn names(work: &Path) -> String {
    let name = |path: Option<&Path>| {
        let name = path.and_then(Path::file_name).unwrap_or_default();
        name.to_string_lossy().into_owned()
    };
    format!("{}\\{}", name(work.parent()), name(Some(work)))
}

/// That of the work folder `…\<a>\<b>` is `<a>-<b>.json`.
fn record_of(work: &Path) -> PathBuf {
    records().join(format!("{}.json", names(work).replace('\\', "-")))
}

/// The folder of the benchmark that the folder of a run or review is in, and `of` of the record.
fn split(part: &Path) -> Option<(&Path, String)> {
    let kind = part.parent()?;
    let of = format!(
        "{}/{}",
        kind.file_name()?.to_str()?,
        part.file_name()?.to_str()?
    );
    Some((kind.parent()?, of))
}

/// When the benchmark in this folder was made; none when its file does not say.
pub fn created(benchmark: &Path) -> Option<u64> {
    let file = read_json::<ExperimentFile>(&benchmark.join("experiment.json"));
    file.ok().map(|file| file.created)
}

/// Says that `work` is of the run or review in `part`. Before the folder is made.
pub fn record(work: &Path, part: &Path) -> Result<()> {
    let (benchmark, of) =
        split(part).ok_or_else(|| format!("{} is no run or review", part.display()))?;
    let file: ExperimentFile = read_json(&benchmark.join("experiment.json"))?;
    let mut owner = Owner {
        work: names(work),
        folder: file_id(benchmark).ok(),
        store: String::new(),
        id: String::new(),
        created: file.created,
        of,
        sessions: Vec::new(),
    };
    if owner.folder.is_none()
        && let (Some(store), Some(id)) = (
            benchmark.parent().and_then(Path::parent),
            benchmark.file_name(),
        )
    {
        owner.work.clear();
        owner.store = real_path(store);
        owner.id = id.to_string_lossy().into_owned();
    }
    let records = records();
    fs::create_dir_all(&records).map_err(at(&records))?;
    write_durable_json(&record_of(work), &owner)
}

fn read(work: &Path) -> Result<Option<Owner>> {
    let file = record_of(work);
    if !file.try_exists().map_err(at(&file))? {
        return Ok(None);
    }
    read_json(&file).map(Some)
}

/// Whether `owner`, the record under the name of `work`, gives it to the run or review in `part`.
fn gives(owner: &Owner, work: &Path, part: &Path) -> Result<bool> {
    let Some((benchmark, of)) = split(part) else {
        return Ok(false);
    };
    if owner.of != of || created(benchmark).is_some_and(|created| created != owner.created) {
        return Ok(false);
    }
    Ok(match owner.folder {
        Some(folder) => {
            owner.work == names(work) && file_id(benchmark).map_err(at(benchmark))? == folder
        }
        // It does not say which folder: only the one that is where it says.
        None => {
            let said = Path::new(&owner.store).join("experiments").join(&owner.id);
            owner.work.is_empty() && real_path(&said) == real_path(benchmark)
        }
    })
}

/// Whether the record of `work` gives it to the run or review in `part`, and not to another one or to nobody. None
/// without a record.
pub fn says(work: &Path, part: &Path) -> Result<Option<bool>> {
    read(work)?
        .map(|owner| gives(&owner, work, part))
        .transpose()
}

/// The work folders that records give to the benchmark in `folder`.
pub fn of_benchmark(folder: &Path, created: Option<u64>) -> Result<Vec<Owned>> {
    let (benchmark, work_root) = (file_id(folder).map_err(at(folder))?, work_root());
    let mut found = Vec::new();
    for file in entries(&records())? {
        let Some(name) = file
            .file_name()
            .and_then(|name| name.to_str()?.strip_suffix(".json"))
        else {
            continue;
        };
        let Some(work) = named(&work_root, &name.replace('-', "\\")) else {
            continue;
        };
        // A damaged one gives its folder to nobody.
        let owner: Owner = match read_json(&file) {
            Ok(owner) => owner,
            Err(e) => {
                aside!("{e}");
                continue;
            }
        };
        if owner.folder == Some(benchmark)
            && owner.work == names(&work)
            && created.is_none_or(|created| created == owner.created)
        {
            found.push(Owned {
                work,
                of: owner.of,
                sessions: owner.sessions,
            });
        }
    }
    Ok(found)
}

/// The sessions that are kept with the record of `work`.
pub fn sessions(work: &Path) -> Result<Vec<String>> {
    Ok(read(work)?.map_or_else(Vec::new, |owner| owner.sessions))
}

/// Keeps these sessions of the run or review in `part` with the record of its work folder, before the note and the logs
/// that name them go: a removal finds their transcripts by them. Not in a record that does not give the folder to it,
/// nor in a damaged one, which gives it to nobody.
pub fn remember(work: &Path, part: &Path, sessions: Vec<String>) -> Result<()> {
    let file = record_of(work);
    let bytes = match patiently(|| fs::read(&file)) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(at(&file)(e)),
    };
    let Ok(mut owner) = serde_json::from_slice::<Owner>(&bytes) else {
        return Ok(());
    };
    if !gives(&owner, work, part)? {
        return Ok(());
    }
    let before = owner.sessions.len();
    for session in sessions {
        if !owner.sessions.contains(&session) {
            owner.sessions.push(session);
        }
    }
    if owner.sessions.len() == before {
        return Ok(());
    }
    write_durable_json(&file, &owner)
}

/// `clear`, only of a record that still gives the folder to the benchmark with this number.
pub fn clear_of(work: &Path, benchmark: FileId) {
    if read(work).is_ok_and(|owner| owner.is_some_and(|owner| owner.folder == Some(benchmark))) {
        clear(work);
    }
}

/// Once the folder and what was kept of its session are gone. One that cannot be removed now does no harm.
pub fn clear(work: &Path) {
    let file = record_of(work);
    match patiently(|| fs::remove_file(&file)) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => aside!("{}", at(&file)(e)),
        _ => {}
    }
}
