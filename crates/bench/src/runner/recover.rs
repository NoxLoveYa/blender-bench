//! What a crash, a restart or a full disk left half done. A session that had ended was paid for: its run is finished,
//! never built again. One that was cut is gone on with, or waits for the word to build it again.

use std::fs;
use std::io;
use std::path::Path;
use std::time::{Duration, UNIX_EPOCH};

use super::build;
use super::session::{self, Fate, How};
use crate::files::{at, write_json};
use crate::result::Verdict;
use crate::{Outcome, Result, Run, State, Version, agent};

/// Why a cut run from before sessions were kept is lost.
const OLDER: &str = "an older version of this program started it";

/// Puts a run into a state that the work goes on from, and drops the reason it waited for. After an error, what this
/// run left is all still there.
pub fn recover(versions: &[Version], run: &mut Run) -> Result<()> {
    let file = run.dir.join("outcome.json");
    // It is written when the benchmark is made: a missing one is damage, and says nothing about what was spent.
    let gone = !file.try_exists().map_err(at(&file))?;
    let mut finished = false;
    if gone && !holds_session(&run.dir)? {
        fs::create_dir_all(&run.dir).map_err(at(&run.dir))?;
    } else if gone || run.outcome.state == State::Building {
        let mut outcome = run.outcome.clone();
        if let Some(verdict) = ended(versions, run, &mut outcome)? {
            if let Some(folder) = build::noted_work(&run.dir)? {
                build::collect(&folder, &run.dir).map_err(|e| {
                    format!("run \"{}\" is built but cannot be finished: {e}", run.id)
                })?;
            }
            let failed = match verdict {
                Verdict::Failed(reason) => Some(reason),
                _ => None,
            };
            build::settle(&mut outcome, failed, &run.dir)
                .map_err(|e| format!("run \"{}\" is built but cannot be finished: {e}", run.id))?;
            run.outcome = outcome;
            finished = true;
        } else if gone {
            return Err(format!(
                "run \"{}\": outcome.json is missing and its log does not show a finished session, so it is not \
                 built again by itself. Nothing was deleted. To build it again, move {} away.",
                run.id,
                run.dir.display()
            ));
        } else {
            cut(versions, run)?;
        }
    } else {
        match run.outcome.state {
            State::Photographing => run.outcome.state = State::Built,
            // Only `Store::build_again` takes it up, and until then it says why.
            State::Waiting if run.outcome.lost => return Ok(()),
            State::Waiting if older(versions, run)? => {
                session::lose(&run.dir, &mut run.outcome, OLDER);
                return write_json(&file, &run.outcome);
            }
            State::Waiting if !run.outcome.reason.is_empty() => {}
            State::Built if !run.outcome.reason.is_empty() => {}
            _ => return Ok(()),
        }
        run.outcome.reason.clear();
    }
    write_json(&file, &run.outcome)?;
    if finished && let Some(model) = model(versions, run) {
        session::forget(model, &run.dir);
    }
    Ok(())
}

fn model<'a>(versions: &'a [Version], run: &Run) -> Option<&'a str> {
    let version = versions.iter().find(|v| v.id == run.version);
    version.map(|v| v.model.as_str())
}

/// A session that was cut before there was a note of it: it has a log that does not show that nothing was spent.
fn older(versions: &[Version], run: &Run) -> Result<bool> {
    let log = run.dir.join(session::LOG);
    // A damaged note is one too: the build says what is wrong with it.
    if !matches!(session::note(&run.dir), Ok(None))
        || !log.try_exists().map_err(at(&log))?
        || run.outcome.reason.contains(" did not start: ")
    {
        return Ok(false);
    }
    let Some(model) = model(versions, run) else {
        return Ok(true);
    };
    let errors = session::read(&run.dir.join(session::ERRORS))?;
    let part = agent::part(model, &session::read(&log)?, &errors)?;
    Ok(!part.unpaid)
}

/// The run was `Building` and its session did not end.
fn cut(versions: &[Version], run: &mut Run) -> Result<()> {
    let model = model(versions, run).ok_or_else(|| format!("no version {}", run.version))?;
    let note = match session::note(&run.dir) {
        Ok(note) => note,
        // Only this run waits, and gets no session: what it used is not known.
        Err(why) => {
            (run.outcome.state, run.outcome.reason) = (State::Waiting, why);
            return Ok(());
        }
    };
    run.outcome.cached = build::cached(model, &run.dir);
    let fate = match &note {
        Some(note) if !note.spent_nothing() => session::fate(model, &run.dir, How::Cut)?,
        None if older(versions, run)? => Fate::Lost(OLDER),
        _ => Fate::Fresh,
    };
    match fate {
        Fate::Fresh => {
            session::forget(model, &run.dir);
            // Its work folder stayed behind, where a later build could read it.
            build::clear_work(&run.dir);
            session::note_nothing_spent(&run.dir)?;
            run.outcome = Outcome::default();
        }
        Fate::Resume => {
            let log = run.dir.join(session::LOG);
            let ran = if log.try_exists().map_err(at(&log))? {
                span(&log, run.outcome.started)?.1
            } else {
                0.0
            };
            run.outcome = Outcome {
                cached: run.outcome.cached,
                started: run.outcome.started,
                seconds: ran.max(note.map_or(0.0, |note| note.used)),
                resumed: run.outcome.resumed,
                ..Outcome::default()
            };
        }
        Fate::Lost(why) => session::lose(&run.dir, &mut run.outcome, why),
    }
    Ok(())
}

fn holds_session(run: &Path) -> Result<bool> {
    for name in [
        "prompt.md",
        "session.txt",
        "log.jsonl",
        "stderr.log",
        "work.txt",
        "out",
        "work",
        "shots",
    ] {
        let path = run.join(name);
        if path.try_exists().map_err(at(&path))? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The start of a build, and the seconds from there to the last write of its log: the time that was not saved.
fn span(log: &Path, started: Option<u64>) -> Result<(u64, f64)> {
    let written = fs::metadata(log).map_err(at(log))?;
    let start = match started {
        Some(seconds) => UNIX_EPOCH + Duration::from_secs(seconds),
        None => written.created().map_err(at(log))?,
    };
    let last = written.modified().map_err(at(log))?;
    Ok((
        start
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs(),
        last.duration_since(start).unwrap_or_default().as_secs_f64(),
    ))
}

/// How the session of this run ended, with its numbers put into `outcome`. None when it was cut in the middle, or
/// ended with a halt.
fn ended(versions: &[Version], run: &Run, outcome: &mut Outcome) -> Result<Option<Verdict>> {
    // Saved right after the session: its time, and in `reason` why the model's build failed.
    if outcome.seconds > 0.0 {
        let reason = std::mem::take(&mut outcome.reason);
        return Ok(Some(if reason.is_empty() {
            Verdict::Completed
        } else {
            Verdict::Failed(reason)
        }));
    }
    let Some(model) = model(versions, run) else {
        return Ok(None);
    };
    // Only the last part tells the end: an earlier one ended in a halt.
    let log_file = run.dir.join(session::LOG);
    let log = match fs::read(&log_file) {
        Ok(log) => String::from_utf8_lossy(&log).into_owned(),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        // Taken for a cut session, a log that is only locked would be paid for again.
        Err(e) => return Err(at(&log_file)(e)),
    };
    let errors = build::read_lossy(&run.dir.join(session::ERRORS));
    let ending = agent::ending(model, &log, &errors)?;
    if matches!(ending.verdict, Verdict::Halt(_)) {
        return Ok(None);
    }
    let folder = build::noted_work(&run.dir)?;
    build::numbers(model, &run.dir, folder.as_deref(), outcome)?;
    let (started, seconds) = span(&log_file, outcome.started)?;
    // A finished session is finished also with a damaged note: that only loses the time of earlier parts.
    let used = session::note(&run.dir)
        .ok()
        .flatten()
        .map_or(0.0, |note| note.used);
    (outcome.started, outcome.seconds) = (Some(started), seconds.max(used));
    Ok(Some(ending.verdict))
}

#[cfg(test)]
mod tests {
    use std::os::windows::fs::OpenOptionsExt;
    use std::path::PathBuf;

    use super::*;
    use crate::Skills;

    /// A run that its worker left `Building`, with this much time saved.
    fn building(name: &str, seconds: f64) -> (PathBuf, Vec<Version>, Run) {
        let dir = std::env::temp_dir().join(format!("bench-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("out")).unwrap();
        let outcome = Outcome {
            state: State::Building,
            seconds,
            ..Outcome::default()
        };
        write_json(&dir.join("outcome.json"), &outcome).unwrap();
        let version = Version {
            id: "a".into(),
            title: "a".into(),
            model: "claude-a".into(),
            effort: "low".into(),
            skills: Skills::None,
        };
        let run = Run {
            id: "a-1".into(),
            version: "a".into(),
            number: 1,
            dir: dir.clone(),
            outcome,
        };
        (dir, vec![version], run)
    }

    #[test]
    fn a_locked_file_leaves_a_paid_build_to_be_finished_later() {
        let (dir, versions, mut run) = building("locked", 10.0);
        fs::write(dir.join("out/model.blend"), "BLENDER").unwrap();
        fs::write(dir.join("out/model.glb"), "glTF").unwrap();
        let saved = fs::read(dir.join("outcome.json")).unwrap();
        let held = fs::File::options()
            .read(true)
            .share_mode(0)
            .open(dir.join("out/model.glb"))
            .unwrap();
        let error = recover(&versions, &mut run).unwrap_err();
        assert!(error.contains("model.glb"), "{error}");
        assert_eq!(fs::read(dir.join("outcome.json")).unwrap(), saved);
        drop(held);
        recover(&versions, &mut run).unwrap();
        assert_eq!(run.outcome.state, State::Built, "{}", run.outcome.reason);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_damaged_note_stops_only_its_own_run() {
        let (dir, versions, mut run) = building("damaged-note", 0.0);
        let note = "11111111-2222-4333-8444-555555555555\ninf\n";
        fs::write(dir.join("session.txt"), note).unwrap();
        // No error, which would stop the start of the whole benchmark.
        recover(&versions, &mut run).unwrap();
        assert_eq!(
            (run.outcome.state, run.outcome.lost),
            (State::Waiting, false)
        );
        assert!(
            run.outcome.reason.contains("damaged"),
            "{}",
            run.outcome.reason
        );
        fs::remove_dir_all(&dir).unwrap();
    }
}
