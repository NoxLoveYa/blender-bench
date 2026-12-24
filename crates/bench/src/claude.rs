//! How Claude Code is started for a build or for a pass of a review.

use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::{Result, Reviewer, Version};

const BLENDER: &str = r"C:\Program Files\Blender Foundation\Blender 5.3\blender.exe";

/// Tools that would ask a person, reach the web, or reach other sessions of the owner.
const DENIED: &str = "WebSearch,WebFetch,AskUserQuestion,SendMessage,ListAgents,RemoteTrigger,PushNotification,\
CronCreate,CronDelete,CronList,PublishPlugin,SavePlugin,ShareOnboardingGuide";

/// Of the `CLAUDE*` variables, those that sign in or find the shell. All others can tell a child that it is nested.
const KEPT: [&str; 6] = [
    "CLAUDE_CONFIG_DIR",
    "CLAUDE_CODE_OAUTH_TOKEN",
    "CLAUDE_CODE_GIT_BASH_PATH",
    "CLAUDE_CODE_USE_BEDROCK",
    "CLAUDE_CODE_USE_VERTEX",
    "CLAUDE_CODE_USE_FOUNDRY",
];

pub fn blender() -> PathBuf {
    env::var_os("BLENDER_EXE").map_or_else(|| PathBuf::from(BLENDER), PathBuf::from)
}

/// The real program, not the npm shim: a `.cmd` or `.ps1` would add a shell between.
fn program() -> Result<PathBuf> {
    if let Some(path) = env::var_os("BENCH_CLAUDE") {
        return Ok(path.into());
    }
    // Only tests move the state: one that forgot its stand-in must not spend the owner's allowance.
    if env::var_os("BENCH_STATE_DIR").is_some() {
        return Err("BENCH_STATE_DIR is for tests: set BENCH_CLAUDE to a stand-in too".into());
    }
    let path = env::var_os("PATH").unwrap_or_default();
    env::split_paths(&path)
        .flat_map(|folder| {
            [
                folder.join(r"node_modules\@anthropic-ai\claude-code\bin\claude.exe"),
                folder.join("claude.exe"),
            ]
        })
        .find(|file| file.is_file())
        .ok_or_else(|| "Claude Code (claude.exe) is not on PATH".into())
}

fn nested(name: &str) -> bool {
    let name = name.to_ascii_uppercase();
    (name.starts_with("CLAUDE") && !KEPT.contains(&name.as_str()))
        || name.starts_with("OPENCODE")
        || name == "AI_AGENT"
}

/// What every session gets: its folder, model and effort, no user settings and nothing of the caller's session.
fn session(model: &str, effort: &str, work: &Path) -> Result<Command> {
    let mut command = Command::new(program()?);
    command.current_dir(work);
    command.args(["-p", "--model", model, "--effort", effort]);
    command.args([
        "--setting-sources",
        "project",
        "--strict-mcp-config",
        "--no-session-persistence",
    ]);
    command.args(["--output-format", "stream-json", "--verbose"]);
    for (name, _) in env::vars_os() {
        if name.to_str().is_some_and(nested) {
            command.env_remove(name);
        }
    }
    // So that only the frozen skills and the prompt are in play.
    command.env("CLAUDE_CODE_DISABLE_BUNDLED_SKILLS", "1");
    command.env("CLAUDE_CODE_DISABLE_AUTO_MEMORY", "1");
    command.env("CLAUDE_CODE_DISABLE_CLAUDE_MDS", "1");
    Ok(command)
}

/// The command of one build, without its input and output. `agent` is the system prompt to add.
pub fn command(version: &Version, work: &Path, agent: Option<&Path>) -> Result<Command> {
    let mut command = session(&version.model, &version.effort, work)?;
    command.args([
        "--permission-mode",
        "bypassPermissions",
        "--disallowedTools",
        DENIED,
    ]);
    if let Some(file) = agent {
        command.arg("--append-system-prompt-file").arg(file);
    }
    command.env("BLENDER_EXE", blender());
    Ok(command)
}

/// The command of one pass of a review: it can read the files of its folder and do nothing else, and answers as
/// `schema` says. `--restricted` refuses a read outside, and nobody answers a prompt for permission.
pub fn review_command(reviewer: &Reviewer, work: &Path, schema: &str) -> Result<Command> {
    let mut command = session(&reviewer.model, &reviewer.effort, work)?;
    command.args([
        "--restricted",
        "--tools",
        "Read",
        "--disable-slash-commands",
        "--permission-prompts",
        "none",
        "--json-schema",
        schema,
    ]);
    Ok(command)
}
