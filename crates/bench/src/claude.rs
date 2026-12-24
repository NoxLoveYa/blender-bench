//! How Claude Code is started for a build or for a pass of a review, and what its log says.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::agent::{self, Ending};
use crate::files::at;
use crate::result::{self, ResultLine};
use crate::{Result, Reviewer, Version};

/// Tools that would ask a person, reach the web, or reach other sessions of the owner.
const DENIED: &str = "WebSearch,WebFetch,AskUserQuestion,SendMessage,ListAgents,RemoteTrigger,PushNotification,\
CronCreate,CronDelete,CronList,PublishPlugin,SavePlugin,ShareOnboardingGuide";

/// The real program, not the npm shim: a `.cmd` or `.ps1` would add a shell between.
fn program() -> Result<PathBuf> {
    agent::program(
        "BENCH_CLAUDE",
        &[
            r"node_modules\@anthropic-ai\claude-code\bin\claude.exe",
            "claude.exe",
        ],
        "Claude Code (claude.exe) is not on PATH",
    )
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
    agent::clear_caller(&mut command);
    // So that only the frozen skills and the prompt are in play.
    command.env("CLAUDE_CODE_DISABLE_BUNDLED_SKILLS", "1");
    command.env("CLAUDE_CODE_DISABLE_AUTO_MEMORY", "1");
    command.env("CLAUDE_CODE_DISABLE_CLAUDE_MDS", "1");
    Ok(command)
}

/// The command of one build, without its input and output. `prompt` is the agent prompt to add to the system prompt.
pub fn command(version: &Version, work: &Path, prompt: Option<&str>) -> Result<Command> {
    let mut command = session(&version.model, &version.effort, work)?;
    command.args([
        "--permission-mode",
        "bypassPermissions",
        "--disallowedTools",
        DENIED,
    ]);
    if let Some(prompt) = prompt {
        let folder = work.join(".claude");
        fs::create_dir_all(&folder).map_err(at(&folder))?;
        let file = folder.join("agent-prompt.md");
        fs::write(&file, prompt).map_err(at(&file))?;
        command.arg("--append-system-prompt-file").arg(file);
    }
    command.env("BLENDER_EXE", agent::blender());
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

pub fn ending(log: &str, stderr: &str) -> Ending {
    let line = result::last(log);
    let verdict = result::judge(line.as_ref(), stderr);
    let numbers = line.as_ref().map_or((0.0, 0.0, 0), |line| {
        (
            line.duration_api_ms / 1000.0,
            line.total_cost_usd,
            line.num_turns,
        )
    });
    let (model_seconds, cost_usd, turns) = numbers;
    Ending {
        verdict,
        model_seconds,
        cost_usd,
        turns,
        answer: line.and_then(ResultLine::answer),
    }
}
