//! One build: a fresh work folder, the coding agent of the version's model in it, and what is left of it into the run.

use std::env;
use std::fs::{self, File};
use std::hash::{BuildHasher, Hasher, RandomState};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use super::session::{self, Fate, Held, How};
use super::stagger::{Lead, Turn};
use super::{STOPPED, Work};
use crate::agent::{Records, Session};
use crate::files::{at, copy_dir, entries, is_link, move_dir, patiently, write_durable};
use crate::freeze::{frames_dir, is_video, now};
use crate::process::Ended;
use crate::providers::provider_of;
use crate::result::Verdict;
use crate::{
    Outcome, Provider, Result, Run, State, Version, agent, outside, owned, places, prompt,
};

/// The file in a run or a review that says where its work folder is: the two random names under the work root.
pub(super) const WORK_NOTE: &str = "work.txt";
/// Why a run is lost whose work folder is not surely its own.
pub(super) const NOT_OURS: &str = "its work folder is not recorded as this benchmark's, as after a copy, a restore \
                                   from a backup or a move to another drive";
/// The second line of a note whose folder got a record. 0.1.0 wrote neither.
const RECORDED: &str = "recorded";

pub fn work_root() -> PathBuf {
    places::state_dir().join("work")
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
/// taken from a file, as that folder gets removed. Its first line names it; 0.1.0 wrote the full path.
pub fn named(root: &Path, note: &str) -> Option<PathBuf> {
    let note = note.trim().lines().next()?;
    let names = Path::new(note)
        .strip_prefix(root)
        .ok()
        .and_then(Path::to_str)
        .unwrap_or(note);
    let (parent, folder) = names.split_once('\\')?;
    (is_random_name(parent) && is_random_name(folder)).then(|| root.join(parent).join(folder))
}

/// Notes in `dir` where the work folder of its session is, once a record says whose it is. Before it is made.
pub fn note_work(dir: &Path, folder: &Path) -> Result<()> {
    check_links(folder)?;
    let names = folder
        .strip_prefix(work_root())
        .map_err(|e| format!("{}: {e}", folder.display()))?;
    owned::record(folder, dir)?;
    let note = format!("{}\n{RECORDED}\n", names.to_string_lossy());
    write_durable(&dir.join(WORK_NOTE), &note)
}

/// The work folder that the note in `dir` names, whoever's it is; none without a note, or with one that names none.
pub fn read_note(dir: &Path) -> Result<Option<PathBuf>> {
    let note = dir.join(WORK_NOTE);
    match fs::read(&note) {
        Ok(text) => Ok(named(&work_root(), &String::from_utf8_lossy(&text))),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(at(&note)(e)),
    }
}

/// Whether the note in `dir` says that its folder got a record: 0.1.0 wrote one line.
fn recorded(dir: &Path) -> Result<bool> {
    let note = dir.join(WORK_NOTE);
    let text = fs::read(&note).map_err(at(&note))?;
    Ok(String::from_utf8_lossy(&text).trim().lines().count() > 1)
}

/// The work folder that the note in `dir` names, only if it is surely of that run or review, as a note can be a copy or
/// damaged: the folder's record gives it, or, for work of 0.1.0, which wrote no record, the program's own record of a
/// session of the run names it. Nothing else is read, collected or removed.
pub fn noted_work(dir: &Path) -> Result<Option<PathBuf>> {
    let Some(work) = read_note(dir)? else {
        return Ok(None);
    };
    let its = match owned::says(&work, dir)? {
        Some(its) => its,
        None => !recorded(dir)? && session::names_folder(dir, &work)?,
    };
    Ok(its.then_some(work))
}

/// Removes the work folder that the note in `dir` leads to.
pub fn clear_work(dir: &Path) {
    if let Ok(Some(folder)) = noted_work(dir) {
        remove_noted(&folder);
    }
}

/// Removes a folder that `noted_work` gave.
pub fn remove_noted(folder: &Path) {
    if let Err(e) = remove_work(folder) {
        aside!("{e}");
    }
}

/// Once the work folder and what was kept of its sessions are gone, so is its record.
pub fn release(folder: &Path) {
    let parent = folder.parent().map(Path::try_exists);
    let transcripts = || session::files_of(&owned::sessions(folder)?, folder);
    // Gone, and not only out of sight behind a link.
    if check_links(folder).is_ok()
        && matches!(parent, Some(Ok(false)))
        && transcripts().is_ok_and(|kept| kept.files.is_empty())
    {
        owned::clear(folder);
    }
}

/// The work folder of a session of which the program keeps nothing.
pub fn discard(folder: &Path) {
    if let Err(e) = remove_work(folder) {
        aside!("{e}");
    }
    release(folder);
}

/// A junction or symlink on the way to a work folder, from the work root on, leads to what is not ours: nothing is
/// made, gone on with, collected or removed through it.
pub fn check_links(folder: &Path) -> Result<()> {
    let parent = folder.parent();
    let way = [parent.and_then(Path::parent), parent, Some(folder)];
    match way.into_iter().flatten().find(|part| is_link(part)) {
        Some(link) => Err(format!(
            "{} is a link to another folder, so nothing is done through it",
            link.display()
        )),
        None => Ok(()),
    }
}

/// Removes a work folder and its private parent, and nothing that is not one.
fn remove_work(folder: &Path) -> Result<()> {
    remove_under(&work_root(), folder)
}

fn remove_under(root: &Path, folder: &Path) -> Result<()> {
    // Exactly the root and two random names: with a `..` or any other name it could lead anywhere.
    let ours = named(root, &folder.to_string_lossy()).as_deref() == Some(folder);
    let Some(parent) = folder.parent().filter(|_| ours) else {
        return Err(format!("{} is no work folder", folder.display()));
    };
    check_links(folder)?;
    // It removes the links that the model left, not what is behind them.
    match fs::remove_dir_all(parent) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(at(parent)(e)),
        _ => Ok(()),
    }
}

/// What a run in the queue gets.
enum Next {
    Fresh,
    /// Its session goes on, in the folder that it had.
    Resume {
        id: String,
        folder: PathBuf,
        used: f64,
    },
    Lost(&'static str),
}

fn next(model: &str, run: &Run) -> Result<Next> {
    let note = match session::held(model, &run.dir, &run.outcome)? {
        Held::Nothing => return Ok(Next::Fresh),
        Held::Unknown => return Ok(Next::Lost(session::NO_NOTE)),
        Held::Session(note) => note,
    };
    let Some(id) = session::id(model, &run.dir)? else {
        return Ok(Next::Lost("its id was not saved"));
    };
    let gone = Next::Lost("its work folder is gone");
    let Some(folder) = read_note(&run.dir)? else {
        return Ok(gone);
    };
    // Without a record only work of 0.1.0 goes on, on the proof that the program's record gives below.
    let says = owned::says(&folder, &run.dir)?;
    if says == Some(false) || says.is_none() && recorded(&run.dir)? {
        return Ok(Next::Lost(NOT_OURS));
    }
    // An error leaves the run waiting, and its session as it is, until the link is gone.
    check_links(&folder)?;
    if !folder.is_dir() {
        return Ok(gone);
    }
    Ok(match agent::records(model, &id, &folder)? {
        Records::Ours(_) => Next::Resume {
            id,
            folder,
            used: run.outcome.seconds.max(note.used),
        },
        Records::Missing => Next::Lost("the program does not know it any more"),
        Records::Other => Next::Lost("the program's record of it is not surely of its work folder"),
    })
}

pub fn build(work: &Work, run: &Run) {
    let provider = work.provider(run);
    // Its clock starts only once it has a place. A cut session stays in the outcome while it waits.
    let waits = |reason: &str| {
        // A failed write stops the runner's new sessions by itself.
        let _ = work.save(
            run,
            &Outcome {
                reason: reason.into(),
                ..run.outcome.clone()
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
    let version = work
        .experiment
        .versions
        .iter()
        .find(|v| v.id == run.version);
    let Some(version) = version else {
        work.halt(provider);
        return waits(&format!("no version {}", run.version));
    };
    // What cannot be read here is this run's own, as a damaged note: the others go on.
    let next = match next(&version.model, run) {
        Ok(next) => next,
        Err(reason) => return waits(&reason),
    };
    // Held until this build is over, however it ends: none waits for a dead one.
    let mut lead = None;
    let (resume, folder, used) = match next {
        Next::Lost(why) => {
            let mut outcome = run.outcome.clone();
            session::lose(&run.dir, &mut outcome, why);
            let _ = work.save(run, &outcome);
            return;
        }
        Next::Resume { id, folder, used } => {
            // For recovery: the time used is on disk before the next part can be cut.
            if let Err(reason) = session::write_note(&run.dir, &id, used) {
                work.halt(provider);
                return waits(&reason);
            }
            (Some(id), folder, used)
        }
        Next::Fresh => {
            // Before anything of the run is on disk: nothing is spent while it waits, and its clock does not run.
            match work.stagger.turn(version, &run.dir) {
                Turn::First(first) => lead = Some(first),
                Turn::After(other) => {
                    if !work.follow(&other, provider, waits) {
                        return;
                    }
                }
            }
            // Before `Building` is on disk: what a run in that state holds is of this session, which recovery
            // relies on. And the note that nothing is owed comes before anything of this try: without a note, what
            // a run holds counts as paid.
            // An `again` that was cut short leaves its work folder, which only this note leads to.
            clear_work(&run.dir);
            if let Err(reason) =
                session::note_nothing_spent(&run.dir).and_then(|()| session::clear(&run.dir))
            {
                work.halt(provider);
                return waits(&reason);
            }
            (None, new_work(), 0.0)
        }
    };
    let mut outcome = Outcome {
        state: State::Building,
        // As if it had run without a break, so that what counts from it shows the time used.
        started: Some(now().saturating_sub(used as u64)),
        resumed: resume.as_ref().map_or(0, |_| run.outcome.resumed + 1),
        ..Outcome::default()
    };
    // Without this on disk a session could be paid for twice.
    if work.save(run, &outcome).is_err() {
        return;
    }
    let mut how = How::NotStarted;
    let verdict = attempt(
        work,
        run,
        version,
        &folder,
        resume.as_deref(),
        used,
        &mut outcome,
        &mut how,
        lead.as_ref(),
    );
    let verdict = match verdict {
        Ok(verdict) => verdict,
        Err(reason) if how == How::NotStarted => Verdict::Halt(reason),
        // It ran, and how it ended cannot be read: left `Building`, so that the next start looks again.
        Err(e) => {
            work.halt(provider);
            return aside!("run \"{}\": {e}", run.id);
        }
    };
    let failed = match verdict {
        Verdict::Completed => None,
        Verdict::Failed(reason) => Some(reason),
        Verdict::Halt(reason) => {
            // A stop by the user is no reason to hold back other builds; `stop` does that.
            if !work.stopped() {
                work.halt(provider);
            }
            let fate = match how {
                // The session that was to go on is as it was.
                How::NotStarted if resume.is_some() => {
                    outcome.seconds = used;
                    outcome.resumed = run.outcome.resumed;
                    Ok(Fate::Resume)
                }
                _ => session::fate(&version.model, &run.dir, how),
            };
            match fate {
                // Its work folder stays where it is, for the session.
                Ok(Fate::Resume) => {
                    outcome = Outcome {
                        reason,
                        cached: cached(&version.model, &run.dir),
                        started: outcome.started,
                        seconds: outcome.seconds,
                        resumed: outcome.resumed,
                        ..Outcome::default()
                    };
                }
                Ok(Fate::Fresh) => {
                    let transcript = session::transcript(&version.model, &run.dir);
                    let noted = session::note_nothing_spent(&run.dir);
                    if let Err(e) = noted.and_then(|()| collect(&folder, &run.dir)) {
                        aside!("run \"{}\": {e}", run.id);
                    }
                    if let Some(transcript) = transcript {
                        session::forget_transcript(&version.model, &transcript);
                    }
                    outcome = Outcome {
                        reason,
                        ..Outcome::default()
                    };
                }
                Ok(Fate::Lost(why)) => session::lose(&run.dir, &mut outcome, why),
                // Left `Building`: the next start looks again.
                Err(e) => return aside!("run \"{}\": {e}", run.id),
            }
            let _ = work.save_end(run, &outcome);
            return;
        }
    };
    // From here on a crash finishes this run and does not build it again.
    let _ = work.save(
        run,
        &Outcome {
            reason: failed.clone().unwrap_or_default(),
            ..outcome.clone()
        },
    );
    // Files that did not get into the run, or cannot be looked at, would look like files the model did not write.
    if let Err(e) = collect(&folder, &run.dir).and_then(|()| settle(&mut outcome, failed, &run.dir))
    {
        // Left `Building`: the next start moves the files and finishes it.
        work.halt(provider);
        return aside!("run \"{}\": {e}", run.id);
    }
    if work.save_end(run, &outcome).is_ok() {
        session::forget(&version.model, &run.dir);
    }
}

/// The state of a run whose session ended, with its files in the run. `failed` is why, if it was the model's fault.
/// An error is a file that cannot be looked at now: then nothing of `outcome` is changed.
pub fn settle(outcome: &mut Outcome, failed: Option<String>, run: &Path) -> Result<()> {
    let failed = match failed {
        Some(reason) => Some(reason),
        None => check_files(&run.join("out"))?,
    };
    match failed {
        None => outcome.state = State::Built,
        Some(reason) => (outcome.state, outcome.reason) = (State::Failed, reason),
    }
    Ok(())
}

/// The numbers of all parts of the run's session, each counted once.
pub fn numbers(
    model: &str,
    run: &Path,
    folder: Option<&Path>,
    outcome: &mut Outcome,
) -> Result<()> {
    let logs = session::logs(run)?;
    (outcome.model_seconds, outcome.cost_usd, outcome.turns) = agent::totals(model, &logs)?;
    outcome.cached = agent::share(agent::input_tokens(model, &logs)?);
    if let Some(folder) = folder {
        outcome.outside = opened_outside(&logs.join("\n"), folder);
    }
    Ok(())
}

/// The share of the input of all parts of the run's session that came from the prompt cache.
pub fn cached(model: &str, run: &Path) -> Option<f64> {
    let logs = session::logs(run).ok()?;
    agent::share(agent::input_tokens(model, &logs).ok()?)
}

/// Sets the work folder up and runs the agent in it, or lets the session `resume` go on there. An error is the app's
/// fault, never the model's.
#[allow(clippy::too_many_arguments)]
fn attempt(
    work: &Work,
    run: &Run,
    version: &Version,
    folder: &Path,
    resume: Option<&str>,
    used: f64,
    outcome: &mut Outcome,
    how: &mut How,
    lead: Option<&Lead>,
) -> Result<Verdict> {
    let experiment = &work.experiment;
    let provider = provider_of(&version.model)?;
    let limit = Duration::from_secs(u64::from(experiment.case.minutes) * 60);
    // A damaged `outcome.json` can hold any number.
    let left = limit.saturating_sub(Duration::try_from_secs_f64(used).unwrap_or(limit));
    if left.is_zero() {
        outcome.seconds = used;
        numbers(&version.model, &run.dir, Some(folder), outcome)?;
        return Ok(Verdict::Failed("Out of time".into()));
    }
    let (prompt_file, text, agent_prompt) = match resume {
        None => {
            note_work(&run.dir, folder)?;
            fs::create_dir_all(folder).map_err(at(folder))?;
            let agent_prompt = fill(work, version, provider, folder)?;
            let text = prompt::build(experiment, &agent::blender())?;
            (run.dir.join("prompt.md"), text, agent_prompt)
        }
        Some(_) => (
            run.dir.join("resume.md"),
            session::PROMPT.into(),
            agent_prompt(work, version)?,
        ),
    };
    fs::write(&prompt_file, text).map_err(at(&prompt_file))?;
    let log_file = run.dir.join(session::LOG);
    let error_file = run.dir.join(session::ERRORS);
    let new_id = agent::new_session_id();
    let session = resume.map_or(Session::New(&new_id), Session::Resume);
    let mut command = agent::build_command(version, folder, agent_prompt.as_deref(), &session)?;
    if resume.is_some() {
        session::put_aside(&run.dir)?;
    }
    command
        .stdin(Stdio::from(
            File::open(&prompt_file).map_err(at(&prompt_file))?,
        ))
        .stdout(Stdio::from(File::create(&log_file).map_err(at(&log_file))?))
        .stderr(Stdio::from(
            File::create(&error_file).map_err(at(&error_file))?,
        ));
    // Until here the note says that nothing is owed. The id is on disk before the session can spend anything, so
    // this comes last; Codex says its own id in its log.
    if resume.is_none() {
        let id = match provider {
            Provider::Claude => new_id.as_str(),
            Provider::OpenAi => "",
        };
        session::write_note(&run.dir, id, 0.0)?;
    }

    // Preparing the folder can take long: a stop or a halt may have come since the place was taken.
    let Some(tree) = work.launch(&mut command, provider)? else {
        let reason = if work.stopped() { STOPPED } else { "" };
        return Ok(Verdict::Halt(reason.into()));
    };
    let program = provider.program();
    *how = How::Cut;
    if let Some(lead) = lead {
        lead.spawned();
    }
    // Codex says its id only in its log, whose end a power cut can take: it goes into the note as soon as it is there.
    // That one is it, whatever the log says later: another file can have come in its place.
    let (mut said, mut noted) = (None, resume.is_some() || provider != Provider::OpenAi);
    let mut note_id = |at_the_end: bool| {
        if noted || said.is_some() && !at_the_end {
            return;
        }
        if said.is_none() {
            said = session::said_id(&version.model, &run.dir);
        }
        noted = said
            .as_ref()
            .is_some_and(|id| session::note_id(&run.dir, id));
    };
    let (ended, ran) = tree
        .watch(left, &work.stop, |_| note_id(false))
        .map_err(|e| format!("{program}: {e}"))?;
    // It can have come after the last look, or its write have failed.
    note_id(true);

    outcome.seconds = used + ran.as_secs_f64();
    numbers(&version.model, &run.dir, Some(folder), outcome)?;
    let ending = agent::ending(
        &version.model,
        &session::read(&log_file)?,
        &read_lossy(&error_file),
    )?;
    Ok(match ended {
        // A stop that came after the session's own end changes nothing.
        Ended::Stopped if matches!(ending.verdict, Verdict::Halt(_)) => {
            Verdict::Halt("Stopped".into())
        }
        Ended::TimedOut => Verdict::Failed("Out of time".into()),
        _ => ending.verdict,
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
    let skills = frozen(work, version).join("skills");
    if skills.is_dir() {
        copy_dir(&skills, &folder.join(agent::skills_dir(provider)))?;
    }
    agent_prompt(work, version)
}

/// Where the skills and the agent prompt of the version are frozen.
fn frozen(work: &Work, version: &Version) -> PathBuf {
    work.store
        .experiment_dir(&work.experiment.id)
        .join("versions")
        .join(&version.id)
}

fn agent_prompt(work: &Work, version: &Version) -> Result<Option<String>> {
    let file = frozen(work, version).join("agent.md");
    if !file.is_file() {
        return Ok(None);
    }
    let text = fs::read_to_string(&file).map_err(at(&file))?;
    Ok(Some(prompt::without_frontmatter(&text).into()))
}

/// What a session left in its work folder goes into the run, and the folder goes.
pub fn collect(folder: &Path, run: &Path) -> Result<()> {
    keep(folder, run)?;
    // What stays, its record still leads to.
    if let Err(e) = remove_work(folder) {
        aside!("{e}");
    }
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

/// Why the files do not count, if both are not there or do not start as their format does. Whether they open is seen
/// with the pictures. An error: one is there but cannot be read now, which says nothing of it.
fn check_files(out: &Path) -> Result<Option<String>> {
    // A .blend is plain or compressed (zstd, or gzip before Blender 3).
    let files: [(&str, &[&[u8]]); 2] = [
        (
            "model.blend",
            &[b"BLENDER", &[0x28, 0xb5, 0x2f, 0xfd], &[0x1f, 0x8b]],
        ),
        ("model.glb", &[b"glTF"]),
    ];
    for (name, starts) in files {
        let file = out.join(name);
        let head = patiently(|| {
            let mut head = Vec::new();
            File::open(&file)?.take(16).read_to_end(&mut head)?;
            Ok(head)
        });
        let broken = match head {
            Ok(head) => !starts.iter().any(|start| head.starts_with(start)),
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                ) =>
            {
                return Ok(Some(format!("No out/{name} was written")));
            }
            // A folder in its place never opens.
            Err(_) if file.is_dir() => true,
            Err(e) => return Err(at(&file)(e)),
        };
        if broken {
            return Ok(Some(format!("out/{name} is broken")));
        }
    }
    Ok(None)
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
    fn renders_held_open_do_not_stop_the_end_of_a_build() {
        let base = env::temp_dir().join(format!("bench-held-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let (root, run) = (base.join("work"), base.join("run"));
        let folder = root.join(A).join(B);
        fs::create_dir_all(folder.join("out")).unwrap();
        fs::create_dir_all(folder.join("views")).unwrap();
        fs::create_dir_all(&run).unwrap();
        fs::write(folder.join("out/a.png"), "a").unwrap();
        fs::write(folder.join("views/b.png"), "b").unwrap();
        // What `Renders` holds for a moment, here all the way through.
        let _files = ["out/a.png", "views/b.png"].map(|f| File::open(folder.join(f)).unwrap());
        let mut listing = fs::read_dir(folder.join("views")).unwrap();
        assert!(listing.next().is_some());
        keep(&folder, &run).unwrap();
        remove_under(&root, &folder).unwrap();
        assert!(run.join("out/a.png").is_file() && run.join("work/views/b.png").is_file());
        assert!(!root.join(A).exists());
        drop(listing);
        drop(_files);
        fs::remove_dir_all(&base).unwrap();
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
        assert!(remove_under(&root, &root.join("..").join("other")).is_err());
        assert!(sentinel.is_file());

        // The parent of the work folder, then the folder itself, is a junction to elsewhere.
        junction(&root.join(A), &other);
        assert!(remove_under(&root, &full).is_err());
        assert!(keep(&full, &run).is_err());
        assert!(sentinel.is_file() && root.join(A).exists());
        fs::remove_dir(root.join(A)).unwrap();
        fs::create_dir_all(root.join(A)).unwrap();
        junction(&full, sentinel.parent().unwrap());
        assert!(remove_under(&root, &full).is_err());
        assert!(keep(&full, &run).is_err());
        assert!(sentinel.is_file() && full.exists());

        // Junctions that the model left in its folder are neither followed by the move nor by the removal.
        fs::remove_dir(&full).unwrap();
        fs::create_dir_all(&full).unwrap();
        for name in ["out", "refs", ".claude", "deeper"] {
            junction(&full.join(name), sentinel.parent().unwrap());
        }
        keep(&full, &run).unwrap();
        remove_under(&root, &full).unwrap();
        assert!(sentinel.is_file());
        assert!(!run.join("out").exists());
        // The way of another drive, which copies.
        copy_dir(&run.join("work"), &base.join("copy")).unwrap();
        assert!(!base.join("copy").join("deeper").exists());
        fs::remove_dir_all(&base).unwrap();
        assert!(!base.exists());
    }
}
