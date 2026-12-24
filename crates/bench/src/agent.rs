//! A coding agent: where the runner and the program of a provider meet. Which program it is follows from the model id.

use std::env;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::providers::provider_of;
use crate::result::Verdict;
use crate::{Provider, Result, Reviewer, Version, claude, codex};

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
    let testing = env::var_os("BENCH_STATE_DIR").is_some();
    if let Some(path) = stand_in(variable, env::var_os(variable), testing)? {
        return Ok(path);
    }
    let path = env::var_os("PATH").unwrap_or_default();
    env::split_paths(&path)
        .flat_map(|folder| places.iter().map(move |place| folder.join(place)))
        .find(|file| file.is_file())
        .ok_or_else(|| missing.into())
}

/// The program that `variable` names instead of the real one, if it does.
fn stand_in(variable: &str, value: Option<OsString>, testing: bool) -> Result<Option<PathBuf>> {
    match value {
        Some(path) => Ok(Some(path.into())),
        // Only tests move the state: one that forgot its stand-in must not spend the owner's allowance.
        None if testing => Err(format!(
            "BENCH_STATE_DIR is for tests: set {variable} to a stand-in too"
        )),
        None => Ok(None),
    }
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

/// The command of one build, without its input and output. `agent` is the agent prompt to add.
pub fn build_command(version: &Version, work: &Path, agent: Option<&str>) -> Result<Command> {
    match provider_of(&version.model)? {
        Provider::Claude => claude::command(version, work, agent),
        Provider::OpenAi => codex::command(version, work, agent),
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
    fn a_test_without_a_stand_in_starts_no_real_agent() {
        for variable in ["BENCH_CLAUDE", "BENCH_CODEX"] {
            let error = stand_in(variable, None, true).unwrap_err();
            assert!(error.contains(variable), "{error}");
        }
        let set = stand_in("BENCH_CODEX", Some("x.exe".into()), true);
        assert_eq!(set, Ok(Some("x.exe".into())));
        assert_eq!(stand_in("BENCH_CODEX", None, false), Ok(None));
    }
}
