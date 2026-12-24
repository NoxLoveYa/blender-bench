//! Reads the `result` line of a Claude Code log and says whose fault an end was. `Verdict` is also that of Codex.

use serde::Deserialize;
use serde_json::Value;

/// The last line of `claude -p --output-format stream-json`.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct ResultLine {
    pub is_error: bool,
    pub subtype: String,
    pub terminal_reason: Option<String>,
    pub stop_reason: Option<String>,
    pub result: Option<String>,
    /// The answer of a session with `--json-schema`.
    pub structured_output: Option<Value>,
    pub duration_api_ms: f64,
    pub total_cost_usd: f64,
    pub num_turns: u32,
}

impl ResultLine {
    /// The structured answer; else the text.
    pub fn answer(self) -> Option<String> {
        self.structured_output
            .map(|answer| answer.to_string())
            .or(self.result)
    }
}

/// What a text holds as JSON, with or without a code fence.
pub fn json_in(text: &str) -> Option<Value> {
    // None, not a panic, when the last `}` comes before the first `{`.
    serde_json::from_str(text.get(text.find('{')?..=text.rfind('}')?)?).ok()
}

#[derive(Debug, PartialEq)]
pub enum Verdict {
    /// The agent ended by itself; the files say the rest.
    Completed,
    /// The model's fault.
    Failed(String),
    /// Not the model's fault: the run waits, and no other build starts.
    Halt(String),
}

pub fn last(log: &str) -> Option<ResultLine> {
    log.lines()
        .rev()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find(|line| line["type"] == "result")
        .and_then(|line| serde_json::from_value(line).ok())
}

/// `stderr` explains an end without a result line.
pub fn judge(line: Option<&ResultLine>, stderr: &str) -> Verdict {
    let Some(line) = line else {
        let last = stderr
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .unwrap_or_default();
        return Verdict::Halt(format!(
            "Claude Code ended without a result. {}",
            short(last)
        ));
    };
    if !line.is_error {
        return Verdict::Completed;
    }
    let reason = line.terminal_reason.as_deref().unwrap_or_default();
    let text = line.result.as_deref().unwrap_or_default();
    let of_the_model = matches!(
        reason,
        "max_turns"
            | "prompt_too_long"
            | "blocking_limit"
            | "image_error"
            | "structured_output_retry_exhausted"
    ) || line.subtype == "error_max_turns"
        || line.stop_reason.as_deref() == Some("refusal")
        || text.contains("output token maximum");
    let said = [text, reason, &line.subtype]
        .into_iter()
        .find(|s| !s.is_empty())
        .unwrap_or("error");
    if of_the_model {
        Verdict::Failed(format!("The build ended early: {}", short(said)))
    } else {
        // Usage limit, network, login, API: and what is unknown, so that it does not burn through all runs.
        Verdict::Halt(short(said))
    }
}

pub fn short(text: &str) -> String {
    text.trim().chars().take(300).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn verdict(log: &str) -> Verdict {
        judge(last(log).as_ref(), "")
    }

    #[test]
    fn success_has_its_numbers() {
        let log = r#"{"type":"system","subtype":"init"}
{"type":"result","subtype":"success","is_error":false,"duration_api_ms":1500,"total_cost_usd":0.25,"num_turns":4,"terminal_reason":"completed","api_error_status":null}
"#;
        let line = last(log).unwrap();
        assert_eq!(
            (line.duration_api_ms, line.total_cost_usd, line.num_turns),
            (1500.0, 0.25, 4)
        );
        assert_eq!(judge(Some(&line), ""), Verdict::Completed);
    }

    #[test]
    fn a_usage_limit_or_an_api_error_halts() {
        let limit = r#"{"type":"result","subtype":"success","is_error":true,"api_error_status":429,"terminal_reason":"api_error","result":"You've hit your limit"}"#;
        assert_eq!(
            verdict(limit),
            Verdict::Halt("You've hit your limit".into())
        );
        let unknown = r#"{"type":"result","subtype":"error_during_execution","is_error":true}"#;
        assert_eq!(
            verdict(unknown),
            Verdict::Halt("error_during_execution".into())
        );
        assert!(matches!(verdict("half a li"), Verdict::Halt(_)));
    }

    #[test]
    fn braces_the_wrong_way_round_hold_no_json() {
        assert_eq!(json_in("} abc {"), None);
    }

    #[test]
    fn a_model_error_fails_the_run() {
        let long = r#"{"type":"result","subtype":"success","is_error":true,"api_error_status":400,"terminal_reason":"prompt_too_long","result":"Prompt is too long"}"#;
        assert_eq!(
            verdict(long),
            Verdict::Failed("The build ended early: Prompt is too long".into())
        );
        let turns = r#"{"type":"result","subtype":"error_max_turns","is_error":true}"#;
        assert!(matches!(verdict(turns), Verdict::Failed(_)));
    }
}
