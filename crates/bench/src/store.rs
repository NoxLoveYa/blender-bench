//! Reads cases, versions and experiments, and writes versions.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::files::{at, entries, read_json, write_json};
use crate::{Case, Experiment, Outcome, Result, Run, Store, Version};

pub const EFFORTS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];

/// `experiments/<id>/experiment.json`. It is written last, so a folder without it is half made.
#[derive(Serialize, Deserialize)]
pub struct ExperimentFile {
    pub title: String,
    pub created: u64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub by: String,
    pub parallel: u32,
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

pub fn check_version(version: &Version) -> Result<()> {
    check_id(&version.id)?;
    let model = &version.model;
    // It goes on a command line.
    if !model.starts_with(|c: char| c.is_ascii_alphanumeric())
        || !model
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_.[]".contains(c))
    {
        return Err(format!("\"{model}\" is not a model id"));
    }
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

pub fn experiments(store: &Store) -> Result<Vec<Experiment>> {
    let mut all = entries(&store.root().join("experiments"))?
        .into_iter()
        .filter(|folder| folder.join("experiment.json").is_file())
        // A damaged one does not hide the others; `experiment` still says what is wrong with it.
        .filter_map(|folder| {
            let id = folder.file_name().unwrap_or_default().to_string_lossy();
            experiment(store, &id)
                .inspect_err(|e| eprintln!("experiment {id} is left out: {e}"))
                .ok()
        })
        .collect::<Vec<_>>();
    all.sort_by(|a, b| (b.created, &b.id).cmp(&(a.created, &a.id)));
    Ok(all)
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
