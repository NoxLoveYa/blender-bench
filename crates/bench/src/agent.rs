//! A coding agent: where the runner and the program of a provider meet. Which program it is follows from the model id.

use std::env;
use std::ffi::OsString;
use std::fs;
use std::hash::{BuildHasher, Hasher, RandomState};
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::places::testing;
use crate::providers::provider_of;
use crate::result::Verdict;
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

/// The id that Codex gave its session, as its log says.
pub fn session_in(log: &str) -> Option<String> {
    codex::session_in(log).filter(|id| is_session_id(id))
}

/// What one log of a build tells about what it spent.
pub struct Part {
    /// The model did something, so something was spent.
    pub worked: bool,
    /// The session ended with an error of its own: without `worked`, at its first request.
    pub refused: bool,
    /// No session began.
    pub silent: bool,
}

pub fn part(model: &str, log: &str) -> Result<Part> {
    Ok(match provider_of(model)? {
        Provider::Claude => claude::part(log),
        Provider::OpenAi => codex::part(log),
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
        if part(model, log)?.worked {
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

/// Removes the program's own record of the session, and nothing else.
pub fn forget_session(model: &str, id: &str) -> Result<()> {
    if !is_session_id(id) {
        return Err(format!("\"{id}\" is not a session id"));
    }
    match provider_of(model)? {
        Provider::Claude => claude::forget(id),
        Provider::OpenAi => codex::forget(id),
    }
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
}
