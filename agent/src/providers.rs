//! The team's own AI providers (BYOK, docs/developers/llm-providers.md):
//! what wgd-cp gives the agent when a team's admin configured them on the
//! team page, and one provider client per registered provider.
//!
//! - AGENT_LLM_PROVIDERS (customer.env, no key): `[{id, kind, url, region,
//!   api_version}]`, `url` always filled.
//! - AGENT_LLM_USAGE (customer.env): `{chat, images, dictation, tasks,
//!   fallback}`, each `provider:model` (the model may itself hold `:`, as
//!   `local:qwen3:14b`: split at the first one); `tasks` a list.
//! - LLM_KEY_<ID> (llm-keys.env, 0600, the agent's env_file): one key per provider, `<ID>` its id
//!   upper-cased, any character outside A-Z0-9 as `_` (`key_var`). Read
//!   once here; never logged, never in `me`, never in an error the model
//!   or the page reads (`mask`). Empty: no auth header (a local server).
//!
//! Both unset or empty (or `chat` empty): wagudesk's credit, LLM_* as
//! before. Set but unreadable, or `chat` on a provider not registered: the
//! agent does not start (nothing goes to a provider the team did not ask
//! for, nor to wagudesk's credit instead).
//!
//! Kinds and their client (oi-kit-providers):
//! - `anthropic`: Anthropic Messages (`AnthropicProvider`, header
//!   `x-api-key`, `anthropic-version`); `url` with or without `/v1`.
//! - `openrouter`: `OpenRouterProvider` (`url` ending in /api/v1).
//! - `azure`: Azure OpenAI through `OpenAiCompatibleProvider`, header
//!   `api-key`, `url` the resource (https://<name>.openai.azure.com): with
//!   `api_version`, `openai/deployments/<model>/chat/completions?api-version=`
//!   (the usage's model is the deployment's name: one client per model);
//!   without, Azure's v1 API `openai/v1/chat/completions` (model in the body).
//!   Not oi-kit's azure_foundry: it lists the Foundry deployments and picks
//!   Responses or Messages by itself, more than a resource and a key.
//! - `openai`, `mistral`, `infomaniak`, `groq`, `mammouth`, `gemini`
//!   (Google's OpenAI-compatible endpoint), `bedrock` (its OpenAI-compatible
//!   endpoint, the region in the URL), `openai-compatible`: OpenAI chat
//!   completions (`OpenAiCompatibleProvider`, Bearer key), `url` + `chat/completions`.
//! - Any other kind: refused (the provider is not used).
//!
//! Images (`vision`): the chat model is given images itself only when the
//! images usage is the chat usage (same provider and model). Otherwise a
//! chat image is kept as a file and read by mcp-site's image_read, which
//! calls the images usage (VISION_PROVIDER); no images usage: the chat
//! page offers no images (`images_on`).

use anyhow::{Context, Result, bail};
use oi_kit_provider_types::{
    base::{MessageStream, ModelInfo, Provider},
    conversation::message::Message,
    errors::ProviderError,
    model::ModelConfig,
};
use oi_kit_providers::{
    anthropic::{ANTHROPIC_API_VERSION, AnthropicProviderBuilder},
    api_client::{ApiClient, AuthMethod},
    openai_compatible::OpenAiCompatibleProvider,
    openrouter::OpenRouterProvider,
};
use rmcp::model::Tool;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};

/// One registered provider (AGENT_LLM_PROVIDERS), never its key.
#[derive(Clone, Debug, Deserialize)]
pub struct Def {
    pub id: String,
    pub kind: String,
    pub url: String,
    /// Bedrock's region: already in `url` (wgd-cp fills it), kept for the contract.
    #[serde(default)]
    #[allow(dead_code)]
    pub region: Option<String>,
    #[serde(default)]
    pub api_version: Option<String>,
}

/// AGENT_LLM_USAGE.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct Usage {
    #[serde(default)]
    pub chat: String,
    #[serde(default)]
    pub images: String,
    #[serde(default)]
    pub dictation: String,
    #[serde(default)]
    pub tasks: Vec<String>,
    #[serde(default)]
    pub fallback: String,
}

/// The protocol a kind speaks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Protocol {
    OpenAi,
    OpenRouter,
    Anthropic,
    Azure,
}

pub fn protocol(kind: &str) -> Option<Protocol> {
    Some(match kind {
        "openai" | "mistral" | "infomaniak" | "groq" | "mammouth" | "gemini" | "bedrock" | "openai-compatible" => Protocol::OpenAi,
        "openrouter" => Protocol::OpenRouter,
        "anthropic" => Protocol::Anthropic,
        "azure" => Protocol::Azure,
        _ => return None,
    })
}

/// The secrets.env variable holding a provider's key.
pub fn key_var(id: &str) -> String {
    format!("LLM_KEY_{}", id.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_uppercase() } else { '_' }).collect::<String>())
}

/// `provider:model`, split at the first `:`.
pub fn split(choice: &str) -> Option<(&str, &str)> {
    let (p, m) = choice.trim().split_once(':')?;
    let (p, m) = (p.trim(), m.trim());
    (!p.is_empty() && !m.is_empty()).then_some((p, m))
}

/// An HTTP request for a non-streamed OpenAI chat completion (dictation):
/// its URL and its auth header, for the kinds that speak it.
pub struct Endpoint {
    pub url: String,
    pub header: (String, String),
}

pub struct Team {
    pub defs: Vec<Def>,
    pub usage: Usage,
    keys: HashMap<String, String>,
    clients: Mutex<HashMap<String, Arc<dyn Provider>>>,
}

impl Team {
    /// From the variables' values and a key lookup (env in the server).
    /// Ok(None): not set, wagudesk's credit.
    pub fn parse(providers: &str, usage: &str, key: impl Fn(&str) -> Option<String>) -> Result<Option<Team>> {
        if providers.trim().is_empty() || usage.trim().is_empty() {
            return Ok(None);
        }
        let defs: Vec<Def> = serde_json::from_str(providers).context("AGENT_LLM_PROVIDERS: a JSON list of {id, kind, url}")?;
        let usage: Usage = serde_json::from_str(usage).context("AGENT_LLM_USAGE: a JSON object {chat, images, dictation, tasks, fallback}")?;
        if usage.chat.trim().is_empty() {
            return Ok(None);
        }
        let mut seen = std::collections::HashSet::new();
        for d in &defs {
            if d.id.trim().is_empty() || !seen.insert(d.id.clone()) {
                bail!("AGENT_LLM_PROVIDERS: an empty or repeated id {:?}", d.id);
            }
            if url::Url::parse(&d.url).map(|u| !matches!(u.scheme(), "http" | "https")).unwrap_or(true) {
                bail!("AGENT_LLM_PROVIDERS: {}: url is not an http(s) URL", d.id);
            }
        }
        let keys = defs.iter().filter_map(|d| key(&key_var(&d.id)).map(|k| (d.id.clone(), k.trim().to_string()))).filter(|(_, k)| !k.is_empty()).collect();
        let team = Team { defs, usage, keys, clients: Mutex::new(HashMap::new()) };
        let (p, _) = split(&team.usage.chat).with_context(|| format!("AGENT_LLM_USAGE: chat {:?} is not provider:model", team.usage.chat))?;
        let d = team.def(p).with_context(|| format!("AGENT_LLM_USAGE: chat on {p:?}, which is not registered"))?;
        if protocol(&d.kind).is_none() {
            bail!("AGENT_LLM_PROVIDERS: {}: unknown kind {:?}", d.id, d.kind);
        }
        Ok(Some(team))
    }

    pub fn def(&self, id: &str) -> Option<&Def> {
        self.defs.iter().find(|d| d.id == id)
    }

    /// A `provider:model` this team may use (its provider registered, of a
    /// known kind).
    pub fn usable(&self, choice: &str) -> Option<(String, String)> {
        let (p, m) = split(choice)?;
        let d = self.def(p)?;
        protocol(&d.kind)?;
        Some((p.to_string(), m.to_string()))
    }

    /// The chat usage: (provider, model).
    pub fn chat(&self) -> (String, String) {
        self.usable(&self.usage.chat).expect("checked at parse")
    }

    /// Whether the chat model is given images itself (module doc).
    pub fn vision(&self) -> bool {
        !self.usage.images.trim().is_empty() && self.usable(&self.usage.images) == Some(self.chat())
    }

    /// Whether the team has an images usage at all (images read by someone).
    pub fn images(&self) -> bool {
        self.usable(&self.usage.images).is_some()
    }

    fn auth(&self, d: &Def, header: Option<&str>) -> AuthMethod {
        match (self.keys.get(&d.id), header) {
            (None, _) => AuthMethod::NoAuth,
            (Some(k), None) => AuthMethod::BearerToken(k.clone()),
            (Some(k), Some(h)) => AuthMethod::ApiKey { header_name: h.into(), key: k.clone() },
        }
    }

    /// The client for `provider` (for `model`: Azure's deployments are one
    /// client each), built once, its errors masked.
    pub fn client(&self, id: &str, model: &str) -> Result<Arc<dyn Provider>> {
        let d = self.def(id).with_context(|| format!("provider {id:?} is not registered"))?;
        let proto = protocol(&d.kind).with_context(|| format!("provider {id:?}: unknown kind {:?}", d.kind))?;
        let per_model = proto == Protocol::Azure && d.api_version.as_deref().is_some_and(|v| !v.trim().is_empty());
        let cache = if per_model { format!("{id}\0{model}") } else { id.to_string() };
        if let Some(c) = self.clients.lock().unwrap().get(&cache) {
            return Ok(c.clone());
        }
        let base = d.url.trim().trim_end_matches('/').to_string();
        let tls = Some(Default::default());
        let inner: Arc<dyn Provider> = match proto {
            Protocol::OpenAi => Arc::new(OpenAiCompatibleProvider::new(d.kind.clone(), ApiClient::new_with_tls(base, self.auth(d, None), tls)?, String::new())),
            Protocol::OpenRouter => match base.strip_suffix("/api/v1") {
                Some(host) => Arc::new(OpenRouterProvider::new(ApiClient::new_with_tls(host.to_string(), self.auth(d, None), tls)?, None, None)),
                None => Arc::new(OpenAiCompatibleProvider::new(d.kind.clone(), ApiClient::new_with_tls(base, self.auth(d, None), tls)?, String::new())),
            },
            Protocol::Anthropic => {
                let host = base.strip_suffix("/v1").unwrap_or(&base).to_string();
                let client = ApiClient::new_with_tls(host, self.auth(d, Some("x-api-key")), tls)?.with_header("anthropic-version", ANTHROPIC_API_VERSION)?;
                Arc::new(AnthropicProviderBuilder::new(client).name("anthropic").skip_canonical_filtering(true).build())
            }
            Protocol::Azure => {
                let (host, prefix, query) = azure_path(&base, d.api_version.as_deref(), model);
                let mut client = ApiClient::new_with_tls(host, self.auth(d, Some("api-key")), tls)?;
                if let Some(v) = query {
                    client = client.with_query(vec![("api-version".into(), v)]);
                }
                Arc::new(OpenAiCompatibleProvider::new("azure".into(), client, prefix))
            }
        };
        let c: Arc<dyn Provider> = Arc::new(Masked { inner, keys: self.keys.values().cloned().collect() });
        self.clients.lock().unwrap().insert(cache, c.clone());
        Ok(c)
    }

    /// Where a non-streamed OpenAI chat completion goes for this provider
    /// (dictation); None: a kind without it (Anthropic: no audio).
    pub fn endpoint(&self, id: &str, model: &str) -> Option<Endpoint> {
        let d = self.def(id)?;
        let base = d.url.trim().trim_end_matches('/').to_string();
        let key = self.keys.get(&d.id).cloned().unwrap_or_default();
        let bearer = ("Authorization".to_string(), if key.is_empty() { String::new() } else { format!("Bearer {key}") });
        match protocol(&d.kind)? {
            Protocol::OpenAi | Protocol::OpenRouter => Some(Endpoint { url: format!("{base}/chat/completions"), header: bearer }),
            Protocol::Azure => {
                let (host, prefix, query) = azure_path(&base, d.api_version.as_deref(), model);
                let q = query.map(|v| format!("?api-version={v}")).unwrap_or_default();
                Some(Endpoint { url: format!("{}/{prefix}chat/completions{q}", host.trim_end_matches('/')), header: ("api-key".into(), key) })
            }
            Protocol::Anthropic => None,
        }
    }

    /// `me.llm` for the chat page: the chat provider, never a key.
    pub fn me(&self) -> Value {
        let (p, model) = self.chat();
        let d = self.def(&p).expect("checked at parse");
        json!({ "host": host_of(&d.url), "own": true, "team": true, "provider": d.id, "kind": d.kind, "model": model })
    }
}

/// Azure OpenAI: (host, path prefix, api-version) for the resource URL
/// (module doc), the URL may already end with /openai or /openai/v1.
fn azure_path(base: &str, api_version: Option<&str>, model: &str) -> (String, String, Option<String>) {
    let base = base.trim_end_matches('/');
    match api_version.map(str::trim).filter(|v| !v.is_empty()) {
        Some(v) => {
            let root = base.strip_suffix("/openai/v1").or_else(|| base.strip_suffix("/openai")).unwrap_or(base);
            (root.to_string(), format!("openai/deployments/{model}/"), Some(v.to_string()))
        }
        None => {
            let prefix = if base.ends_with("/openai/v1") { "" } else if base.ends_with("/openai") { "v1/" } else { "openai/v1/" };
            (base.to_string(), prefix.to_string(), None)
        }
    }
}

/// host[:port] of a URL.
pub fn host_of(url: &str) -> String {
    url.split_once("://").map_or(url, |(_, h)| h).split('/').next().unwrap_or_default().to_string()
}

pub fn mask_with<'a>(keys: impl Iterator<Item = &'a str>, s: &str) -> String {
    let mut out = s.to_string();
    for k in keys.filter(|k| k.len() >= 4) {
        if out.contains(k) {
            out = out.replace(k, "••••");
        }
    }
    out
}

static TEAM: LazyLock<Option<Team>> = LazyLock::new(|| {
    match Team::parse(&std::env::var("AGENT_LLM_PROVIDERS").unwrap_or_default(), &std::env::var("AGENT_LLM_USAGE").unwrap_or_default(), |k| std::env::var(k).ok()) {
        Ok(t) => t,
        // main checks first (`check`), so this is never reached there.
        Err(e) => {
            tracing::error!("{e:#}");
            None
        }
    }
});

/// The team's providers, when it uses them (read once: wgd-cp recreates
/// the agent when they change).
pub fn team() -> Option<&'static Team> {
    TEAM.as_ref()
}

/// At start: the configuration readable, else the agent does not start.
pub fn check() -> Result<()> {
    Team::parse(&std::env::var("AGENT_LLM_PROVIDERS").unwrap_or_default(), &std::env::var("AGENT_LLM_USAGE").unwrap_or_default(), |k| std::env::var(k).ok()).map(|_| ())
}

/// A provider whose errors never carry a key (a server echoing it back).
struct Masked {
    inner: Arc<dyn Provider>,
    keys: Vec<String>,
}

impl Masked {
    fn err(&self, e: ProviderError) -> ProviderError {
        mask_err(&self.keys, e)
    }
}

/// A provider error with any of `keys` masked in its text.
fn mask_err(keys: &[String], e: ProviderError) -> ProviderError {
    use ProviderError::*;
    let m = |s: String| mask_with(keys.iter().map(String::as_str), &s);
    match e {
        Authentication(s) => Authentication(m(s)),
        ContextLengthExceeded(s) => ContextLengthExceeded(m(s)),
        RateLimitExceeded { details, retry_delay } => RateLimitExceeded { details: m(details), retry_delay },
        ServerError(s) => ServerError(m(s)),
        NetworkError(s) => NetworkError(m(s)),
        RequestFailed(s) => RequestFailed(m(s)),
        InvalidValue(s) => InvalidValue(m(s)),
        ExecutionError(s) => ExecutionError(m(s)),
        UsageError(s) => UsageError(m(s)),
        NotImplemented(s) => NotImplemented(m(s)),
        EndpointNotFound(s) => EndpointNotFound(m(s)),
        CreditsExhausted { details, top_up_url } => CreditsExhausted { details: m(details), top_up_url },
        Refusal { details, category } => Refusal { details: m(details), category },
        e => e,
    }
}

#[async_trait::async_trait]
impl Provider for Masked {
    fn get_name(&self) -> &str {
        self.inner.get_name()
    }

    fn provider_session_id(&self) -> Option<String> {
        self.inner.provider_session_id()
    }

    async fn resume(&self, session_id: &str) -> Result<(), ProviderError> {
        self.inner.resume(session_id).await.map_err(|e| self.err(e))
    }

    async fn stream(&self, model_config: &ModelConfig, system: &str, messages: &[Message], tools: &[Tool]) -> Result<MessageStream, ProviderError> {
        use futures::StreamExt;
        let s = self.inner.stream(model_config, system, messages, tools).await.map_err(|e| self.err(e))?;
        let keys = self.keys.clone();
        Ok(Box::pin(s.map(move |item| item.map_err(|e| mask_err(&keys, e)))))
    }

    async fn get_context_limit(&self, model: &str, override_limit: Option<usize>) -> usize {
        self.inner.get_context_limit(model, override_limit).await
    }

    fn retry_config(&self) -> oi_kit_provider_types::retry::RetryConfig {
        self.inner.retry_config()
    }

    async fn fetch_model_info(&self, model_name: &str) -> Result<ModelInfo, ProviderError> {
        self.inner.fetch_model_info(model_name).await.map_err(|e| self.err(e))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEFS: &str = r#"[{"id":"mistral","kind":"mistral","url":"https://api.mistral.ai/v1"},{"id":"local","kind":"openai-compatible","url":"http://10.8.0.5:11434/v1/"},{"id":"claude","kind":"anthropic","url":"https://api.anthropic.com/v1"},{"id":"az","kind":"azure","url":"https://r.openai.azure.com","api_version":"2024-10-21"},{"id":"odd","kind":"telepathy","url":"https://x.example"}]"#;

    fn keys(k: &str) -> Option<String> {
        match k {
            "LLM_KEY_MISTRAL" => Some("sk-mistral-1234".into()),
            "LLM_KEY_CLAUDE" => Some("sk-ant-5678".into()),
            "LLM_KEY_AZ" => Some("az-key-9999".into()),
            _ => None,
        }
    }

    #[test]
    fn key_names() {
        assert_eq!(key_var("mistral"), "LLM_KEY_MISTRAL");
        assert_eq!(key_var("my-local.1"), "LLM_KEY_MY_LOCAL_1");
        assert_eq!(split("local:qwen3:14b"), Some(("local", "qwen3:14b")));
        assert_eq!(split("nocolon"), None);
        assert_eq!(split(":m"), None);
    }

    #[test]
    fn parse_and_usages() {
        // Not set: wagudesk's credit.
        assert!(Team::parse("", "", keys).unwrap().is_none());
        assert!(Team::parse(DEFS, r#"{"chat":""}"#, keys).unwrap().is_none());
        let t = Team::parse(DEFS, r#"{"chat":"mistral:mistral-large-latest","images":"mistral:mistral-large-latest","tasks":["local:qwen3:14b","odd:x","ghost:y"],"fallback":"local:qwen3:14b"}"#, keys).unwrap().unwrap();
        assert_eq!(t.chat(), ("mistral".into(), "mistral-large-latest".into()));
        assert!(t.vision() && t.images());
        assert_eq!(t.usable("local:qwen3:14b"), Some(("local".into(), "qwen3:14b".into())));
        assert!(t.usable("odd:x").is_none() && t.usable("ghost:y").is_none());
        let me = t.me();
        assert_eq!(me, json!({ "host": "api.mistral.ai", "own": true, "team": true, "provider": "mistral", "kind": "mistral", "model": "mistral-large-latest" }));
        assert!(!me.to_string().contains("sk-mistral"));
        // Images on another model: not the chat model's.
        let t2 = Team::parse(DEFS, r#"{"chat":"mistral:a","images":"mistral:pixtral"}"#, keys).unwrap().unwrap();
        assert!(!t2.vision() && t2.images());
        let t3 = Team::parse(DEFS, r#"{"chat":"mistral:a"}"#, keys).unwrap().unwrap();
        assert!(!t3.vision() && !t3.images());
        // Refused: chat on an unregistered provider, an unknown kind, bad JSON, a repeated id, a non-http URL.
        assert!(Team::parse(DEFS, r#"{"chat":"ghost:a"}"#, keys).is_err());
        assert!(Team::parse(DEFS, r#"{"chat":"odd:a"}"#, keys).is_err());
        assert!(Team::parse("{", r#"{"chat":"mistral:a"}"#, keys).is_err());
        assert!(Team::parse(r#"[{"id":"a","kind":"openai","url":"https://a"},{"id":"a","kind":"openai","url":"https://b"}]"#, r#"{"chat":"a:m"}"#, keys).is_err());
        assert!(Team::parse(r#"[{"id":"a","kind":"openai","url":"file:///etc"}]"#, r#"{"chat":"a:m"}"#, keys).is_err());
    }

    #[test]
    fn clients_and_endpoints() {
        let t = Team::parse(DEFS, r#"{"chat":"mistral:m","dictation":"local:whisper"}"#, keys).unwrap().unwrap();
        // One client per provider (per deployment for Azure with api_version).
        let a = t.client("mistral", "m").unwrap();
        assert!(Arc::ptr_eq(&a, &t.client("mistral", "other").unwrap()));
        assert!(!Arc::ptr_eq(&t.client("az", "d1").unwrap(), &t.client("az", "d2").unwrap()));
        assert!(t.client("claude", "claude-x").is_ok());
        assert!(t.client("odd", "x").is_err() && t.client("ghost", "x").is_err());
        let e = t.endpoint("mistral", "voxtral").unwrap();
        assert_eq!(e.url, "https://api.mistral.ai/v1/chat/completions");
        assert_eq!(e.header, ("Authorization".into(), "Bearer sk-mistral-1234".into()));
        let e = t.endpoint("local", "whisper").unwrap();
        assert_eq!((e.url.as_str(), e.header.1.as_str()), ("http://10.8.0.5:11434/v1/chat/completions", ""));
        let e = t.endpoint("az", "dep").unwrap();
        assert_eq!(e.url, "https://r.openai.azure.com/openai/deployments/dep/chat/completions?api-version=2024-10-21");
        assert_eq!(e.header, ("api-key".into(), "az-key-9999".into()));
        assert!(t.endpoint("claude", "x").is_none());
        assert_eq!(azure_path("https://r.openai.azure.com/openai/v1", None, "m"), ("https://r.openai.azure.com/openai/v1".into(), String::new(), None));
        assert_eq!(azure_path("https://r.openai.azure.com", None, "m").1, "openai/v1/");
        assert_eq!(azure_path("https://r.openai.azure.com/openai", Some("v"), "m"), ("https://r.openai.azure.com".into(), "openai/deployments/m/".into(), Some("v".into())));
    }

    #[test]
    fn masks_keys() {
        let t = Team::parse(DEFS, r#"{"chat":"mistral:m"}"#, keys).unwrap().unwrap();
        assert_eq!(mask_with(t.keys.values().map(String::as_str), "401: invalid key sk-mistral-1234 (or sk-ant-5678)"), "401: invalid key •••• (or ••••)");
        let k = vec!["sk-mistral-1234".to_string()];
        let e = mask_err(&k, ProviderError::Authentication("bad sk-mistral-1234".into()));
        assert!(!e.to_string().contains("sk-mistral") && e.to_string().contains("••••"));
        let e = mask_err(&k, ProviderError::RateLimitExceeded { details: "sk-mistral-1234".into(), retry_delay: None });
        assert!(matches!(&e, ProviderError::RateLimitExceeded { details, .. } if details == "••••"));
    }
}
