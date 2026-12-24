//! One build: a fresh work folder, the coding agent of the version's model in it, and what is left of it into the run.

use std::env;
use std::fs::{self, File};
use std::hash::{BuildHasher, Hasher, RandomState};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

use super::{STOPPED, Work};
use crate::files::{at, copy_dir, entries, is_link, move_dir};
use crate::freeze::{frames_dir, is_video, now};
use crate::process::{Ended, Tree};
use crate::providers::provider_of;
use crate::result::Verdict;
use crate::{Outcome, Provider, Result, Run, State, Version, agent, outside, places, prompt};

/// The file in a run or a review that says where its work folder is: the two random names under the work root.
const WORK_NOTE: &str = "work.txt";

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

fn is_random_name(name: &str) -> bool {
    name.len() == 16 && name.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f'))
}

/// A new work folder, not yet made, with a parent of its own: `..` shows the session no other one.
pub fn new_work() -> PathBuf {
    work_root().join(random_name()).join(random_name())
}

/// The work folder under `root` that a note names, if it names one that `new_work` can have made: nothing else is
/// taken from a file, as that folder gets removed. Notes used to hold the full path.
fn named(root: &Path, note: &str) -> Option<PathBuf> {
    let note = note.trim();
    let names = Path::new(note)
        .strip_prefix(root)
        .ok()
        .and_then(Path::to_str)
        .unwrap_or(note);
    let (parent, folder) = names.split_once('\\')?;
    (is_random_name(parent) && is_random_name(folder)).then(|| root.join(parent).join(folder))
}

/// Notes in `dir` where the work folder of its session is.
pub fn note_work(dir: &Path, folder: &Path) -> Result<()> {
    let names = folder
        .strip_prefix(work_root())
        .map_err(|e| format!("{}: {e}", folder.display()))?;
    let note = dir.join(WORK_NOTE);
    fs::write(&note, names.to_string_lossy().as_bytes()).map_err(at(&note))
}

/// The work folder that the note in `dir` leads to; none without a note, or with one that names none.
pub fn noted_work(dir: &Path) -> Result<Option<PathBuf>> {
    let note = dir.join(WORK_NOTE);
    match fs::read(&note) {
        Ok(text) => Ok(named(&work_root(), &String::from_utf8_lossy(&text))),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(at(&note)(e)),
    }
}

/// Removes the work folder that the note in `dir` leads to.
pub fn clear_work(dir: &Path) {
    if let Ok(Some(folder)) = noted_work(dir) {
        remove_work(&folder);
    }
}

/// A junction or symlink on the way down from the work root leads to what is not ours.
fn check_links(folder: &Path) -> Result<()> {
    let link = [folder.parent(), Some(folder)]
        .into_iter()
        .flatten()
        .find(|part| is_link(part));
    match link {
        Some(link) => Err(format!(
            "{} is a link to another folder: it is left as it is",
            link.display()
        )),
        None => Ok(()),
    }
}

/// Removes a work folder and its private parent, and nothing that is not one.
pub fn remove_work(folder: &Path) {
    remove_under(&work_root(), folder);
}

fn remove_under(root: &Path, folder: &Path) {
    // Exactly the root and two random names: with a `..` or any other name it could lead anywhere.
    let ours = named(root, &folder.to_string_lossy()).as_deref() == Some(folder);
    if ours
        && check_links(folder).is_ok()
        && let Some(parent) = folder.parent()
    {
        // It removes the links that the model left, not what is behind them.
        let _ = fs::remove_dir_all(parent);
    }
}

pub fn build(work: &Work, run: &Run) {
    let provider = work.provider(run);
    // Its clock starts only once it has a place.
    let waits = |reason: &str| {
        // A failed write stops the runner's new sessions by itself.
        let _ = work.save(
            run,
            &Outcome {
                reason: reason.into(),
                ..Outcome::default()
            },
        );
    };
    let _place = match work.place(places::take, || work.halted(provider), waits) {
        Ok(Some(place)) => place,
        Ok(None) => return,
        Err(reason) => {
            work.halt(provider);
            return waits(&reason);
        }
    };
    // Before `Building` is on disk: what a run in that state holds is of this session, which recovery relies on.
    if let Err(reason) = clear(&run.dir) {
        work.halt(provider);
        return waits(&reason);
    }
    let mut outcome = Outcome {
        state: State::Building,
        started: Some(now()),
        ..Outcome::default()
    };
    // Without this on disk a session could be paid for twice.
    if work.save(run, &outcome).is_err() {
        return;
    }
    let folder = new_work();
    let mut verdict = attempt(work, run, &folder, &mut outcome).unwrap_or_else(Verdict::Halt);
    let ended = match &verdict {
        Verdict::Completed => Some(String::new()),
        Verdict::Failed(reason) => Some(reason.clone()),
        // A stop by the user is no reason to hold back other builds; `stop` does that.
        Verdict::Halt(_) => {
            if !work.stopped() {
                work.halt(provider);
            }
            None
        }
    };
    let paid = ended.is_some();
    if let Some(reason) = ended {
        // From here on a crash finishes this run and does not build it again.
        let _ = work.save(
            run,
            &Outcome {
                reason,
                ..outcome.clone()
            },
        );
    }
    // Files that did not get into the run would look like files the model did not write.
    if let Err(e) = collect(&folder, &run.dir) {
        if paid {
            // Left `Building`: the next start moves the files and finishes it.
            work.halt(provider);
            return eprintln!("run \"{}\": {e}", run.id);
        }
        verdict = Verdict::Halt(e);
    }
    settle(&mut outcome, verdict, &run.dir);
    let _ = work.save_end(run, &outcome);
}

/// The state of a run whose session ended so, with its files in the run.
pub fn settle(outcome: &mut Outcome, verdict: Verdict, run: &Path) {
    match verdict {
        Verdict::Completed => match check_files(&run.join("out")) {
            Ok(()) => outcome.state = State::Built,
            Err(reason) => (outcome.state, outcome.reason) = (State::Failed, reason),
        },
        Verdict::Failed(reason) => (outcome.state, outcome.reason) = (State::Failed, reason),
        Verdict::Halt(reason) => {
            *outcome = Outcome {
                reason,
                ..Outcome::default()
            };
        }
    }
}

/// Sets the work folder up and runs the agent in it. An error is the app's fault, never the model's.
fn attempt(work: &Work, run: &Run, folder: &Path, outcome: &mut Outcome) -> Result<Verdict> {
    let experiment = &work.experiment;
    let version = experiment
        .versions
        .iter()
        .find(|v| v.id == run.version)
        .ok_or_else(|| format!("no version {}", run.version))?;
    fs::create_dir_all(folder).map_err(at(folder))?;
    note_work(&run.dir, folder)?;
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

    // Preparing the folder can take long: a stop or a halt may have come since the place was taken.
    if work.stopped() {
        return Ok(Verdict::Halt(STOPPED.into()));
    }
    if work.halted(provider) {
        return Ok(Verdict::Halt(String::new()));
    }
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
    outcome.outside = opened_outside(&log, folder);
    Ok(match ended {
        Ended::Stopped => Verdict::Halt("Stopped".into()),
        Ended::TimedOut => Verdict::Failed("Out of time".into()),
        Ended::Exit(_) => ending.verdict,
    })
}

/// The paths outside its work folder that the log of a build shows.
pub fn opened_outside(log: &str, folder: &Path) -> Vec<String> {
    let blender = agent::blender();
    let allowed: Vec<&Path> = blender.parent().into_iter().collect();
    // TEMP can be in its short 8.3 form; a log shows either.
    let short = env::temp_dir();
    let long = fs::canonicalize(&short).map_or_else(
        |_| short.clone(),
        |p| PathBuf::from(p.to_string_lossy().trim_start_matches(r"\\?\")),
    );
    outside::scan(log, folder, &[&short, &long], &allowed)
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

/// What a session left in its work folder goes into the run, and the folder goes.
pub fn collect(folder: &Path, run: &Path) -> Result<()> {
    keep(folder, run)?;
    remove_work(folder);
    Ok(())
}

/// `out/` of the work folder becomes `out/` of the run, and the rest (the scripts) `work/`.
fn keep(folder: &Path, run: &Path) -> Result<()> {
    check_links(folder)?;
    if !folder.try_exists().map_err(at(folder))? {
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

#[cfg(test)]
mod tests {
    use std::process::Command;

    use super::*;

    const A: &str = "0123456789abcdef";
    const B: &str = "fedcba9876543210";

    fn junction(link: &Path, target: &Path) {
        let made = Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .args([link, target])
            .output()
            .unwrap();
        assert!(made.status.success(), "{made:?}");
    }

    #[test]
    fn a_damaged_note_or_a_junction_leads_to_no_other_folder() {
        let base = env::temp_dir().join(format!("bench-work-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let (root, other, run) = (base.join("work"), base.join("other"), base.join("run"));
        // What must still be there at the end.
        let sentinel = other.join(B).join("sentinel");
        fs::create_dir_all(sentinel.parent().unwrap()).unwrap();
        fs::write(&sentinel, "").unwrap();
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(&run).unwrap();

        let full = root.join(A).join(B);
        for note in [
            r"..\x".into(),
            format!(r"{A}\.."),
            format!(r"{A}\{B}\..\.."),
            format!(r"{}\..\x", root.display()),
            format!(r"{}\{A}\{B}", other.display()),
            other.display().to_string(),
            format!(r"{A}\{}", B.to_uppercase()),
        ] {
            assert_eq!(named(&root, &note), None, "{note}");
        }
        assert_eq!(named(&root, &format!("{A}\\{B}\n")), Some(full.clone()));
        // As written before.
        assert_eq!(
            named(&root, &full.display().to_string()),
            Some(full.clone())
        );
        remove_under(&root, &root.join("..").join("other"));
        assert!(sentinel.is_file());

        // The parent of the work folder, then the folder itself, is a junction to elsewhere.
        junction(&root.join(A), &other);
        remove_under(&root, &full);
        assert!(keep(&full, &run).is_err());
        assert!(sentinel.is_file() && root.join(A).exists());
        fs::remove_dir(root.join(A)).unwrap();
        fs::create_dir_all(root.join(A)).unwrap();
        junction(&full, sentinel.parent().unwrap());
        remove_under(&root, &full);
        assert!(keep(&full, &run).is_err());
        assert!(sentinel.is_file() && full.exists());

        // Junctions that the model left in its folder are neither followed by the move nor by the removal.
        fs::remove_dir(&full).unwrap();
        fs::create_dir_all(&full).unwrap();
        for name in ["out", "refs", ".claude", "deeper"] {
            junction(&full.join(name), sentinel.parent().unwrap());
        }
        keep(&full, &run).unwrap();
        remove_under(&root, &full);
        assert!(sentinel.is_file());
        assert!(!run.join("out").exists());
        // The way of another drive, which copies.
        copy_dir(&run.join("work"), &base.join("copy")).unwrap();
        assert!(!base.join("copy").join("deeper").exists());
        fs::remove_dir_all(&base).unwrap();
        assert!(!base.exists());
    }
}
