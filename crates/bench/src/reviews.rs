//! The reviews of an experiment on disk, and who can review.

use std::path::Path;

use crate::files::{entries, read_json};
use crate::{OfferedReviewer, Result, Review, Reviewer};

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
