//! A coding agent: where the runner and the program of a provider meet. Which program it is follows from the model id.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::env;
use std::ffi::OsString;
use std::fs;
use std::hash::{BuildHasher, Hasher, RandomState};
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use crate::files::{patiently, plain, real_path, remove_empty, remove_whole, within};
use crate::places::testing;
use crate::providers::provider_of;
use crate::result::Verdict;
use crate::runner::check_links;
use crate::{Provider, Result, Reviewer, Version, claude, codex, result};

const BLENDER: &str = r"C:\Program Files\Blender Foundation\Blender 5.3\blender.exe";

/// Of the `CLAUDE*` and `CODEX*` variables, those that sign in or find the shell. All others can tell a child that it
/// is nested.
const KEPT: [&str; 10] = [
    "CLAUDE_CONFIG_DIR",
    "CLAUDE_CODE_OAUTH_TOKEN",
    "CLAUDE_CODE_GIT_BASH_PATH",
    "CLAUDE_CODE_USE_BEDROCK",
    "CLAUDE_CODE_USE_VERTEX",
    "CLAUDE_CODE_USE_FOUNDRY",
    "CODEX_HOME",
    "CODEX_API_KEY",
    "CODEX_ACCESS_TOKEN",
    "CODEX_CA_CERTIFICATE",
];

/// What a session's log says.
pub struct Ending {
    pub verdict: Verdict,
    /// 0 is unknown, also for the next two.
    pub model_seconds: f64,
    pub cost_usd: f64,
    pub turns: u32,
    /// What the session answered, as text; only a review reads it.
    pub answer: Option<String>,
}

/// What a review pass gives its session, in its blind folder.
pub struct ReviewInput<'a> {
    /// The JSON schema of the answer.
    pub schema: &'a str,
    /// The pictures of the prompt in its order, relative to the folder.
    pub pictures: &'a [String],
}

pub fn blender() -> PathBuf {
    env::var_os("BLENDER_EXE").map_or_else(|| PathBuf::from(BLENDER), PathBuf::from)
}

/// The program in `variable`, else the first of `places` under a folder of `PATH`.
pub fn program(variable: &str, places: &[&str], missing: &str) -> Result<PathBuf> {
    let found = || {
        let path = env::var_os("PATH").unwrap_or_default();
        env::split_paths(&path)
            .flat_map(|folder| places.iter().map(move |place| folder.join(place)))
            .find(|file| file.is_file())
    };
    match stand_in(variable, env::var_os(variable), testing(), found)? {
        Some(path) => Ok(path),
        None => found().ok_or_else(|| missing.into()),
    }
}

/// The program that `variable` names instead of the real one, if it does. Only tests move the state: one that
/// forgot its stand-in, or names the `real` program, must not spend the owner's allowance.
fn stand_in(
    variable: &str,
    value: Option<OsString>,
    testing: bool,
    real: impl FnOnce() -> Option<PathBuf>,
) -> Result<Option<PathBuf>> {
    let path = value.map(PathBuf::from);
    if !testing {
        return Ok(path);
    }
    let refuse = |why: &str| Err(format!("BENCH_STATE_DIR is for tests: {variable} {why}"));
    let Some(path) = path else {
        return refuse("is not set: name a stand-in");
    };
    if !path.is_absolute() {
        return refuse("is not a full path");
    }
    let Ok(file) = fs::canonicalize(&path) else {
        return refuse("is not there");
    };
    if !file.is_file() {
        return refuse("is not a file");
    }
    if called_as_real(&path)
        || called_as_real(&file)
        || real().and_then(|real| fs::canonicalize(real).ok()) == Some(file)
    {
        return refuse("names the real program, not a stand-in");
    }
    Ok(Some(path))
}

/// Whether the file is `claude.*` or `codex.*`.
fn called_as_real(path: &Path) -> bool {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let stem = name.split('.').next().unwrap_or_default();
    ["claude", "codex"]
        .iter()
        .any(|real| stem.eq_ignore_ascii_case(real))
}

fn nested(name: &str) -> bool {
    let name = name.to_ascii_uppercase();
    ((name.starts_with("CLAUDE") || name.starts_with("CODEX")) && !KEPT.contains(&name.as_str()))
        || name.starts_with("OPENCODE")
        || name == "AI_AGENT"
        // Without the cache, or with its short one, a build pays for its input many times over.
        || name.starts_with("DISABLE_PROMPT_CACHING")
        || name == "FORCE_PROMPT_CACHING_5M"
}

/// Nothing of the caller's session gets to the child.
pub fn clear_caller(command: &mut Command) {
    for (name, _) in env::vars_os() {
        if name.to_str().is_some_and(nested) {
            command.env_remove(name);
        }
    }
}

/// Where the program looks for the skills of its folder.
pub fn skills_dir(provider: Provider) -> &'static str {
    match provider {
        Provider::Claude => ".claude/skills",
        Provider::OpenAi => ".agents/skills",
    }
}

/// Which session a build's command is for.
pub enum Session<'a> {
    /// A new one. Claude Code takes this id; Codex makes its own and says it in its log.
    New(&'a str),
    /// One that was cut off.
    Resume(&'a str),
}

/// The command of one build, without its input and output. `agent` is the agent prompt to add.
pub fn build_command(
    version: &Version,
    work: &Path,
    agent: Option<&str>,
    session: &Session,
) -> Result<Command> {
    match provider_of(&version.model)? {
        Provider::Claude => claude::command(version, work, agent, session),
        Provider::OpenAi => codex::command(version, work, agent, session),
    }
}

/// A random UUID (version 4).
pub fn new_session_id() -> String {
    let random = || u128::from(RandomState::new().build_hasher().finish());
    let bits = random() << 64 | random();
    let bits = bits & !(0xf << 76) & !(0x3 << 62) | (0x4 << 76) | (0x2 << 62);
    let hex = format!("{bits:032x}");
    format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    )
}

/// A whole UUID. Only such an id goes on a command line or picks files to delete.
pub fn is_session_id(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(at, byte)| match at {
            8 | 13 | 18 | 23 => byte == b'-',
            _ => byte.is_ascii_hexdigit(),
        })
}

/// Each id that a line of the logs says, once, whatever it is.
fn said(model: &str, logs: &[String]) -> Vec<String> {
    let said_in = match provider_of(model) {
        Ok(Provider::Claude) => claude::id_said,
        Ok(Provider::OpenAi) => codex::id_said,
        Err(_) => return Vec::new(),
    };
    let mut ids: Vec<String> = Vec::new();
    for line in logs.iter().flat_map(|log| lines(log).0) {
        if let Some(id) = said_in(&line)
            && !ids.iter().any(|known| known == id)
        {
            ids.push(id.into());
        }
    }
    ids
}

/// The session's id as the logs of its parts say it; none unless every line that says one says the same.
pub fn session_in(model: &str, logs: &[String]) -> Option<String> {
    match &*said(model, logs) {
        [id] if is_session_id(id) => Some(id.clone()),
        _ => None,
    }
}

/// Every session id that the logs name.
pub fn ids_in(model: &str, logs: &[String]) -> Vec<String> {
    let mut ids = said(model, logs);
    ids.retain(|id| is_session_id(id));
    ids
}

/// The lines of a log that can be read, and whether that is all of them.
pub fn lines(log: &str) -> (Vec<Value>, bool) {
    let mut whole = true;
    let lines = log
        .lines()
        .filter(|line| !line.trim().is_empty())
        .filter_map(|line| {
            let read = serde_json::from_str(line).ok();
            whole &= read.is_some();
            read
        })
        .collect();
    (lines, whole)
}

/// What one log of a session tells about what it spent.
pub struct Part {
    /// The model did something, so something was spent.
    pub worked: bool,
    /// The log shows that a request was turned down before a model did anything, as after a usage limit or without a
    /// sign-in. Only what is recognized counts, and in doubt it is false: then it was spent.
    pub unpaid: bool,
}

/// `log` must be the whole log: one that could not be read is not an empty one.
pub fn part(model: &str, log: &str, stderr: &str) -> Result<Part> {
    Ok(match provider_of(model)? {
        Provider::Claude => claude::part(log),
        Provider::OpenAi => codex::part(log, stderr),
    })
}

/// Whether the program said that it has no session of the id it was to go on with.
pub fn knows_no_session(model: &str, log: &str, stderr: &str) -> Result<bool> {
    let said = match provider_of(model)? {
        Provider::Claude => "No conversation found with session ID",
        Provider::OpenAi => "no rollout found for thread id",
    };
    Ok(log.contains(said) || stderr.contains(said))
}

/// Model seconds, cost and turns of a build over the logs of all its parts, each counted once. 0 is unknown.
pub fn totals(model: &str, logs: &[String]) -> Result<(f64, f64, u32)> {
    let numbers =
        |log: &str| ending(model, log, "").map(|e| (e.model_seconds, e.cost_usd, e.turns));
    if let [only] = logs {
        return numbers(only);
    }
    let mut worked = Vec::new();
    for log in logs {
        if part(model, log, "")?.worked {
            worked.push(log);
        }
    }
    let Some(last) = worked.last() else {
        return Ok((0.0, 0.0, 0));
    };
    // Both programs report a running total of the whole session, so only the last one counts.
    let (model_seconds, cost_usd, _) = numbers(last)?;
    let (counted, complete) = match provider_of(model)? {
        // Codex's steps are in the logs, and its total holds also those of a part that was killed.
        Provider::OpenAi => (logs.iter().collect(), true),
        // Claude Code saves its total only when it ends by itself: what a killed part spent is in no later one.
        Provider::Claude => {
            let complete = worked.iter().all(|log| result::last(log).is_some());
            (worked, complete)
        }
    };
    if !complete {
        return Ok((0.0, 0.0, 0));
    }
    let mut turns = 0;
    for log in counted {
        turns += numbers(log)?.2;
    }
    Ok((model_seconds, cost_usd, turns))
}

/// The input tokens of one session that came from the prompt cache, and all of them, over the logs of its parts.
pub fn input_tokens(model: &str, logs: &[String]) -> Result<(u64, u64)> {
    Ok(match provider_of(model)? {
        Provider::Claude => claude::input_tokens(logs),
        Provider::OpenAi => codex::input_tokens(logs),
    })
}

/// The share of the input that came from the cache; None when the logs do not say.
pub fn share((cached, all): (u64, u64)) -> Option<f64> {
    (all > 0).then(|| cached as f64 / all as f64)
}

/// What the program keeps of a session, held against the work folder that it is said to be of. Only `Ours` is proof:
/// nothing else is gone on with or removed.
#[derive(Debug)]
pub enum Records {
    /// None is there; links are not followed.
    Missing,
    /// One says another folder, or none.
    Other,
    /// Every one says that folder.
    Ours(Vec<PathBuf>),
}

/// An error is a record that cannot be read now, which says nothing either way, or a link on the way to the work
/// folder, which would make another folder's record pass for one of it.
pub fn records(model: &str, id: &str, folder: &Path) -> Result<Records> {
    if !is_session_id(id) {
        return Err(format!("\"{id}\" is not a session id"));
    }
    check_links(folder)?;
    type FolderOf = fn(&Path) -> io::Result<Option<String>>;
    let (found, folder_of): (_, FolderOf) = match provider_of(model)? {
        Provider::Claude => (claude::records(id)?, claude::folder_of),
        Provider::OpenAi => (codex::records(id)?, codex::folder_of),
    };
    if found.is_empty() {
        return Ok(Records::Missing);
    }
    let mut unread = None;
    for record in &found {
        match patiently(|| folder_of(record)) {
            Ok(Some(said)) if same_work(&said, folder) => {}
            Ok(_) => return Ok(Records::Other),
            // Bytes that are no text were read, and prove nothing.
            Err(e) if e.kind() == io::ErrorKind::InvalidData => return Ok(Records::Other),
            Err(e) => {
                unread = Some(format!(
                    "The program's record of its session cannot be read now, continue to try again: {}: {e}",
                    record.display()
                ));
            }
        }
    }
    unread.map_or(Ok(Records::Ours(found)), Err)
}

/// The session of the program's only record of work in `folder`, for one whose id was never saved; none when there is
/// no such record or there are several. Claude Code is given its id, which is on disk before its launch. An error is a
/// record that cannot be read now and could be a second one.
pub fn session_of_folder(model: &str, folder: &Path) -> Result<Option<String>> {
    if provider_of(model)? != Provider::OpenAi {
        return Ok(None);
    }
    check_links(folder)?;
    let (mut found, mut unread) = (Vec::new(), None);
    // For the whole scan: every rollout of the owner is in it, and a runner waits for it.
    let mut patience = Duration::from_secs(2);
    for rollout in codex::rollouts()? {
        // Bytes that are no text were read: no wait mends them.
        let meta = within(&mut patience, || match codex::meta(&rollout) {
            Err(e) if e.kind() == io::ErrorKind::InvalidData => Ok(None),
            read => read.map(Some),
        });
        match meta {
            Ok(None) => {}
            Ok(Some(meta)) => {
                let of_it = meta["cwd"]
                    .as_str()
                    .is_some_and(|said| same_work(said, folder));
                if let Some(id) = meta["id"].as_str().filter(|id| of_it && is_session_id(id))
                    && !found.iter().any(|known| known == id)
                {
                    found.push(id.to_string());
                }
            }
            Err(e) => {
                unread = Some(format!(
                    "The program's record of its session cannot be read now, continue to try again: {}: {e}",
                    rollout.display()
                ));
            }
        }
    }
    match (&*found, unread) {
        ([_] | [], Some(error)) => Err(error),
        ([id], None) => Ok(Some(id.clone())),
        _ => Ok(None),
    }
}

/// Whether a record's folder is that one, however the way to it is written: with `\\?\`, other slashes, in another
/// case or with short names. The work folder may be gone by now.
fn same_work(said: &str, folder: &Path) -> bool {
    let said = plain(said);
    Path::new(&said).is_absolute() && real_path(Path::new(&said)) == real_path(folder)
}

/// The folder of a program that a record of it is in.
pub fn root_of(record: &Path) -> Option<PathBuf> {
    let codex = codex::kept().map(|(folder, _)| folder);
    [claude::projects()]
        .into_iter()
        .chain(codex)
        .find(|root| record.starts_with(root))
}

/// What the programs keep of sessions, to be removed.
#[derive(Default, Debug, Serialize, Deserialize)]
pub struct Kept {
    /// Files and folders, in the order to remove them: of each session the record that proves them last.
    pub files: Vec<PathBuf>,
    /// Folders that go after them, and only once empty.
    pub emptied: Vec<PathBuf>,
}

impl Kept {
    /// Each path once: the note and the logs of a run name the same session.
    pub fn add(&mut self, other: Kept) {
        for (list, more) in [
            (&mut self.files, other.files),
            (&mut self.emptied, other.emptied),
        ] {
            for path in more {
                if !list.contains(&path) {
                    list.push(path);
                }
            }
        }
    }
}

/// What is kept of the session `id` of work in `folder`. A record that is not surely of that work is none of it; one
/// that cannot be read is an error.
pub fn session_files(model: &str, id: &str, folder: &Path) -> Result<Kept> {
    let Records::Ours(found) = records(model, id, folder)? else {
        return Ok(Kept::default());
    };
    Ok(match provider_of(model)? {
        Provider::Claude => claude::files_of(id, &found)?,
        Provider::OpenAi => Kept {
            files: found,
            emptied: Vec::new(),
        },
    })
}

/// Removes the program's own record of the session of work in `folder`, and nothing else.
pub fn forget_session(model: &str, id: &str, folder: &Path) -> Result<()> {
    let kept = session_files(model, id, folder)?;
    kept.files.iter().try_for_each(|file| remove_whole(file))?;
    kept.emptied
        .iter()
        .try_for_each(|folder| remove_empty(folder))
}

/// The command of one pass of a review.
pub fn review_command(reviewer: &Reviewer, work: &Path, input: &ReviewInput) -> Result<Command> {
    match provider_of(&reviewer.model)? {
        Provider::Claude => claude::review_command(reviewer, work, input.schema),
        Provider::OpenAi => codex::review_command(reviewer, work, input),
    }
}

/// How the session of this model ended, from its log; `stderr` explains a log without an end.
pub fn ending(model: &str, log: &str, stderr: &str) -> Result<Ending> {
    let provider = provider_of(model)?;
    let mut ending = match provider {
        Provider::Claude => claude::ending(log, stderr),
        Provider::OpenAi => codex::ending(model, log, stderr),
    };
    // A halt holds back the builds of one provider only, so its reason names whose.
    if let Verdict::Halt(reason) = &mut ending.verdict
        && !reason.starts_with(provider.program())
    {
        *reason = format!("{}: {reason}", provider.program());
    }
    Ok(ending)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_test_starts_no_real_agent() {
        let folder = env::temp_dir().join(format!("bench-stand-in-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let [other, named, real] = ["other.exe", "Claude.cmd", "real.exe"].map(|name| {
            let file = folder.join(name);
            fs::write(&file, "").unwrap();
            file
        });
        let tried = |value: Option<&Path>| {
            let found = Some(folder.join(".").join("real.exe"));
            stand_in("BENCH_CLAUDE", value.map(Into::into), true, || found)
        };
        // None; relative, though there; missing; a folder; by its name; the one that would be found anyway.
        let refused: [Option<&Path>; 6] = [
            None,
            Some("Cargo.toml".as_ref()),
            Some(&folder.join("gone.exe")),
            Some(&folder),
            Some(&named),
            Some(&real),
        ];
        for value in refused {
            let error = tried(value).unwrap_err();
            assert!(error.contains("BENCH_CLAUDE"), "{value:?}: {error}");
        }
        assert_eq!(tried(Some(&other)), Ok(Some(other.clone())));
        let free = stand_in("BENCH_CODEX", Some("x.exe".into()), false, || None);
        assert_eq!(free, Ok(Some("x.exe".into())));
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn only_the_very_work_folder_is_known_as_it() {
        let base = env::temp_dir().join(format!("bench-same-{}", std::process::id()));
        let names = r"0123456789abcdef\fedcba9876543210";
        let (folder, other) = (
            base.join("wörk").join(names),
            base.join("other").join(names),
        );
        fs::create_dir_all(&folder).unwrap();
        fs::create_dir_all(&other).unwrap();
        let text = folder.to_string_lossy().into_owned();
        let written = [
            text.clone(),
            format!(r"\\?\{text}"),
            text.replace('\\', "/"),
            text.to_uppercase(),
        ];
        // There, and then gone, as after the build.
        for gone in [false, true] {
            if gone {
                fs::remove_dir_all(base.join("wörk").join("0123456789abcdef")).unwrap();
            }
            for way in &written {
                assert!(same_work(way, &folder), "{gone} {way}");
            }
            assert!(!same_work(&other.to_string_lossy(), &folder), "{gone}");
            assert!(!same_work(names, &folder), "{gone}");
        }
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn a_session_id_counts_only_when_all_logs_agree() {
        let said = |id: &str| format!(r#"{{"type":"thread.started","thread_id":"{id}"}}"#);
        let [one, two] = [
            "11111111-2222-4333-8444-555555555555",
            "22222222-2222-4333-8444-555555555555",
        ];
        let id = |logs: &[String]| session_in("gpt-6-luna", logs);
        assert_eq!(id(&[said(one), String::new(), said(one)]), Some(one.into()));
        assert_eq!(id(&[said(one), said(two)]), None);
    }

    #[test]
    fn a_build_gets_nothing_that_switches_the_prompt_cache_off() {
        for name in [
            "DISABLE_PROMPT_CACHING",
            "disable_prompt_caching_opus",
            "FORCE_PROMPT_CACHING_5M",
            "CLAUDE_CODE_PROMPT_CACHE_TTL",
        ] {
            assert!(nested(name), "{name}");
        }
        assert!(!nested("ENABLE_PROMPT_CACHING_1H"));
    }

    #[test]
    fn the_cache_share_counts_each_request_once_over_all_parts() {
        let request = |id: &str, written: u64, read: u64| {
            let usage = serde_json::json!({ "input_tokens": 0, "cache_creation_input_tokens": written,
                "cache_read_input_tokens": read });
            let message = serde_json::json!({ "id": id, "model": "claude-a", "usage": usage });
            serde_json::json!({ "type": "assistant", "message": message }).to_string()
        };
        // A request is in the log once for each block of its answer.
        let first = [
            request("1", 100, 0),
            request("1", 100, 0),
            request("2", 0, 100),
        ]
        .join("\n");
        let resumed = request("3", 0, 100);
        let tokens = input_tokens("claude-a", &[first, resumed]).unwrap();
        assert_eq!(share(tokens), Some(200.0 / 300.0));
        assert_eq!(share((0, 0)), None);
    }

    #[test]
    fn only_a_session_that_surely_did_nothing_is_unpaid() {
        let init = r#"{"type":"system","subtype":"init"}"#;
        let limit = r#"{"type":"assistant","message":{"model":"<synthetic>","content":[]},"error":"rate_limit"}"#;
        let result = r#"{"type":"result","is_error":true,"total_cost_usd":0,"usage":{"input_tokens":0,"output_tokens":0,"cache_read_input_tokens":0,"cache_creation_input_tokens":0},"modelUsage":{},"result":"You've hit your limit"}"#;
        let answered = r#"{"type":"assistant","message":{"model":"claude-a","content":[]}}"#;
        let claude = |lines: &[&str]| part("claude-a", &lines.join("\n"), "").unwrap().unpaid;
        assert!(claude(&[init, limit, result]));
        let signed_out = limit.replace("rate_limit", "authentication_failed");
        assert!(claude(&[init, &signed_out, result]));
        // The model worked before the limit.
        assert!(!claude(&[init, answered, limit, result]));
        // An error that is not a refusal, one that nobody knows, and a result without one.
        for error in ["server_error", "unknown", "something_new"] {
            assert!(!claude(&[
                init,
                &limit.replace("rate_limit", error),
                result
            ]));
        }
        assert!(!claude(&[init, result]));
        // A number that says more than 0, is missing or is none.
        for (from, to) in [
            (r#""output_tokens":0"#, r#""output_tokens":7"#),
            (r#""output_tokens":0,"#, ""),
            (r#""total_cost_usd":0,"#, ""),
            (r#""total_cost_usd":0"#, r#""total_cost_usd":"0""#),
            (r#""modelUsage":{},"#, ""),
            (
                r#""modelUsage":{}"#,
                r#""modelUsage":{"m":{"costUSD":0.1}}"#,
            ),
            (r#""modelUsage":{}"#, r#""modelUsage":{"m":{}}"#),
        ] {
            assert!(
                !claude(&[init, limit, &result.replace(from, to)]),
                "{from} {to}"
            );
        }
        // Cut off, or a line half written: what it did is not known.
        assert!(!claude(&[init, limit]));
        assert!(!claude(&[init, limit, "{\"ty", result]));
        assert!(!claude(&[]));

        let started = r#"{"type":"thread.started","thread_id":"t"}
{"type":"turn.started"}"#;
        let codex = |lines: &[&str]| part("gpt-6-luna", &lines.join("\n"), "").unwrap().unpaid;
        let line = |kind: &str, message: &str| {
            let mut line = serde_json::json!({ "type": kind, "message": message });
            if kind == "turn.failed" {
                line["error"] = serde_json::json!({ "message": message });
            }
            line.to_string()
        };
        let failed = |message: &str| line("turn.failed", message);
        let limit = failed("You’ve hit your usage limit. Try again at 4:00 PM.");
        assert!(codex(&[started, &limit]));
        for refusal in [
            "unexpected status 401 Unauthorized: no, url: https://x",
            "Your access token could not be refreshed. Please log out and sign in again.",
            "Connection failed: error sending request",
        ] {
            assert!(codex(&[started, &failed(refusal)]), "{refusal}");
        }
        let waiting = line(
            "error",
            "Reconnecting... waiting for network (Connection failed: error sending request)",
        );
        assert!(codex(&[started, &waiting, &limit]));
        for other in [
            "stream disconnected before completion: error sending request",
            "something nobody has seen",
            "",
        ] {
            assert!(!codex(&[started, &failed(other)]), "{other}");
        }
        assert!(!codex(&[started, r#"{"type":"turn.failed"}"#]));
        // A request before the refused one broke off: it had reached the model.
        let broke = line(
            "error",
            "Reconnecting... 1/5 (stream disconnected before completion)",
        );
        assert!(!codex(&[started, &broke, &limit]));
        let thought = r#"{"type":"item.completed","item":{"type":"reasoning"}}"#;
        assert!(!codex(&[started, thought, &limit]));
        assert!(!codex(&[started]));

        let said = "Not logged in. Run `codex login` or set CODEX_API_KEY.\n";
        let signed_out = |log: &str| part("gpt-6-luna", log, said).unwrap().unpaid;
        assert!(signed_out(""));
        assert!(!signed_out(started));
        assert!(!codex(&[]));
    }
}
