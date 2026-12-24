//! The reviews of an experiment on disk, and who can review.

use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::figures::Counts;
use crate::files::{at, entries, read_json, write_json};
use crate::providers::provider_of;
use crate::store::EFFORTS;
use crate::{
    MODELS, OfferedReviewer, Result, Review, ReviewState, Reviewer, Run, State, Store, agent,
    runner, worker,
};

/// Sessions of one review. Each scores every result.
pub const PASSES: u32 = 3;

/// The most sessions of one review, over every start of it: an answer that does not fit is asked for once again.
pub const MOST_SESSIONS: u32 = 2 * PASSES;

/// The effort of a reviewer when none is said.
const EFFORT: &str = "high";

/// Why a review waits while its request is not admitted: no worker takes up one that waits for a reason.
const ASKED: &str = "Not started yet";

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
    let n: u32 = name.strip_prefix("review-")?.parse().ok()?;
    // Only as it is written here: `review-01` would be a second `review-1`.
    (n > 0 && name == format!("review-{n}")).then_some(n)
}

/// Why a review that is spent waits. Also said of one of an older program, which did not count its sessions.
pub fn spent_reason() -> String {
    format!(
        "None of its {MOST_SESSIONS} sessions is left to get {PASSES} usable answers. Ask for a new review to try again."
    )
}

/// The runs that a review scores: a failed one has no pictures, it counts 0 and is not shown.
pub fn scored(runs: &[Run]) -> impl Iterator<Item = &Run> {
    runs.iter().filter(|r| r.outcome.state == State::Done)
}

/// The share, 0 to 1, of the input of the review's sessions that came from the prompt cache; `experiment` is its
/// folder. From the logs that are there; None when they do not say.
pub fn cached(experiment: &Path, review: &Review) -> Option<f64> {
    let (mut cached, mut all) = (0, 0);
    for log in entries(&folder(experiment, &review.id)).ok()? {
        if !log.to_string_lossy().ends_with(".log.jsonl") {
            continue;
        }
        // Each log is of a session of its own.
        let log = String::from_utf8_lossy(&fs::read(log).ok()?).into_owned();
        let (read, input) = agent::input_tokens(&review.reviewer.model, &[log]).ok()?;
        (cached, all) = (cached + read, all + input);
    }
    agent::share((cached, all))
}

fn passes_on_disk(review: &Path) -> u32 {
    (1..=PASSES)
        .filter(|n| review.join(format!("pass-{n}.json")).is_file())
        .count() as u32
}

/// For a `review.json` from before `sessions`. A lower bound: then a pass done again wrote over its log.
fn sessions_on_disk(review: &Path) -> Result<u32> {
    let logs = entries(review)?
        .iter()
        .filter_map(|file| file.file_name()?.to_str())
        .filter(|name| name.starts_with("pass-") && name.ends_with(".log.jsonl"))
        .count() as u32;
    Ok(logs.max(passes_on_disk(review)))
}

fn read_one(folder: &Path, file: &Path, runs: Option<&[String]>) -> Result<Review> {
    let value: Value = read_json(file)?;
    let counted = value.get("sessions").is_some();
    let mut review: Review =
        serde_json::from_value(value).map_err(|e| format!("{}: {e}", file.display()))?;
    if !counted {
        review.sessions = sessions_on_disk(folder)?;
        // A lower bound is not enough to go on with: it may have used them all.
        if review.state != ReviewState::Done {
            review.sessions = review.sessions.max(MOST_SESSIONS);
        }
    }
    if review.state != ReviewState::Done && review.sessions >= MOST_SESSIONS {
        // A crash can come before `review.json` counts the last pass, and then it is not spent. Nor is it while the
        // answer of a pass is only in the log of its session.
        let model = &review.reviewer.model;
        review.passes = (1..=PASSES)
            .filter(|&n| {
                folder.join(format!("pass-{n}.json")).is_file()
                    || runner::may_have_answer(folder, model, n, runs)
            })
            .count() as u32;
        if review.state == ReviewState::Waiting && review.is_spent() {
            review.reason = spent_reason();
        }
    }
    Ok(review)
}

/// The reviews of the experiment in this folder, the newest last. A folder without `review.json` is half made. `runs`:
/// the ids of those that are scored, if the caller knows them.
pub fn read(experiment: &Path, runs: Option<&[String]>) -> Result<Vec<Review>> {
    let mut found: Vec<(u32, Review)> = Vec::new();
    for folder in entries(&experiment.join("reviews"))? {
        let file = folder.join("review.json");
        let Some(number) = number(&folder).filter(|_| file.is_file()) else {
            continue;
        };
        let mut review = read_one(&folder, &file, runs)?;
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
    publish(experiment, reviewer, by, "")
}

fn publish(experiment: &Path, reviewer: &Reviewer, by: &str, reason: &str) -> Result<String> {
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
            reason: reason.into(),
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

/// Reads this review alone, so that another one that does not read is no doubt about it.
pub fn find(experiment: &Path, id: &str) -> Result<Option<Review>> {
    let folder = folder(experiment, id);
    let file = folder.join("review.json");
    if number(&folder).is_none() || !file.try_exists().map_err(at(&file))? {
        return Ok(None);
    }
    let mut review = read_one(&folder, &file, None)?;
    review.id = id.into();
    Ok(Some(review))
}

/// Whether the review of `ask` is still held back.
pub fn held_back(experiment: &Path, id: &str) -> Result<bool> {
    Ok(find(experiment, id)?.is_some_and(|r| r.reason == ASKED))
}

/// Lets a worker take up the review of `ask`: only for a request that no stop wins over, with the starting lock or
/// that of the experiment held.
pub fn admit(experiment: &Path, id: &str) -> Result<()> {
    if let Some(mut review) = find(experiment, id)?.filter(|r| r.reason == ASKED) {
        review.reason.clear();
        save(experiment, &review)?;
    }
    Ok(())
}

fn remove(experiment: &Path, id: &str) {
    let folder = folder(experiment, id);
    if let Err(e) = fs::remove_dir_all(&folder) {
        eprintln!("{}", at(&folder)(e));
    }
}

/// Takes back the review of a request that gave an error. None: it was admitted and stays. Else nothing of it has begun,
/// and whether it is gone: one that stays is done only by a worker that still takes up this request. An error: which
/// of these cannot be known. Called with the starting lock held.
pub fn withdraw(experiment: &Path, id: &str) -> Result<Option<bool>> {
    // Once admitted it may be at a worker, which holds this lock and alone writes it then. Taken before the read.
    let lock = File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .open(experiment.join(worker::LOCK));
    let is_free = lock.as_ref().is_ok_and(|file| file.try_lock().is_ok());
    let Some(mut review) = find(experiment, id)? else {
        return Ok(Some(true));
    };
    if review.state != ReviewState::Waiting
        || review.sessions > 0
        || !(review.reason == ASKED || is_free)
    {
        return Ok(None);
    }
    // An admitted one that no worker has is marked first: what cannot be removed now is then never done.
    if review.reason != ASKED {
        review.reason = ASKED.into();
        if let Err(e) = save(experiment, &review) {
            eprintln!("{e}");
            return Ok(None);
        }
    }
    // Quietly, as `bbench` prints its error alone: the next start removes one that stays.
    Ok(Some(fs::remove_dir_all(folder(experiment, id)).is_ok()))
}

/// Drops those that were refused and could not be removed yet: with nothing at the benchmark, one that still says
/// `ASKED` is no work left. Called after the read, as a request writes its review only with its lock held.
pub fn drop_refused(experiment: &Path, reviews: &mut Vec<Review>) {
    if reviews.iter().any(|r| r.reason == ASKED) && !worker::is_starting_or_at_work(experiment) {
        reviews.retain(|r| r.reason != ASKED);
    }
}

/// Removes the reviews that were never admitted, as a starter that died leaves them, but not `asked`, which is about
/// to be. For a worker that is admitted: no other request is under way then.
pub fn remove_unadmitted(experiment: &Path, reviews: &mut Vec<Review>, asked: Option<&str>) {
    reviews.retain(|review| {
        let stays = review.reason != ASKED || Some(&*review.id) == asked;
        if !stays {
            remove(experiment, &review.id);
        }
        stays
    });
}

/// A new review of a benchmark that is finished, held back until `admit`.
pub fn ask(store: &Store, id: &str, reviewer: &Reviewer, by: &str) -> Result<String> {
    if !Counts::of(&store.experiment(id)?).is_finished() {
        return Err(format!(
            "\"{id}\" is not finished: a review needs all its pictures"
        ));
    }
    publish(&store.experiment_dir(id), reviewer, by, ASKED)
}

#[cfg(test)]
mod tests {
    use std::os::windows::fs::OpenOptionsExt;

    use super::*;

    #[test]
    fn a_review_is_taken_back_beside_a_damaged_one_and_said_to_stay_when_held() {
        let experiment = std::env::temp_dir().join(format!("bench-back-{}", std::process::id()));
        for _ in 0..2 {
            publish(&experiment, &Reviewer::default(), "x", ASKED).unwrap();
        }
        let record = |id| folder(&experiment, id).join("review.json");
        fs::write(record("review-2"), "{").unwrap();
        // Read but not removed, as a scanner can hold it.
        let held = File::options()
            .read(true)
            .share_mode(1)
            .open(record("review-1"))
            .unwrap();
        assert_eq!(withdraw(&experiment, "review-1"), Ok(Some(false)));
        drop(held);
        assert_eq!(withdraw(&experiment, "review-1"), Ok(Some(true)));
        assert!(!folder(&experiment, "review-1").exists());
        fs::remove_dir_all(&experiment).unwrap();
    }

    #[test]
    fn a_folder_written_another_way_is_no_second_review_of_one_number() {
        let experiment = std::env::temp_dir().join(format!("bench-names-{}", std::process::id()));
        add(&experiment, &Reviewer::default(), "x").unwrap();
        for name in ["review-01", "review-0", "review-+1"] {
            let other = experiment.join("reviews").join(name);
            fs::create_dir_all(&other).unwrap();
            let record = folder(&experiment, "review-1").join("review.json");
            fs::copy(record, other.join("review.json")).unwrap();
        }
        let ids: Vec<String> = read(&experiment, None)
            .unwrap()
            .into_iter()
            .map(|r| r.id)
            .collect();
        fs::remove_dir_all(&experiment).unwrap();
        assert_eq!(ids, ["review-1"]);
    }
}
