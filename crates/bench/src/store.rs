//! Reads cases, versions and experiments, and writes versions.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::files::{at, entries, patiently, read_json, write_json, write_new_json};
use crate::freeze::{check_case, commit_files, skills_repo};
use crate::providers::provider_of;
use crate::{
    Case, Damaged, Experiment, NewCase, Outcome, Result, Run, Skills, Store, Version, View,
    judgement, remove, reviews, worker,
};

pub const EFFORTS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];

/// `experiments/<id>/experiment.json`. It is written last: see `published`.
#[derive(Serialize, Deserialize)]
pub struct ExperimentFile {
    pub title: String,
    pub created: u64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub by: String,
    pub parallel: u32,
    #[serde(default)]
    pub human_first: bool,
    /// The runs are in an order that says nothing of the versions, as for a blind one. Absent for a blind one of 0.1.0,
    /// which built them in the order the versions were chosen.
    #[serde(default)]
    pub mixed: bool,
    pub case: String,
    pub versions: Vec<String>,
    /// Run ids in the order they are built.
    pub runs: Vec<String>,
}

/// An id is used as a file or folder name, so it must be a plain one that Windows keeps as written.
pub fn check_id(id: &str) -> Result<()> {
    let edge = |c: Option<char>| c.is_some_and(|c| c.is_ascii_alphanumeric());
    let plain = id.len() <= 80
        && edge(id.chars().next())
        && edge(id.chars().last())
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
    let stem = id
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let device = matches!(stem.as_str(), "con" | "prn" | "aux" | "nul")
        || (stem.len() == 4
            && (stem.starts_with("com") || stem.starts_with("lpt"))
            && stem.ends_with(|c: char| c.is_ascii_digit()));
    if plain && !device {
        Ok(())
    } else {
        Err(format!(
            "\"{id}\" is not a plain name: use letters, digits, - _ and ."
        ))
    }
}

impl Store {
    pub(crate) fn case_dir(&self, id: &str) -> PathBuf {
        self.root().join("cases").join(id)
    }

    pub(crate) fn version_file(&self, id: &str) -> PathBuf {
        self.root().join("versions").join(format!("{id}.json"))
    }

    pub(crate) fn experiment_dir(&self, id: &str) -> PathBuf {
        self.root().join("experiments").join(id)
    }
}

pub fn case(store: &Store, id: &str) -> Result<Case> {
    check_id(id)?;
    let mut case: Case = read_json(&store.case_dir(id).join("case.json"))?;
    case.id = id.into();
    Ok(case)
}

pub fn version(store: &Store, id: &str) -> Result<Version> {
    check_id(id)?;
    let mut version: Version = read_json(&store.version_file(id))?;
    version.id = id.into();
    Ok(version)
}

pub fn cases(store: &Store) -> Result<Vec<Case>> {
    entries(&store.root().join("cases"))?
        .into_iter()
        .filter(|folder| folder.join("case.json").is_file())
        .map(|folder| {
            case(
                store,
                &folder.file_name().unwrap_or_default().to_string_lossy(),
            )
        })
        .collect()
}

pub fn versions(store: &Store) -> Result<Vec<Version>> {
    entries(&store.root().join("versions"))?
        .into_iter()
        .filter(|file| file.extension().is_some_and(|e| e == "json"))
        .map(|file| {
            version(
                store,
                &file.file_stem().unwrap_or_default().to_string_lossy(),
            )
        })
        .collect()
}

/// It goes on a command line.
pub fn is_model_id(model: &str) -> bool {
    model.starts_with(|c: char| c.is_ascii_alphanumeric())
        && model
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_.[]".contains(c))
}

pub fn check_version(version: &Version) -> Result<()> {
    check_id(&version.id)?;
    provider_of(&version.model)?;
    if !EFFORTS.contains(&version.effort.as_str()) {
        return Err(format!("the effort is one of {}", EFFORTS.join(", ")));
    }
    Ok(())
}

pub fn save_version(store: &Store, version: &Version) -> Result<()> {
    check_version(version)?;
    let folder = store.root().join("versions");
    std::fs::create_dir_all(&folder).map_err(at(&folder))?;
    write_json(&store.version_file(&version.id), version)
}

/// `BLENDER_BENCH_ROOT`, else the nearest folder with the cases and versions over the exe, over the source it was built
/// from (the exe can be anywhere), or over the current folder.
pub fn find_root() -> Option<PathBuf> {
    if let Some(root) = std::env::var_os("BLENDER_BENCH_ROOT") {
        return Some(root.into());
    }
    let built_from = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let starts = [
        std::env::current_exe(),
        Ok(built_from),
        std::env::current_dir(),
    ];
    starts.iter().flatten().find_map(|start| {
        let holds =
            |folder: &&Path| folder.join("cases").is_dir() && folder.join("versions").is_dir();
        start.ancestors().find(holds).map(Path::to_path_buf)
    })
}

/// Copies the files into `cases/<id>/`; `case.json` comes last, so that nobody sees half a case.
pub fn add_case(store: &Store, new: &NewCase) -> Result<Case> {
    check_id(&new.id)?;
    if new.title.trim().is_empty() {
        return Err("a case needs a title".into());
    }
    let prompt = fs::read_to_string(&new.prompt).map_err(at(&new.prompt))?;
    if prompt.trim().is_empty() {
        return Err(format!("{} is empty", new.prompt.display()));
    }
    // Each reference file once, and no two under one name.
    let mut refs: Vec<(PathBuf, String)> = Vec::new();
    let mut name_of = |file: &Path| -> Result<String> {
        if !file.is_file() {
            return Err(format!("{} is not a file", file.display()));
        }
        // A symlink leads elsewhere than its path says. A file of OneDrive is none, though it is a reparse point.
        if fs::symlink_metadata(file).is_ok_and(|m| m.is_symlink()) {
            return Err(format!(
                "{} is a link: give the file that it leads to",
                file.display()
            ));
        }
        let name = file
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let full = std::path::absolute(file).map_err(at(file))?;
        match refs.iter().find(|(_, n)| n.eq_ignore_ascii_case(&name)) {
            Some((other, n)) if *other == full => Ok(n.clone()),
            Some(_) => Err(format!("two reference files are called {name}")),
            None => {
                refs.push((full, name.clone()));
                Ok(name)
            }
        }
    };
    let mut views: Vec<View> = new.views.clone();
    for view in &mut views {
        if let Some(file) = &view.reference {
            // Written with `/`, as in a case made by hand.
            view.reference = Some(format!("refs/{}", name_of(file)?).into());
        }
    }
    for file in &new.refs {
        name_of(file)?;
    }
    let case = Case {
        id: new.id.clone(),
        title: new.title.clone(),
        minutes: new.minutes,
        views,
    };

    let all = store.root().join("cases");
    fs::create_dir_all(&all).map_err(at(&all))?;
    let folder = store.case_dir(&new.id);
    fs::create_dir(&folder).map_err(|e| match e.kind() {
        io::ErrorKind::AlreadyExists => format!("the case \"{}\" is there already", new.id),
        _ => at(&folder)(e),
    })?;
    let filled = (|| {
        let target = folder.join("prompt.md");
        fs::write(&target, &prompt).map_err(at(&target))?;
        if !refs.is_empty() {
            let inside = folder.join("refs");
            fs::create_dir(&inside).map_err(at(&inside))?;
            for (file, name) in &refs {
                fs::copy(file, inside.join(name)).map_err(at(file))?;
            }
        }
        check_case(&case, &folder)?;
        write_json(&folder.join("case.json"), &case)
    })();
    if filled.is_err() {
        let _ = fs::remove_dir_all(&folder);
    }
    filled.map(|()| case)
}

/// A new version file; one that is there is not changed. The skills it names must be there.
pub fn add_version(store: &Store, version: &Version) -> Result<()> {
    check_version(version)?;
    if version.title.trim().is_empty() {
        return Err("a version needs a title".into());
    }
    match &version.skills {
        Skills::None => {}
        Skills::WorkingCopy => {
            let skills = skills_repo()?.join("skills");
            if !skills.is_dir() {
                return Err(format!("{} is not there", skills.display()));
            }
        }
        Skills::Commit(commit) => {
            commit_files(&skills_repo()?, commit)?;
        }
    }
    let folder = store.root().join("versions");
    fs::create_dir_all(&folder).map_err(at(&folder))?;
    write_new_json(&store.version_file(&version.id), version)
}

/// None there is no error: another window may have removed it.
pub fn remove_version(store: &Store, id: &str) -> Result<()> {
    check_id(id)?;
    let file = store.version_file(id);
    match patiently(|| fs::remove_file(&file)) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(at(&file)(e)),
        _ => Ok(()),
    }
}

/// Leaves the sign that the experiment in this folder was made to the end, for when `experiment.json` is lost later.
pub fn mark_published(folder: &Path) {
    // Without it that file is still the sign, so a failure is no failure to make the experiment.
    if let Err(e) = fs::File::create(folder.join(worker::LOCK)) {
        aside!("{}: {e}", folder.display());
    }
}

/// Whether it was made to the end, and so is listed, damaged or not: `experiment.json` is written last, and only an
/// experiment that had it gets the lock of its runners.
pub fn published(folder: &Path) -> bool {
    folder.join("experiment.json").is_file() || folder.join(worker::LOCK).is_file()
}

/// The ids of all experiments, also of those that do not read.
pub fn ids(store: &Store) -> Result<Vec<String>> {
    let folders = entries(&store.root().join("experiments"))?.into_iter();
    Ok(folders
        .filter(|folder| published(folder) && !remove::being_removed(folder))
        .map(|folder| {
            folder
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        })
        .collect())
}

/// All experiments, newest first, and apart the folders that do not read, with why.
pub fn scan(store: &Store) -> Result<(Vec<Experiment>, Vec<Damaged>)> {
    let (mut all, mut damaged) = (Vec::new(), Vec::new());
    for id in ids(store)? {
        match experiment(store, &id) {
            Ok(found) => all.push(found),
            // One that was removed since it was listed is not damaged.
            Err(error) if published(&store.experiment_dir(&id)) => {
                damaged.push(Damaged { id, error });
            }
            Err(_) => {}
        }
    }
    all.sort_by(|a, b| (b.created, &b.id).cmp(&(a.created, &a.id)));
    Ok((all, damaged))
}

pub fn experiments(store: &Store) -> Result<Vec<Experiment>> {
    // A damaged one does not hide the others; `experiment` still says what is wrong with it.
    let (all, damaged) = scan(store)?;
    for Damaged { id, error } in damaged {
        aside!("experiment {id} is left out: {error}");
    }
    Ok(all)
}

/// `Store::hides_names`.
pub fn hides_names(store: &Store, id: &str) -> bool {
    // As Windows finds the folder, whatever the case of the letters.
    if ids(store).is_ok_and(|all| !all.iter().any(|known| known.eq_ignore_ascii_case(id))) {
        return false;
    }
    if let Ok(found) = experiment(store, id) {
        return found.hides_names();
    }
    let folder = store.experiment_dir(id);
    let judgement = judgement::read(&folder).ok().flatten();
    let decided = judgement.is_some_and(|j| j.ranked.is_some() || j.skipped.is_some());
    let file = read_json::<ExperimentFile>(&folder.join("experiment.json"));
    !decided && file.map_or(true, |file| file.human_first)
}

pub fn experiment(store: &Store, id: &str) -> Result<Experiment> {
    check_id(id)?;
    let folder = store.experiment_dir(id);
    let file: ExperimentFile = read_json(&folder.join("experiment.json"))?;
    let case_dir = folder.join("case");
    let mut case: Case = read_json(&case_dir.join("case.json"))?;
    case.id = file.case;
    let versions = file
        .versions
        .iter()
        .map(|id| {
            check_id(id)?;
            let mut version: Version =
                read_json(&folder.join("versions").join(id).join("version.json"))?;
            version.id = id.clone();
            Ok(version)
        })
        .collect::<Result<Vec<_>>>()?;
    let runs = file
        .runs
        .into_iter()
        .map(|id| {
            check_id(&id)?;
            let dir = folder.join("runs").join(&id);
            let (version, number) = id
                .rsplit_once('-')
                .and_then(|(version, number)| Some((version.to_string(), number.parse().ok()?)))
                .ok_or_else(|| format!("\"{id}\" is not a run id"))?;
            let outcome_file = dir.join("outcome.json");
            let outcome = if outcome_file.is_file() {
                read_json(&outcome_file)?
            } else {
                Outcome::default()
            };
            Ok(Run {
                id,
                version,
                number,
                dir,
                outcome,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let scored: Vec<String> = reviews::scored(&runs).map(|r| r.id.clone()).collect();
    let mut reviews = reviews::read(&folder, Some(&scored))?;
    reviews::drop_refused(&folder, &mut reviews);
    Ok(Experiment {
        id: id.into(),
        title: file.title,
        created: file.created,
        by: file.by,
        parallel: file.parallel,
        case,
        versions,
        runs,
        case_dir,
        reviews,
        human_first: file.human_first,
        mixed: file.mixed,
        judgement: judgement::read(&folder)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_damaged_experiment_is_left_out() {
        let root = std::env::temp_dir().join(format!("bench-damaged-{}", std::process::id()));
        for (id, json) in [
            (
                "good",
                r#"{"title":"","created":1,"parallel":1,"case":"c","versions":[],"runs":[]}"#,
            ),
            ("bad", "{"),
        ] {
            let folder = root.join("experiments").join(id);
            std::fs::create_dir_all(folder.join("case")).unwrap();
            std::fs::write(folder.join("experiment.json"), json).unwrap();
            std::fs::write(
                folder.join("case/case.json"),
                r#"{"title":"","minutes":1,"views":[]}"#,
            )
            .unwrap();
        }
        let store = Store::open(&root).unwrap();
        let listed: Vec<String> = experiments(&store)
            .unwrap()
            .into_iter()
            .map(|e| e.id)
            .collect();
        let bad = experiment(&store, "bad");
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(listed, ["good"]);
        assert!(bad.is_err());
    }

    #[test]
    fn an_old_experiment_reads_and_reviews_are_only_added() {
        let root = std::env::temp_dir().join(format!("bench-old-{}", std::process::id()));
        let folder = root.join("experiments/old");
        std::fs::create_dir_all(folder.join("case")).unwrap();
        // As written before there were reviews.
        std::fs::write(
            folder.join("experiment.json"),
            r#"{"title":"Old","created":1,"by":"","parallel":1,"case":"c","versions":[],"runs":[]}"#,
        )
        .unwrap();
        std::fs::write(
            folder.join("case/case.json"),
            r#"{"title":"","minutes":1,"views":[]}"#,
        )
        .unwrap();
        let store = Store::open(&root).unwrap();
        let old = experiment(&store, "old").unwrap();

        let reviewer = crate::Reviewer::default();
        // By number: `review-10` is after `review-2`.
        let added: Vec<String> = (0..10)
            .map(|_| reviews::add(&folder, &reviewer, "x").unwrap())
            .collect();
        // Half made, and one with only what it must have.
        std::fs::create_dir_all(folder.join("reviews/review-11")).unwrap();
        std::fs::write(
            folder.join("reviews/review-1/review.json"),
            r#"{"reviewer":{"model":"claude-opus-5-6","effort":"low"}}"#,
        )
        .unwrap();
        let next = reviews::add(&folder, &reviewer, "x").unwrap();
        let read = experiment(&store, "old").unwrap().reviews;
        std::fs::remove_dir_all(&root).unwrap();
        assert!(old.reviews.is_empty());
        // As written before there was an owner's ranking.
        assert!(!old.human_first && old.judgement.is_none() && !old.hides_names());
        assert_eq!(
            (added[0].as_str(), next.as_str()),
            ("review-1", "review-12")
        );
        let ids: Vec<&str> = read.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids[1..3], ["review-2", "review-3"]);
        assert_eq!(ids[9..], ["review-10", "review-12"]);
        assert_eq!(read[0].reviewer.effort, "low");
        assert_eq!(read[0].state, crate::ReviewState::Waiting);
    }

    #[test]
    fn ids_are_plain_names() {
        for good in ["smoke", "opus-4.6_high", "a"] {
            assert!(check_id(good).is_ok(), "{good}");
        }
        for bad in [
            "", ".", "..", "a/b", r"a\b", "C:x", "a.", "a ", "-rf", "nul", "COM1.txt", "é",
        ] {
            assert!(check_id(bad).is_err(), "{bad}");
        }
    }
}
