//! What a build that is at work does now, read from its logs alone: nothing here opens its work folder or asks the
//! agent.

use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::time::UNIX_EPOCH;

use serde_json::Value;

use crate::Run;
use crate::outside::without_shell;
use crate::runner::session;

/// One thing an agent does. No words of the model and no names of files: they could tell a blind ranker which result
/// is whose.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Step {
    /// The program runs and the model has not answered yet.
    Starting,
    /// No tool is at work.
    Thinking,
    Reading,
    /// Writes or changes a file.
    Writing,
    /// A command that runs Blender.
    Blender,
    /// Any other command.
    Command,
    /// Looks at a picture: a reference or a render of its own.
    Looking,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Activity {
    pub now: Step,
    /// The tool calls that ended, of all parts of the build, the oldest first. Never `Starting` or `Thinking`.
    pub steps: Vec<Step>,
    /// Unix seconds of the last write to the log.
    pub heard: Option<u64>,
}

/// Follows the logs of one build. Each look reads only what is new.
pub struct Follower {
    dir: PathBuf,
    /// The logs of the earlier parts that `seen` holds.
    earlier: Vec<PathBuf>,
    /// The bytes of the current log that `seen` holds: whole lines only.
    offset: u64,
    seen: Seen,
    heard: Option<u64>,
}

impl Follower {
    /// `model` is that of the run's version.
    pub fn new(run: &Run, _model: &str) -> Self {
        // The lines of the two programs have types of their own, so the model need not say whose log it is.
        Self {
            dir: run.dir.clone(),
            earlier: Vec::new(),
            offset: 0,
            seen: Seen::default(),
            heard: None,
        }
    }

    pub fn look(&mut self) -> Activity {
        // What cannot be read now is read at a later look.
        let _ = self.read();
        let open = &self.seen.open;
        let at_work = open
            .iter()
            .rfind(|call| call.step == Step::Blender)
            .or(open.last());
        Activity {
            now: match at_work {
                Some(call) => call.step,
                None if self.seen.worked => Step::Thinking,
                None => Step::Starting,
            },
            steps: self.seen.steps.clone(),
            heard: self.heard,
        }
    }

    /// No handle outlives this: the runner renames the logs.
    fn read(&mut self) -> Option<()> {
        let mut earlier = session::log_files(&self.dir).ok()?;
        let current = earlier.pop()?;
        // Size and time from the handle: the folder's entry is stale while the program holds the file.
        let current = File::open(current)
            .and_then(|file| Ok((file.metadata()?, file)))
            .ok();
        let shorter = current
            .as_ref()
            .is_some_and(|(now, _)| now.len() < self.offset);
        if earlier != self.earlier || shorter {
            let mut seen = Seen::default();
            for log in &earlier {
                match File::open(log) {
                    Ok(file) => seen.lines(file, &mut 0).ok()?,
                    Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                    Err(_) => return None,
                }
                seen.part_over();
            }
            (self.seen, self.earlier, self.offset) = (seen, earlier, 0);
        }
        let (now, mut file) = current?;
        let written = now.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
        self.heard = Some(written.as_secs());
        file.seek(SeekFrom::Start(self.offset)).ok()?;
        let new = file.take(now.len() - self.offset);
        self.seen.lines(new, &mut self.offset).ok()
    }
}

struct Call {
    id: String,
    step: Step,
}

/// What the lines read so far say.
#[derive(Default)]
struct Seen {
    /// The calls that have not ended, in the order they started.
    open: Vec<Call>,
    steps: Vec<Step>,
    /// The model of the current part has done something.
    worked: bool,
}

impl Seen {
    /// Takes the whole lines of `log` and adds their bytes to `read`. A line without its newline stays.
    fn lines(&mut self, log: impl Read, read: &mut u64) -> io::Result<()> {
        let mut log = BufReader::new(log);
        let mut line = Vec::new();
        while log.read_until(b'\n', &mut line)? > 0 && line.ends_with(b"\n") {
            if let Ok(value) = serde_json::from_slice(&line) {
                self.line(&value);
            }
            *read += line.len() as u64;
            line.clear();
        }
        Ok(())
    }

    fn line(&mut self, line: &Value) {
        let blocks = || line["message"]["content"].as_array().into_iter().flatten();
        match line["type"].as_str().unwrap_or_default() {
            "assistant" => {
                self.worked |= line["message"]["model"] != "<synthetic>";
                for block in blocks().filter(|block| block["type"] == "tool_use") {
                    self.open.push(Call {
                        id: text(&block["id"]).into(),
                        step: tool(text(&block["name"]), &block["input"]),
                    });
                }
            }
            // A command in the background has its result at once and goes on until its notification.
            "user" if !line["tool_use_result"]["backgroundTaskId"].is_string() => {
                for block in blocks().filter(|block| block["type"] == "tool_result") {
                    self.end(text(&block["tool_use_id"]));
                }
            }
            "system" => match text(&line["subtype"]) {
                "thinking_tokens" => self.worked = true,
                "task_notification" => self.end(text(&line["tool_use_id"])),
                _ => {}
            },
            kind @ ("item.started" | "item.updated" | "item.completed") => {
                let item = &line["item"];
                self.worked |= item["type"] != "error";
                let Some(step) = codex_item(item) else {
                    return;
                };
                let id = text(&item["id"]);
                if kind == "item.started" {
                    self.open.push(Call {
                        id: id.into(),
                        step,
                    });
                } else if kind == "item.completed" {
                    // A file change may come without a start.
                    self.open.retain(|call| call.id != id);
                    self.steps.push(step);
                }
            }
            _ => {}
        }
    }

    fn end(&mut self, id: &str) {
        if let Some(at) = self.open.iter().position(|call| call.id == id) {
            self.steps.push(self.open.remove(at).step);
        }
    }

    /// Its processes are gone, so what was open is over.
    fn part_over(&mut self) {
        self.steps.extend(self.open.drain(..).map(|call| call.step));
        self.worked = false;
    }
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

/// A tool of Claude Code.
fn tool(name: &str, input: &Value) -> Step {
    match name {
        "Bash" | "PowerShell" => command(text(&input["command"])),
        "Read" if is_picture(text(&input["file_path"])) => Step::Looking,
        "Read" | "Skill" | "Grep" | "Glob" => Step::Reading,
        "Write" | "Edit" => Step::Writing,
        _ => Step::Command,
    }
}

/// None for what is no step of Codex.
fn codex_item(item: &Value) -> Option<Step> {
    Some(match text(&item["type"]) {
        "command_execution" => command(text(&item["command"])),
        "file_change" => Step::Writing,
        "mcp_tool_call" => Step::Command,
        "tool_call" => match text(&item["tool"]) {
            // The wrapper of a command, which has an item of its own, and the wait for one.
            "exec" | "wait" => return None,
            "view_image" => Step::Looking,
            "apply_patch" => Step::Writing,
            _ => Step::Command,
        },
        _ => return None,
    })
}

fn is_picture(path: &str) -> bool {
    let ending = path.rsplit('.').next().unwrap_or_default();
    ["png", "jpg", "jpeg", "webp", "gif", "bmp"]
        .iter()
        .any(|picture| ending.eq_ignore_ascii_case(picture))
}

fn command(command: &str) -> Step {
    let command = command.to_ascii_lowercase();
    if runs_blender(&command) {
        Step::Blender
    } else if only_reads(&command) {
        Step::Reading
    } else {
        Step::Command
    }
}

/// Of a command in lower case: a word that names Blender, followed by one of its arguments or preceded by the `&` that
/// runs it in PowerShell. A name alone is listed, printed or written into a script.
fn runs_blender(command: &str) -> bool {
    let holds = command.contains("blender.exe") || command.contains("blender_exe");
    let words: Vec<&str> = command
        .split(|c: char| c.is_whitespace() || ";|()".contains(c))
        .map(|word| word.trim_matches(['"', '\'', '`', '\\']))
        .filter(|word| !word.is_empty())
        .collect();
    words.iter().enumerate().any(|(at, word)| {
        let next = words.get(at + 1).copied().unwrap_or_default();
        let name = word.rsplit(['/', '\\']).next().unwrap_or_default();
        let names_it = matches!(name, "blender" | "blender.exe")
            || matches!(
                *word,
                "$env:blender_exe"
                    | "${env:blender_exe}"
                    | "$blender_exe"
                    | "${blender_exe}"
                    | "%blender_exe%"
            );
        if names_it {
            next.starts_with("--")
                || matches!(next, "-b" | "-p" | "-t" | "-noaudio" | "-argumentlist")
                || next.starts_with('@')
                || next.ends_with(".blend")
                || at > 0 && words[at - 1].ends_with('&')
        } else {
            // A variable that was set to it before.
            holds
                && word.starts_with('$')
                && matches!(next, "-b" | "--background" | "--factory-startup")
        }
    })
}

/// Of a command in lower case: one that starts by printing a file and writes none. Codex reads files in no other way.
fn only_reads(command: &str) -> bool {
    let first = without_shell(command)
        .split_whitespace()
        .find(|word| !word.starts_with('-') && *word != "/c")
        .unwrap_or_default();
    ["get-content", "cat", "type"].contains(&first.trim_start_matches(['"', '\'']))
        && !["<<", ">", "set-content", "add-content", "out-file"]
            .iter()
            .any(|writes| command.contains(writes))
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::io::Write;

    use serde_json::json;

    use super::Step::{Blender, Command, Looking, Reading, Starting, Thinking, Writing};
    use super::*;

    fn follower(name: &str) -> Follower {
        let dir = std::env::temp_dir().join(format!("bench-live-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Follower {
            dir,
            earlier: Vec::new(),
            offset: 0,
            seen: Seen::default(),
            heard: None,
        }
    }

    fn add(follower: &Follower, text: &str) {
        let file = follower.dir.join(session::LOG);
        let mut file = File::options()
            .create(true)
            .append(true)
            .open(file)
            .unwrap();
        file.write_all(text.as_bytes()).unwrap();
    }

    fn used(id: &str, name: &str, input: Value) -> String {
        let block = json!({"type": "tool_use", "id": id, "name": name, "input": input});
        format!(
            "{}\n",
            json!({"type": "assistant", "message": {"content": [block]}})
        )
    }

    fn answered(id: &str, result: Value) -> String {
        let block = json!({"type": "tool_result", "tool_use_id": id});
        let line =
            json!({"type": "user", "message": {"content": [block]}, "tool_use_result": result});
        format!("{line}\n")
    }

    fn item(kind: &str, item: Value) -> String {
        format!("{}\n", json!({"type": kind, "item": item}))
    }

    fn now_and_steps(follower: &mut Follower) -> (Step, Vec<Step>) {
        let activity = follower.look();
        (activity.now, activity.steps)
    }

    #[test]
    fn a_call_of_claude_code_is_open_until_its_result() {
        let mut f = follower("claude");
        assert_eq!(now_and_steps(&mut f), (Starting, vec![]));
        assert_eq!(f.look().heard, None);
        add(&f, "{\"type\":\"system\",\"subtype\":\"init\"}\n");
        assert_eq!(f.look().now, Starting);
        // A line that is cut between two looks.
        let read = used("a", "Read", json!({"file_path": "refs/front.PNG"}));
        let (head, tail) = read.split_at(read.len() / 2);
        add(&f, head);
        assert_eq!(now_and_steps(&mut f), (Starting, vec![]));
        add(&f, tail);
        assert_eq!(now_and_steps(&mut f), (Looking, vec![]));
        assert!(f.look().heard.is_some());
        add(&f, &answered("a", json!({})));
        assert_eq!(now_and_steps(&mut f), (Thinking, vec![Looking]));
        // Blender counts before what started after it.
        add(
            &f,
            &used("b", "Bash", json!({"command": "blender -b -P a.py"})),
        );
        add(&f, &used("c", "Write", json!({"file_path": "a.py"})));
        assert_eq!(f.look().now, Blender);
        // In the background: the result comes at once, the command ends with the notification.
        add(&f, &answered("b", json!({"backgroundTaskId": "t"})));
        add(&f, &answered("c", json!({})));
        assert_eq!(now_and_steps(&mut f), (Blender, vec![Looking, Writing]));
        let done = json!({"type": "system", "subtype": "task_notification", "tool_use_id": "b"});
        add(&f, &format!("{done}\n"));
        assert_eq!(
            now_and_steps(&mut f),
            (Thinking, vec![Looking, Writing, Blender])
        );
        fs::remove_dir_all(&f.dir).unwrap();
    }

    #[test]
    fn a_command_of_codex_counts_once() {
        let mut f = follower("codex");
        let exec = json!({"id": "1", "type": "tool_call", "tool": "exec"});
        let shell = json!({"id": "2", "type": "command_execution", "command": "ls"});
        add(&f, &item("item.started", exec.clone()));
        assert_eq!(f.look().now, Thinking);
        add(&f, &item("item.started", shell.clone()));
        assert_eq!(f.look().now, Command);
        let wait = json!({"id": "3", "type": "tool_call", "tool": "wait"});
        add(&f, &item("item.completed", exec));
        add(&f, &item("item.started", wait.clone()));
        add(&f, &item("item.completed", wait));
        add(&f, &item("item.completed", shell));
        add(
            &f,
            &item("item.completed", json!({"id": "4", "type": "file_change"})),
        );
        assert_eq!(now_and_steps(&mut f), (Thinking, vec![Command, Writing]));
        fs::remove_dir_all(&f.dir).unwrap();
    }

    #[test]
    fn a_resumed_build_is_counted_once() {
        let mut f = follower("resumed");
        add(&f, &used("a", "Write", json!({})));
        add(&f, &answered("a", json!({})));
        add(&f, &used("b", "Grep", json!({})));
        assert_eq!(now_and_steps(&mut f), (Reading, vec![Writing]));
        session::put_aside(&f.dir).unwrap();
        // The open call of the cut part is over, and the new part has not answered.
        assert_eq!(now_and_steps(&mut f), (Starting, vec![Writing, Reading]));
        add(&f, &used("c", "Edit", json!({})));
        add(&f, &answered("c", json!({})));
        let all = (Thinking, vec![Writing, Reading, Writing]);
        assert_eq!(now_and_steps(&mut f), all);
        assert_eq!(now_and_steps(&mut f), all);
        // A log that got shorter is another one.
        fs::write(f.dir.join(session::LOG), "").unwrap();
        assert_eq!(now_and_steps(&mut f), (Starting, vec![Writing, Reading]));
        fs::remove_dir_all(&f.dir).unwrap();
    }

    #[test]
    fn only_a_command_that_runs_blender_is_blender() {
        for run in [
            r#""/c/Program Files/Blender Foundation/Blender 5.3/blender.exe" -b -P a.py"#,
            r#"(timeout 60 "$BLENDER_EXE" -b --python a.py > a.log 2>&1 & wait)"#,
            "B=\"/c/x/blender.exe\"\n\"$B\" -b -P a.py",
            r#""C:\x\powershell.exe" -Command '$env:A="b"; & $env:BLENDER_EXE -b -P a.py'"#,
            "$b = $env:BLENDER_EXE; & $b --background --python a.py",
            "Start-Process -FilePath $env:BLENDER_EXE -ArgumentList '-b'",
            "blender --version",
        ] {
            assert_eq!(command(run), Blender, "{run}");
        }
        for other in [
            r#"echo "BLENDER_EXE=$BLENDER_EXE"; ls -la"#,
            r#"ls "/c/Program Files/Blender Foundation/""#,
            "cat > a.py <<'E'\nimport bpy\nE\npython a.py",
            "git checkout -b blender",
            r#""C:\x\powershell.exe" -Command 'Get-Command python; $env:BLENDER_EXE'"#,
        ] {
            assert_eq!(command(other), Command, "{other}");
        }
        let read =
            r#""C:\x\powershell.exe" -NoProfile -Command 'Get-Content .agents/blender/SKILL.md'"#;
        assert_eq!(command(read), Reading);
        assert_eq!(command("cat a.py > b.py"), Command);
    }
}
