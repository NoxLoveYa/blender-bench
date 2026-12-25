//! Whose a work folder is: one record for each in `owners` of the state folder, not near the work folder, where a
//! session would come across the name of its run. It is there from before the folder is made until the folder and the
//! program's record of its session are gone.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::Result;
use crate::files::{at, entries, patiently, read_json, real_path, write_json};
use crate::places::state_dir;
use crate::runner::{named, work_root};
use crate::store::ExperimentFile;

#[derive(Serialize, Deserialize)]
struct Owner {
    /// The store of the benchmark, as it really is.
    store: String,
    id: String,
    /// When the benchmark was made.
    created: u64,
    /// Its run or review: `runs/<run>` or `reviews/<review>`.
    of: String,
}

fn records() -> PathBuf {
    state_dir().join("owners")
}

/// That of the work folder `…/<a>/<b>` is `<a>-<b>.json`.
fn record_of(work: &Path) -> PathBuf {
    let name = |path: Option<&Path>| {
        let name = path.and_then(Path::file_name).unwrap_or_default();
        name.to_string_lossy().into_owned()
    };
    records().join(format!("{}-{}.json", name(work.parent()), name(Some(work))))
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
    let store = benchmark.parent().and_then(Path::parent);
    let id = benchmark.file_name();
    let (Some(store), Some(id)) = (store, id) else {
        return Err(format!("{} is in no store", part.display()));
    };
    let owner = Owner {
        store: real_path(store),
        id: id.to_string_lossy().into_owned(),
        created: file.created,
        of,
    };
    let records = records();
    fs::create_dir_all(&records).map_err(at(&records))?;
    write_json(&record_of(work), &owner)
}

fn read(work: &Path) -> Result<Option<Owner>> {
    let file = record_of(work);
    if !file.try_exists().map_err(at(&file))? {
        return Ok(None);
    }
    read_json(&file).map(Some)
}

/// Whether the run or review in `part` may use the work folder that its note names: not when its record gives it to
/// another. One without a record was made by 0.1.0.
pub fn allows(work: &Path, part: &Path) -> Result<bool> {
    let Some(owner) = read(work)? else {
        return Ok(true);
    };
    let Some((benchmark, of)) = split(part) else {
        return Ok(false);
    };
    if owner.of != of || created(benchmark).is_some_and(|created| created != owner.created) {
        return Ok(false);
    }
    let recorded = Path::new(&owner.store).join("experiments").join(&owner.id);
    // Its own, or one whose folder or store was renamed or moved since. A copy is neither: the first one is there.
    Ok(real_path(&recorded) == real_path(benchmark) || !recorded.is_dir())
}

/// The work folders that records give to the benchmark `id` of the store in `root`, each with its `of`.
pub fn of_benchmark(root: &Path, id: &str, created: Option<u64>) -> Result<Vec<(PathBuf, String)>> {
    let (store, work_root) = (real_path(root), work_root());
    let mut found = Vec::new();
    for file in entries(&records())? {
        let Some(names) = file
            .file_name()
            .and_then(|name| name.to_str()?.strip_suffix(".json"))
        else {
            continue;
        };
        let Some(work) = named(&work_root, &names.replace('-', "\\")) else {
            continue;
        };
        // A damaged one gives its folder to nobody.
        let owner: Owner = match read_json(&file) {
            Ok(owner) => owner,
            Err(e) => {
                eprintln!("{e}");
                continue;
            }
        };
        if owner.store == store
            && owner.id.eq_ignore_ascii_case(id)
            && created.is_none_or(|created| created == owner.created)
        {
            found.push((work, owner.of));
        }
    }
    Ok(found)
}

/// Once the folder and what was kept of its session are gone. One that cannot be removed now does no harm.
pub fn clear(work: &Path) {
    let file = record_of(work);
    match patiently(|| fs::remove_file(&file)) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => eprintln!("{}", at(&file)(e)),
        _ => {}
    }
}
