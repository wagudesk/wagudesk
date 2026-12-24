//! The customers' LLM. Either one shared key (wagudesk.toml [llm]
//! api_key_gopass) or OpenRouter ([llm.openrouter]): one key per customer,
//! made with the management key, with a monthly spending limit
//! (monthly_usd, customer.toml [llm] monthly_usd overrides it), kept in
//! gopass <prefix>/<id>/openrouter/{key,hash}. The model is an OpenRouter
//! preset (@preset/<slug>): it pins the provider and turns reasoning on,
//! which the agent's OpenAI-compatible requests do not carry themselves.

use crate::util::{secret_get, secret_put};
use crate::Ctx;
use anyhow::{anyhow, bail, Context, Result};
use serde::Deserialize;
use serde_json::{json, Value};

const API: &str = "https://openrouter.ai/api/v1";

fn default_provider() -> String {
    "openai_compatible".into()
}

#[derive(Deserialize)]
pub struct LlmCfg {
    /// The provider's kind (openai_compatible, openrouter): the agent speaks
    /// OpenAI-compatible chat/completions to base_url either way.
    #[serde(default = "default_provider")]
    pub provider: String,
    #[serde(default)]
    pub base_url: String,
    pub model: String,
    /// One key for every customer (not with [llm.openrouter]); default
    /// <prefix>/llm/api-key (config::fill_defaults).
    #[serde(default)]
    pub api_key_gopass: Option<String>,
    #[serde(default)]
    pub openrouter: Option<OpenRouterCfg>,
}

#[derive(Deserialize)]
pub struct OpenRouterCfg {
    /// Default (empty): <prefix>/openrouter/management-key (config::fill_defaults).
    #[serde(default)]
    pub management_key_gopass: String,
    /// Monthly spending limit of each customer's key (USD, reset monthly).
    pub monthly_usd: f64,
    #[serde(default)]
    pub preset: Option<PresetCfg>,
    /// The models a team may choose (mcp-llm, through wgd-llm); the first
    /// is the default. Empty: no wgd-llm, every team on [llm] model.
    #[serde(default)]
    pub models: Vec<ModelCfg>,
    /// At most this much extra credit (USD) per request from a chat.
    #[serde(default = "default_max_credit")]
    pub max_credit_usd: f64,
    /// What a team may buy with Stripe (wgd-llm).
    #[serde(default)]
    pub packs: Vec<PackCfg>,
    /// Stripe's secret key (first line) and the event destination's signing
    /// secret (made by `wgd stripe-setup`).
    /// Defaults (empty): <prefix>/stripe, <prefix>/stripe-webhook.
    #[serde(default)]
    pub stripe_key_gopass: String,
    #[serde(default)]
    pub stripe_webhook_gopass: String,
}
fn default_max_credit() -> f64 {
    50.0
}

/// wagudesk.toml [[llm.openrouter.packs]]: credit (USD) for a price (CHF).
#[derive(Deserialize, serde::Serialize, Clone)]
pub struct PackCfg {
    pub name: String,
    pub credit_usd: f64,
    pub price_chf: f64,
}

/// wagudesk.toml [[llm.openrouter.models]] (wgd-llm's presets).
#[derive(Deserialize, serde::Serialize, Clone)]
pub struct ModelCfg {
    pub name: String,
    pub label: String,
    pub model: String,
    #[serde(default)]
    pub providers: Vec<String>,
    #[serde(default)]
    pub allow_fallbacks: bool,
    #[serde(default)]
    pub reasoning: bool,
    #[serde(default)]
    pub note: String,
}

#[derive(Deserialize)]
pub struct PresetCfg {
    pub slug: String,
    pub model: String,
    /// provider.only (e.g. "inceptron/fp4"); no fallbacks unless allow_fallbacks.
    #[serde(default)]
    pub providers: Vec<String>,
    #[serde(default)]
    pub allow_fallbacks: bool,
    #[serde(default)]
    pub reasoning: bool,
}

/// customer.toml [llm].
#[derive(Deserialize, Default)]
pub struct CustomerLlm {
    #[serde(default)]
    pub monthly_usd: Option<f64>,
    /// The team's fallback model, a short name of [[llm.openrouter.models]]
    /// (`wgd team <id> set --llm-fallback`; agent/src/models.rs).
    #[serde(default)]
    pub fallback: Option<String>,
    /// The team may use its own AI providers (set by a superadmin, « BYOK
    /// autorisé »; docs/developers/llm-providers.md). Off by default.
    #[serde(default)]
    pub byok: bool,
    /// [[llm.providers]]: the team's registered providers (team_llm.rs).
    #[serde(default)]
    pub providers: Vec<crate::team_llm::TeamProvider>,
    /// [llm.usage]: which provider and model for each usage; absent:
    /// wagudesk's credit.
    #[serde(default)]
    pub usage: Option<crate::team_llm::Usage>,
}

/// AGENT_LLM_MODELS and AGENT_LLM_FALLBACK for wgd-agent (agent/src/
/// models.rs): the models a scheduled task or a sub-agent may take, and
/// the team's fallback; empty for a team's own endpoint (its one model).
fn models_env(models: &[ModelCfg], own_endpoint: bool, fallback: Option<&str>) -> Vec<(&'static str, String)> {
    if own_endpoint || models.is_empty() {
        return vec![("AGENT_LLM_MODELS", String::new()), ("AGENT_LLM_FALLBACK", String::new())];
    }
    let list: Vec<Value> = models.iter().map(|m| json!({ "name": m.name, "label": m.label, "model": m.model, "providers": m.providers, "allow_fallbacks": m.allow_fallbacks, "reasoning": m.reasoning })).collect();
    let fallback = fallback.filter(|f| models.iter().any(|m| m.name == *f)).unwrap_or_default();
    vec![("AGENT_LLM_MODELS", Value::Array(list).to_string()), ("AGENT_LLM_FALLBACK", fallback.to_string())]
}

/// OpenRouter's API (WGD_OPENROUTER_API: a stand-in, for tests).
fn api() -> String {
    std::env::var("WGD_OPENROUTER_API").ok().filter(|u| !u.is_empty()).unwrap_or_else(|| API.to_string())
}

/// A team's own OpenAI-compatible endpoint: the API key on the first line,
/// then `url: https://…/v1/` and `model: <name>` (gopass's layout); plain
/// http only to a private address (a local model: endpoint_check.rs).
/// `vision: yes|no` is written by the check (`wgd byok set-endpoint`):
/// whether the model reads images (none: kept before the check existed).
pub struct Endpoint {
    pub key: String,
    pub url: String,
    pub model: String,
    pub vision: Option<bool>,
}

impl Endpoint {
    pub fn parse(text: &str) -> Result<Endpoint> {
        let mut lines = text.lines();
        let key = lines.next().unwrap_or("").trim().to_string();
        let (mut url, mut model, mut vision) = (String::new(), String::new(), None);
        for l in lines {
            if let Some((k, v)) = l.split_once(':') {
                match k.trim() {
                    "url" => url = v.trim().to_string(),
                    "model" => model = v.trim().to_string(),
                    "vision" => vision = Some(v.trim() == "yes"),
                    _ => {}
                }
            }
        }
        if key.len() < 8 || key.contains(char::is_whitespace) || key.contains(':') {
            bail!("the first line must be the API key");
        }
        let plain_ok = url.strip_prefix("http://").is_some_and(crate::endpoint_check::private_host);
        if !(url.starts_with("https://") || plain_ok) || url.contains(char::is_whitespace) {
            bail!("url: https://… (plain http only to a private address)");
        }
        if model.is_empty() || model.contains(char::is_whitespace) {
            bail!("model: <name>");
        }
        Ok(Endpoint { key, url: url.trim_end_matches('/').to_string(), model, vision })
    }
    /// Where the requests go, for people: the host (and port), no path.
    pub fn host(&self) -> String {
        crate::endpoint_check::host_of(&self.url)
    }
}

/// A team's own OpenRouter key (BYOK): OpenRouter must know it (GET /key).
/// Its label, limit and usage, for the history.
pub fn check_byok(key: &str) -> Result<Value> {
    if !key.starts_with("sk-or-") || key.len() < 20 || key.contains(char::is_whitespace) {
        bail!("not an OpenRouter key (sk-or-…)");
    }
    match call(key, "GET", "/key", None) {
        Ok(v) if v.get("data").is_some() => Ok(v["data"].clone()),
        Ok(_) => bail!("OpenRouter did not recognise the key"),
        Err(e) if e.to_string().contains(": 401") => bail!("OpenRouter refused the key (401)"),
        Err(e) => Err(e),
    }
}

fn call(mk: &str, method: &str, path: &str, body: Option<Value>) -> Result<Value> {
    let r = ureq::request(method, &format!("{}{path}", api()))
        .set("Authorization", &format!("Bearer {mk}"))
        .set("User-Agent", "wagudesk-wgd");
    let res = match body {
        Some(b) => r.send_json(b),
        None => r.call(),
    };
    match res {
        Ok(resp) => Ok(resp.into_json().unwrap_or(Value::Null)),
        Err(ureq::Error::Status(code, resp)) => {
            let v: Value = resp.into_json().unwrap_or(Value::Null);
            let msg = v.pointer("/error/message").and_then(Value::as_str).unwrap_or("");
            bail!("OpenRouter {method} {path}: {code} {msg}")
        }
        Err(e) => Err(e.into()),
    }
}

impl Ctx {
    fn openrouter(&self) -> Option<&OpenRouterCfg> {
        self.cfg.llm.openrouter.as_ref()
    }
    fn monthly_usd(&self, id: &str, or: &OpenRouterCfg) -> f64 {
        self.customer_file(id).ok().and_then(|cf| cf.llm.monthly_usd).unwrap_or(or.monthly_usd)
    }
    /// The agent's LLM slot (customer.env / compose): from wagudesk.toml, not
    /// from the customer's portable env, so a change reaches every customer.
    /// On the server with wgd-llm: the team's own preset (its chosen
    /// model); image reading (mcp-site) stays on [llm] model.
    /// A BYOK team (its own OpenRouter key): wagudesk's presets are not
    /// its account's, so the plain model (the first one a team may choose,
    /// else [llm.openrouter.preset] model).
    /// With the models a task or a sub-agent may take and the team's
    /// fallback (models_env; none for its own endpoint).
    /// With the team's own providers (team_llm.rs): their slot and the
    /// contract's variables (AGENT_LLM_PROVIDERS, AGENT_LLM_USAGE,
    /// VISION_PROVIDER, LLM_KEYS_ENV), empty otherwise.
    pub fn llm_env(&self, id: &str, remote: bool) -> Vec<(&'static str, String)> {
        let own = self.llm_endpoint(id).is_some() || self.team_llm_on(id).is_some();
        let models = self.openrouter().filter(|_| self.cfg.llm.provider == "openrouter").map(|o| o.models.as_slice()).unwrap_or_default();
        let fallback = self.customer_file(id).ok().and_then(|cf| cf.llm.fallback);
        let mut env = self.llm_slot(id, remote);
        env.extend(models_env(models, own, fallback.as_deref()));
        env.extend(self.team_llm_vars(id, remote));
        env
    }
    fn llm_slot(&self, id: &str, remote: bool) -> Vec<(&'static str, String)> {
        let l = &self.cfg.llm;
        // The team's own providers in use win over the older paths.
        if let Some((slot, _)) = self.team_llm_slot(id) {
            return slot;
        }
        // The team's own endpoint: its URL and model, images included unless
        // the check found it blind ("none": mcp-site's image_read says so;
        // empty would fall back to LLM_MODEL in compose). LLM_OWN: the agent
        // counts no cost and the chat names the endpoint's host. Every branch
        // sets the same keys (push_llm replaces the lines it sets).
        if let Some(e) = self.llm_endpoint(id) {
            let vision = if e.vision == Some(false) { "none".to_string() } else { e.model.clone() };
            return vec![("LLM_BASE_URL", e.url), ("LLM_MODEL", e.model), ("VISION_MODEL", vision), ("LLM_OWN", "1".into())];
        }
        if self.byok_key(id).is_some() {
            let or = self.openrouter();
            let plain = or
                .and_then(|o| o.models.first().map(|m| m.model.clone()).or_else(|| o.preset.as_ref().map(|p| p.model.clone())))
                .unwrap_or_else(|| l.model.clone());
            return vec![("LLM_BASE_URL", l.base_url.clone()), ("LLM_MODEL", plain.clone()), ("VISION_MODEL", plain), ("LLM_OWN", String::new())];
        }
        let model = if remote && self.llm_central() { format!("@preset/{PRESET_PREFIX}{id}") } else { l.model.clone() };
        vec![("LLM_BASE_URL", l.base_url.clone()), ("LLM_MODEL", model), ("VISION_MODEL", l.model.clone()), ("LLM_OWN", String::new())]
    }
    /// The team's own OpenAI-compatible endpoint (`wgd byok <id>
    /// set-endpoint`, vault <id>/llm/endpoint): its key, URL and model in
    /// place of OpenRouter's; wgd-llm leaves it alone, as a BYOK team.
    pub fn llm_endpoint(&self, id: &str) -> Option<Endpoint> {
        Endpoint::parse(&crate::util::secret_get_full(&self.secret(id, "llm/endpoint")).ok()?).ok()
    }
    /// The team pays its AI itself: its OpenRouter key, its own endpoint,
    /// or its own providers in use (team_llm.rs).
    pub fn own_llm(&self, id: &str) -> bool {
        self.byok_key(id).is_some() || self.llm_endpoint(id).is_some() || self.team_llm_on(id).is_some()
    }
    /// The team's own OpenRouter key (BYOK, gopass <id>/openrouter/byok).
    pub fn byok_key(&self, id: &str) -> Option<String> {
        self.openrouter()?;
        secret_get(&self.secret(id, "openrouter/byok")).ok().filter(|k| !k.is_empty())
    }
    /// The customer's LLM key: its own (BYOK), else with OpenRouter one made
    /// by wagudesk on first use.
    pub fn llm_key(&self, id: &str) -> Result<String> {
        // The chat provider's, with the team's own providers in use.
        if let Some((_, key)) = self.team_llm_slot(id) {
            return Ok(key);
        }
        if let Some(e) = self.llm_endpoint(id) {
            return Ok(e.key);
        }
        let Some(or) = self.openrouter() else {
            let p = self.cfg.llm.api_key_gopass.as_deref().ok_or_else(|| anyhow!("wagudesk.toml [llm]: no api_key_gopass nor [llm.openrouter]"))?;
            return secret_get(p);
        };
        if let Some(k) = self.byok_key(id) {
            return Ok(k);
        }
        if let Ok(k) = secret_get(&self.secret(id, "openrouter/key")) {
            if !k.is_empty() {
                return Ok(k);
            }
        }
        let mk = secret_get(&or.management_key_gopass)?;
        let limit = self.monthly_usd(id, or);
        let v = call(&mk, "POST", "/keys", Some(json!({ "name": format!("wagudesk {id}"), "limit": limit, "limit_reset": "monthly" })))?;
        let key = v.get("key").and_then(Value::as_str).context("OpenRouter: no key in the answer")?;
        let hash = v.pointer("/data/hash").and_then(Value::as_str).context("OpenRouter: no hash in the answer")?;
        secret_put(&self.secret(id, "openrouter/key"), key)?;
        secret_put(&self.secret(id, "openrouter/hash"), hash)?;
        println!("OpenRouter key \"wagudesk {id}\" created: {limit} USD a month (gopass {})", self.secret(id, "openrouter/key"));
        Ok(key.to_string())
    }
}

/// `wgd llm <id>`: make the key if needed, apply the limit, show the usage.
pub fn llm(ctx: &Ctx, id: &str) -> Result<()> {
    let Some(or) = ctx.openrouter() else {
        println!("shared key ({}), model {}", ctx.cfg.llm.api_key_gopass.as_deref().unwrap_or("?"), ctx.cfg.llm.model);
        return Ok(());
    };
    ctx.llm_key(id)?;
    let mk = secret_get(&or.management_key_gopass)?;
    let hash = secret_get(&ctx.secret(id, "openrouter/hash"))?;
    // With wgd-llm the limit is its own (monthly + extra credit left).
    if !ctx.llm_central() {
        let limit = ctx.monthly_usd(id, or);
        call(&mk, "PATCH", &format!("/keys/{hash}"), Some(json!({ "limit": limit, "limit_reset": "monthly" })))?;
    }
    let v = call(&mk, "GET", &format!("/keys/{hash}"), None)?;
    let d = v.get("data").unwrap_or(&Value::Null);
    let f = |k: &str| d.get(k).and_then(Value::as_f64).unwrap_or(0.0);
    println!(
        "{id}: key \"{}\", limit {} USD/{} (left {:.4}), used this month {:.4} USD, total {:.4} USD{}",
        d.get("name").and_then(Value::as_str).unwrap_or("?"),
        f("limit"),
        d.get("limit_reset").and_then(Value::as_str).unwrap_or("never"),
        f("limit_remaining"),
        f("usage_monthly"),
        f("usage"),
        if d.get("disabled").and_then(Value::as_bool) == Some(true) { " (DISABLED)" } else { "" },
    );
    if ctx.llm_central() {
        println!("model @preset/{PRESET_PREFIX}{id} on the server (wgd-llm: the team's choice; limit = monthly + extra credit)");
    } else {
        println!("model {} via {}", ctx.cfg.llm.model, ctx.cfg.llm.provider);
    }
    Ok(())
}

/// `wgd llm-preset`: create or update the OpenRouter preset (new version).
pub fn llm_preset(ctx: &Ctx) -> Result<()> {
    let or = ctx.openrouter().context("wagudesk.toml: no [llm.openrouter]")?;
    let p = or.preset.as_ref().context("wagudesk.toml: no [llm.openrouter.preset]")?;
    let mk = secret_get(&or.management_key_gopass)?;
    let mut body = json!({ "model": p.model });
    if !p.providers.is_empty() {
        body["provider"] = json!({ "only": p.providers, "allow_fallbacks": p.allow_fallbacks });
    }
    if p.reasoning {
        body["reasoning"] = json!({ "enabled": true });
    }
    call(&mk, "POST", &format!("/presets/{}/chat/completions", p.slug), Some(body.clone()))?;
    println!("preset @preset/{} = {body}", p.slug);
    if ctx.cfg.llm.model != format!("@preset/{}", p.slug) {
        println!("note: [llm] model is {:?}, not this preset", ctx.cfg.llm.model);
    }
    Ok(())
}

// ---------- wgd-llm (the central service) and mcp-llm (each stack) ----------

/// The teams' presets: @preset/<PRESET_PREFIX><id> (wgd-llm sets them).
pub const PRESET_PREFIX: &str = "wagudesk-team-";
/// wgd-llm on each customer's network: <net>.251 (wgd-auth is .250).
const LLM_HOST: &str = "251";
pub const LLM_CONTAINER: &str = "wagudesk-auth-llm-1";
/// wgd-llm on its own network (stack/auth/compose.yml): the edge's upstream.
pub const LLM_IP: &str = "172.30.250.11";

impl Ctx {
    /// wgd-llm runs (on the server) when wagudesk.toml lists models.
    pub fn llm_central(&self) -> bool {
        self.openrouter().is_some_and(|o| !o.models.is_empty())
    }
    fn llm_net(&self, id: &str) -> Result<String> {
        let gw = crate::read_env_var(&self.env_file(id), "GATEWAY_IP")?;
        Ok(gw.rsplit_once('.').map(|(n, _)| n.to_string()).context("GATEWAY_IP")?)
    }
    /// The team's key for wgd-llm (gopass <id>/llm-service-key, made once).
    fn llm_service_key(&self, id: &str) -> Result<String> {
        let path = self.secret(id, "llm-service-key");
        match secret_get(&path) {
            Ok(k) if k.len() >= 32 => Ok(k),
            _ => {
                let k = crate::util::random_hex(32);
                secret_put(&path, &k)?;
                Ok(k)
            }
        }
    }
    /// mcp-llm: LLM_MCP_IP (.18), WGD_LLM_URL (wgd-llm on this network, on
    /// the server); the secret apart: WGD_LLM_KEY (empty without wgd-llm).
    pub fn llm_mcp_env(&self, id: &str, remote: bool) -> Result<(Vec<(&'static str, String)>, String)> {
        let net = self.llm_net(id)?;
        let on = remote && self.llm_central();
        let url = if on { format!("http://{net}.{LLM_HOST}:8000") } else { String::new() };
        let key = if on { self.llm_service_key(id)? } else { String::new() };
        Ok((vec![("LLM_MCP_IP", format!("{net}.18")), ("WGD_LLM_URL", url)], key))
    }
}

/// wgd-llm's config: every deployed team (and `also`, being deployed).
pub fn central_config(ctx: &Ctx, also: Option<&str>) -> Result<String> {
    use sha2::{Digest, Sha256};
    let or = ctx.openrouter().context("wagudesk.toml: no [llm.openrouter]")?;
    let mut ids: Vec<String> = std::fs::read_dir(ctx.customers())?
        .filter_map(|e| e.ok())
        .filter(|e| e.path().join("deployed").exists())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    if let Some(a) = also {
        if !ids.iter().any(|i| i == a) {
            ids.push(a.to_string());
        }
    }
    ids.sort();
    let mut customers = serde_json::Map::new();
    for id in &ids {
        // BYOK: wgd-llm leaves the team's key alone (no limit, no credit).
        let byok = ctx.own_llm(id);
        let hash = if byok {
            String::new()
        } else {
            ctx.llm_key(id)?;
            secret_get(&ctx.secret(id, "openrouter/hash"))?
        };
        let key = ctx.llm_service_key(id)?;
        let name = ctx.customer_file(id).map(|cf| cf.customer.name.clone()).unwrap_or_else(|_| id.clone());
        customers.insert(
            id.clone(),
            json!({
                "name": name,
                "chat_url": ctx.chat_url(id),
                "key_sha256": hex::encode(Sha256::digest(key.as_bytes())),
                "net": ctx.llm_net(id)?,
                "hash": hash,
                "byok": byok,
                "monthly_usd": ctx.monthly_usd(id, or),
            }),
        );
    }
    Ok(serde_json::to_string_pretty(&json!({
        "customers": customers,
        "models": or.models,
        "max_credit_usd": or.max_credit_usd,
        "packs": or.packs,
        // Free extra credit: wagudesk's superadmins only.
        "superadmins": ctx.cfg.auth.superadmins.iter().map(|e| e.trim().to_lowercase()).collect::<Vec<_>>(),
    }))?)
}

/// wgd-llm's env file (0600): the management key.
pub fn central_env(ctx: &Ctx) -> Result<String> {
    let or = ctx.openrouter().context("wagudesk.toml: no [llm.openrouter]")?;
    let mut env = format!("OPENROUTER_MANAGEMENT_KEY={}\nPRESET_PREFIX={PRESET_PREFIX}\n", secret_get(&or.management_key_gopass)?);
    // wgd-auth's superadmin page (from wgd-auth's address only).
    env.push_str(&format!("LLM_ADMIN_KEY={}\nLLM_ADMIN_FROM={}\n", admin_key(ctx)?, crate::auth::AUTH_IP));
    // Payments: without both secrets, wgd-llm sells nothing (says so).
    match (secret_get(&or.stripe_key_gopass), secret_get(&or.stripe_webhook_gopass)) {
        (Ok(k), Ok(w)) if !k.is_empty() && !w.is_empty() => env.push_str(&format!("STRIPE_SECRET_KEY={k}\nSTRIPE_WEBHOOK_SECRET={w}\n")),
        (Ok(_), Err(_)) => println!("  stripe: no signing secret yet (`wgd stripe-setup`): no payments"),
        _ => println!("  stripe: no key in gopass {}: no payments", or.stripe_key_gopass),
    }
    Ok(env)
}

/// The config on the server; then, for a team being deployed, wait until
/// wgd-llm has set its preset (the agent's model) — at most a minute.
pub fn central_push(ctx: &Ctx, wait_for: Option<&str>) -> Result<()> {
    crate::remote::put_private(ctx, "auth/llm/config.json", &central_config(ctx, wait_for)?)?;
    // A BYOK team has no preset (its model is plain, Ctx::llm_env).
    if let Some(id) = wait_for.filter(|id| !ctx.own_llm(id)) {
        crate::util::run(crate::remote::ssh(
            ctx,
            &format!(
                "for i in $(seq 30); do docker exec {LLM_CONTAINER} cat /var/lib/wgd-llm/state.json 2>/dev/null \
                   | tr -d ' \\n' | grep -q '\"{id}\":{{[^}}]*\"preset_applied\":\"{{' && exit 0; sleep 2; done; \
                 echo 'wgd-llm: no preset for {id} after 60 s (docker logs {LLM_CONTAINER})' >&2; exit 1"
            ),
        ))?;
    }
    Ok(())
}

/// wgd-llm joined to the customer's network at <net>.251 (once).
pub fn central_connect(ctx: &Ctx, id: &str) -> Result<()> {
    let ip = format!("{}.{LLM_HOST}", ctx.llm_net(id)?);
    crate::util::run(crate::remote::ssh(
        ctx,
        &format!(
            "docker inspect -f '{{{{json .NetworkSettings.Networks}}}}' {LLM_CONTAINER} | grep -q '\"wagudesk-{id}_default\"' \
             || docker network connect --ip {ip} wagudesk-{id}_default {LLM_CONTAINER}"
        ),
    ))
    .with_context(|| format!("wgd-llm on {id}'s network"))
}

fn stripe_call(key: &str, method: &str, path: &str, query: &[(&str, &str)], body: Option<Value>) -> Result<Value> {
    let mut r = ureq::request(method, &format!("https://api.stripe.com{path}"))
        .set("Authorization", &format!("Bearer {key}"))
        .set("Stripe-Version", STRIPE_VERSION)
        .set("User-Agent", "wagudesk-wgd");
    for (k, v) in query {
        r = r.query(k, v);
    }
    let res = match body {
        Some(b) => r.send_json(b),
        None => r.call(),
    };
    match res {
        Ok(resp) => Ok(resp.into_json().unwrap_or(Value::Null)),
        Err(ureq::Error::Status(code, resp)) => {
            let v: Value = resp.into_json().unwrap_or(Value::Null);
            bail!(
                "Stripe {method} {path}: {code} {} {}",
                v.pointer("/error/code").and_then(Value::as_str).unwrap_or(""),
                v.pointer("/error/message").and_then(Value::as_str).unwrap_or("")
            )
        }
        Err(e) => Err(e.into()),
    }
}

/// As wgd-llm (stack/llm/src/stripe.rs).
const STRIPE_VERSION: &str = "2026-11-18.endive";

/// `wgd stripe-setup`: Stripe's event destination (API v2, thin events:
/// Checkout Sessions paid or expired) to wgd-llm's public endpoint
/// (https://auth.<domain>/stripe/events); its signing secret, shown once by
/// Stripe, into gopass. Then `wgd auth up --remote` gives wgd-llm both.
pub fn stripe_setup(ctx: &Ctx) -> Result<()> {
    let or = ctx.openrouter().context("wagudesk.toml: no [llm.openrouter]")?;
    let key = secret_get(&or.stripe_key_gopass).with_context(|| format!("Stripe's secret key in gopass {}", or.stripe_key_gopass))?;
    let url = format!("{}/stripe/events", ctx.auth_url());
    let list = stripe_call(&key, "GET", "/v2/core/event_destinations", &[("include[0]", "webhook_endpoint.url")], None)?;
    for d in list.get("data").and_then(Value::as_array).cloned().unwrap_or_default() {
        if d.pointer("/webhook_endpoint/url").and_then(Value::as_str) == Some(url.as_str()) {
            let id = d.get("id").and_then(Value::as_str).unwrap_or("?");
            if secret_get(&or.stripe_webhook_gopass).is_ok_and(|s| !s.is_empty()) {
                println!("Stripe event destination {id} -> {url}: already there (signing secret in gopass {})", or.stripe_webhook_gopass);
                return Ok(());
            }
            bail!(
                "Stripe event destination {id} already points to {url}, but its signing secret is not in gopass {} (Stripe shows it only once): delete it in Stripe's dashboard (Developers > Event destinations) and run this again",
                or.stripe_webhook_gopass
            );
        }
    }
    let v = stripe_call(
        &key,
        "POST",
        "/v2/core/event_destinations",
        &[],
        Some(json!({
            "name": "wagudesk wgd-llm",
            "description": "Extra AI credit paid by the teams (Checkout Sessions)",
            "type": "webhook_endpoint",
            "event_payload": "thin",
            "enabled_events": ["v1.checkout.session.completed", "v1.checkout.session.async_payment_succeeded", "v1.checkout.session.expired"],
            "webhook_endpoint": { "url": url },
            "include": ["webhook_endpoint.signing_secret"],
        })),
    )?;
    let secret = v.pointer("/webhook_endpoint/signing_secret").and_then(Value::as_str).context("Stripe: no signing secret in the answer")?;
    secret_put(&or.stripe_webhook_gopass, secret)?;
    println!(
        "Stripe event destination {} -> {url} ({}); signing secret in gopass {}. Next: `wgd auth up --remote`.",
        v.get("id").and_then(Value::as_str).unwrap_or("?"),
        if v.get("livemode").and_then(Value::as_bool) == Some(true) { "live" } else { "sandbox" },
        or.stripe_webhook_gopass
    );
    Ok(())
}

/// wgd-auth <-> wgd-llm (the superadmin page): gopass <prefix>/auth/llm-admin-key, made once.
pub fn admin_key(ctx: &Ctx) -> Result<String> {
    let path = format!("{}/auth/llm-admin-key", ctx.cfg.gopass.prefix);
    match secret_get(&path) {
        Ok(k) if k.len() >= 32 => Ok(k),
        _ => {
            let k = crate::util::random_hex(32);
            secret_put(&path, &k)?;
            Ok(k)
        }
    }
}

#[cfg(test)]
mod endpoint_tests {
    use super::Endpoint;

    #[test]
    fn parse() {
        let e = Endpoint::parse("sk-abcdefgh123\nurl: https://api.example.ai/v1/\nmodel: claude-x-5.2\n").unwrap();
        assert_eq!((e.key.as_str(), e.url.as_str(), e.model.as_str()), ("sk-abcdefgh123", "https://api.example.ai/v1", "claude-x-5.2"));
        assert!(Endpoint::parse("url: https://x/v1\nmodel: m").is_err());
        assert!(Endpoint::parse("sk-abcdefgh123\nurl: http://api.example.ai/v1\nmodel: m").is_err());
        let local = Endpoint::parse("ollama-local\nurl: http://10.0.0.5:11434/v1\nmodel: qwen3:8b\nvision: no\n").unwrap();
        assert_eq!((local.host().as_str(), local.model.as_str(), local.vision), ("10.0.0.5:11434", "qwen3:8b", Some(false)));
        assert_eq!(e.vision, None);
        assert!(Endpoint::parse("sk-abcdefgh123\nurl: https://x/v1").is_err());
    }
}

#[cfg(test)]
mod models_tests {
    use super::{ModelCfg, models_env};

    #[test]
    fn env() {
        let m = |name: &str, model: &str| ModelCfg { name: name.into(), label: name.to_uppercase(), model: model.into(), providers: vec!["p/fp8".into()], allow_fallbacks: false, reasoning: true, note: String::new() };
        let list = [m("deepseek", "deepseek/x"), m("mistral", "mistralai/y")];
        let env = models_env(&list, false, Some("mistral"));
        let v: serde_json::Value = serde_json::from_str(&env[0].1).unwrap();
        assert_eq!((env[0].0, env[1].0, env[1].1.as_str()), ("AGENT_LLM_MODELS", "AGENT_LLM_FALLBACK", "mistral"));
        assert_eq!((v[1]["name"].as_str(), v[1]["model"].as_str(), v[0]["providers"][0].as_str(), v[0]["reasoning"].as_bool()), (Some("mistral"), Some("mistralai/y"), Some("p/fp8"), Some(true)));
        // No note in it (people's text), one line (an env file).
        assert!(v[0].get("note").is_none() && !env[0].1.contains('\n'));
        // A fallback not in the list: none; the team's own endpoint: no choice at all.
        assert_eq!(models_env(&list, false, Some("gpt")).remove(1).1, "");
        assert!(models_env(&list, true, Some("mistral")).iter().all(|(_, v)| v.is_empty()));
        assert!(models_env(&[], false, None).iter().all(|(_, v)| v.is_empty()));
    }
}
