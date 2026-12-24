//! What a crash, a restart or a full disk left half done. A session that had ended was paid for: its run is finished,
//! never built again.

use std::fs;
use std::io;
use std::path::Path;
use std::time::{Duration, UNIX_EPOCH};

use super::build;
use crate::files::{at, write_json};
use crate::result::Verdict;
use crate::{Outcome, Result, Run, State, Version, agent};

/// Puts a run into a state that the work goes on from, and drops the reason it waited for. After an error, what this
/// run left is all still there.
pub fn recover(versions: &[Version], run: &mut Run) -> Result<()> {
    let file = run.dir.join("outcome.json");
    // It is written when the benchmark is made: a missing one is damage, and says nothing about what was spent.
    let lost = !file.try_exists().map_err(at(&file))?;
    if lost && !holds_session(&run.dir)? {
        fs::create_dir_all(&run.dir).map_err(at(&run.dir))?;
    } else if lost || run.outcome.state == State::Building {
        let mut outcome = run.outcome.clone();
        if let Some(verdict) = ended(versions, run, &mut outcome)? {
            if let Some(folder) = build::noted_work(&run.dir)? {
                build::collect(&folder, &run.dir).map_err(|e| {
                    format!("run \"{}\" is built but cannot be finished: {e}", run.id)
                })?;
            }
            build::settle(&mut outcome, verdict, &run.dir);
            run.outcome = outcome;
        } else if lost {
            return Err(format!(
                "run \"{}\": outcome.json is missing and its log does not show a finished session, so it is not \
                 built again by itself. Nothing was deleted. To build it again, move {} away.",
                run.id,
                run.dir.display()
            ));
        } else {
            // Its work folder stayed behind, where a later build could read it.
            build::clear_work(&run.dir);
            run.outcome = Outcome::default();
        }
    } else {
        match run.outcome.state {
            State::Photographing => run.outcome.state = State::Built,
            State::Waiting if !run.outcome.reason.is_empty() => run.outcome = Outcome::default(),
            State::Built if !run.outcome.reason.is_empty() => {}
            _ => return Ok(()),
        }
        run.outcome.reason.clear();
    }
    write_json(&file, &run.outcome)
}

fn holds_session(run: &Path) -> Result<bool> {
    for name in [
        "prompt.md",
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

/// How the session of this run ended, with its numbers put into `outcome`. None when it was cut in the middle, or
/// ended with a halt: such a run is built again.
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
    let Some(version) = versions.iter().find(|v| v.id == run.version) else {
        return Ok(None);
    };
    let log_file = run.dir.join("log.jsonl");
    let log = match fs::read(&log_file) {
        Ok(log) => String::from_utf8_lossy(&log).into_owned(),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        // Taken for a cut session, a log that is only locked would be paid for again.
        Err(e) => return Err(at(&log_file)(e)),
    };
    let errors = build::read_lossy(&run.dir.join("stderr.log"));
    let ending = agent::ending(&version.model, &log, &errors)?;
    if matches!(ending.verdict, Verdict::Halt(_)) {
        return Ok(None);
    }
    outcome.model_seconds = ending.model_seconds;
    outcome.cost_usd = ending.cost_usd;
    outcome.turns = ending.turns;
    if let Some(folder) = build::noted_work(&run.dir)? {
        outcome.outside = build::opened_outside(&log, &folder);
    }
    // The time was not saved: from the start to the last write of the log.
    let written = fs::metadata(&log_file).map_err(at(&log_file))?;
    let start = match outcome.started {
        Some(seconds) => UNIX_EPOCH + Duration::from_secs(seconds),
        None => written.created().map_err(at(&log_file))?,
    };
    let last = written.modified().map_err(at(&log_file))?;
    outcome.seconds = last.duration_since(start).unwrap_or_default().as_secs_f64();
    outcome.started = Some(
        start
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs(),
    );
    Ok(Some(ending.verdict))
}
