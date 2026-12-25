//! The blind reviews of a finished benchmark: `PASSES` sessions each, one after another, in one place of the PC.

mod answer;
mod blind;

use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io;
use std::path::Path;
use std::process::Stdio;
use std::slice;
use std::sync::atomic::Ordering;
use std::thread;
use std::time::{Duration, Instant};

use super::{STOPPED, Start, Work, build};
use crate::agent::{self, ReviewInput};
use crate::figures::Counts;
use crate::files::{at, entries, patiently, write_json};
use crate::freeze::now;
use crate::process::Ended;
use crate::providers::provider_of;
use crate::result::{self, Verdict};
use crate::{
    Experiment, MOST_SESSIONS, PASSES, Provider, Result, Review, ReviewState, Run, Score, places,
    reviews,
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
    if review.state == ReviewState::Reviewing
        && let Ok(Some(work)) = build::noted_work(&reviews::folder(experiment, &review.id))
    {
        build::discard(&work);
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
    let runs: Vec<&Run> = reviews::scored(&experiment.runs).collect();
    match scores(work, experiment, &runs, review) {
        Ok(Some(scores)) => {
            (review.state, review.scores) = (ReviewState::Done, scores);
            review.reason.clear();
        }
        // A stop ended the wait for a place, and that is saved.
        Ok(None) => return,
        // Whether it is spent is seen when it is read, which knows what is left in the logs.
        Err(reason) => (review.state, review.reason) = (ReviewState::Waiting, reason),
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
    // Before a session is bought: one that ended and whose marks never got to their file.
    for (n, done) in (1..).zip(&mut passes) {
        if done.is_none()
            && let Some(marks) = unused(&folder, &review.reviewer.model, n, Some(&ids))?
        {
            write_marks(&folder.join(format!("pass-{n}.json")), &marks)?;
            *done = Some(marks);
        }
    }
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
        let name = session_name(folder, n)?;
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

/// What the files of the `count`th session of pass `n` begin with.
fn name_of(n: u32, count: u32) -> String {
    match count {
        1 => format!("pass-{n}"),
        _ => format!("pass-{n}-{count}"),
    }
}

/// The sessions of pass `n` that any file here tells of: one whose files are gone does not hide those after it.
fn sessions_of(folder: &Path, n: u32) -> Result<BTreeSet<u32>> {
    const ENDS: [&str; 4] = ["letters.json", "log.jsonl", "prompt.md", "stderr.log"];
    let count_of = |file: &Path| {
        let (name, end) = file.file_name()?.to_str()?.split_once('.')?;
        let count = match name.strip_prefix(&name_of(n, 1))? {
            "" => 1,
            more => more.strip_prefix('-')?.parse().ok()?,
        };
        // Only as it is written here: `pass-1-02` is no name of ours.
        (ENDS.contains(&end) && count > 0 && name == name_of(n, count)).then_some(count)
    };
    Ok(entries(folder)?
        .iter()
        .filter_map(|f| count_of(f))
        .collect())
}

/// That of the next session of pass `n`: above every one there is, so that nothing is written over.
fn session_name(folder: &Path, n: u32) -> Result<String> {
    let last = sessions_of(folder, n)?.last().copied().unwrap_or(0);
    Ok(name_of(n, last + 1))
}

/// The marks of a session of pass `n` that ended with an answer which is not in `pass-<n>.json`, as after a crash or a
/// failed write: it is paid for. `runs`: those that are scored, if known. None: no such session, or only ones from
/// before the letters were kept. An error: the files of a session cannot be read now, so nothing says that the pass
/// must be paid for again.
fn unused(
    folder: &Path,
    model: &str,
    n: u32,
    runs: Option<&[String]>,
) -> Result<Option<Vec<answer::Mark>>> {
    for count in sessions_of(folder, n)? {
        let name = name_of(n, count);
        let [letters, log, errors] = ["letters.json", "log.jsonl", "stderr.log"]
            .map(|end| folder.join(format!("{name}.{end}")));
        let Some(labels) = kept(&letters)? else {
            continue;
        };
        let Ok(labels) = serde_json::from_slice::<Vec<(String, String)>>(&labels) else {
            continue;
        };
        // Marks of other runs would be put aside from `pass-<n>.json` and written there again, for ever.
        if runs.is_some_and(|runs| {
            labels.len() != runs.len()
                || !runs.iter().all(|run| labels.iter().any(|(_, r)| r == run))
        }) {
            continue;
        }
        let log = kept(&log)?.unwrap_or_default();
        let errors = build::read_lossy(&errors);
        let ending = agent::ending(model, &String::from_utf8_lossy(&log), &errors)?;
        if matches!(ending.verdict, Verdict::Completed)
            && let Ok(marks) = marks(ending.answer, &labels)
        {
            return Ok(Some(marks));
        }
    }
    Ok(None)
}

/// Whether pass `n` may have such an answer, so that its review is not given up: what cannot be read now counts.
pub fn may_have_answer(folder: &Path, model: &str, n: u32, runs: Option<&[String]>) -> bool {
    !matches!(unused(folder, model, n, runs), Ok(None))
}

/// The bytes of a file of a session, tried for a moment as a virus scanner can hold it. None: it is not there.
fn kept(file: &Path) -> Result<Option<Vec<u8>>> {
    match patiently(|| fs::read(file)) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!(
            "An answer that is paid for cannot be read, so no new session starts: {}",
            at(file)(e)
        )),
    }
}

fn marks(answer: Option<String>, labels: &[(String, String)]) -> Result<Vec<answer::Mark>> {
    let answer = answer.as_deref().and_then(result::json_in);
    answer::parse(&answer.unwrap_or_default(), labels)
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
    // A review's session is not kept by its program.
    build::discard(&blind);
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
    build::note_work(folder, blind).map_err(halt)?;
    fs::create_dir_all(blind).map_err(|e| halt(at(blind)(e)))?;
    let provider = provider_of(&review.reviewer.model).map_err(halt)?;
    let attached = provider == Provider::OpenAi;
    let filled = blind::fill(blind, experiment, runs, attached).map_err(halt)?;

    let prompt_file = folder.join(format!("{name}.prompt.md"));
    let log_file = folder.join(format!("{name}.log.jsonl"));
    let error_file = folder.join(format!("{name}.stderr.log"));
    fs::write(&prompt_file, &filled.prompt).map_err(|e| halt(at(&prompt_file)(e)))?;
    // Which run is behind which letter, for an answer that is read later. Never in the folder of the reviewer.
    let letters_file = folder.join(format!("{name}.letters.json"));
    write_json(&letters_file, &filled.labels).map_err(halt)?;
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
    // On disk before the session starts, so that a crash in it counts it too.
    review.sessions += 1;
    if let Err(e) = save(work, review) {
        review.sessions -= 1;
        return Err(halt(format!("Not started: {e}")));
    }
    let tree = match work.launch(&mut command, provider) {
        Ok(Some(tree)) => tree,
        not_started => {
            // `one` saves the count that is taken back.
            review.sessions -= 1;
            return Err(halt(match not_started {
                Err(e) => e,
                _ if work.stopped() => STOPPED.into(),
                _ => format!("Not started: an earlier session of {program} halted"),
            }));
        }
    };
    let (ended, ran) = tree
        .wait(LIMIT, &work.stop)
        .map_err(|e| halt(format!("{program}: {e}")))?;
    review.seconds += ran.as_secs_f64();
    // Not taken for empty when it cannot be read: the answer in it is paid for, and a later start takes it from there.
    let log = kept(&log_file).map_err(halt)?.unwrap_or_default();
    let log = String::from_utf8_lossy(&log);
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
            // So that halts which spend nothing cannot use a review up.
            let part = agent::part(&review.reviewer.model, &log, &errors);
            if part.is_ok_and(|part| part.unpaid) {
                review.sessions -= 1;
            }
            // Nor would another review of this provider get further now.
            work.halt(provider);
            return Err(halt(reason));
        }
    }
    marks(ending.answer, &filled.labels).map_err(|why| {
        // It stays bad: not looked at again.
        let _ = fs::remove_file(&letters_file);
        Trouble::Bad(why)
    })
}
