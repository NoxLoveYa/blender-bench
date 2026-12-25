//! The session of a build, so that a cut one is gone on with: the note of its id, the logs of its parts, whether
//! anything of a run may have been paid for and what becomes of a run whose session did not end.

use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use super::build;
use crate::agent::Kept;
use crate::files::{at, entries, patiently, write_durable};
use crate::{MODELS, Outcome, Provider, Result, agent, owned};

const NOTE: &str = "session.txt";
/// In place of the id: nothing is owed, so the run is built afresh. It is on disk before anything else of a try, and
/// is replaced right before the launch.
const NOTHING: &str = "none";
pub const LOG: &str = "log.jsonl";
pub const ERRORS: &str = "stderr.log";
/// What else a try leaves in its run, besides the logs.
const LEFT: [&str; 7] = [
    "prompt.md",
    "resume.md",
    build::WORK_NOTE,
    "photograph.log",
    "out",
    "work",
    "shots",
];
/// Why a run is lost whose session nothing names.
pub const NO_NOTE: &str = "the note of its session is missing or damaged";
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

/// The text of the note, also of a damaged one.
fn note_text(run: &Path) -> Result<Option<String>> {
    let file = run.join(NOTE);
    match patiently(|| fs::read(&file)) {
        Ok(text) => Ok(Some(String::from_utf8_lossy(&text).into_owned())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(at(&file)(e)),
    }
}

/// None for a damaged one: anything but what `write_note` writes. A damaged time must not pass for none, which would
/// give the session its whole time again.
fn parse(text: &str) -> Option<Note> {
    let text = text.replace("\r\n", "\n");
    let (id, used) = text.strip_suffix('\n')?.split_once('\n')?;
    let written = match id {
        NOTHING => used == "0",
        // Codex, before it has said its id.
        "" => true,
        _ => agent::is_session_id(id),
    };
    if !written {
        return None;
    }
    let used = used.parse::<f64>().ok()?;
    (0.0..=1e9).contains(&used).then(|| Note {
        id: id.into(),
        used,
    })
}

pub fn note(run: &Path) -> Result<Option<Note>> {
    let Some(text) = note_text(run)? else {
        return Ok(None);
    };
    parse(&text).map(Some).ok_or_else(|| {
        format!(
            "{} is damaged: it does not say how long the session has run, so it is not gone on with",
            run.join(NOTE).display()
        )
    })
}

/// Whether the note is anything but the word that nothing is owed. Looked at once, as the window asks while it draws.
pub fn may_owe(run: &Path) -> bool {
    match fs::read(run.join(NOTE)) {
        Ok(text) => parse(&String::from_utf8_lossy(&text)).is_none_or(|note| !note.spent_nothing()),
        Err(e) => e.kind() != io::ErrorKind::NotFound,
    }
}

/// Whether the note says that nothing is owed; one that does not read says nothing. Of a lost run only
/// `Store::build_again` writes that.
pub fn given_up(run: &Path) -> bool {
    note(run).is_ok_and(|note| note.is_some_and(|note| note.spent_nothing()))
}

/// Still there after a power cut: before a program is launched, the note that says so must be.
pub fn write_note(run: &Path, id: &str, used: f64) -> Result<()> {
    write_durable(&run.join(NOTE), &format!("{id}\n{used}\n"))
}

pub fn note_nothing_spent(run: &Path) -> Result<()> {
    // The id that the old note names is kept before it goes; those of the logs, before they go (`clear`).
    keep(run, noted_id(run)?)?;
    write_note(run, NOTHING, 0.0)
}

/// Keeps these sessions of the run with the record of its work folder, by which a removal finds their transcripts.
fn keep(run: &Path, ids: Vec<String>) -> Result<()> {
    match build::read_note(run)? {
        Some(folder) => owned::remember(&folder, run, ids),
        None => Ok(()),
    }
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

/// The number of the part whose log or `stderr` was put aside under this name.
fn part_number(name: &str) -> Option<u32> {
    let number = |start: &str, end: &str| -> Option<u32> {
        name.strip_prefix(start)?.strip_suffix(end)?.parse().ok()
    };
    number("log.", ".jsonl").or_else(|| number("stderr.", ".log"))
}

fn name_of(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

/// The numbers of the parts that were put aside, the oldest first, also after a gap.
fn parts_aside(run: &Path) -> Result<Vec<u32>> {
    let mut found: Vec<u32> = entries(run)?
        .iter()
        .filter_map(|path| part_number(&name_of(path)))
        .collect();
    found.sort_unstable();
    found.dedup();
    Ok(found)
}

/// Whether the session was never gone on with: what its newest log proves then holds for the whole of it.
fn first_part(run: &Path) -> Result<bool> {
    let resumed = run.join("resume.md");
    Ok(parts_aside(run)?.is_empty() && !resumed.try_exists().map_err(at(&resumed))?)
}

/// Everything that tries at the build have left in the run, but the note.
fn traces(run: &Path) -> Result<Vec<PathBuf>> {
    let mut found = entries(run)?;
    found.retain(|path| {
        let name = name_of(path);
        LEFT.contains(&name.as_str())
            || name == LOG
            || name == ERRORS
            || part_number(&name).is_some()
    });
    Ok(found)
}

/// Whether the run holds anything of a try.
pub fn holds(run: &Path) -> Result<bool> {
    let note = run.join(NOTE);
    Ok(note.try_exists().map_err(at(&note))? || !traces(run)?.is_empty())
}

/// The log files of all parts, the oldest first. The last is the current one, which need not be there.
pub fn log_files(run: &Path) -> Result<Vec<PathBuf>> {
    Ok(parts_aside(run)?
        .into_iter()
        .map(|n| {
            let [log, _] = aside(run, n);
            log
        })
        .chain([run.join(LOG)])
        .collect())
}

/// The logs of all parts, the oldest first.
pub fn logs(run: &Path) -> Result<Vec<String>> {
    log_files(run)?.iter().map(|log| read(log)).collect()
}

/// Keeps the log of the last part, before the next one writes its own.
pub fn put_aside(run: &Path) -> Result<()> {
    let last = parts_aside(run)?.last().copied().unwrap_or(0);
    for (name, to) in [LOG, ERRORS].into_iter().zip(aside(run, last + 1)) {
        let from = run.join(name);
        if from.exists() {
            fs::rename(&from, to).map_err(at(&from))?;
        }
    }
    Ok(())
}

/// Removes what earlier tries left, but the note: it says that nothing of this is owed.
pub fn clear(run: &Path) -> Result<()> {
    keep(run, logged_ids(run)?)?;
    for path in traces(run)? {
        let gone = if path.is_dir() {
            fs::remove_dir_all(&path)
        } else {
            fs::remove_file(&path)
        };
        match gone {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(at(&path)(e)),
            _ => {}
        }
    }
    Ok(())
}

/// The start of a build, and the seconds from there to the last write of its log: the time that was not saved.
pub fn span(log: &Path, started: Option<u64>) -> Result<(u64, f64)> {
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

/// The id of the run's session: from the note, else as Codex said it in the logs, else that of the program's only record
/// of work in the run's work folder, which is of this try alone.
pub fn id(model: &str, run: &Path) -> Result<Option<String>> {
    let Some(note) = note(run)?.filter(|note| !note.spent_nothing()) else {
        return Ok(None);
    };
    if agent::is_session_id(&note.id) {
        return Ok(Some(note.id));
    }
    if let Some(id) = agent::session_in(model, &logs(run)?) {
        return Ok(Some(id));
    }
    match build::noted_work(run)? {
        Some(folder) => agent::session_of_folder(model, &folder),
        None => Ok(None),
    }
}

/// The id that the program has said so far in the log of a session that was launched without one. Only the start of
/// the log is read, where it says it.
pub fn said_id(model: &str, run: &Path) -> Option<String> {
    let mut head = Vec::new();
    let read = File::open(run.join(LOG)).and_then(|log| log.take(64 << 10).read_to_end(&mut head));
    read.ok()?;
    agent::session_in(model, &[String::from_utf8_lossy(&head).into_owned()])
}

/// Writes the id into the note of a session that was launched without one. Tells whether it is there.
pub fn note_id(run: &Path, id: &str) -> bool {
    write_note(run, id, 0.0)
        .inspect_err(|e| aside!("{e}"))
        .is_ok()
}

/// What names the transcript of the run's session: its id, from the note, and its work folder. A failure to remove it
/// costs only disk space, so here and in `forget_transcript` it is only said.
pub fn transcript(model: &str, run: &Path) -> Option<(String, PathBuf)> {
    let found = id(model, run).and_then(|id| {
        let found = id.zip(build::noted_work(run)?);
        // The clean-up of this one can take the record of the folder, which has to name all the others by then: a note
        // can name a session by mistake, and the logs the run's own.
        if let Some((id, _)) = &found {
            let mut ids = named_ids(run)?;
            ids.push(id.clone());
            keep(run, ids)?;
        }
        Ok(found)
    });
    found.unwrap_or_else(|e| {
        aside!("the transcript of {}: {e}", run.display());
        None
    })
}

/// Removes it, if it is surely of that work folder. Its record goes too, if the folder went before.
pub fn forget_transcript(model: &str, (id, folder): &(String, PathBuf)) {
    match agent::forget_session(model, id, folder) {
        Ok(()) => build::release(folder),
        Err(e) => aside!("the transcript of {}: {e}", folder.display()),
    }
}

/// A model of each provider: any of it says which program's records and logs these are.
fn of_each_provider() -> impl Iterator<Item = &'static str> {
    [Provider::Claude, Provider::OpenAi]
        .into_iter()
        .filter_map(|provider| MODELS.iter().find(|model| model.provider == provider))
        .map(|model| model.id)
}

/// The id that the note names, also where it is damaged.
fn noted_id(run: &Path) -> Result<Vec<String>> {
    let noted = note_text(run)?.and_then(|text| Some(text.lines().next()?.to_string()));
    Ok(noted
        .into_iter()
        .filter(|id| agent::is_session_id(id))
        .collect())
}

/// Every id that the logs of the run name, also where the version is unknown. For clean-up, where each counts only on
/// the proof of its work folder; to go on with a session, `id` takes only one that they all say.
fn logged_ids(run: &Path) -> Result<Vec<String>> {
    let logs = logs(run)?;
    Ok(of_each_provider()
        .flat_map(|model| agent::ids_in(model, &logs))
        .collect())
}

/// Every id that the run names, in its note or its logs.
fn named_ids(run: &Path) -> Result<Vec<String>> {
    let mut ids = noted_id(run)?;
    ids.extend(logged_ids(run)?);
    Ok(ids)
}

/// Whether the program's own record of a session that the run names, in its note or its logs, is of work in `folder`.
pub fn names_folder(run: &Path, folder: &Path) -> Result<bool> {
    Ok(!files_of(&named_ids(run)?, folder)?.files.is_empty())
}

/// What the programs keep of these sessions of work in `folder`: each counts only on the proof that it is of it.
pub fn files_of(ids: &[String], folder: &Path) -> Result<Kept> {
    let mut kept = Kept::default();
    for model in of_each_provider() {
        for id in ids.iter().filter(|id| agent::is_session_id(id)) {
            kept.add(agent::session_files(model, id, folder)?);
        }
    }
    Ok(kept)
}

/// What the programs still keep of sessions of the run in `dir`, one of whose work folders is `folder`, with those that
/// its record kept. For a removal.
pub fn kept(dir: &Path, folder: &Path, mut recorded: Vec<String>) -> Result<Kept> {
    recorded.extend(named_ids(dir)?);
    files_of(&recorded, folder)
}

/// The transcript that the program keeps of the run's session.
pub fn forget(model: &str, run: &Path) {
    if let Some(found) = transcript(model, run) {
        forget_transcript(model, &found);
    }
}

/// The work folder of the run's session goes, and the program's transcript of it.
pub fn discard(model: Option<&str>, run: &Path) {
    // Read while the folder is there.
    let transcript = model.and_then(|model| Some((model, transcript(model, run)?)));
    build::clear_work(run);
    if let Some((model, transcript)) = transcript {
        forget_transcript(model, &transcript);
    }
}

/// What a run holds of a session, for recovery and the build alike.
pub enum Held {
    /// Nothing was spent, on proof: it is built as if it had not been tried.
    Nothing,
    /// The session of this note.
    Session(Note),
    /// It may have been paid for, and nothing says surely which session it was.
    Unknown,
}

/// Once a program may have been launched, that nothing of it is to be seen never means that nothing is owed. So
/// without a note, or with a damaged one, a run that holds anything, on disk or in its outcome, is only free on proof.
pub fn held(model: &str, run: &Path, outcome: &Outcome) -> Result<Held> {
    let text = note_text(run)?;
    if let Some(note) = text.as_deref().and_then(parse) {
        return Ok(if note.spent_nothing() {
            Held::Nothing
        } else {
            Held::Session(note)
        });
    }
    let saved =
        text.is_some() || outcome.started.is_some() || outcome.seconds > 0.0 || outcome.resumed > 0;
    if !saved && traces(run)?.is_empty() {
        return Ok(Held::Nothing);
    }
    if never_paid(model, run, outcome)? {
        // Kept, as the saved reason that proves it may not be there the next time.
        note_nothing_spent(run)?;
        return Ok(Held::Nothing);
    }
    Ok(match restore(model, run, outcome)? {
        Some(note) => Held::Session(note),
        None => Held::Unknown,
    })
}

/// Proof without a note, of a session that was never gone on with: its log shows a request turned down, or the saved
/// reason says that the program did not start and the log is empty.
fn never_paid(model: &str, run: &Path, outcome: &Outcome) -> Result<bool> {
    let log = run.join(LOG);
    if outcome.resumed > 0
        || outcome.seconds > 0.0
        || !first_part(run)?
        || !log.try_exists().map_err(at(&log))?
    {
        return Ok(false);
    }
    let text = read(&log)?;
    let unpaid = agent::part(model, &text, &read(&run.join(ERRORS))?).is_ok_and(|part| part.unpaid);
    Ok(unpaid || text.is_empty() && outcome.reason.contains(" did not start: "))
}

/// The note anew from what the logs say, when that is sure: they give one id, the program's record of it is of the
/// run's work folder and the time used is known.
fn restore(model: &str, run: &Path, outcome: &Outcome) -> Result<Option<Note>> {
    let Some(id) = agent::session_in(model, &logs(run)?) else {
        return Ok(None);
    };
    let Some(folder) = build::noted_work(run)? else {
        return Ok(None);
    };
    if !matches!(
        agent::records(model, &id, &folder)?,
        agent::Records::Ours(_)
    ) {
        return Ok(None);
    }
    // From the saved outcome and the newest log. A guess could give the session its time again.
    let log = run.join(LOG);
    let until_last_write = match outcome.started {
        Some(_) if log.try_exists().map_err(at(&log))? => span(&log, outcome.started)?.1,
        _ => 0.0,
    };
    let used = [outcome.seconds, until_last_write]
        .into_iter()
        .filter(|seconds| *seconds > 0.0 && *seconds <= 1e9)
        .reduce(f64::max);
    let Some(used) = used else {
        return Ok(None);
    };
    write_note(run, &id, used)?;
    Ok(Some(Note { id, used }))
}

/// How the last part of a session that did not end was left.
#[derive(Clone, Copy, PartialEq)]
pub enum How {
    NotStarted,
    /// By itself, or stopped, or the process that watched it is gone.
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
    let first = note(run)?.is_none_or(|note| note.used == 0.0) && first_part(run)?;
    if first && how == How::NotStarted {
        return Ok(Fate::Fresh);
    }
    let log = read(&run.join(LOG))?;
    let errors = read(&run.join(ERRORS))?;
    let part = agent::part(model, &log, &errors)?;
    if !part.worked && agent::knows_no_session(model, &log, &errors)? {
        return Ok(Fate::Lost("the program does not know it any more"));
    }
    // A usage limit or a sign-in error at the very first request.
    if first && !part.worked && part.unpaid {
        return Ok(Fate::Fresh);
    }
    Ok(match id(model, run)? {
        Some(_) => Fate::Resume,
        None => Fate::Lost("its id was not saved"),
    })
}

/// Its session cannot be gone on with: what it left goes into the run, and only `Store::build_again` builds it. A work
/// folder that is not surely its own stays as it is, and is named.
pub fn lose(run: &Path, outcome: &mut Outcome, why: &str) {
    let mut left = String::new();
    match build::noted_work(run) {
        Ok(Some(folder)) => {
            if let Err(e) = build::collect(&folder, run) {
                aside!("{}: {e}", run.display());
            }
        }
        unsure => {
            if let Err(e) = unsure {
                aside!("{}: {e}", run.display());
            }
            if let Ok(Some(folder)) = build::read_note(run)
                && folder.is_dir()
            {
                left = format!(
                    " The work folder {} is left as it is: nothing says surely that it is of this run.",
                    folder.display()
                );
            }
        }
    }
    *outcome = Outcome {
        reason: format!(
            "Its session was cut off and cannot be gone on with: {why}. Building it again spends one more session.{left}"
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
        // Also a program that ended by itself at once: without a word, or half of one, it may have been paid.
        let garbled = r#"{"type":"assist"#;
        for log in [None, Some(""), Some(garbled)] {
            assert_eq!(fate_of("claude-a", ID, log, How::Cut), "resume", "{log:?}");
            assert_eq!(fate_of("gpt-6-luna", "", log, How::Cut), "lost", "{log:?}");
        }
        // Work counts, also without a word of a session.
        let worked = r#"{"type":"item.completed","item":{"type":"reasoning"}}"#;
        assert_eq!(fate_of("gpt-6-luna", "", Some(worked), How::Cut), "lost");
        assert_eq!(fate_of("claude-a", ID, None, How::NotStarted), "fresh");
        fs::remove_dir_all(&run).unwrap();
    }

    #[test]
    fn only_the_written_marker_says_that_nothing_is_owed() {
        let run = run_folder("marker");
        let paid = r#"{"type":"assistant","message":{"model":"claude-a"}}"#;
        fs::write(run.join(LOG), paid).unwrap();
        let free = |note: &str| {
            fs::write(run.join(NOTE), note).unwrap();
            let held = held("claude-a", &run, &Outcome::default()).unwrap();
            matches!(held, Held::Nothing)
        };
        for note in ["none\n0\n", "none\r\n0\r\n"] {
            assert!(free(note), "{note:?}");
        }
        for note in ["none\n120\n", "none\n0\nextra\n", "none\n0", "none \n0\n"] {
            assert!(!free(note), "{note:?}");
        }
        for text in ["garbage\n0\n", "11111111\n12\n"] {
            fs::write(run.join(NOTE), text).unwrap();
            assert!(note(&run).is_err(), "{text:?}");
        }
        // Nor is a time that was cut short taken for the whole one.
        for text in [format!("{ID}\n12"), format!("{ID}\n12\nextra\n")] {
            fs::write(run.join(NOTE), &text).unwrap();
            assert!(note(&run).is_err(), "{text:?}");
        }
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
