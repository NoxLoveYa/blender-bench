//! The session of a build, so that a cut one is gone on with: the note of its id, the logs of its parts and what
//! becomes of a run whose session did not end.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use super::build;
use crate::files::{at, write_text};
use crate::{Outcome, Result, agent};

const NOTE: &str = "session.txt";
/// In place of the id: the last try spent nothing, so the run is built afresh.
const NOTHING: &str = "none";
pub const LOG: &str = "log.jsonl";
pub const ERRORS: &str = "stderr.log";
/// What a session that goes on reads. It tells nothing of the benchmark.
pub const PROMPT: &str = "Your session was interrupted, and every process that you had started is gone. Check the \
                          files in this folder and go on until the task is done.\n";

pub struct Note {
    /// Empty while Codex has not said it.
    id: String,
    /// The seconds of the parts before the one that the note was written for.
    pub used: f64,
}

impl Note {
    pub fn spent_nothing(&self) -> bool {
        self.id == NOTHING
    }
}

pub fn note(run: &Path) -> Result<Option<Note>> {
    let file = run.join(NOTE);
    let text = match fs::read_to_string(&file) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(at(&file)(e)),
    };
    let mut lines = text.lines();
    Ok(Some(Note {
        id: lines.next().unwrap_or_default().into(),
        used: lines
            .next()
            .and_then(|used| used.parse().ok())
            .unwrap_or(0.0),
    }))
}

pub fn write_note(run: &Path, id: &str, used: f64) -> Result<()> {
    write_text(&run.join(NOTE), &format!("{id}\n{used}\n"))
}

pub fn note_nothing_spent(run: &Path) -> Result<()> {
    write_note(run, NOTHING, 0.0)
}

/// Empty when there is no file. One that cannot be read must not pass for empty.
pub fn read(file: &Path) -> Result<String> {
    match fs::read(file) {
        Ok(bytes) => Ok(String::from_utf8_lossy(&bytes).into_owned()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(at(file)(e)),
    }
}

/// The log and `stderr` of the `n`th part that is put aside.
fn aside(run: &Path, n: u32) -> [PathBuf; 2] {
    [
        run.join(format!("log.{n}.jsonl")),
        run.join(format!("stderr.{n}.log")),
    ]
}

fn parts_aside(run: &Path) -> impl Iterator<Item = [PathBuf; 2]> {
    (1..)
        .map(|n| aside(run, n))
        .take_while(|files| files.iter().any(|file| file.exists()))
}

/// The logs of all parts, the oldest first.
pub fn logs(run: &Path) -> Result<Vec<String>> {
    parts_aside(run)
        .map(|[log, _]| log)
        .chain([run.join(LOG)])
        .map(|log| read(&log))
        .collect()
}

/// Keeps the log of the last part, before the next one writes its own.
pub fn put_aside(run: &Path) -> Result<()> {
    let free = aside(run, parts_aside(run).count() as u32 + 1);
    for (name, to) in [LOG, ERRORS].into_iter().zip(free) {
        let from = run.join(name);
        if from.exists() {
            fs::rename(&from, to).map_err(at(&from))?;
        }
    }
    Ok(())
}

/// Removes the note and every log.
pub fn clear(run: &Path) -> Result<()> {
    let current = [NOTE, LOG, ERRORS].map(|name| run.join(name));
    let all: Vec<PathBuf> = parts_aside(run).flatten().chain(current).collect();
    // The newest first: a gap in the numbers would hide the parts after it.
    for file in all.iter().rev() {
        if file.exists() {
            fs::remove_file(file).map_err(at(file))?;
        }
    }
    Ok(())
}

/// The id of the run's session: from the note, else as Codex said it in a log.
pub fn id(run: &Path) -> Result<Option<String>> {
    let Some(note) = note(run)?.filter(|note| !note.spent_nothing()) else {
        return Ok(None);
    };
    if agent::is_session_id(&note.id) {
        return Ok(Some(note.id));
    }
    Ok(logs(run)?.iter().find_map(|log| agent::session_in(log)))
}

/// Removes the transcript that the program keeps of the run's session. A failure costs only disk space.
pub fn forget(model: &str, run: &Path) {
    let forgotten = id(run).and_then(|id| match id {
        Some(id) => agent::forget_session(model, &id),
        None => Ok(()),
    });
    if let Err(e) = forgotten {
        eprintln!("the transcript of {}: {e}", run.display());
    }
}

/// How the last part of a session that did not end was left.
#[derive(Clone, Copy, PartialEq)]
pub enum How {
    NotStarted,
    /// By itself, or out of time.
    Exited,
    Stopped,
    /// The process that watched it is gone.
    Crashed,
}

pub enum Fate {
    /// Nothing was spent: build it as if it had not been tried.
    Fresh,
    Resume,
    Lost(&'static str),
}

/// What becomes of a run whose session did not end. What it spent decides, and in doubt it is not built afresh.
pub fn fate(model: &str, run: &Path, how: How) -> Result<Fate> {
    let first = note(run)?.is_none_or(|note| note.used == 0.0) && parts_aside(run).next().is_none();
    let file = run.join(LOG);
    if first && (how == How::NotStarted || !file.try_exists().map_err(at(&file))?) {
        return Ok(Fate::Fresh);
    }
    let log = read(&file)?;
    let part = agent::part(model, &log)?;
    if !first && !part.worked && agent::knows_no_session(model, &log, &read(&run.join(ERRORS))?)? {
        return Ok(Fate::Lost("the program does not know it any more"));
    }
    // A usage limit or a sign-in error at the very first request, or a program that never began.
    if first && (part.unpaid || how == How::Exited && part.silent) {
        return Ok(Fate::Fresh);
    }
    Ok(match id(run)? {
        Some(_) => Fate::Resume,
        // Codex says its id before its first request: none, under our eyes, is no session.
        None if how != How::Crashed && !part.worked => Fate::Fresh,
        None => Fate::Lost("its id was not saved"),
    })
}

/// Its session cannot be gone on with: what it left goes into the run, and only `Store::build_again` builds it.
pub fn lose(run: &Path, outcome: &mut Outcome, why: &str) {
    if let Ok(Some(folder)) = build::noted_work(run)
        && let Err(e) = build::collect(&folder, run)
    {
        eprintln!("{}: {e}", run.display());
    }
    *outcome = Outcome {
        reason: format!(
            "Its session was cut off and cannot be gone on with: {why}. Building it again spends one more session."
        ),
        lost: true,
        cached: outcome.cached,
        started: outcome.started,
        seconds: outcome.seconds,
        resumed: outcome.resumed,
        ..Outcome::default()
    };
}
