//! How Codex CLI is started for a build or for a pass of a review. It gets what a session of Claude Code gets and no
//! more: its folder, model and effort, the frozen skills of the version and nothing of the owner's.

mod log;
mod price;

use std::collections::{HashSet, VecDeque};
use std::env;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

pub use log::{ending, folder_of, input_tokens, part, session_in};

use crate::agent::{self, ReviewInput, Session};
use crate::files::{at, entries, find_named, remove_named};
use crate::places::{home, state_dir, testing};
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

/// How far Codex 0.180.0 looks below a skills folder, and into how many folders at most.
const SKILL_DEPTH: u32 = 6;
const SKILL_FOLDERS: usize = 2000;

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

fn codex_home() -> PathBuf {
    env::var_os("CODEX_HOME").map_or_else(|| home().join(".codex"), PathBuf::from)
}

/// What Codex reads for every user of the PC.
fn machine_home() -> PathBuf {
    env::var_os("ProgramData")
        .map_or_else(|| PathBuf::from(r"C:\ProgramData"), PathBuf::from)
        .join(r"OpenAI\Codex")
}

/// The file of the owner's instructions that Codex would read, if there is one with something in it.
fn own_instructions(codex_home: &Path) -> Option<PathBuf> {
    OWN_INSTRUCTIONS
        .iter()
        .map(|name| codex_home.join(name))
        .find(|file| fs::read(file).is_ok_and(|bytes| !bytes.trim_ascii().is_empty()))
}

/// Every `SKILL.md` that Codex can find under `root`: through links, not in hidden folders below it. A folder that
/// cannot be read is an error, as a skill in it could not be switched off.
fn skill_files(root: &Path) -> Result<Vec<PathBuf>> {
    let mut found = Vec::new();
    match fs::metadata(root) {
        Ok(kind) if kind.is_dir() => {}
        Ok(_) => return Ok(found),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(found),
        Err(e) => return Err(at(root)(e)),
    }
    // By their real paths: a link that leads back up would go round for ever.
    let mut seen = HashSet::from([fs::canonicalize(root).map_err(at(root))?]);
    // Level by level, as Codex does, so that a folder with two paths is read at its least depth.
    let mut queue = VecDeque::from([(root.to_path_buf(), 0)]);
    while let Some((folder, depth)) = queue.pop_front() {
        for path in entries(&folder)? {
            // A link that leads nowhere is nothing, for Codex too.
            let Ok(kind) = fs::metadata(&path) else {
                continue;
            };
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            if kind.is_file() {
                if name == "SKILL.md" {
                    found.push(path);
                }
            } else if depth < SKILL_DEPTH
                && !name.starts_with('.')
                && seen.len() < SKILL_FOLDERS
                && seen.insert(fs::canonicalize(&path).map_err(at(&path))?)
            {
                queue.push_back((path, depth + 1));
            }
        }
    }
    Ok(found)
}

/// A text as a TOML string; a JSON string is one.
fn quoted(text: &str) -> String {
    serde_json::Value::from(text).to_string()
}

/// The setting that switches the owner's own skills off, if there are any.
fn without_skills(folders: &[PathBuf]) -> Result<Option<String>> {
    let mut off = Vec::new();
    for folder in folders {
        let files = skill_files(folder).map_err(|e| {
            format!("Codex cannot be told to skip your skills, as a folder cannot be read: {e}")
        })?;
        off.extend(
            files
                .iter()
                .map(|file| format!("{{path={},enabled=false}}", quoted(&file.to_string_lossy()))),
        );
    }
    Ok((!off.is_empty()).then(|| format!("skills.config=[{}]", off.join(","))))
}

/// Where Codex keeps its sessions, and how far down: `sessions/<year>/<month>/<day>/`. Tests have a folder of their
/// own.
fn kept() -> [(PathBuf, u32); 2] {
    let home = if testing() {
        state_dir().join("codex")
    } else {
        codex_home()
    };
    [
        (home.join("sessions"), 3),
        (home.join("archived_sessions"), 0),
    ]
}

fn is_rollout_of(id: &str) -> impl Fn(&str, bool) -> bool + '_ {
    move |name, is_dir| !is_dir && name.starts_with("rollout-") && name.contains(id)
}

/// The rollout files of the session.
pub fn records(id: &str) -> Result<Vec<PathBuf>> {
    let mut found = Vec::new();
    for (folder, depth) in kept() {
        found.extend(find_named(&folder, depth, &is_rollout_of(id))?);
    }
    Ok(found)
}

/// Removes the rollout files of the session, and no other.
pub fn forget(id: &str) -> Result<()> {
    for (folder, depth) in kept() {
        remove_named(&folder, depth, &is_rollout_of(id))?;
    }
    Ok(())
}

/// What every session gets. `codex exec resume` refuses two of the options, so for it one is said as a setting;
/// `agents.enabled=false` of `SETTINGS` says the other.
fn session(model: &str, effort: &str, work: &Path, resume: bool) -> Result<Command> {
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
        "--skip-git-repo-check",
        "--ignore-user-config",
        "--ignore-rules",
        "--strict-config",
        "--color",
        "never",
        "--web-search",
        "disabled",
    ]);
    if resume {
        command.args(["-c", "memories.use_memories=false"]);
    } else {
        command.args(["--no-subagents", "--no-read-memories"]);
    }
    for setting in SETTINGS {
        command.args(["-c", setting]);
    }
    let folders = [
        home().join(".agents").join("skills"),
        codex_home().join("skills"),
        machine_home().join("skills"),
    ];
    if let Some(setting) = without_skills(&folders)? {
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
pub fn command(
    version: &Version,
    work: &Path,
    prompt: Option<&str>,
    which: &Session,
) -> Result<Command> {
    let resume = matches!(which, Session::Resume(_));
    let mut command = session(&version.model, &version.effort, work, resume)?;
    command.arg("--dangerously-bypass-approvals-and-sandbox");
    if let Some(prompt) = prompt {
        command.args(["-c", &format!("developer_instructions={}", quoted(prompt))]);
    }
    command.env("BLENDER_EXE", agent::blender());
    // The options of `exec` stand before the subcommand.
    if let Session::Resume(id) = which {
        command.args(["resume", id]);
    }
    // The prompt is on stdin.
    command.arg("-");
    Ok(command)
}

/// The command of one pass of a review: no shell and no way to open a file, the pictures attached, the answer as the
/// schema says.
pub fn review_command(reviewer: &Reviewer, work: &Path, input: &ReviewInput) -> Result<Command> {
    let mut command = session(&reviewer.model, &reviewer.effort, work, false)?;
    command.args(["--ephemeral", "--sandbox", "read-only"]);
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
    use std::os::windows::fs::OpenOptionsExt;

    use super::*;

    #[test]
    fn the_owners_instructions_and_skills_are_found() {
        let folder = env::temp_dir().join(format!("bench-codex-own-{}", std::process::id()));
        let skill = folder.join("skills").join("mine");
        fs::create_dir_all(&skill).unwrap();
        assert_eq!(own_instructions(&folder), None);
        assert_eq!(without_skills(&[folder.join("skills")]), Ok(None));
        fs::write(folder.join("AGENTS.md"), " \n").unwrap();
        assert_eq!(own_instructions(&folder), None);
        fs::write(folder.join("AGENTS.md"), "Always answer in French.").unwrap();
        assert_eq!(own_instructions(&folder), Some(folder.join("AGENTS.md")));
        fs::write(skill.join("SKILL.md"), "---\nname: mine\n---\n").unwrap();
        let folders = [folder.join("skills"), folder.join("none")];
        let setting = without_skills(&folders).unwrap().unwrap();
        let file = quoted(&skill.join("SKILL.md").to_string_lossy());
        assert_eq!(
            setting,
            format!("skills.config=[{{path={file},enabled=false}}]")
        );
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_deep_skill_is_found_and_a_folder_that_cannot_be_read_refuses() {
        let skills = env::temp_dir().join(format!("bench-codex-deep-{}", std::process::id()));
        let deep = skills.join(r"1\2\3\4\5\6");
        fs::create_dir_all(&deep).unwrap();
        fs::write(deep.join("SKILL.md"), "").unwrap();
        assert_eq!(skill_files(&skills), Ok(vec![deep.join("SKILL.md")]));
        // Held without sharing, a folder cannot be listed.
        let held = fs::File::options()
            .read(true)
            // FILE_FLAG_BACKUP_SEMANTICS: what opens a folder.
            .custom_flags(0x0200_0000)
            .share_mode(0)
            .open(&deep)
            .unwrap();
        let error = without_skills(std::slice::from_ref(&skills)).unwrap_err();
        assert!(error.contains(&*deep.to_string_lossy()), "{error}");
        drop(held);
        fs::remove_dir_all(&skills).unwrap();
    }
}
