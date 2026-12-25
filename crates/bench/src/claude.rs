//! How Claude Code is started for a build or for a pass of a review, and what its log says.

use std::collections::HashSet;
use std::env;
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

use crate::agent::{self, Ending, Kept, Part, Session};
use crate::files::{at, find_named};
use crate::places::{home, state_dir, testing};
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
    command.args(["--setting-sources", "project", "--strict-mcp-config"]);
    command.args(["--output-format", "stream-json", "--verbose"]);
    agent::clear_caller(&mut command);
    // So that only the frozen skills and the prompt are in play.
    command.env("CLAUDE_CODE_DISABLE_BUNDLED_SKILLS", "1");
    command.env("CLAUDE_CODE_DISABLE_AUTO_MEMORY", "1");
    command.env("CLAUDE_CODE_DISABLE_CLAUDE_MDS", "1");
    Ok(command)
}

/// The command of one build, without its input and output. `prompt` is the agent prompt to add to the system prompt.
/// Its session is kept, so that it can be gone on with.
pub fn command(
    version: &Version,
    work: &Path,
    prompt: Option<&str>,
    which: &Session,
) -> Result<Command> {
    let mut command = session(&version.model, &version.effort, work)?;
    command.args(match which {
        Session::New(id) => ["--session-id", id],
        Session::Resume(id) => ["--resume", id],
    });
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
        "--no-session-persistence",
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

pub fn part(log: &str) -> Part {
    let (lines, whole) = agent::lines(log);
    // Claude Code writes its own errors as messages of a model `<synthetic>`.
    let answered = lines
        .iter()
        .any(|l| l["type"] == "assistant" && l["message"]["model"] != "<synthetic>");
    Part {
        worked: answered || result::last(log).is_some_and(|line| line.total_cost_usd > 0.0),
        unpaid: whole && gave_up(&lines),
    }
}

/// The session's id, as the first line of a log says it.
pub fn id_said(line: &Value) -> Option<&str> {
    (line["type"] == "system" && line["subtype"] == "init")
        .then(|| line["session_id"].as_str())
        .flatten()
}

/// The errors of a message (`SDKAssistantMessageError` of the Agent SDK) that turn a request down before a model does
/// anything. Not `server_error`, `overloaded` or `unknown`: those can come in the middle of an answer.
const REFUSALS: [&str; 6] = [
    "rate_limit",
    "billing_error",
    "authentication_failed",
    "oauth_org_not_allowed",
    "account_on_hold",
    "model_not_found",
];

/// Claude Code itself (`<synthetic>`) wrote every message, one of them a refusal, and its `result` is an error that
/// says it used nothing. A number that is missing says nothing.
fn gave_up(lines: &[Value]) -> bool {
    let zero = |of: &Value, names: &[&str]| names.iter().all(|name| of[name].as_f64() == Some(0.0));
    let (mut refused, mut used_nothing) = (false, false);
    for line in lines {
        match line["type"].as_str().unwrap_or_default() {
            "system" if line["subtype"] != "thinking_tokens" => {}
            "rate_limit_event" => {}
            "assistant" if line["message"]["model"] == "<synthetic>" => {
                match line["error"].as_str() {
                    Some(error) if REFUSALS.contains(&error) => refused = true,
                    None if line["error"].is_null() => {}
                    _ => return false,
                }
            }
            "result" => {
                used_nothing = line["is_error"] == true
                    && zero(line, &["total_cost_usd"])
                    && zero(
                        &line["usage"],
                        &[
                            "input_tokens",
                            "output_tokens",
                            "cache_read_input_tokens",
                            "cache_creation_input_tokens",
                        ],
                    )
                    && line["modelUsage"].as_object().is_some_and(|models| {
                        models.values().all(|model| {
                            zero(
                                model,
                                &[
                                    "inputTokens",
                                    "outputTokens",
                                    "cacheReadInputTokens",
                                    "cacheCreationInputTokens",
                                    "costUSD",
                                ],
                            )
                        })
                    });
                if !used_nothing {
                    return false;
                }
            }
            _ => return false,
        }
    }
    refused && used_nothing
}

/// The input of the requests in the logs that came from the cache, and all of it. A log says the usage of a request
/// with each block of its answer, so each message counts once.
pub fn input_tokens(logs: &[String]) -> (u64, u64) {
    let mut seen = HashSet::new();
    let (mut cached, mut all) = (0, 0);
    for line in logs.iter().flat_map(|log| agent::lines(log).0) {
        let message = &line["message"];
        let usage = &message["usage"];
        if line["type"] != "assistant"
            || !usage.is_object()
            || !message["id"]
                .as_str()
                .is_some_and(|id| seen.insert(id.to_string()))
        {
            continue;
        }
        let tokens = |name: &str| usage[name].as_u64().unwrap_or(0);
        let read = tokens("cache_read_input_tokens");
        cached += read;
        all += read + tokens("input_tokens") + tokens("cache_creation_input_tokens");
    }
    (cached, all)
}

/// Where Claude Code keeps its sessions. Tests have a folder of their own and never touch the owner's.
fn config_dir() -> PathBuf {
    if testing() {
        return state_dir().join("claude");
    }
    env::var_os("CLAUDE_CONFIG_DIR").map_or_else(|| home().join(".claude"), PathBuf::from)
}

/// The folder of the project folders.
pub fn projects() -> PathBuf {
    config_dir().join("projects")
}

/// The transcripts of the session, `projects/<project>/<id>.jsonl`.
pub fn records(id: &str) -> Result<Vec<PathBuf>> {
    let transcript = format!("{id}.jsonl");
    find_named(&projects(), 1, &|name, is_dir| {
        !is_dir && name == transcript
    })
}

/// The folder that a transcript is of: the first `cwd` that a line of it says.
pub fn folder_of(transcript: &Path) -> io::Result<Option<String>> {
    for line in BufReader::new(File::open(transcript)?).lines() {
        let line: Value = serde_json::from_str(&line?).unwrap_or_default();
        if let Some(cwd) = line["cwd"].as_str() {
            return Ok(Some(cwd.into()));
        }
    }
    Ok(None)
}

/// The project folder that Claude Code gives to sessions in this folder: its path with `-` for what is not a letter or
/// digit. None for a path so long that Claude Code cuts the name.
pub fn project_of(folder: &str) -> Option<PathBuf> {
    let name: String = folder
        .encode_utf16()
        .map(|unit| match u8::try_from(unit) {
            Ok(byte) if byte.is_ascii_alphanumeric() => char::from(byte),
            _ => '-',
        })
        .collect();
    (name.len() <= 200).then(|| projects().join(name))
}

/// What goes of these transcripts of the session `id`: in the project folder of each what else has its name and the
/// folder `<id>`, the transcript last; and that project folder once empty, if it is the one of the folder that the
/// transcript is of. Nothing in any other project.
pub fn files_of(id: &str, records: &[PathBuf]) -> Result<Kept> {
    let prefix = format!("{id}.");
    let mut kept = Kept::default();
    for record in records {
        let Some(project) = record.parent() else {
            continue;
        };
        let mut files = find_named(project, 0, &|name, is_dir| {
            if is_dir {
                name == id
            } else {
                name.starts_with(&prefix)
            }
        })?;
        files.sort_by_key(|file| file == record);
        kept.files.append(&mut files);
        let of = folder_of(record).map_err(at(record))?;
        let same = |own: &PathBuf| {
            let [own, project] = [own, project].map(|path| path.to_string_lossy());
            own.eq_ignore_ascii_case(&project)
        };
        if of
            .and_then(|of| project_of(&of))
            .is_some_and(|own| same(&own))
        {
            kept.emptied.push(project.to_path_buf());
        }
    }
    Ok(kept)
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
