//! A model per scheduled task or sub-agent, and the team's fallback model
//! (docs/BACKLOG.md 14).
//!
//! - The models a team may choose: AGENT_LLM_MODELS, written by wgd from
//!   wagudesk.toml `[[llm.openrouter.models]]` (the operator's list, the
//!   same as mcp-llm's llm_models): [{name, label, model, providers,
//!   allow_fallbacks, reasoning}]. Unset or empty (a team's own endpoint):
//!   no choice, no fallback, every run on the team's model (LLM_MODEL).
//! - A task's header `model: <name>` or task_start's `model`: one of
//!   them, by its short name; any other is refused (at the write, at the
//!   call). The run goes to the same endpoint with the same key as the
//!   team's model: the team's credit (the key's limit) counts it, as
//!   today; the model's own `providers` (provider.only) go with it, as in
//!   wgd-llm's presets.
//! - AGENT_LLM_FALLBACK (customer.toml `[llm] fallback`, set by the
//!   operator: `wgd team <id> set --llm-fallback <name>`): one of the
//!   list, tried once when a model turn fails before any output with a
//!   passing error (the provider's server, the network, too many requests).
//!   Never on a credit refusal (402), a refused key, a refused content or
//!   a bad request. Only the model's turn is asked again: no tool call is
//!   in it (tools run in their own step after the answer), so no write is
//!   replayed. The thread says so (a note the model does not see).

use oi_kit_provider_types::{
    base::{MessageStream, Provider},
    conversation::message::Message,
    errors::ProviderError,
    model::ModelConfig,
};
use rmcp::model::Tool;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, LazyLock};

/// One model a team may choose (wagudesk.toml [[llm.openrouter.models]]).
#[derive(Clone, Debug, Deserialize)]
pub struct Choice {
    pub name: String,
    #[serde(default)]
    pub label: String,
    /// The provider's model id (OpenRouter: "mistralai/mistral-large-4-0").
    pub model: String,
    #[serde(default)]
    pub providers: Vec<String>,
    #[serde(default)]
    pub allow_fallbacks: bool,
    #[serde(default)]
    pub reasoning: bool,
}

impl Choice {
    pub fn label(&self) -> &str {
        if self.label.trim().is_empty() { &self.name } else { &self.label }
    }

    /// Its request: the model id, its providers and reasoning (as wgd-llm's
    /// preset for it).
    pub fn config(&self) -> ModelConfig {
        let mut params: HashMap<String, Value> = HashMap::new();
        if !self.providers.is_empty() {
            params.insert("provider".into(), json!({ "only": self.providers, "allow_fallbacks": self.allow_fallbacks }));
        }
        if self.reasoning {
            params.insert("reasoning".into(), json!({ "enabled": true }));
        }
        let c = ModelConfig::new(&self.model);
        if params.is_empty() { c } else { c.with_merged_request_params(params) }
    }
}

#[derive(Debug, Default)]
pub struct Models {
    pub list: Vec<Choice>,
    /// The fallback's name (one of `list`).
    pub fallback: Option<String>,
}

impl Models {
    pub fn parse(list: &str, fallback: &str) -> Models {
        let list: Vec<Choice> = match list.trim() {
            "" => vec![],
            s => serde_json::from_str(s).unwrap_or_else(|e| {
                tracing::warn!("AGENT_LLM_MODELS: {e} (no model choice)");
                vec![]
            }),
        };
        let fallback = Some(fallback.trim().to_string()).filter(|f| !f.is_empty());
        let fallback = match fallback {
            Some(f) if list.iter().any(|c| c.name == f) => Some(f),
            Some(f) => {
                tracing::warn!("AGENT_LLM_FALLBACK: {f:?} is not one of the team's models (no fallback)");
                None
            }
            None => None,
        };
        Models { list, fallback }
    }

    pub fn find(&self, name: &str) -> Option<&Choice> {
        let n = name.trim();
        self.list.iter().find(|c| c.name.eq_ignore_ascii_case(n))
    }

    /// The names a task or a sub-agent may take, for a message.
    pub fn names(&self) -> String {
        self.list.iter().map(|c| c.name.as_str()).collect::<Vec<_>>().join(", ")
    }

    /// `name`, if the team may choose it: its short name as listed.
    pub fn check(&self, name: &str) -> Result<String, String> {
        if self.list.is_empty() {
            return Err("model: this team has no choice of model (its own model only): leave it out".into());
        }
        self.find(name).map(|c| c.name.clone()).ok_or_else(|| format!("model: {:?} is not one of the team's models ({})", name.trim(), self.names()))
    }

    /// What people see for a model id the provider gave back (its label
    /// when it is one of the list, else the id).
    pub fn label_of(&self, id: &str) -> String {
        self.list.iter().find(|c| c.model == id || id.starts_with(&format!("{}-", c.model))).map_or_else(|| id.to_string(), |c| c.label().to_string())
    }

    /// The fallback, as a choice.
    pub fn fallback(&self) -> Option<&Choice> {
        self.fallback.as_deref().and_then(|f| self.find(f))
    }

    /// A line for the assistant's instructions (memory.rs): the names it
    /// may give a task or a sub-agent; empty without a choice.
    pub fn prompt_line(&self) -> String {
        if self.list.is_empty() {
            return String::new();
        }
        let names: Vec<String> = self.list.iter().map(|c| format!("{} ({})", c.name, c.label())).collect();
        format!(
            "\n\nModèles au choix pour une tâche planifiée (`model: <nom>` dans son en-tête) ou un sous-agent (task_start, `model`) : {}. Sans rien, c'est le modèle de l'équipe ; n'en choisis un autre que si la personne le demande ou si la tâche le justifie (plus simple : moins cher ; plus difficile : plus capable), et dis-le. Chaque passage compte sur le crédit de l'équipe.",
            names.join(", ")
        )
    }
}

static MODELS: LazyLock<Models> = LazyLock::new(|| Models::parse(&std::env::var("AGENT_LLM_MODELS").unwrap_or_default(), &std::env::var("AGENT_LLM_FALLBACK").unwrap_or_default()));

/// The team's models (read once: wgd recreates the agent when they change).
pub fn get() -> &'static Models {
    &MODELS
}

/// A passing failure, worth one try on the fallback: the provider's server
/// (5xx), the network, too many requests. Never credit (402), a key, a
/// refusal, a bad request, a context too long.
pub fn passing(e: &ProviderError) -> bool {
    matches!(e, ProviderError::ServerError(_) | ProviderError::NetworkError(_) | ProviderError::RateLimitExceeded { .. })
}

fn why_fr(e: &ProviderError) -> &'static str {
    match e {
        ProviderError::RateLimitExceeded { .. } => "trop de demandes en ce moment",
        ProviderError::NetworkError(_) => "réseau",
        _ => "service indisponible",
    }
}

/// Says in the thread that the fallback answered (the run's own, run.rs).
pub type Notice = Arc<dyn Fn(String) -> futures::future::BoxFuture<'static, ()> + Send + Sync>;

/// A run's provider: the team's (same endpoint, same key), with its
/// fallback for a passing failure before any output.
pub struct Routed {
    pub inner: Arc<dyn Provider>,
    /// What the thread calls the model asked for (« le modèle de l'équipe »).
    pub primary: String,
    pub fallback: Option<Choice>,
    pub notice: Notice,
}

impl Routed {
    async fn to_fallback(&self, asked: &ModelConfig, e: &ProviderError, system: &str, messages: &[Message], tools: &[Tool]) -> Option<Result<MessageStream, ProviderError>> {
        let fb = self.fallback.as_ref()?;
        if !passing(e) || fb.model == asked.model_name {
            return None;
        }
        tracing::warn!(model = asked.model_name, fallback = fb.model, "model turn failed ({e}): fallback");
        (self.notice)(format!("{} ne répond pas ({}) : cette réponse vient du modèle de secours de l'équipe, {}.", self.primary, why_fr(e), fb.label())).await;
        Some(self.inner.stream(&fb.config(), system, messages, tools).await)
    }
}

#[async_trait::async_trait]
impl Provider for Routed {
    fn get_name(&self) -> &str {
        self.inner.get_name()
    }

    fn provider_session_id(&self) -> Option<String> {
        self.inner.provider_session_id()
    }

    async fn resume(&self, session_id: &str) -> Result<(), ProviderError> {
        self.inner.resume(session_id).await
    }

    async fn stream(&self, model_config: &ModelConfig, system: &str, messages: &[Message], tools: &[Tool]) -> Result<MessageStream, ProviderError> {
        use futures::StreamExt;
        match self.inner.stream(model_config, system, messages, tools).await {
            Ok(mut s) => {
                // An error as the first thing the stream gives: nothing was
                // shown yet, the fallback may answer instead.
                let first = s.next().await;
                if let Some(Err(e)) = &first {
                    if let Some(r) = self.to_fallback(model_config, e, system, messages, tools).await {
                        return r;
                    }
                }
                Ok(Box::pin(futures::stream::iter(first).chain(s)))
            }
            Err(e) => match self.to_fallback(model_config, &e, system, messages, tools).await {
                Some(r) => r,
                None => Err(e),
            },
        }
    }

    async fn get_context_limit(&self, model: &str, override_limit: Option<usize>) -> usize {
        self.inner.get_context_limit(model, override_limit).await
    }

    fn retry_config(&self) -> oi_kit_provider_types::retry::RetryConfig {
        self.inner.retry_config()
    }

    async fn fetch_model_info(&self, model_name: &str) -> Result<oi_kit_provider_types::base::ModelInfo, ProviderError> {
        self.inner.fetch_model_info(model_name).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST: &str = r#"[{"name":"deepseek","label":"DeepSeek V4.1 Flash","model":"deepseek/deepseek-v4.1-flash-1017","providers":["inceptron/fp4"],"reasoning":true},{"name":"mistral","label":"Mistral Large 4","model":"mistralai/mistral-large-4-0"}]"#;

    #[test]
    fn choices() {
        let m = Models::parse(LIST, "mistral");
        assert_eq!(m.check("Mistral").unwrap(), "mistral");
        assert!(m.check("gpt-9").unwrap_err().contains("deepseek, mistral"));
        assert_eq!(m.fallback().unwrap().model, "mistralai/mistral-large-4-0");
        let c = m.find("deepseek").unwrap().config();
        let p = c.request_params.unwrap();
        assert_eq!(p["provider"], json!({ "only": ["inceptron/fp4"], "allow_fallbacks": false }));
        assert_eq!(p["reasoning"], json!({ "enabled": true }));
        assert!(m.find("mistral").unwrap().config().request_params.is_none());
        assert_eq!(m.label_of("deepseek/deepseek-v4.1-flash-1017"), "DeepSeek V4.1 Flash");
        assert_eq!(m.label_of("other/x"), "other/x");
        assert!(m.prompt_line().contains("mistral (Mistral Large 4)"));
        // A fallback that is not in the list: none.
        assert!(Models::parse(LIST, "gpt").fallback.is_none());
        // No list: no choice, no fallback, nothing said to the model.
        let none = Models::parse("", "mistral");
        assert!(none.check("mistral").is_err() && none.fallback.is_none() && none.prompt_line().is_empty());
    }

    #[test]
    fn only_passing_failures() {
        assert!(passing(&ProviderError::ServerError("503".into())));
        assert!(passing(&ProviderError::NetworkError("reset".into())));
        assert!(passing(&ProviderError::RateLimitExceeded { details: "x".into(), retry_delay: None }));
        assert!(!passing(&ProviderError::CreditsExhausted { details: "402".into(), top_up_url: None }));
        assert!(!passing(&ProviderError::Authentication("401".into())));
        assert!(!passing(&ProviderError::RequestFailed("400".into())));
        assert!(!passing(&ProviderError::ContextLengthExceeded("x".into())));
        assert!(!passing(&ProviderError::Refusal { details: "x".into(), category: None }));
    }
}
