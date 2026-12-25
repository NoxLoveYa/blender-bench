//! What a crash, a restart or a full disk left half done. A session that had ended was paid for: its run is finished,
//! never built again. One that was cut is gone on with, or waits for the word to build it again.

use std::fs;
use std::io;

use super::build;
use super::session::{self, Fate, Held, How};
use crate::files::{at, write_json};
use crate::result::Verdict;
use crate::{Outcome, Result, Run, State, Version, agent};

/// Puts a run into a state that the work goes on from, and drops the reason it waited for. After an error, what this
/// run left is all still there.
pub fn recover(versions: &[Version], run: &mut Run) -> Result<()> {
    let file = run.dir.join("outcome.json");
    // It is written when the benchmark is made: a missing one is damage, and says nothing about what was spent.
    let gone = !file.try_exists().map_err(at(&file))?;
    let mut finished = false;
    if gone && !session::holds(&run.dir)? {
        fs::create_dir_all(&run.dir).map_err(at(&run.dir))?;
    } else if gone || run.outcome.state == State::Building {
        let mut outcome = run.outcome.clone();
        if let Some(verdict) = ended(versions, run, &mut outcome)? {
            let folder = build::noted_work(&run.dir)?;
            // It ended, and its files are in a work folder that is another's: not the model's fault.
            if folder.is_none()
                && matches!(verdict, Verdict::Completed)
                && build::read_note(&run.dir)?.is_some()
                && !run.dir.join("out").is_dir()
            {
                session::lose(&run.dir, &mut outcome, build::NOT_OURS);
                run.outcome = outcome;
                return write_json(&file, &run.outcome);
            }
            if let Some(folder) = folder {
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
            State::Waiting if run.outcome.lost && !session::given_up(&run.dir) => return Ok(()),
            // That was asked for, and only its note could be written.
            State::Waiting if run.outcome.lost => run.outcome = Outcome::default(),
            // What cannot be read now is for the build to say, which waits and looks again.
            State::Waiting
                if matches!(
                    session::held(
                        model(versions, run).unwrap_or_default(),
                        &run.dir,
                        &run.outcome
                    ),
                    Ok(Held::Unknown)
                ) =>
            {
                session::lose(&run.dir, &mut run.outcome, session::NO_NOTE);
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

pub(super) fn model<'a>(versions: &'a [Version], run: &Run) -> Option<&'a str> {
    let version = versions.iter().find(|v| v.id == run.version);
    version.map(|v| v.model.as_str())
}

/// The run was `Building` and its session did not end.
fn cut(versions: &[Version], run: &mut Run) -> Result<()> {
    let model = model(versions, run).ok_or_else(|| format!("no version {}", run.version))?;
    // Only this run waits, and gets no session: a file does not read now.
    let waits = |run: &mut Run, why| {
        run.outcome.seconds = ran(run)?;
        (run.outcome.state, run.outcome.reason) = (State::Waiting, why);
        Ok(())
    };
    let held = match session::held(model, &run.dir, &run.outcome) {
        Ok(held) => held,
        Err(why) => return waits(run, why),
    };
    run.outcome.cached = build::cached(model, &run.dir);
    let (fate, used) = match held {
        Held::Session(note) => match session::fate(model, &run.dir, How::Cut) {
            Ok(fate) => (fate, note.used),
            // As when a record of Codex that could be of this run does not read.
            Err(why) => return waits(run, why),
        },
        Held::Unknown => (Fate::Lost(session::NO_NOTE), 0.0),
        Held::Nothing => (Fate::Fresh, 0.0),
    };
    match fate {
        Fate::Fresh => {
            // Its work folder stayed behind, where a later build could read it.
            session::discard(Some(model), &run.dir);
            session::note_nothing_spent(&run.dir)?;
            run.outcome = Outcome::default();
        }
        Fate::Resume => {
            run.outcome = Outcome {
                cached: run.outcome.cached,
                started: run.outcome.started,
                seconds: ran(run)?.max(used),
                resumed: run.outcome.resumed,
                ..Outcome::default()
            };
        }
        Fate::Lost(why) => {
            run.outcome.seconds = ran(run)?.max(used);
            session::lose(&run.dir, &mut run.outcome, why);
        }
    }
    Ok(())
}

/// The seconds from the run's start to the last write of its newest log: the time of the cut part that was not saved.
fn ran(run: &Run) -> Result<f64> {
    let log = run.dir.join(session::LOG);
    Ok(if log.try_exists().map_err(at(&log))? {
        session::span(&log, run.outcome.started)?.1
    } else {
        0.0
    })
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
    let (started, seconds) = session::span(&log_file, outcome.started)?;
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
    fn without_its_note_a_run_is_fresh_only_on_proof() {
        let worked = r#"{"type":"assistant","message":{"model":"claude-a"}}"#;
        let refused = concat!(
            r#"{"type":"assistant","message":{"model":"<synthetic>"},"error":"rate_limit"}"#,
            "\n",
            r#"{"type":"result","is_error":true,"total_cost_usd":0,"usage":{"input_tokens":0,"output_tokens":0,"cache_read_input_tokens":0,"cache_creation_input_tokens":0},"modelUsage":{}}"#,
        );
        // What a run holds besides its state, whether a start is saved, and whether it may be built by itself.
        type Case<'a> = (&'a [(&'a str, &'a str)], bool, bool);
        let cases: [Case; 8] = [
            (&[], false, true),
            (&[("work.txt", "x"), ("prompt.md", "x")], false, false),
            (&[("log.2.jsonl", worked)], false, false),
            (&[("session.txt", "")], false, false),
            (&[], true, false),
            // A crash before the launch: the note that nothing is owed is there from the outset.
            (
                &[("session.txt", "none\n0\n"), ("prompt.md", "x")],
                true,
                true,
            ),
            (&[("log.jsonl", refused)], true, true),
            // The refusal is of the last part only.
            (
                &[("log.1.jsonl", worked), ("log.jsonl", refused)],
                true,
                false,
            ),
        ];
        for (n, (files, started, fresh)) in cases.into_iter().enumerate() {
            let (dir, versions, mut run) = building(&format!("no-note-{n}"), 0.0);
            fs::remove_dir(dir.join("out")).unwrap();
            run.outcome.started = started.then_some(1);
            for (name, text) in files {
                fs::write(dir.join(name), text).unwrap();
            }
            recover(&versions, &mut run).unwrap();
            assert_eq!(
                (run.outcome.state, run.outcome.lost),
                (State::Waiting, !fresh),
                "{n}: {}",
                run.outcome.reason
            );
            fs::remove_dir_all(&dir).unwrap();
        }
    }

    #[test]
    fn a_lost_run_is_taken_up_only_once_its_session_was_given_up() {
        let session = "11111111-2222-4333-8444-555555555555\n0\n";
        for (n, note) in [None, Some("damaged"), Some(session), Some("none\n0\n")]
            .into_iter()
            .enumerate()
        {
            let (dir, versions, mut run) = building(&format!("given-up-{n}"), 0.0);
            run.outcome = Outcome {
                lost: true,
                reason: "why".into(),
                ..Outcome::default()
            };
            write_json(&dir.join("outcome.json"), &run.outcome).unwrap();
            if let Some(note) = note {
                fs::write(dir.join("session.txt"), note).unwrap();
            }
            recover(&versions, &mut run).unwrap();
            let saved: Outcome = crate::files::read_json(&dir.join("outcome.json")).unwrap();
            assert_eq!(saved.lost, note != Some("none\n0\n"), "{note:?}");
            fs::remove_dir_all(&dir).unwrap();
        }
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
    fn a_locked_note_costs_a_cut_run_no_used_time() {
        let (dir, versions, mut run) = building("locked-note", 0.0);
        let now = std::time::UNIX_EPOCH.elapsed().unwrap().as_secs();
        run.outcome.started = Some(now - 100);
        fs::write(dir.join("log.jsonl"), "").unwrap();
        session::write_note(&dir, "11111111-2222-4333-8444-555555555555", 0.0).unwrap();
        let held = fs::File::options()
            .read(true)
            .share_mode(0)
            .open(dir.join("session.txt"))
            .unwrap();
        recover(&versions, &mut run).unwrap();
        drop(held);
        assert_eq!(
            (run.outcome.state, run.outcome.lost, run.outcome.started),
            (State::Waiting, false, Some(now - 100))
        );
        // The next part gets what is left after these.
        let saved: Outcome = crate::files::read_json(&dir.join("outcome.json")).unwrap();
        assert!(saved.seconds >= 90.0, "{}", saved.seconds);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_run_with_a_damaged_note_is_lost_alone() {
        let (dir, versions, mut run) = building("damaged-note", 0.0);
        let note = "11111111-2222-4333-8444-555555555555\ninf\n";
        fs::write(dir.join("session.txt"), note).unwrap();
        // No error, which would stop the start of the whole benchmark.
        recover(&versions, &mut run).unwrap();
        assert_eq!(
            (run.outcome.state, run.outcome.lost),
            (State::Waiting, true)
        );
        assert!(
            run.outcome.reason.contains("damaged"),
            "{}",
            run.outcome.reason
        );
        fs::remove_dir_all(&dir).unwrap();
    }
}
