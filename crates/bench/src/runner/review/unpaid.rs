//! Whether a session that halted spent nothing, from its log: such a one does not count among those of its review.

use serde_json::Value;

use crate::Provider;

/// True only when the log shows that the program gave up before a model did anything, as after a usage limit or a
/// sign-in or network error at the first request. In doubt false.
pub fn unpaid(provider: Provider, log: &str) -> bool {
    let lines: std::result::Result<Vec<Value>, _> = log
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(serde_json::from_str)
        .collect();
    let Ok(lines) = lines else {
        return false;
    };
    match provider {
        Provider::Claude => claude(&lines),
        Provider::OpenAi => codex(&lines),
    }
}

fn zero(of: &Value, names: &[&str]) -> bool {
    names
        .iter()
        .all(|name| of[name].as_f64().is_none_or(|n| n == 0.0))
}

/// Its `result` says an error that cost nothing, and only Claude Code itself (`<synthetic>`) wrote a message.
fn claude(lines: &[Value]) -> bool {
    let mut gave_up = false;
    for line in lines {
        let nothing = match line["type"].as_str().unwrap_or_default() {
            "system" => line["subtype"] != "thinking_tokens",
            "rate_limit_event" => true,
            "assistant" => line["message"]["model"] == "<synthetic>",
            "result" => {
                gave_up = line["is_error"] == true;
                zero(line, &["total_cost_usd"])
                    && zero(
                        &line["usage"],
                        &[
                            "input_tokens",
                            "output_tokens",
                            "cache_read_input_tokens",
                            "cache_creation_input_tokens",
                        ],
                    )
                    && line["modelUsage"].as_object().is_none_or(|models| {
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
                    })
            }
            _ => false,
        };
        if !nothing {
            return false;
        }
    }
    gave_up
}

/// The turn failed with no item but errors. A stream that broke had reached the model, unless the request itself
/// could not be sent.
fn codex(lines: &[Value]) -> bool {
    let broke = |message: &Value| {
        let message = message.as_str().unwrap_or_default();
        message.contains("stream disconnected") && !message.contains("error sending request")
    };
    let mut gave_up = false;
    for line in lines {
        let nothing = match line["type"].as_str().unwrap_or_default() {
            "thread.started" | "turn.started" => true,
            "error" => !broke(&line["message"]),
            "turn.failed" => {
                gave_up = true;
                !broke(&line["error"]["message"])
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_session_that_surely_did_nothing_is_unpaid() {
        let init = r#"{"type":"system","subtype":"init"}"#;
        let limit = r#"{"type":"assistant","message":{"model":"<synthetic>","content":[]},"error":"rate_limit"}"#;
        let result = r#"{"type":"result","is_error":true,"total_cost_usd":0,"usage":{"input_tokens":0,"output_tokens":0},"modelUsage":{},"result":"You've hit your limit"}"#;
        let answered = r#"{"type":"assistant","message":{"model":"claude-a","content":[]}}"#;
        let claude = |lines: &[&str]| unpaid(Provider::Claude, &lines.join("\n"));
        assert!(claude(&[init, limit, result]));
        // The model worked before the limit.
        assert!(!claude(&[init, answered, limit, result]));
        let charged = result.replace(r#""output_tokens":0"#, r#""output_tokens":7"#);
        assert!(!claude(&[init, &charged]));
        let priced = result.replace(
            r#""modelUsage":{}"#,
            r#""modelUsage":{"m":{"costUSD":0.1}}"#,
        );
        assert!(!claude(&[init, &priced]));
        // Cut off, or a line half written: what it did is not known.
        assert!(!claude(&[init]));
        assert!(!claude(&[init, "{\"ty", result]));
        assert!(!claude(&[]));

        let started = r#"{"type":"thread.started","thread_id":"t"}
{"type":"turn.started"}"#;
        let codex = |lines: &[&str]| unpaid(Provider::OpenAi, &lines.join("\n"));
        let failed = |message: &str| {
            serde_json::json!({ "type": "turn.failed", "error": { "message": message } })
                .to_string()
        };
        let limit = failed("You've hit your usage limit.");
        assert!(codex(&[started, &limit]));
        let offline = failed("stream disconnected before completion: error sending request");
        assert!(codex(&[started, &offline]));
        let dropped = failed("stream disconnected before completion: idle timeout");
        assert!(!codex(&[started, &dropped]));
        let thought = r#"{"type":"item.completed","item":{"type":"reasoning"}}"#;
        assert!(!codex(&[started, thought, &limit]));
        assert!(!codex(&[started]));
    }
}
