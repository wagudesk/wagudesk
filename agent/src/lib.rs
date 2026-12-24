//! wgd-agent: one team's agent server and its chat page (docs/PROJECT.md §4, Agent container).
//! The gateway signs people in and tells us who speaks (X-Wgd-User, with
//! the stack's X-Wgd-Gateway-Key); threads and messages live in the stack's
//! Postgres (schema wgd_agent); each run is an oi-kit state machine whose
//! output streams to the browser over SSE and is saved as it completes.
//!
//! env: AGENT_LISTEN (0.0.0.0:3000), DATABASE_URL, AGENT_GATEWAY_KEY (>= 32
//! chars), AGENT_MEMBERS (JSON file written by wgd: [{login, email, name,
//! role, bearer}]: bearer = their MCP bearer), AGENT_TOOLS (MCP servers and
//! the gate, tools.rs), AGENT_SYSTEM (the persona, AGENT.md from `wgd persona`; optional), AGENT_NAME
//! (the assistant's name, default Wagu), LLM_API_KEY, LLM_MODEL,
//! LLM_BASE_URL (default https://openrouter.ai/api/v1), LLM_PARAMS (JSON
//! object merged into every request, e.g. {"provider": {...}}; optional),
//! LLM_VISION (1: the model sees images; unset: oi-kit guesses),
//! AGENT_LLM_MODELS and AGENT_LLM_FALLBACK (the models a scheduled task
//! or a sub-agent may take, the team's fallback: models.rs),
//! LLM_OWN (1: LLM_BASE_URL is the team's own endpoint, `wgd byok
//! set-endpoint`: the chat names it, no cost is counted; docs/SELF-HOSTING.md),
//! AGENT_LLM_PROVIDERS, AGENT_LLM_USAGE and LLM_KEY_<ID> (the team's own
//! providers, configured on the team page: they replace LLM_* and
//! AGENT_LLM_MODELS/FALLBACK when set; providers.rs),
//! AGENT_ATTACH_DIR (images are saved there for mcp-site's image_read when
//! the model has no vision, and the files users attach, files.rs: the
//! volume it reads chat attachments from; unset: no files in the chat),
//! AGENT_UI_DIR (the chat page, ui/build: served for any other path),
//! AGENT_SKILLS_DIR (wagudesk's common skills, stack/skills in the image:
//! memory.rs), AGENT_MEMORY_CARDS (1: the memory read as cards, a team's
//! opt-in: cards.rs, docs/MEMORY.md §12),
//! AGENT_CONNECTORS (the connectors' catalogue; default the built-in
//! agent/connectors.toml), AGENT_SECRETS_KEY (>= 32 chars: seals their
//! credentials; unset: derived from AGENT_GATEWAY_KEY; connectors.rs),
//! PUBLIC_HOSTS, WISP_DENY (what http_fetch and the code workspace may
//! never reach besides private ranges: fetch.rs, vm/mod.rs),
//! AGENT_API_TOKENS (on: personal API tokens, tokens.rs; off by default),
//! AGENT_GITHUB_TOKEN_FILE and AGENT_GITHUB_API (pull requests on GitHub:
//! github.rs, docs/BACKLOG.md 13; unset: none), AGENT_RELEASE_REPO (the
//! repository released from the chat by a superadmin when AGENT_DEVELOP is
//! on: release_tool.rs, docs/developers/self-development.md), AGENT_BROWSER_SITES (the
//! interactive browser's allowed sites, browser.rs, docs/BACKLOG.md 12;
//! unset: none; AGENT_BROWSER_IDLE and AGENT_BROWSER_MAX, seconds: tests),
//! AGENT_SKILLS ("catalog" or
//! "import": the catalogue of skills, and the import of a SKILL.md; unset:
//! off) and AGENT_SKILL_CATALOG (the catalogue; default the built-in
//! agent/skills.toml): skill_catalog.rs, docs/BACKLOG.md 15. AGENT_TELEGRAM_TOKEN
//! (the team's bot, docs/BACKLOG.md 07: telegram.rs; unset: no Telegram),
//! AGENT_TELEGRAM_API, AGENT_PUBLIC_URL (the chat page's address, for the
//! links Telegram gets), AGENT_VOICE (on: dictation
//! in the chat page, through the team's LLM key) and AGENT_VOICE_MODEL
//! (voice.rs, docs/BACKLOG.md 20; unset: off). AGENT_MQTT_URL, AGENT_MQTT_TOPICS,
//! AGENT_MQTT_USERNAME, AGENT_MQTT_PASSWORD (the team's broker, read only,
//! docs/BACKLOG.md 23: mqtt.rs; unset: no MQTT), AGENT_MQTT_COOLDOWN_S and
//! AGENT_MQTT_PER_MIN (its limits). `wgd-agent replay <corpus.jsonl>`: trajectories
//! replayed with simulated tools (trajectory.rs, docs/BACKLOG.md 24).

mod api;
mod api_errors;
mod browser;
mod builtin;
mod connectors;
mod dunning;
mod fetch;
mod files;
mod github;
mod guard;
mod journal;
mod run;
mod store;
mod tasks;
mod tokens;
mod tools;
mod memory;
mod memory_api;
mod merge;
mod models;
mod providers;
mod mqtt;
mod notify;
mod procedure;
mod publish_gate;
mod push;
mod release_tool;
mod schedule;
mod search;
mod share;
mod skill_catalog;
mod skill_guard;
mod subtasks;
mod routine;
mod suggest;
mod telegram;
mod trajectory;
mod view;
mod vm;
mod voice;

use anyhow::{Context, Result, bail};
use oi_kit_provider_types::{base::Provider, model::ModelConfig};
use oi_kit_providers::{
    api_client::{ApiClient, AuthMethod},
    openai_compatible::OpenAiCompatibleProvider,
    openrouter::OpenRouterProvider,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

/// A team member, as wgd writes them (the gateway's login is the key).
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Member {
    pub login: String,
    #[serde(default)]
    pub email: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub role: String,
    /// Their bearer for the stack's MCP servers (none: no tools).
    #[serde(default, skip_serializing)]
    pub bearer: String,
}

/// A file re-read when it changes (members, persona).
pub struct Watched<T> {
    path: Option<PathBuf>,
    cache: Mutex<(Option<SystemTime>, Arc<T>)>,
    parse: fn(&str) -> Result<T>,
}

impl<T: Default> Watched<T> {
    fn new(path: Option<PathBuf>, parse: fn(&str) -> Result<T>) -> Self {
        Self { path, cache: Mutex::new((None, Arc::new(T::default()))), parse }
    }

    /// A value that never changes (no file).
    fn fixed(value: T) -> Self {
        Self { path: None, cache: Mutex::new((None, Arc::new(value))), parse: |_| anyhow::bail!("fixed") }
    }

    pub fn get(&self) -> Arc<T> {
        let Some(path) = &self.path else { return self.cache.lock().unwrap().1.clone() };
        let mtime = std::fs::metadata(path).and_then(|m| m.modified()).ok();
        let mut c = self.cache.lock().unwrap();
        if mtime.is_some() && mtime != c.0 {
            match std::fs::read_to_string(path).map_err(anyhow::Error::from).and_then(|s| (self.parse)(&s)) {
                Ok(v) => *c = (mtime, Arc::new(v)),
                Err(e) => tracing::warn!("{}: {e:#} (keeping the previous version)", path.display()),
            }
        }
        c.1.clone()
    }
}

pub struct App {
    pub db: store::Db,
    pub gateway_key: String,
    pub members: Watched<Vec<Member>>,
    pub persona: Watched<String>,
    pub tools: Watched<tools::ToolsFile>,
    pub extensions: Arc<tools::Manager>,
    /// Where images go for mcp-site's image_read (a model without vision).
    pub attach_dir: Option<PathBuf>,
    /// The chat page's files (ui/build), served for every other path.
    pub ui_dir: Option<PathBuf>,
    /// The code workspace (module `code`), when on.
    pub vm: Option<Arc<vm::Workspace>>,
    /// The built-in tools' MCP endpoint (builtin.rs), for its client.
    pub builtin_url: String,
    /// http_fetch's client, under the egress policy (fetch.rs).
    pub fetcher: fetch::Fetcher,
    /// The team's and the members' memory (mcp-git), when it is reachable.
    pub memory: Option<Arc<memory::Memory>>,
    pub name: String,
    /// The team's id (wgd: <id>), for the tab title.
    pub team: String,
    /// wgd-auth's public URL (AGENT_AUTH_URL), and wagudesk's superadmins
    /// (AGENT_SUPERADMINS, emails): the chat's links to the team page and
    /// the superadmin page.
    pub auth_url: String,
    pub superadmins: Vec<String>,
    pub provider: Arc<dyn Provider>,
    pub model: ModelConfig,
    /// Where the requests to the model go (host[:port] of LLM_BASE_URL),
    /// and whether it is the team's own endpoint (LLM_OWN=1, `wgd byok
    /// set-endpoint`): the chat says so, and no cost is counted.
    pub llm_host: String,
    pub llm_own: bool,
    /// Per thread: its live run (events, partial message, cancellation).
    pub live: Mutex<HashMap<uuid::Uuid, Arc<run::Live>>>,
    /// Runs as tasks: rows, limits, the members' event stream (tasks.rs).
    pub tasks: tasks::Tasks,
    /// This server's own tool calls in flight, with their thread (tools.rs).
    pub calls: Arc<tools::Calls>,
    /// The catalogue's connectors and which are on (connectors.rs).
    pub connectors: connectors::Connectors,
    /// Pull requests on GitHub (github.rs), when the server has an access.
    pub github: Option<Arc<github::Github>>,
    /// The interactive browser (browser.rs), when the team has the module.
    pub browser: Option<Arc<browser::Browser>>,
    /// The team's Telegram bot (telegram.rs), when the module is on.
    pub telegram: Option<Arc<telegram::Telegram>>,
}

impl App {
    pub fn live(&self, thread: uuid::Uuid) -> Arc<run::Live> {
        self.live.lock().unwrap().entry(thread).or_insert_with(|| Arc::new(run::Live::new())).clone()
    }
}

fn env(k: &str) -> Result<String> {
    std::env::var(k).with_context(|| format!("{k} not set"))
}

/// OpenRouter's host from LLM_BASE_URL (its provider adds /api/v1/…);
/// None: another OpenAI-compatible endpoint (a team's own, `wgd byok
/// set-endpoint`), used as given (+ chat/completions).
fn openrouter_host(base: &str) -> Option<String> {
    base.trim_end_matches('/').strip_suffix("/api/v1").map(str::to_string)
}

/// The model from LLM_* (the server, and `wgd-agent replay`: trajectory.rs).
pub(crate) fn llm_from_env() -> Result<(Arc<dyn Provider>, ModelConfig)> {
    let (_, provider, model) = llm()?;
    Ok((provider, model))
}

/// LLM_BASE_URL, LLM_API_KEY, LLM_MODEL, LLM_PARAMS, LLM_VISION.
fn llm() -> Result<(String, Arc<dyn Provider>, ModelConfig)> {
    // The team's own providers (providers.rs): its chat usage, LLM_* unused.
    providers::check()?;
    if let Some(t) = providers::team() {
        let (p, m) = t.chat();
        let provider = t.client(&p, &m)?;
        let url = t.def(&p).map(|d| d.url.clone()).unwrap_or_default();
        return Ok((url, provider, ModelConfig::new(m).with_vision_support(t.vision())));
    }
    let params: Option<HashMap<String, serde_json::Value>> = match std::env::var("LLM_PARAMS").ok().filter(|s| !s.trim().is_empty()) {
        Some(s) => Some(serde_json::from_str(&s).context("LLM_PARAMS: a JSON object")?),
        None => None,
    };
    let base = std::env::var("LLM_BASE_URL").ok().filter(|s| !s.trim().is_empty()).unwrap_or_else(|| "https://openrouter.ai/api/v1".into());
    let auth = || -> Result<AuthMethod> { Ok(AuthMethod::BearerToken(env("LLM_API_KEY")?)) };
    let (host, provider): (String, Arc<dyn Provider>) = match openrouter_host(&base) {
        Some(host) => {
            let client = ApiClient::new_with_tls(host.clone(), auth()?, Some(Default::default()))?;
            (host, Arc::new(OpenRouterProvider::new(client, params, None)))
        }
        None => {
            let host = base.trim_end_matches('/').to_string();
            let client = ApiClient::new_with_tls(host.clone(), auth()?, Some(Default::default()))?;
            (host, Arc::new(OpenAiCompatibleProvider::new("openai-compatible".into(), client, String::new())))
        }
    };
    let mut model = ModelConfig::new(env("LLM_MODEL")?);
    // Images to the model: LLM_VISION=1|0 (a preset hides the model, so
    // wgd says); unset, oi-kit guesses from the model's name.
    if let Ok(v) = std::env::var("LLM_VISION") {
        model = model.with_vision_support(matches!(v.trim(), "1" | "true" | "yes"));
    }
    Ok((host, provider, model))
}

#[tokio::main]
pub async fn main() -> Result<()> {
    // oi-kit's http_status logs a refused request's whole answer, which a
    // provider may fill with the key it got (providers.rs masks the error
    // itself, logged by oi_kit_agent::inference): never shown.
    let filter = tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()).add_directive("oi_kit_providers::http_status=off".parse()?);
    tracing_subscriber::fmt().with_env_filter(filter).init();
    // A corpus of trajectories replayed, tools simulated (docs/BACKLOG.md 24).
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("replay") {
        return trajectory::replay_main(&args[2..]).await;
    }
    let gateway_key = env("AGENT_GATEWAY_KEY")?;
    if gateway_key.len() < 32 {
        bail!("AGENT_GATEWAY_KEY: at least 32 characters");
    }
    let (host, provider, model) = llm()?;
    let listen = std::env::var("AGENT_LISTEN").unwrap_or_else(|_| "0.0.0.0:3000".into());
    let workspace = vm::Workspace::from_env(&listen).await;
    let db = store::Db::connect(&env("DATABASE_URL")?).await?;
    let connectors = connectors::Connectors::from_env(&gateway_key, &listen);
    let app = Arc::new(App {
        db,
        gateway_key,
        members: Watched::new(std::env::var("AGENT_MEMBERS").ok().map(PathBuf::from), |s| Ok(serde_json::from_str(s)?)),
        persona: Watched::new(std::env::var("AGENT_SYSTEM").ok().filter(|s| !s.is_empty()).map(PathBuf::from), |s| Ok(s.to_string())),
        tools: Watched::new(std::env::var("AGENT_TOOLS").ok().filter(|s| !s.is_empty()).map(PathBuf::from), |s| Ok(serde_json::from_str(s)?)),
        extensions: tools::manager(),
        attach_dir: std::env::var("AGENT_ATTACH_DIR").ok().filter(|s| !s.is_empty()).map(PathBuf::from),
        ui_dir: std::env::var("AGENT_UI_DIR").ok().filter(|s| !s.is_empty()).map(PathBuf::from).filter(|p| p.join("index.html").is_file()),
        vm: workspace,
        memory: memory::Memory::from_env(&listen),
        builtin_url: format!("http://127.0.0.1:{}/mcp/agent", listen.rsplit_once(':').map_or("3000", |(_, p)| p)),
        fetcher: fetch::Fetcher::from_env().await,
        name: std::env::var("AGENT_NAME").unwrap_or_else(|_| "Wagu".into()),
        team: std::env::var("AGENT_TEAM").unwrap_or_default(),
        auth_url: std::env::var("AGENT_AUTH_URL").unwrap_or_default().trim_end_matches('/').to_string(),
        superadmins: std::env::var("AGENT_SUPERADMINS").unwrap_or_default().split(',').map(|e| e.trim().to_lowercase()).filter(|e| !e.is_empty()).collect(),
        provider,
        model,
        llm_host: host.split_once("://").map_or(host.as_str(), |(_, h)| h).split('/').next().unwrap_or_default().to_string(),
        llm_own: providers::team().is_some() || matches!(std::env::var("LLM_OWN").as_deref().map(str::trim), Ok("1" | "true" | "yes")),
        live: Mutex::new(HashMap::new()),
        tasks: tasks::Tasks::from_env(),
        calls: Arc::default(),
        connectors,
        github: github::Github::from_env(),
        browser: browser::Browser::from_env(&listen),
        telegram: telegram::Telegram::from_env(),
    });
    // The attach volume's older layout, moved before anything is served.
    if let Some(dir) = &app.attach_dir {
        files::migrate_layout(dir);
    }
    // The connectors on: from the database only (no remote reached here).
    connectors::load(&app).await;
    connectors::spawn(app.clone());
    // The sensitive actions a restart cut: result unknown (journal.rs).
    if let Err(e) = journal::recover(&app).await {
        tracing::error!("journal recovery: {e:#}");
    }
    // Runs a restart cut: interrupted, resumed once (tasks.rs).
    if let Err(e) = tasks::recover(&app).await {
        tracing::error!("recovery: {e:#}");
    }
    // Scheduled tasks and the departed members' threads (schedule.rs).
    schedule::spawn(app.clone());
    // The server machine's background commands: their end told (vm/jobs.rs).
    vm::jobs::spawn(app.clone());
    // Shared threads: the members gone lose their invitations (share.rs).
    share::spawn(app.clone());
    // Telegram: long polling, when the module is on (telegram.rs).
    telegram::spawn(app.clone());
    // Personal API tokens: those of members gone, revoked (tokens.rs).
    tokens::spawn(app.clone());
    // MQTT: the team's broker, read only, when the module is on (mqtt.rs).
    mqtt::spawn(app.clone());
    tracing::info!(members = app.members.get().len(), servers = app.tools.get().servers.len(), llm = host, model = app.model.model_name, code = app.vm.is_some(), memory = app.memory.is_some(), "ready");
    let l = tokio::net::TcpListener::bind(&listen).await?;
    tracing::info!("listening on {listen}");
    axum::serve(l, api::router(app)).with_graceful_shutdown(async {
        let _ = tokio::signal::ctrl_c().await;
    }).await?;
    Ok(())
}
