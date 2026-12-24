//! One build: a fresh work folder, the coding agent of the version's model in it, and what is left of it into the run.

use std::env;
use std::fs::{self, File};
use std::hash::{BuildHasher, Hasher, RandomState};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use super::Work;
use crate::files::{at, copy_dir, entries, move_dir};
use crate::freeze::{frames_dir, is_video, now};
use crate::process::{Ended, Tree};
use crate::providers::provider_of;
use crate::result::Verdict;
use crate::{Outcome, Provider, Result, Run, State, Version, agent, outside, places, prompt};

/// The file in a run that says where its work folder is.
pub const WORK_NOTE: &str = "work.txt";

fn work_root() -> PathBuf {
    env::var_os("LOCALAPPDATA")
        .map_or_else(env::temp_dir, PathBuf::from)
        .join("blender-bench")
        .join("work")
}

/// Random names: they tell nothing of the version or of other runs.
fn random_name() -> String {
    format!("{:016x}", RandomState::new().build_hasher().finish())
}

/// A new work folder, not yet made, with a parent of its own: `..` shows the session no other one.
pub fn new_work() -> PathBuf {
    work_root().join(random_name()).join(random_name())
}

/// Removes a work folder and its private parent, and nothing that is not one.
pub fn remove_work(folder: &Path) {
    let root = work_root();
    if let Some(parent) = folder.parent().filter(|p| p.parent() == Some(&root)) {
        let _ = fs::remove_dir_all(parent);
    }
}

pub fn build(work: &Work, run: &Run) {
    let halt = work.halted(work.provider(run));
    let halted = || halt.load(Ordering::SeqCst);
    // Its clock starts only once it has a place.
    let waits = |reason: &str| {
        work.save(
            run,
            &Outcome {
                reason: reason.into(),
                ..Outcome::default()
            },
        );
    };
    let _place = match work.place(places::take, halted, waits) {
        Ok(Some(place)) => place,
        Ok(None) => return,
        Err(reason) => {
            halt.store(true, Ordering::SeqCst);
            return work.save(
                run,
                &Outcome {
                    reason,
                    ..Outcome::default()
                },
            );
        }
    };
    let mut outcome = Outcome {
        state: State::Building,
        started: Some(now()),
        ..Outcome::default()
    };
    let folder = new_work();
    work.save(run, &outcome);
    let mut verdict = attempt(work, run, &folder, &mut outcome).unwrap_or_else(Verdict::Halt);
    // Files that did not get into the run would look like files the model did not write.
    match keep(&folder, &run.dir) {
        Ok(()) => remove_work(&folder),
        Err(e) => verdict = Verdict::Halt(e),
    }
    match verdict {
        Verdict::Completed => match check_files(&run.dir.join("out")) {
            Ok(()) => outcome.state = State::Built,
            Err(reason) => (outcome.state, outcome.reason) = (State::Failed, reason),
        },
        Verdict::Failed(reason) => (outcome.state, outcome.reason) = (State::Failed, reason),
        Verdict::Halt(reason) => {
            // A stop by the user is no reason to hold back other builds; `stop` does that.
            if !work.stopped() {
                halt.store(true, Ordering::SeqCst);
            }
            outcome = Outcome {
                reason,
                ..Outcome::default()
            };
        }
    }
    work.save(run, &outcome);
}

/// Sets the work folder up and runs the agent in it. An error is the app's fault, never the model's.
fn attempt(work: &Work, run: &Run, folder: &Path, outcome: &mut Outcome) -> Result<Verdict> {
    clear(&run.dir)?;
    let experiment = &work.experiment;
    let version = experiment
        .versions
        .iter()
        .find(|v| v.id == run.version)
        .ok_or_else(|| format!("no version {}", run.version))?;
    fs::create_dir_all(folder).map_err(at(folder))?;
    fs::write(run.dir.join(WORK_NOTE), folder.to_string_lossy().as_bytes())
        .map_err(at(&run.dir))?;
    let provider = provider_of(&version.model)?;
    let agent_prompt = fill(work, version, provider, folder)?;

    let prompt_file = run.dir.join("prompt.md");
    let text = prompt::build(&experiment.case, &experiment.case_dir, &agent::blender())?;
    fs::write(&prompt_file, text).map_err(at(&prompt_file))?;
    let log_file = run.dir.join("log.jsonl");
    let error_file = run.dir.join("stderr.log");
    let mut command = agent::build_command(version, folder, agent_prompt.as_deref())?;
    command
        .stdin(Stdio::from(
            File::open(&prompt_file).map_err(at(&prompt_file))?,
        ))
        .stdout(Stdio::from(File::create(&log_file).map_err(at(&log_file))?))
        .stderr(Stdio::from(
            File::create(&error_file).map_err(at(&error_file))?,
        ));

    let start = Instant::now();
    let limit = Duration::from_secs(u64::from(experiment.case.minutes) * 60);
    let program = provider.program();
    let tree = Tree::spawn(&mut command).map_err(|e| format!("{program} did not start: {e}"))?;
    let ended = tree
        .wait(limit, &work.stop)
        .map_err(|e| format!("{program}: {e}"))?;

    outcome.seconds = start.elapsed().as_secs_f64();
    let log = read_lossy(&log_file);
    let ending = agent::ending(&version.model, &log, &read_lossy(&error_file))?;
    outcome.model_seconds = ending.model_seconds;
    outcome.cost_usd = ending.cost_usd;
    outcome.turns = ending.turns;
    let blender = agent::blender();
    let allowed: Vec<&Path> = blender.parent().into_iter().collect();
    // TEMP can be in its short 8.3 form; a log shows either.
    let short = env::temp_dir();
    let long = fs::canonicalize(&short).map_or_else(
        |_| short.clone(),
        |p| PathBuf::from(p.to_string_lossy().trim_start_matches(r"\\?\")),
    );
    outcome.outside = outside::scan(&log, folder, &[&short, &long], &allowed);
    Ok(match ended {
        Ended::Stopped => Verdict::Halt("Stopped".into()),
        Ended::TimedOut => Verdict::Failed("Out of time".into()),
        Ended::Exit(_) => ending.verdict,
    })
}

/// Removes what an earlier try left.
fn clear(run: &Path) -> Result<()> {
    for name in ["out", "work", "shots"] {
        let folder = run.join(name);
        if folder.exists() {
            fs::remove_dir_all(&folder).map_err(at(&folder))?;
        }
    }
    for name in ["log.jsonl", "stderr.log", "photograph.log"] {
        let file = run.join(name);
        if file.exists() {
            fs::remove_file(&file).map_err(at(&file))?;
        }
    }
    Ok(())
}

/// The references and the skills; gives the agent prompt, if the version has one.
fn fill(
    work: &Work,
    version: &Version,
    provider: Provider,
    folder: &Path,
) -> Result<Option<String>> {
    let case_refs = work.experiment.case_dir.join("refs");
    if case_refs.is_dir() {
        let refs = folder.join("refs");
        copy_dir(&case_refs, &refs)?;
        // The frames stand for the video, so that every version sees the same.
        for file in entries(&refs)? {
            if is_video(&file) && frames_dir(&file).is_dir() {
                fs::remove_file(&file).map_err(at(&file))?;
            }
        }
    }
    let frozen = work
        .store
        .experiment_dir(&work.experiment.id)
        .join("versions")
        .join(&version.id);
    if frozen.join("skills").is_dir() {
        copy_dir(
            &frozen.join("skills"),
            &folder.join(agent::skills_dir(provider)),
        )?;
    }
    let file = frozen.join("agent.md");
    if !file.is_file() {
        return Ok(None);
    }
    let text = fs::read_to_string(&file).map_err(at(&file))?;
    Ok(Some(prompt::without_frontmatter(&text).into()))
}

/// `out/` of the work folder becomes `out/` of the run, and the rest (the scripts) `work/`.
fn keep(folder: &Path, run: &Path) -> Result<()> {
    if !folder.is_dir() {
        return Ok(());
    }
    // Copies of frozen files.
    for name in [".claude", ".agents", "refs"] {
        let _ = fs::remove_dir_all(folder.join(name));
    }
    if folder.join("out").is_dir() {
        move_dir(&folder.join("out"), &run.join("out"))?;
    }
    move_dir(folder, &run.join("work"))
}

/// Both files are there and start as their format does. Whether they open is seen with the pictures.
fn check_files(out: &Path) -> std::result::Result<(), String> {
    // A .blend is plain or compressed (zstd, or gzip before Blender 3).
    let files: [(&str, &[&[u8]]); 2] = [
        (
            "model.blend",
            &[b"BLENDER", &[0x28, 0xb5, 0x2f, 0xfd], &[0x1f, 0x8b]],
        ),
        ("model.glb", &[b"glTF"]),
    ];
    for (name, starts) in files {
        let mut head = Vec::new();
        File::open(out.join(name))
            .and_then(|file| file.take(16).read_to_end(&mut head))
            .map_err(|_| format!("No out/{name} was written"))?;
        if !starts.iter().any(|start| head.starts_with(start)) {
            return Err(format!("out/{name} is broken"));
        }
    }
    Ok(())
}

pub fn read_lossy(file: &Path) -> String {
    String::from_utf8_lossy(&fs::read(file).unwrap_or_default()).into_owned()
}
