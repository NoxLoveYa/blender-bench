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
    let id = lines.next().unwrap_or_default().into();
    // A damaged time must not pass for none, which would give the session its whole time again.
    let used = lines
        .next()
        .and_then(|used| used.parse::<f64>().ok())
        .filter(|used| (0.0..=1e9).contains(used));
    let Some(used) = used else {
        return Err(format!(
            "{} is damaged: it does not say how long the session has run, so it is not gone on with",
            file.display()
        ));
    };
    Ok(Some(Note { id, used }))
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

/// Removes the transcript that the program keeps of the run's session, if it is surely of the run's work folder. A
/// failure costs only disk space.
pub fn forget(model: &str, run: &Path) {
    let forgotten = id(run).and_then(|id| match (id, build::noted_work(run)?) {
        (Some(id), Some(folder)) => agent::forget_session(model, &id, &folder),
        _ => Ok(()),
    });
    if let Err(e) = forgotten {
        eprintln!("the transcript of {}: {e}", run.display());
    }
}

/// How the last part of a session that did not end was left.
#[derive(Clone, Copy, PartialEq)]
pub enum How {
    NotStarted,
    /// By itself, so soon that it cannot have got anywhere without a word of it.
    EndedAtOnce,
    /// Later, or stopped, or the process that watched it is gone.
    Cut,
}

pub enum Fate {
    /// Nothing was spent: build it as if it had not been tried.
    Fresh,
    Resume,
    Lost(&'static str),
}

/// What becomes of a run whose session did not end. Once the program may have been started, it is built afresh only
/// on proof that nothing was spent; what is missing or damaged is none.
pub fn fate(model: &str, run: &Path, how: How) -> Result<Fate> {
    let first = note(run)?.is_none_or(|note| note.used == 0.0) && parts_aside(run).next().is_none();
    if first && how == How::NotStarted {
        return Ok(Fate::Fresh);
    }
    let file = run.join(LOG);
    let log = read(&file)?;
    let errors = read(&run.join(ERRORS))?;
    let part = agent::part(model, &log, &errors)?;
    if !part.worked && agent::knows_no_session(model, &log, &errors)? {
        return Ok(Fate::Lost("the program does not know it any more"));
    }
    // A usage limit or a sign-in error at the very first request, or a program that never began.
    let never_began =
        how == How::EndedAtOnce && log.trim().is_empty() && file.try_exists().map_err(at(&file))?;
    if first && !part.worked && (part.unpaid || never_began) {
        return Ok(Fate::Fresh);
    }
    Ok(match id(run)? {
        Some(_) => Fate::Resume,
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

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "11111111-2222-4333-8444-555555555555";

    fn run_folder(name: &str) -> PathBuf {
        let run = std::env::temp_dir().join(format!("bench-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&run);
        fs::create_dir_all(&run).unwrap();
        run
    }

    #[test]
    fn a_cut_session_is_built_afresh_only_on_proof() {
        let run = run_folder("fate");
        let fate_of = |model: &str, id: &str, log: Option<&str>, how: How| {
            write_note(&run, id, 0.0).unwrap();
            let file = run.join(LOG);
            let _ = fs::remove_file(&file);
            if let Some(log) = log {
                fs::write(&file, log).unwrap();
            }
            match fate(model, &run, how).unwrap() {
                Fate::Fresh => "fresh",
                Fate::Resume => "resume",
                Fate::Lost(_) => "lost",
            }
        };
        let garbled = r#"{"type":"assist"#;
        for log in [None, Some(""), Some(garbled)] {
            assert_eq!(fate_of("claude-a", ID, log, How::Cut), "resume", "{log:?}");
            assert_eq!(fate_of("gpt-6-luna", "", log, How::Cut), "lost", "{log:?}");
        }
        // At once and without a word, it never began. Without the log, or with half a line, that is not sure.
        let at_once = |log| fate_of("gpt-6-luna", "", log, How::EndedAtOnce);
        assert_eq!(at_once(Some("")), "fresh");
        assert_eq!(at_once(Some(garbled)), "lost");
        assert_eq!(at_once(None), "lost");
        // Work counts, also without a word of a session.
        let worked = r#"{"type":"item.completed","item":{"type":"reasoning"}}"#;
        assert_eq!(at_once(Some(worked)), "lost");
        assert_eq!(fate_of("claude-a", ID, None, How::NotStarted), "fresh");
        fs::remove_dir_all(&run).unwrap();
    }

    #[test]
    fn a_damaged_time_in_the_note_is_an_error_not_a_fresh_allowance() {
        let run = run_folder("note");
        for used in ["inf", "1e300", "-1", "NaN", "soon", ""] {
            fs::write(run.join(NOTE), format!("{ID}\n{used}\n")).unwrap();
            assert!(note(&run).is_err_and(|e| e.contains("damaged")), "{used}");
        }
        write_note(&run, ID, 12.5).unwrap();
        assert_eq!(note(&run).unwrap().unwrap().used, 12.5);
        fs::remove_dir_all(&run).unwrap();
    }
}
