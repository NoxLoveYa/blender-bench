//! What the tokens of an OpenAI model cost at list price. Codex reports tokens, not money.
//!
//! USD per 1M tokens, Standard tier, from <https://developers.openai.com/api/docs/pricing.md>, read 2026-12-24.
//! Writing to the cache costs 1.25 times the input price.
// shortcut: a request above 272,000 input tokens is billed higher (twice the input, 1.5 times the output), but the
// log sums all requests, so long requests are priced too low. Price per request when the log lists them.

use serde_json::Value;

const CACHE_WRITE: f64 = 1.25;

/// Model, input, cached input, output.
const PRICES: [(&str, f64, f64, f64); 4] = [
    ("gpt-6.3-astra", 8.0, 0.40, 40.0),
    ("gpt-6.2-sol", 2.0, 0.10, 10.0),
    ("gpt-6.1-terra", 1.0, 0.05, 5.0),
    ("gpt-6-luna", 0.10, 0.01, 0.50),
];

/// Tokens of a session. The cached and the written ones are part of the input, the reasoning is part of the output.
#[derive(Debug, Default)]
pub struct Usage {
    input: u64,
    cached: u64,
    written: u64,
    output: u64,
}

impl Usage {
    /// Adds the `usage` of one turn.
    pub fn add(&mut self, usage: &Value) {
        let tokens = |name: &str| usage[name].as_u64().unwrap_or(0);
        self.input += tokens("input_tokens");
        self.cached += tokens("cached_input_tokens");
        self.written += tokens("cache_write_input_tokens");
        self.output += tokens("output_tokens");
    }
}

/// 0 for a model that is not in the list: its cost is unknown.
pub fn cost(model: &str, usage: &Usage) -> f64 {
    let Some(&(_, input, cached, output)) = PRICES.iter().find(|p| p.0 == model) else {
        return 0.0;
    };
    let plain = usage.input.saturating_sub(usage.cached + usage.written);
    (plain as f64 * input
        + usage.cached as f64 * cached
        + usage.written as f64 * input * CACHE_WRITE
        + usage.output as f64 * output)
        / 1_000_000.0
}
