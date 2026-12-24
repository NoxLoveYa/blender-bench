//! The blind reviews of a finished benchmark: `PASSES` sessions each, one after another, in one place of the PC.

mod answer;
mod blind;

use std::fs::{self, File};
use std::io;
use std::path::Path;
use std::process::Stdio;
use std::slice;
use std::sync::atomic::Ordering;
use std::thread;
use std::time::{Duration, Instant};

use super::{STOPPED, Start, Work};
use super::{build, session};
use crate::agent::{self, ReviewInput};
use crate::figures::Counts;
use crate::files::{at, write_json};
use crate::freeze::now;
use crate::process::{Ended, Tree};
use crate::providers::provider_of;
use crate::result::{self, Verdict};
use crate::{
    Experiment, MOST_SESSIONS, PASSES, Provider, Result, Review, ReviewState, Run, Score, State,
    places, reviews,
};

/// The longest one session may take.
const LIMIT: Duration = Duration::from_secs(30 * 60);
/// How long the disk is tried for the marks of a session, which was paid for.
const PATIENCE: Duration = Duration::from_secs(5);
/// Why a review that a crash cut off waits.
const INTERRUPTED: &str = "Interrupted";
/// Why one that was asked for earlier and never begun waits while another is done.
const NOT_BEGUN: &str = "Not begun yet";

/// Why a session gave no marks.
enum Trouble {
    /// No new try: usage limit, network, sign-in, a stop, or a session that did not finish, as after a refusal.
    Halt(String),
    /// An answer that cannot be read or does not fit.
    Bad(String),
}

/// The next review to do, once every run has ended. One with a reason waits for `Store::start`.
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
        .find(|r| r.state == ReviewState::Waiting && r.reason.is_empty() && !tried.contains(&r.id))?
        .clone();
    Some((experiment, review))
}

/// Whether a review is asked for that this runner has not tried.
pub fn waits(work: &Work, tried: &[String]) -> bool {
    next(work, tried).is_some()
}

/// Does every review that is asked for, each once: one that halts does not hold back the others.
pub fn reviews(work: &Work, tried: &mut Vec<String>) {
    while let Some((experiment, mut review)) = next(work, tried) {
        tried.push(review.id.clone());
        if work.stopped() {
            // Without a reason, the next review that is asked for would do this one too.
            review.reason = STOPPED.into();
            let _ = save(work, &review);
        } else {
            one(work, &experiment, &mut review);
        }
    }
}

/// Puts a review that a crash left at work back to waiting; its passes stay. `Start::Continue` also takes up one that
/// waits for a reason; for any other start it goes on waiting. A spent one is never taken up.
pub fn recover(experiment: &Path, review: &mut Review, start: Start) -> Result<()> {
    let reason = match (start, review.state) {
        (_, ReviewState::Done) => return Ok(()),
        (_, ReviewState::Waiting) if review.is_spent() => return Ok(()),
        (_, ReviewState::Reviewing) if review.is_spent() => reviews::spent_reason(),
        (Start::Continue | Start::Again(_), ReviewState::Waiting) if review.reason.is_empty() => {
            return Ok(());
        }
        (Start::Continue | Start::Again(_), _) => String::new(),
        (Start::Review(_), ReviewState::Reviewing) => INTERRUPTED.into(),
        // It would be paid for unasked, along with the one that is asked for.
        (Start::Review(id), ReviewState::Waiting)
            if review.reason.is_empty() && review.id != id =>
        {
            NOT_BEGUN.into()
        }
        (Start::Review(_), ReviewState::Waiting) => return Ok(()),
    };
    if review.state == ReviewState::Reviewing {
        build::clear_work(&reviews::folder(experiment, &review.id));
    }
    review.state = ReviewState::Waiting;
    review.reason = reason;
    reviews::save(experiment, review)
}

/// Writes the state. When that fails no further session may start: what it spends would not be on record.
fn save(work: &Work, review: &Review) -> Result<()> {
    let experiment = work.store.experiment_dir(&work.experiment.id);
    let saved = reviews::save(&experiment, review);
    if let Err(e) = &saved {
        eprintln!("{e}");
        work.unwritable.store(true, Ordering::SeqCst);
    }
    (work.changed)();
    saved
}

fn one(work: &Work, experiment: &Experiment, review: &mut Review) {
    // A failed run has no pictures: it counts 0 and is not shown.
    let runs: Vec<&Run> = experiment
        .runs
        .iter()
        .filter(|r| r.outcome.state == State::Done)
        .collect();
    match scores(work, experiment, &runs, review) {
        Ok(Some(scores)) => {
            (review.state, review.scores) = (ReviewState::Done, scores);
            review.reason.clear();
        }
        // A stop ended the wait for a place, and that is saved.
        Ok(None) => return,
        Err(reason) => {
            (review.state, review.reason) = (ReviewState::Waiting, reason);
            if review.is_spent() {
                review.reason = reviews::spent_reason();
            }
        }
    }
    let _ = save(work, review);
}

/// The scores of a review, after a session for each pass that is not on disk yet. None: a stop ended the wait for a
/// place.
fn scores(
    work: &Work,
    experiment: &Experiment,
    runs: &[&Run],
    review: &mut Review,
) -> Result<Option<Vec<Score>>> {
    let folder = reviews::folder(&work.store.experiment_dir(&experiment.id), &review.id);
    let ids: Vec<String> = runs.iter().map(|r| r.id.clone()).collect();
    // The files say which passes are done: a crash can come before `review.json` counts one.
    let mut passes = (1..=PASSES)
        .map(|n| done_pass(&folder, n, &ids))
        .collect::<Result<Vec<_>>>()?;
    review.passes = passes.iter().flatten().count() as u32;
    if !runs.is_empty() && review.passes < PASSES {
        if review.sessions >= MOST_SESSIONS {
            return Err(reviews::spent_reason());
        }
        let place = work.place(
            places::take,
            || false,
            |reason| {
                review.reason = reason.into();
                let _ = save(work, review);
            },
        )?;
        let Some(_place) = place else {
            return Ok(None);
        };
        review.state = ReviewState::Reviewing;
        review.started = Some(now());
        review.reason.clear();
        save(work, review)?;
        for (n, done) in (1..).zip(&mut passes) {
            if done.is_none() {
                *done = Some(pass(work, experiment, runs, &folder, n, review)?);
                review.passes += 1;
                save(work, review)?;
            }
        }
    }
    let passes: Vec<_> = passes.into_iter().flatten().collect();
    answer::combine(&passes, &ids).map(Some)
}

/// The marks of pass `n`, if its file holds them. A damaged file is put aside, so that this pass alone is done again.
/// One that cannot be read at the moment is an error: its session was paid for.
fn done_pass(folder: &Path, n: u32, runs: &[String]) -> Result<Option<Vec<answer::Mark>>> {
    let file = folder.join(format!("pass-{n}.json"));
    let bytes = match fs::read(&file) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(at(&file)(e)),
    };
    let marks = serde_json::from_slice::<Vec<answer::Mark>>(&bytes)
        .ok()
        .filter(|marks| answer::combine(slice::from_ref(marks), runs).is_ok());
    if marks.is_none()
        && let Some(aside) = (1..)
            .map(|i| folder.join(format!("pass-{n}.damaged-{i}.json")))
            .find(|aside| !aside.exists())
    {
        fs::rename(&file, aside).map_err(at(&file))?;
    }
    Ok(marks)
}

/// Pass `n`, with one more try for an answer that does not fit. Writes `pass-<n>.json`.
fn pass(
    work: &Work,
    experiment: &Experiment,
    runs: &[&Run],
    folder: &Path,
    n: u32,
    review: &mut Review,
) -> Result<Vec<answer::Mark>> {
    let mut why = String::new();
    for _ in 0..2 {
        let name = session_name(folder, n);
        match session(work, experiment, runs, folder, &name, review) {
            Ok(marks) => {
                write_marks(&folder.join(format!("pass-{n}.json")), &marks)?;
                return Ok(marks);
            }
            Err(Trouble::Halt(reason)) => return Err(reason),
            Err(Trouble::Bad(reason)) => why = reason,
        }
    }
    Err(format!("The reviewer's answer does not fit: {why}"))
}

/// What the files of the next session of pass `n` begin with: each session has its own, also over a continue.
fn session_name(folder: &Path, n: u32) -> String {
    let mut name = format!("pass-{n}");
    let mut count = 1;
    while folder.join(format!("{name}.log.jsonl")).exists() {
        count += 1;
        name = format!("pass-{n}-{count}");
    }
    name
}

/// A full disk or a virus scanner may let go in a moment, and the session need not be paid for again.
fn write_marks(file: &Path, marks: &[answer::Mark]) -> Result<()> {
    let end = Instant::now() + PATIENCE;
    loop {
        match write_json(file, &marks) {
            Err(_) if Instant::now() < end => thread::sleep(Duration::from_millis(200)),
            written => return written,
        }
    }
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
    // Before anything of a session is written.
    if review.sessions >= MOST_SESSIONS {
        return Err(halt(reviews::spent_reason()));
    }
    fs::create_dir_all(blind).map_err(|e| halt(at(blind)(e)))?;
    build::note_work(folder, blind).map_err(halt)?;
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
        // A log is never written over: it says what a session used.
        .stdout(Stdio::from(File::create_new(&log_file).map_err(open)?))
        .stderr(Stdio::from(File::create(&error_file).map_err(open)?));

    let program = provider.program();
    // Looked at right before each session: a stop or a halt may have come since the last one.
    if work.stopped() {
        return Err(halt(STOPPED.into()));
    }
    if work.halted(provider) {
        return Err(halt(format!(
            "Not started: an earlier session of {program} halted"
        )));
    }
    // On disk before the session starts, so that a crash in it counts it too.
    review.sessions += 1;
    if let Err(e) = save(work, review) {
        review.sessions -= 1;
        return Err(halt(format!("Not started: {e}")));
    }
    let tree = match Tree::spawn(&mut command) {
        Ok(tree) => tree,
        Err(e) => {
            review.sessions -= 1;
            return Err(halt(format!("{program} did not start: {e}")));
        }
    };
    let (ended, ran) = tree
        .wait(LIMIT, &work.stop)
        .map_err(|e| halt(format!("{program}: {e}")))?;
    review.seconds += ran.as_secs_f64();
    let log = build::read_lossy(&log_file);
    let errors = build::read_lossy(&error_file);
    let ending = agent::ending(&review.reviewer.model, &log, &errors).map_err(halt)?;
    review.cost_usd += ending.cost_usd;
    match ended {
        Ended::Stopped => return Err(halt("Stopped".into())),
        Ended::TimedOut => return Err(halt("Out of time".into())),
        Ended::Exit(_) => {}
    }
    match ending.verdict {
        Verdict::Completed => {}
        // A refusal or a full context would only come again.
        Verdict::Failed(reason) => return Err(halt(reason)),
        Verdict::Halt(reason) => {
            // So that halts which spend nothing cannot use a review up. A log that cannot be read shows nothing.
            let part = session::read(&log_file)
                .and_then(|log| agent::part(&review.reviewer.model, &log, &errors));
            if part.is_ok_and(|part| part.unpaid) {
                review.sessions -= 1;
            }
            // Nor would another review of this provider get further now.
            work.halt(provider);
            return Err(halt(reason));
        }
    }
    let answer = ending
        .answer
        .as_deref()
        .and_then(result::json_in)
        .unwrap_or_default();
    answer::parse(&answer, &filled.labels).map_err(Trouble::Bad)
}
