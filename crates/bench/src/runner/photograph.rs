//! The pictures and checks of one built run, with `blender/photograph.py` in headless Blender.

use std::fs::{self, File};
use std::process::{Command, Stdio};
use std::time::Duration;

use super::Work;
use crate::files::{at, read_json};
use crate::process::{Ended, Tree};
use crate::{Checks, Outcome, Result, Run, State, agent, places};

/// The exit code of the script for a file that the model got wrong.
const BROKEN: i32 = 3;
const LIMIT: Duration = Duration::from_secs(20 * 60);

pub fn photograph(work: &Work, run: &Run) {
    let mut outcome = run.outcome.clone();
    let waits = |reason: &str| {
        let mut waiting = outcome.clone();
        waiting.reason = reason.into();
        // Pictures cost nothing: a failed write only stops the runner's new sessions.
        let _ = work.save(run, &waiting);
    };
    let _place = match work.place(places::take_picture, || false, waits) {
        Ok(Some(place)) => place,
        Ok(None) => return,
        Err(reason) => {
            outcome.reason = reason;
            let _ = work.save(run, &outcome);
            return;
        }
    };
    outcome.state = State::Photographing;
    outcome.reason.clear();
    let _ = work.save(run, &outcome);
    if let Err(reason) = attempt(work, run, &mut outcome) {
        // Not the model's fault: the next start tries again.
        (outcome.state, outcome.reason) = (State::Built, reason);
    }
    let _ = work.save(run, &outcome);
}

fn attempt(work: &Work, run: &Run, outcome: &mut Outcome) -> Result<()> {
    let shots = run.dir.join("shots");
    if shots.exists() {
        fs::remove_dir_all(&shots).map_err(at(&shots))?;
    }
    fs::create_dir_all(&shots).map_err(at(&shots))?;
    let log_file = run.dir.join("photograph.log");
    let log = File::create(&log_file).map_err(at(&log_file))?;
    let errors = log.try_clone().map_err(at(&log_file))?;
    let out = run.dir.join("out");
    let mut command = Command::new(agent::blender());
    command
        .args([
            "-b",
            "--factory-startup",
            "--disable-autoexec",
            "--python-exit-code",
            "1",
            "-P",
        ])
        .arg(work.store.root().join("blender").join("photograph.py"))
        .arg("--")
        .args([out.join("model.blend"), out.join("model.glb")])
        .arg(&shots)
        .arg(work.experiment.case_dir.join("case.json"))
        .stdin(Stdio::null())
        .stdout(Stdio::from(log))
        .stderr(Stdio::from(errors));
    let tree = Tree::spawn(&mut command).map_err(|e| format!("Blender did not start: {e}"))?;
    let (ended, _) = tree
        .wait(LIMIT, &work.stop)
        .map_err(|e| format!("Blender: {e}"))?;
    match ended {
        Ended::Stopped => return Err("Stopped".into()),
        Ended::TimedOut => {
            outcome.state = State::Failed;
            outcome.reason = "Its pictures take more than 20 minutes".into();
        }
        Ended::Exit(status) if status.success() => {
            let checks: Checks = read_json(&shots.join("checks.json"))?;
            outcome.checks = Some(checks);
            outcome.state = State::Done;
        }
        Ended::Exit(status) if status.code() == Some(BROKEN) => {
            outcome.state = State::Failed;
            outcome.reason = fs::read_to_string(shots.join("broken.txt"))
                .unwrap_or_else(|_| "Broken files".into());
        }
        Ended::Exit(_) => return Err("The pictures failed: see photograph.log in the run".into()),
    }
    Ok(())
}
