//! The blind reviews of a finished benchmark: `PASSES` sessions each, one after another, in one place of the PC.

mod answer;
mod blind;

use std::fs::{self, File};
use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, Instant};

use super::Work;
use super::build::{self, WORK_NOTE};
use crate::agent::{self, ReviewInput};
use crate::figures::Counts;
use crate::files::{at, read_json, write_json};
use crate::freeze::now;
use crate::process::{Ended, Tree};
use crate::providers::provider_of;
use crate::result::Verdict;
use crate::{
    Experiment, PASSES, Provider, Result, Review, ReviewState, Run, State, places, reviews,
};

/// The longest one session may take.
const LIMIT: Duration = Duration::from_secs(30 * 60);

/// Why a session gave no marks.
enum Trouble {
    /// Not the answer's fault: usage limit, network, sign-in, a stop.
    Halt(String),
    /// An answer that cannot be used.
    Bad(String),
}

/// The next review to do, once every run has ended.
fn next(work: &Work, tried: &[String]) -> Option<(Experiment, Review)> {
    let experiment = work
        .store
        .experiment(&work.experiment.id)
        .map_err(|e| eprintln!("{e}"))
        .ok()?;
    if !Counts::of(&experiment).is_finished() {
        return None;
    }
    let review = experiment
        .reviews
        .iter()
        .find(|r| r.state != ReviewState::Done && !tried.contains(&r.id))?
        .clone();
    Some((experiment, review))
}

/// Whether a review is asked for that this runner has not tried.
pub fn waits(work: &Work, tried: &[String]) -> bool {
    next(work, tried).is_some()
}

/// Does every review that is asked for, each once: one that halts does not hold back the others.
pub fn reviews(work: &Work, tried: &mut Vec<String>) {
    while !work.stopped() {
        let Some((experiment, mut review)) = next(work, tried) else {
            break;
        };
        tried.push(review.id.clone());
        one(work, &experiment, &mut review);
    }
}

/// Puts a review that was at work or had a reason back to waiting; its passes stay.
pub fn recover(experiment: &Path, review: &mut Review) -> Result<()> {
    if review.state == ReviewState::Done
        || (review.state == ReviewState::Waiting && review.reason.is_empty())
    {
        return Ok(());
    }
    if review.state == ReviewState::Reviewing
        && let Ok(folder) =
            fs::read_to_string(reviews::folder(experiment, &review.id).join(WORK_NOTE))
    {
        build::remove_work(folder.trim().as_ref());
    }
    review.state = ReviewState::Waiting;
    review.reason.clear();
    reviews::save(experiment, review)
}

fn save(work: &Work, review: &Review) {
    let experiment = work.store.experiment_dir(&work.experiment.id);
    // The next start does the pass again, so a full disk is no reason to end here.
    if let Err(e) = reviews::save(&experiment, review) {
        eprintln!("{e}");
    }
    (work.changed)();
}

fn one(work: &Work, experiment: &Experiment, review: &mut Review) {
    let folder = reviews::folder(&work.store.experiment_dir(&experiment.id), &review.id);
    // A failed run has no pictures: it counts 0 and is not shown.
    let runs: Vec<&Run> = experiment
        .runs
        .iter()
        .filter(|r| r.outcome.state == State::Done)
        .collect();
    let mut outcome = Ok(());
    if !runs.is_empty() && review.passes < PASSES {
        let place = work.place(
            places::take,
            || false,
            |reason| {
                review.reason = reason.into();
                save(work, review);
            },
        );
        let _place = match place {
            Ok(Some(place)) => place,
            Ok(None) => return,
            Err(reason) => {
                review.reason = reason;
                return save(work, review);
            }
        };
        review.state = ReviewState::Reviewing;
        review.started = Some(now());
        review.reason.clear();
        save(work, review);
        for n in review.passes + 1..=PASSES {
            outcome = pass(work, experiment, &runs, &folder, n, review);
            if outcome.is_err() {
                break;
            }
            review.passes = n;
            save(work, review);
        }
    }
    let scores = outcome.and_then(|()| {
        let passes = (1..=review.passes)
            .map(|n| read_json(&folder.join(format!("pass-{n}.json"))))
            .collect::<Result<Vec<_>>>();
        let ids: Vec<String> = runs.iter().map(|r| r.id.clone()).collect();
        passes
            .and_then(|passes| answer::combine(&passes, &ids))
            // Damaged passes would be read again for ever.
            .inspect_err(|_| review.passes = 0)
    });
    match scores {
        Ok(scores) => {
            (review.state, review.scores) = (ReviewState::Done, scores);
            review.reason.clear();
        }
        Err(reason) => (review.state, review.reason) = (ReviewState::Waiting, reason),
    }
    save(work, review);
}

/// Pass `n`, with one more try for an answer that does not fit. Writes `pass-<n>.json`.
fn pass(
    work: &Work,
    experiment: &Experiment,
    runs: &[&Run],
    folder: &Path,
    n: u32,
    review: &mut Review,
) -> Result<()> {
    let mut why = String::new();
    for name in [format!("pass-{n}"), format!("pass-{n}-again")] {
        match session(work, experiment, runs, folder, &name, review) {
            Ok(marks) => return write_json(&folder.join(format!("pass-{n}.json")), &marks),
            Err(Trouble::Halt(reason)) => return Err(reason),
            Err(Trouble::Bad(reason)) => why = reason,
        }
    }
    Err(format!("The reviewer's answer does not fit: {why}"))
}

/// One fresh session over all results, in a blind folder of its own.
fn session(
    work: &Work,
    experiment: &Experiment,
    runs: &[&Run],
    folder: &Path,
    name: &str,
    review: &mut Review,
) -> std::result::Result<Vec<answer::Mark>, Trouble> {
    let blind = build::new_work();
    let marks = ask(work, experiment, runs, folder, &blind, name, review);
    build::remove_work(&blind);
    marks
}

fn ask(
    work: &Work,
    experiment: &Experiment,
    runs: &[&Run],
    folder: &Path,
    blind: &Path,
    name: &str,
    review: &mut Review,
) -> std::result::Result<Vec<answer::Mark>, Trouble> {
    let halt = Trouble::Halt;
    fs::create_dir_all(blind).map_err(|e| halt(at(blind)(e)))?;
    let note = folder.join(WORK_NOTE);
    fs::write(&note, blind.to_string_lossy().as_bytes()).map_err(|e| halt(at(&note)(e)))?;
    let provider = provider_of(&review.reviewer.model).map_err(halt)?;
    let attached = provider == Provider::OpenAi;
    let filled = blind::fill(blind, experiment, runs, attached).map_err(halt)?;

    let prompt_file = folder.join(format!("{name}.prompt.md"));
    let log_file = folder.join(format!("{name}.log.jsonl"));
    let error_file = folder.join(format!("{name}.stderr.log"));
    fs::write(&prompt_file, &filled.prompt).map_err(|e| halt(at(&prompt_file)(e)))?;
    let schema = answer::schema(&filled.labels);
    let input = ReviewInput {
        schema: &schema,
        pictures: &filled.pictures,
    };
    let mut command = agent::review_command(&review.reviewer, blind, &input).map_err(halt)?;
    let open = |e| halt(at(folder)(e));
    command
        .stdin(Stdio::from(File::open(&prompt_file).map_err(open)?))
        .stdout(Stdio::from(File::create(&log_file).map_err(open)?))
        .stderr(Stdio::from(File::create(&error_file).map_err(open)?));

    let start = Instant::now();
    let program = provider.program();
    let ended = Tree::spawn(&mut command)
        .map_err(|e| halt(format!("{program} did not start: {e}")))?
        .wait(LIMIT, &work.stop)
        .map_err(|e| halt(format!("{program}: {e}")))?;
    review.seconds += start.elapsed().as_secs_f64();
    let ending = agent::ending(
        &review.reviewer.model,
        &build::read_lossy(&log_file),
        &build::read_lossy(&error_file),
    )
    .map_err(halt)?;
    review.cost_usd += ending.cost_usd;
    match ended {
        Ended::Stopped => return Err(halt("Stopped".into())),
        Ended::TimedOut => return Err(halt("Out of time".into())),
        Ended::Exit(_) => {}
    }
    match ending.verdict {
        Verdict::Completed => {}
        Verdict::Failed(reason) => return Err(Trouble::Bad(reason)),
        Verdict::Halt(reason) => return Err(halt(reason)),
    }
    let answer = ending.answer.unwrap_or_default();
    answer::parse(&answer, &filled.labels).map_err(Trouble::Bad)
}
