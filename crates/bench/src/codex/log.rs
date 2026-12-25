//! Reads the log of `codex exec --json`: how the session ended, what it cost and what it answered.

use std::fs::File;
use std::io::{self, BufRead, BufReader};
use std::path::Path;

use serde_json::Value;

use super::price::{self, Usage};
use crate::agent::{self, Ending, Part};
use crate::result::{self, Verdict};

/// What an error says when the model itself is why the session ended: its context is full, or it was stopped for what
/// it wrote. Lower case. All else is a halt.
const OF_THE_MODEL: [&str; 7] = [
    "ran out of room",
    "context window",
    "context_length_exceeded",
    "flagged for possible",
    "content was flagged",
    "usage policy",
    "usage policies",
];

/// The API's errors come as JSON in the message.
fn said(message: &Value) -> String {
    let text = message.as_str().unwrap_or_default();
    serde_json::from_str::<Value>(text)
        .ok()
        .and_then(|json| json["error"]["message"].as_str().map(str::to_string))
        .unwrap_or_else(|| text.to_string())
}

fn judge(message: String) -> Verdict {
    let lower = message.to_lowercase();
    if OF_THE_MODEL.iter().any(|sign| lower.contains(sign)) {
        Verdict::Failed(format!(
            "The build ended early: {}",
            result::short(&message)
        ))
    } else if message.trim().is_empty() {
        Verdict::Halt("the turn failed without a reason".into())
    } else {
        // Usage limit, network, sign-in, a model that the plan or this Codex does not have, and what is unknown.
        Verdict::Halt(result::short(&message))
    }
}

fn lines(log: &str) -> impl Iterator<Item = Value> {
    log.lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
}

/// The id of the thread, which Codex says before its first request, also when it resumes one.
pub fn id_said(line: &Value) -> Option<&str> {
    (line["type"] == "thread.started")
        .then(|| line["thread_id"].as_str())
        .flatten()
}

pub fn part(log: &str, stderr: &str) -> Part {
    let (lines, whole) = agent::lines(log);
    // Without a sign-in, `codex exec` ends before it starts a thread and says so on `stderr` alone.
    let signed_out = log.trim().is_empty() && stderr.contains("Not logged in. Run `codex login`");
    let worked = lines
        .iter()
        .any(|line| match line["type"].as_str().unwrap_or_default() {
            "turn.completed" => line["usage"]["output_tokens"].as_u64() > Some(0),
            kind => kind.starts_with("item.") && line["item"]["type"] != "error",
        });
    Part {
        worked,
        unpaid: signed_out || whole && gave_up(&lines),
    }
}

/// How a message of Codex 0.180.0 starts that turns a request down before a model does anything
/// (`protocol/src/error.rs`, `login/src/auth/manager.rs`). Any other may have been paid for.
const REFUSALS: [&str; 8] = [
    "You’ve hit your usage limit",
    "Your workspace is out of credits.",
    "You hit your spend cap set",
    "Quota exceeded. Check your plan and billing details.",
    "To use Codex with your ChatGPT plan, upgrade to Plus",
    "Your access token could not be refreshed",
    "unexpected status 401 Unauthorized",
    // Only a request that could not be sent.
    "Connection failed: ",
];

fn refused(message: &Value) -> bool {
    let text = message.as_str().unwrap_or_default();
    // A new try says in brackets why.
    let text = text
        .strip_prefix("Reconnecting... ")
        .and_then(|rest| rest.split_once(" ("))
        .map_or(text, |(_, why)| why);
    REFUSALS.iter().any(|start| text.starts_with(start))
}

/// The turn failed with no item but errors, and every error is a refusal.
fn gave_up(lines: &[Value]) -> bool {
    let mut gave_up = false;
    for line in lines {
        let nothing = match line["type"].as_str().unwrap_or_default() {
            "thread.started" | "turn.started" => true,
            "error" => refused(&line["message"]),
            "turn.failed" => {
                gave_up = true;
                refused(&line["error"]["message"])
            }
            "item.started" | "item.updated" | "item.completed" => line["item"]["type"] == "error",
            _ => false,
        };
        if !nothing {
            return false;
        }
    }
    gave_up
}

/// The input that came from the cache, and all of it, of the logs of one thread. The `usage` of a turn that resumes
/// one is a total of the whole thread, so the last one holds them all.
pub fn input_tokens(logs: &[String]) -> (u64, u64) {
    let last = logs.iter().rev().find_map(|log| {
        lines(log)
            .filter(|line| line["type"] == "turn.completed")
            .last()
    });
    let tokens = |name: &str| {
        last.as_ref()
            .and_then(|line| line["usage"][name].as_u64())
            .unwrap_or(0)
    };
    (tokens("cached_input_tokens"), tokens("input_tokens"))
}

/// `stderr` explains a log without an end.
pub fn ending(model: &str, log: &str, stderr: &str) -> Ending {
    let mut usage = Usage::default();
    // How the last turn ended.
    let mut end = None;
    let mut error = String::new();
    let mut answer = None;
    let mut turns = 0;
    for line in lines(log) {
        match line["type"].as_str().unwrap_or_default() {
            "item.completed" => {
                let item = &line["item"];
                if item["type"] != "reasoning" {
                    turns += 1;
                }
                if item["type"] == "agent_message" {
                    answer = item["text"].as_str().map(str::to_string);
                }
            }
            "turn.completed" => {
                usage.add(&line["usage"]);
                end = Some(Verdict::Completed);
            }
            "turn.failed" => end = Some(judge(said(&line["error"]["message"]))),
            // Also warnings on the way, such as a new try; only a log without an end needs them.
            "error" => error = said(&line["message"]),
            _ => {}
        }
    }
    let verdict = end.unwrap_or_else(|| {
        if error.is_empty() {
            error = stderr
                .lines()
                .rev()
                .find(|l| !l.trim().is_empty())
                .unwrap_or_default()
                .into();
        }
        Verdict::Halt(format!(
            "Codex ended without a result. {}",
            result::short(&error)
        ))
    });
    Ending {
        verdict,
        model_seconds: 0.0,
        cost_usd: price::cost(model, &usage),
        turns,
        answer,
    }
}

/// What the first line of a rollout, `session_meta`, says: its `id` and `cwd`, among others. Null without one.
pub fn meta(rollout: &Path) -> io::Result<Value> {
    let mut first = String::new();
    BufReader::new(File::open(rollout)?).read_line(&mut first)?;
    let mut line: Value = serde_json::from_str(&first).unwrap_or_default();
    Ok(match line["type"] == "session_meta" {
        true => line["payload"].take(),
        false => Value::Null,
    })
}

/// The folder that a rollout is of.
pub fn folder_of(rollout: &Path) -> io::Result<Option<String>> {
    Ok(meta(rollout)?["cwd"].as_str().map(str::to_string))
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOG: &str = r#"{"type":"thread.started","thread_id":"t"}
{"type":"turn.started"}
{"type":"item.completed","item":{"id":"0","type":"reasoning","text":"hm"}}
{"type":"item.started","item":{"id":"1","type":"command_execution","command":"ls","status":"in_progress"}}
{"type":"item.completed","item":{"id":"1","type":"command_execution","command":"ls","exit_code":0,"status":"completed"}}
{"type":"error","message":"Reconnecting... 1/5"}
{"type":"item.completed","item":{"id":"2","type":"agent_message","text":"```json\n{\"results\":[]}\n```"}}
{"type":"turn.completed","usage":{"input_tokens":1000000,"cached_input_tokens":800000,"output_tokens":100000,"reasoning_output_tokens":60000}}
"#;

    #[test]
    fn a_finished_session_has_its_numbers() {
        let ending = ending("gpt-6.3-astra", LOG, "");
        assert_eq!(ending.verdict, Verdict::Completed);
        // 0.2M input at 8, 0.8M cached at 0.40, 0.1M output (the reasoning is in it) at 40.
        assert!((ending.cost_usd - 5.92).abs() < 1e-9, "{}", ending.cost_usd);
        assert_eq!((ending.turns, ending.model_seconds), (2, 0.0));
        assert_eq!(ending.answer.unwrap(), "```json\n{\"results\":[]}\n```");
        // A resumed thread's usage is a total: the last one counts alone, and a part without one changes nothing.
        let parts = [LOG.replace("800000", "1"), LOG.to_string(), String::new()];
        assert_eq!(input_tokens(&parts), (800_000, 1_000_000));
        // A model with no known price: unknown, not free of charge in the report.
        assert_eq!(super::ending("gpt-9", LOG, "").cost_usd, 0.0);
    }

    fn failed(message: &str) -> Verdict {
        let log = serde_json::json!({ "type": "turn.failed", "error": { "message": message } });
        ending("gpt-6-luna", &log.to_string(), "").verdict
    }

    #[test]
    fn whose_fault_an_end_was() {
        for of_the_model in [
            "Codex ran out of room in the model's context window. Start a new thread.",
            "This content was flagged for possible cybersecurity risk.",
        ] {
            assert!(matches!(failed(of_the_model), Verdict::Failed(_)));
        }
        for other in [
            "You've hit your usage limit. Visit https://chatgpt.com/settings/usage",
            "Quota exceeded. Check your plan and billing details.",
            "stream disconnected before completion",
            "something nobody has seen",
        ] {
            assert_eq!(failed(other), Verdict::Halt(other.into()));
        }
        let api = r#"{"type":"error","status":400,"error":{"message":"The 'gpt-6-luna' model is not supported when using Codex with a ChatGPT account."}}"#;
        assert_eq!(
            failed(api),
            Verdict::Halt(
                "The 'gpt-6-luna' model is not supported when using Codex with a ChatGPT account."
                    .into()
            )
        );
        let cut = r#"{"type":"turn.started"}"#;
        assert_eq!(
            ending("gpt-6-luna", cut, "Error: not signed in\n").verdict,
            Verdict::Halt("Codex ended without a result. Error: not signed in".into())
        );
    }
}
