//! The reviews of an experiment on disk, and who can review.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::figures::Counts;
use crate::files::{at, entries, read_json, write_json};
use crate::providers::provider_of;
use crate::store::EFFORTS;
use crate::{MODELS, OfferedReviewer, Result, Review, ReviewState, Reviewer, Store};

/// Sessions of one review. Each scores every result.
pub const PASSES: u32 = 3;

/// The most sessions of one review: an answer that does not fit is asked for once again.
pub const MOST_SESSIONS: u32 = 2 * PASSES;

/// The effort of a reviewer when none is said.
const EFFORT: &str = "high";

/// The reviewers to offer, the default first: `MODELS`. Any other full id of either provider is accepted too.
pub fn reviewers() -> Vec<OfferedReviewer> {
    MODELS
        .iter()
        .map(|model| OfferedReviewer {
            title: model.title,
            reviewer: Reviewer {
                model: model.id.into(),
                effort: EFFORT.into(),
            },
        })
        .collect()
}

impl Default for Reviewer {
    fn default() -> Self {
        Self {
            model: MODELS[0].id.into(),
            effort: EFFORT.into(),
        }
    }
}

pub fn check(reviewer: &Reviewer) -> Result<()> {
    provider_of(&reviewer.model)?;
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
            sessions: 0,
            scores: Vec::new(),
        },
    )?;
    Ok(id)
}

/// Gives a review whose runner did not start a reason, so that only `Store::start` does it later.
pub fn did_not_start(experiment: &Path, id: &str, why: &str) {
    let Some(mut review) = read(experiment)
        .ok()
        .and_then(|all| all.into_iter().find(|r| r.id == id))
    else {
        return;
    };
    if review.state == ReviewState::Waiting && review.reason.is_empty() {
        review.reason = format!("Did not start: {why}");
        if let Err(e) = save(experiment, &review) {
            eprintln!("{e}");
        }
    }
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
