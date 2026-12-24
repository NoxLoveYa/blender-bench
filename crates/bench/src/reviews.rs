//! The reviews of an experiment on disk, and who can review.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::figures::Counts;
use crate::files::{at, entries, read_json, write_json};
use crate::store::{EFFORTS, is_model_id};
use crate::{OfferedReviewer, Result, Review, ReviewState, Reviewer, Store};

/// Sessions of one review. Each scores every result.
pub const PASSES: u32 = 3;

/// The effort of a reviewer when none is said.
const EFFORT: &str = "high";

const OFFERED: [(&str, &str); 4] = [
    ("claude-fable-5-2", "Fable 5.2"),
    ("claude-opus-5-6", "Opus 5.6"),
    ("claude-sonnet-5-6", "Sonnet 5.6"),
    ("claude-haiku-5-5", "Haiku 5.5"),
];

/// The reviewers to offer, the default first. Any other full Claude model id is accepted too.
pub fn reviewers() -> Vec<OfferedReviewer> {
    OFFERED
        .iter()
        .map(|&(model, title)| OfferedReviewer {
            title,
            reviewer: Reviewer {
                model: model.into(),
                effort: EFFORT.into(),
            },
        })
        .collect()
}

impl Default for Reviewer {
    fn default() -> Self {
        Self {
            model: OFFERED[0].0.into(),
            effort: EFFORT.into(),
        }
    }
}

pub fn check(reviewer: &Reviewer) -> Result<()> {
    let model = &reviewer.model;
    if !model.starts_with("claude-") || !is_model_id(model) {
        return Err(format!(
            "\"{model}\" is not a full Claude model id, such as {}",
            OFFERED[0].0
        ));
    }
    if !EFFORTS.contains(&reviewer.effort.as_str()) {
        return Err(format!("the effort is one of {}", EFFORTS.join(", ")));
    }
    Ok(())
}

/// `reviews/<id>/` of the experiment in this folder.
pub fn folder(experiment: &Path, id: &str) -> PathBuf {
    experiment.join("reviews").join(id)
}

/// `review-<n>`, so that they sort by when they were asked for.
fn number(folder: &Path) -> Option<u32> {
    let name = folder.file_name()?.to_str()?;
    name.strip_prefix("review-")?.parse().ok()
}

/// The reviews of the experiment in this folder, the newest last. A folder without `review.json` is half made.
pub fn read(experiment: &Path) -> Result<Vec<Review>> {
    let mut found: Vec<(u32, Review)> = Vec::new();
    for folder in entries(&experiment.join("reviews"))? {
        let file = folder.join("review.json");
        let Some(number) = number(&folder).filter(|_| file.is_file()) else {
            continue;
        };
        let mut review: Review = read_json(&file)?;
        review.id = format!("review-{number}");
        found.push((number, review));
    }
    found.sort_by_key(|(number, _)| *number);
    Ok(found.into_iter().map(|(_, review)| review).collect())
}

pub fn save(experiment: &Path, review: &Review) -> Result<()> {
    write_json(&folder(experiment, &review.id).join("review.json"), review)
}

/// A new review that waits, never over one that is there; gives its id.
pub fn add(experiment: &Path, reviewer: &Reviewer, by: &str) -> Result<String> {
    check(reviewer)?;
    let all = experiment.join("reviews");
    fs::create_dir_all(&all).map_err(at(&all))?;
    let mut n = entries(&all)?
        .iter()
        .filter_map(|f| number(f))
        .max()
        .unwrap_or(0);
    let id = loop {
        n += 1;
        let id = format!("review-{n}");
        match fs::create_dir(all.join(&id)) {
            Ok(()) => break id,
            // Another one took the number at the same moment.
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(at(&all)(e)),
        }
    };
    save(
        experiment,
        &Review {
            id: id.clone(),
            reviewer: reviewer.clone(),
            by: by.into(),
            state: ReviewState::Waiting,
            reason: String::new(),
            started: None,
            seconds: 0.0,
            cost_usd: 0.0,
            passes: 0,
            scores: Vec::new(),
        },
    )?;
    Ok(id)
}

/// `add` for a benchmark that is finished.
pub fn ask(store: &Store, id: &str, reviewer: &Reviewer, by: &str) -> Result<String> {
    if !Counts::of(&store.experiment(id)?).is_finished() {
        return Err(format!(
            "\"{id}\" is not finished: a review needs all its pictures"
        ));
    }
    add(&store.experiment_dir(id), reviewer, by)
}
