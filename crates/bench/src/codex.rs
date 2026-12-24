//! How Codex CLI is started for a build or for a pass of a review. It gets what a session of Claude Code gets and no
//! more: its folder, model and effort, the frozen skills of the version and nothing of the owner's.

mod log;
mod price;

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

pub use log::ending;

use crate::agent::{self, ReviewInput};
use crate::files::{at, entries};
use crate::{Result, Reviewer, Version};

/// Settings of every session, as `-c`. `--strict-config` refuses one that Codex does not know (any more).
const SETTINGS: [&str; 7] = [
    "project_doc_max_bytes=0",
    // Else the skills of the folders above are found too.
    "project_root_markers=[]",
    "skills.bundled.enabled=false",
    // Room for the list of the frozen skills, so that no description is cut.
    "skills.max_context_tokens=10000",
    "agents.enabled=false",
    // A login shell would run the owner's shell profile.
    "allow_login_shell=false",
    // Nobody is there to answer.
    "tools.experimental_request_user_input.enabled=false",
];

/// Features that add tools, skills, memories or context of the owner's.
const OFF: [&str; 21] = [
    "apps",
    "browser_use",
    "browser_use_external",
    "browser_use_full_cdp_access",
    "computer_use",
    "external_agent_memory_import",
    "goals",
    "hooks",
    "image_generation",
    "in_app_browser",
    "memories",
    "multi_agent",
    "omit_skill_descriptions",
    "plugin_sharing",
    "plugins",
    "remote_plugin",
    "shell_snapshot",
    "skill_mcp_dependency_install",
    "sleep_tool",
    "tool_suggest",
    "workspace_dependencies",
];

/// Also off for a review: what runs a command or opens a file, so that it cannot read anything of the disk.
const REVIEW_OFF: [&str; 3] = ["shell_tool", "unified_exec", "view_image"];

/// Codex puts these of its home folder into every session and has no switch for it.
const OWN_INSTRUCTIONS: [&str; 2] = ["AGENTS.override.md", "AGENTS.md"];

/// The real program, not the npm shim: a `.cmd` or `.ps1` would add a shell between.
fn program() -> Result<PathBuf> {
    agent::program(
        "BENCH_CODEX",
        &[
            r"node_modules\@openai\codex\node_modules\@openai\codex-win32-x64\vendor\x86_64-pc-windows-msvc\bin\codex.exe",
            r"node_modules\@openai\codex-win32-x64\vendor\x86_64-pc-windows-msvc\bin\codex.exe",
            "codex.exe",
        ],
        "Codex CLI (codex.exe) is not on PATH",
    )
}

fn home() -> PathBuf {
    env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .unwrap_or_default()
}

fn codex_home() -> PathBuf {
    env::var_os("CODEX_HOME").map_or_else(|| home().join(".codex"), PathBuf::from)
}

/// The file of the owner's instructions that Codex would read, if there is one with something in it.
fn own_instructions(codex_home: &Path) -> Option<PathBuf> {
    OWN_INSTRUCTIONS
        .iter()
        .map(|name| codex_home.join(name))
        .find(|file| fs::read(file).is_ok_and(|bytes| !bytes.trim_ascii().is_empty()))
}

/// Every `SKILL.md` under `folder`.
fn skill_files(folder: &Path, depth: u32, found: &mut Vec<PathBuf>) {
    for path in entries(folder).unwrap_or_default() {
        if path.is_dir() {
            if depth > 0 {
                skill_files(&path, depth - 1, found);
            }
        } else if path.file_name().is_some_and(|name| name == "SKILL.md") {
            found.push(path);
        }
    }
}

/// A text as a TOML string; a JSON string is one.
fn quoted(text: &str) -> String {
    serde_json::Value::from(text).to_string()
}

/// The setting that switches the owner's own skills off, if there are any.
fn without_skills(folders: &[PathBuf]) -> Option<String> {
    let mut found = Vec::new();
    for folder in folders {
        skill_files(folder, 3, &mut found);
    }
    let off: Vec<String> = found
        .iter()
        .map(|file| format!("{{path={},enabled=false}}", quoted(&file.to_string_lossy())))
        .collect();
    (!off.is_empty()).then(|| format!("skills.config=[{}]", off.join(",")))
}

fn session(model: &str, effort: &str, work: &Path) -> Result<Command> {
    // A stand-in reads no instructions.
    if env::var_os("BENCH_CODEX").is_none()
        && let Some(file) = own_instructions(&codex_home())
    {
        return Err(format!(
            "Codex cannot be told to skip {}: move it away to run GPT models",
            file.display()
        ));
    }
    let mut command = Command::new(program()?);
    command.current_dir(work);
    command.args(["exec", "--json", "--model", model, "--effort", effort]);
    command.args([
        "--ephemeral",
        "--skip-git-repo-check",
        "--ignore-user-config",
        "--ignore-rules",
        "--strict-config",
        "--color",
        "never",
        "--web-search",
        "disabled",
        "--no-subagents",
        "--no-read-memories",
    ]);
    for setting in SETTINGS {
        command.args(["-c", setting]);
    }
    let folders = [
        home().join(".agents").join("skills"),
        codex_home().join("skills"),
    ];
    if let Some(setting) = without_skills(&folders) {
        command.args(["-c", &setting]);
    }
    for feature in OFF {
        command.args(["--disable", feature]);
    }
    agent::clear_caller(&mut command);
    Ok(command)
}

/// The command of one build, without its input and output. `prompt` is the agent prompt, added to Codex's own
/// instructions. It has the whole shell of the owner's account and asks nobody.
pub fn command(version: &Version, work: &Path, prompt: Option<&str>) -> Result<Command> {
    let mut command = session(&version.model, &version.effort, work)?;
    command.arg("--dangerously-bypass-approvals-and-sandbox");
    if let Some(prompt) = prompt {
        command.args(["-c", &format!("developer_instructions={}", quoted(prompt))]);
    }
    command.env("BLENDER_EXE", agent::blender());
    // The prompt is on stdin.
    command.arg("-");
    Ok(command)
}

/// The command of one pass of a review: no shell and no way to open a file, the pictures attached, the answer as the
/// schema says.
pub fn review_command(reviewer: &Reviewer, work: &Path, input: &ReviewInput) -> Result<Command> {
    let mut command = session(&reviewer.model, &reviewer.effort, work)?;
    command.args(["--sandbox", "read-only"]);
    for feature in REVIEW_OFF {
        command.args(["--disable", feature]);
    }
    let schema = work.join("schema.json");
    fs::write(&schema, input.schema).map_err(at(&schema))?;
    command.args(["--output-schema", "schema.json"]);
    // One value each, with `=`: the option would else take what follows. Short names, for the limit of a command line.
    for picture in input.pictures {
        command.arg(format!("--image={picture}"));
    }
    command.arg("-");
    Ok(command)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_owners_instructions_and_skills_are_found() {
        let folder = env::temp_dir().join(format!("bench-codex-own-{}", std::process::id()));
        let skill = folder.join("skills").join("mine");
        fs::create_dir_all(&skill).unwrap();
        assert_eq!(own_instructions(&folder), None);
        assert_eq!(without_skills(&[folder.join("skills")]), None);
        fs::write(folder.join("AGENTS.md"), " \n").unwrap();
        assert_eq!(own_instructions(&folder), None);
        fs::write(folder.join("AGENTS.md"), "Always answer in French.").unwrap();
        assert_eq!(own_instructions(&folder), Some(folder.join("AGENTS.md")));
        fs::write(skill.join("SKILL.md"), "---\nname: mine\n---\n").unwrap();
        let setting = without_skills(&[folder.join("skills"), folder.join("none")]).unwrap();
        let file = quoted(&skill.join("SKILL.md").to_string_lossy());
        assert_eq!(
            setting,
            format!("skills.config=[{{path={file},enabled=false}}]")
        );
        fs::remove_dir_all(&folder).unwrap();
    }
}
