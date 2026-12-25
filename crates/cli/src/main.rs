//! `bbench`: all that the window of blender-bench does, for an agent. One JSON document on stdout; an error is
//! `{"error": "..."}` on stderr with exit code 1. `docs/AGENT-GUIDE.md` says how to use it.

mod args;
mod blind;
mod commands;
mod report;

use std::io::Write;
use std::process::ExitCode;

use bench::Result;
use serde_json::{Value, json};

use args::Args;

const HELP: &str = "bbench: benchmarks of Blender skills and models. Prints JSON.

  cases
  case add <id> --title <text> --minutes <n> --prompt <file>
           [--view name:yaw:pitch[:picture]]... [--ref <file>]...
  models                         title, program, account and efforts; any other full claude- or gpt- id works too
  versions
  version add <id> --title <text> --model <model> --effort low|medium|high|xhigh|max
              --skills none|working-copy|<commit>
  commits [--limit <n>]
  plan  --case <id> --versions <a,b> --builds <1-5> [--parallel <1-4>] [--title <text>]
        [--reviewer <model>[:<effort>]] [--human first|later]
  start --case <id> --versions <a,b> --builds <1-5> [--parallel <1-4>] [--title <text>]
        [--reviewer <model>[:<effort>]] [--human first|later] --by <name>
  list
  show <id>
  wait <id> [--minutes <n>]      exit 0 finished, 3 stands still, 4 time is up, 5 waits for the owner
  stop <id>
  continue <id>                  goes on with what is left; a cut build resumes its session
  again <id> --run <run id>      builds a lost or cut run anew: one more session, only on the owner's word
  leave-out <id> --run <run id>  ends a lost or cut run unpaid: it counts for nothing, for good; on the owner's word
  reviewers
  review <id> [--reviewer <model>[:<effort>]] --by <name>
  ranking <id> [--review <review id>] [--quality <0-100>]
  notes <id>                     the owner's ranking and notes: read them when the owner asks
  compare <id> (--view <name> | --turn <degrees>) [--runs <a,b>] --out <file.png>
  open [<id>] [--screen runs|compare|ranking|rank]
  limit [1-8]                    jobs at once on this PC
  guide                          the full guide

A claude- model runs in Claude Code on the owner's Claude allowance, a gpt- model in Codex CLI on the owner's ChatGPT
plan, as a builder and as a reviewer. Every build and every review spends one of them: run plan first.
";

pub enum Output {
    Json(Value),
    /// With an exit code of its own.
    Exit(Value, u8),
    Text(&'static str),
}

fn run(mut argv: Vec<String>) -> Result<Output> {
    if argv
        .iter()
        .any(|a| a == "--help" || a == "-h" || a == "help")
    {
        return Ok(Output::Text(HELP));
    }
    if argv.is_empty() {
        return Err("no command: `bbench --help` lists them".into());
    }
    let mut command = argv.remove(0);
    if (command == "case" || command == "version") && argv.first().is_some_and(|a| a == "add") {
        argv.remove(0);
        command = format!("{command} add");
    }
    let options: &[&str] = match command.as_str() {
        "case add" => &["title", "minutes", "prompt", "view", "ref"],
        "version add" => &["title", "model", "effort", "skills"],
        "commits" => &["limit"],
        "plan" | "start" => &[
            "case", "versions", "builds", "parallel", "title", "by", "reviewer", "human",
        ],
        "review" => &["reviewer", "by"],
        "ranking" => &["review", "quality"],
        "wait" => &["minutes"],
        "again" | "leave-out" => &["run"],
        "compare" => &["view", "turn", "runs", "out"],
        "open" => &["screen"],
        _ => &[],
    };
    let args = Args::parse(argv, options)?;
    match command.as_str() {
        "cases" => commands::setup::cases(args),
        "case add" => commands::setup::add_case(args),
        "models" => commands::setup::models(args),
        "versions" => commands::setup::versions(args),
        "version add" => commands::setup::add_version(args),
        "commits" => commands::setup::commits(args),
        "plan" => commands::runs::plan(args),
        "start" => commands::runs::start(args),
        "list" => commands::runs::list(args),
        "show" => commands::runs::show(args),
        "wait" => commands::runs::wait(args),
        "stop" => commands::runs::stop(args),
        "continue" => commands::runs::resume(args),
        "again" => commands::runs::again(args),
        "leave-out" => commands::runs::leave_out(args),
        "reviewers" => commands::review::reviewers(args),
        "review" => commands::review::review(args),
        "ranking" => commands::review::ranking(args),
        "notes" => commands::notes::notes(args),
        "compare" => commands::compare::compare(args),
        "open" => commands::open::open(args),
        "limit" => commands::setup::limit(args),
        "guide" => {
            args.none()?;
            Ok(Output::Text(include_str!("../../../docs/AGENT-GUIDE.md")))
        }
        _ => Err(format!(
            "no command \"{command}\": `bbench --help` lists them"
        )),
    }
}

/// Escaped to ASCII, so that a shell with another code page reads it right.
fn text_of(value: &Value) -> String {
    bench::ascii(&serde_json::to_string_pretty(value).unwrap_or_default())
}

fn main() -> ExitCode {
    // `start` and `continue` start this program again as the background process of a benchmark.
    if bench::is_worker() {
        return ExitCode::SUCCESS;
    }
    bench::no_asides();
    let argv = std::env::args_os()
        .skip(1)
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    let (text, code) = match run(argv) {
        Ok(Output::Json(value)) => (text_of(&value) + "\n", 0),
        Ok(Output::Exit(value, code)) => (text_of(&value) + "\n", code),
        Ok(Output::Text(text)) => (text.to_string(), 0),
        Err(error) => {
            eprintln!("{}", text_of(&json!({ "error": error })));
            return ExitCode::FAILURE;
        }
    };
    // A reader that took only the first lines and went is no failure.
    let _ = std::io::stdout().write_all(text.as_bytes());
    ExitCode::from(code)
}
