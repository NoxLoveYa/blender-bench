//! Whose model a model id is, and the models to offer.

use crate::Result;
use crate::store::is_model_id;

/// Whose model it is, and so which program runs it. Told from the model id alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Provider {
    /// `claude-...`: Claude Code, on the owner's Claude allowance.
    Claude,
    /// `gpt-...`: Codex CLI, on the owner's ChatGPT plan.
    OpenAi,
}

impl Provider {
    /// None for an id that is of neither.
    pub fn of(model: &str) -> Option<Self> {
        if !is_model_id(model) {
            None
        } else if model.starts_with("claude-") {
            Some(Self::Claude)
        } else if model.starts_with("gpt-") {
            Some(Self::OpenAi)
        } else {
            None
        }
    }

    /// The program that runs its models.
    pub fn program(self) -> &'static str {
        match self {
            Self::Claude => "Claude Code",
            Self::OpenAi => "Codex",
        }
    }

    /// What a build or a review session of its models spends.
    pub fn account(self) -> &'static str {
        match self {
            Self::Claude => "Claude allowance",
            Self::OpenAi => "ChatGPT plan",
        }
    }
}

/// A model to offer in a picker, for a version or a reviewer. Each takes every one of `EFFORTS`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OfferedModel {
    pub id: &'static str,
    pub title: &'static str,
    pub provider: Provider,
}

const fn offered(id: &'static str, title: &'static str, provider: Provider) -> OfferedModel {
    OfferedModel {
        id,
        title,
        provider,
    }
}

/// The default reviewer is the first. Any other full id of either provider is accepted too.
pub const MODELS: [OfferedModel; 8] = [
    offered("claude-fable-5-2", "Fable 5.2", Provider::Claude),
    offered("claude-opus-5-6", "Opus 5.6", Provider::Claude),
    offered("claude-sonnet-5-6", "Sonnet 5.6", Provider::Claude),
    offered("claude-haiku-5-5", "Haiku 5.5", Provider::Claude),
    offered("gpt-6.3-astra", "GPT-6.3 Astra", Provider::OpenAi),
    offered("gpt-6.2-sol", "GPT-6.2 Sol", Provider::OpenAi),
    offered("gpt-6.1-terra", "GPT-6.1 Terra", Provider::OpenAi),
    offered("gpt-6-luna", "GPT-6 Luna", Provider::OpenAi),
];

/// `Provider::of` with the error for the user.
pub fn provider_of(model: &str) -> Result<Provider> {
    Provider::of(model).ok_or_else(|| {
        format!(
            "\"{model}\" is not a full model id: it starts with claude- (such as claude-opus-5-6) or gpt- (such as \
             gpt-6.3-astra)"
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_model_id_tells_its_provider() {
        for model in MODELS {
            assert_eq!(Provider::of(model.id), Some(model.provider), "{}", model.id);
        }
        assert_eq!(Provider::of("claude-x[1m]"), Some(Provider::Claude));
        for wrong in ["opus", "o3", "astra", "gpt-6 luna", "-gpt-6", ""] {
            let error = provider_of(wrong).unwrap_err();
            assert!(
                error.contains("claude-") && error.contains("gpt-"),
                "{error}"
            );
        }
    }
}
