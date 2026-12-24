//! The team's own AI providers (BYOK, docs/developers/llm-providers.md):
//! allowed per team by a superadmin (customer.toml `[llm] byok = true`),
//! configured by the team's admins on the team page through wgd-cp.
//!
//! - customer.toml (commits by wgd, author = who acted, never a key):
//!   `[[llm.providers]]` (id, kind, url, region, api_version) and
//!   `[llm.usage]` (chat, images, dictation, tasks, fallback: each
//!   `<provider id>:<model>`).
//! - Keys: wgd-cp's vault, `<id>/llm/<provider id>`, write only.
//! - The last checks of each provider and model (state, no secret):
//!   `.data/customers/<id>/llm-checks.json`.
//! - In use when `[llm] byok` and `[llm.usage] chat` are set: then the
//!   stack gets the contract's environment (AGENT_LLM_PROVIDERS,
//!   AGENT_LLM_USAGE, VISION_PROVIDER in customer.env; LLM_KEY_<ID> in
//!   llm-keys.env, the agent's env_file; VISION_API_KEY in secrets.env),
//!   the LLM slot points at the chat provider (LLM_OWN=1) and wgd-llm
//!   leaves the team alone (no credit), as BYOK. Otherwise wagudesk's
//!   credit, as before.
//! - The operator's older paths (`wgd byok <id> set`: an OpenRouter key;
//!   `set-endpoint`: one OpenAI-compatible endpoint) keep working as they
//!   were, below these: the team's providers in use win over them.
//!
//! Each action: `wgd ai <id> …` (a task of wgd-cp for the pages), one line
//! in the team's history.

use crate::endpoint_check::{self, Target};
use crate::providers::{self, Preset, Protocol};
use crate::{remote, secrets, team, Ctx};
use anyhow::{bail, Context, Result};
use serde::Deserialize;
use serde_json::{json, Value};
use std::fs;
use std::io::Read;

/// customer.toml [[llm.providers]].
#[derive(Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(deny_unknown_fields)]
pub struct TeamProvider {
    pub id: String,
    pub kind: String,
    /// The base URL (OpenAI-compatible, Infomaniak, Azure's resource; any
    /// kind may override its preset's).
    #[serde(default)]
    pub url: Option<String>,
    /// Bedrock's region.
    #[serde(default)]
    pub region: Option<String>,
    /// Azure's API version (none: its v1 API).
    #[serde(default)]
    pub api_version: Option<String>,
}

/// customer.toml [llm.usage]: `<provider id>:<model>` each, "" for none.
#[derive(Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(deny_unknown_fields)]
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


impl Usage {
    /// (usage, reference) for every one set.
    pub fn refs(&self) -> Vec<(&'static str, &str)> {
        let mut v = vec![];
        for (u, r) in [("chat", &self.chat), ("images", &self.images), ("dictation", &self.dictation)] {
            if !r.is_empty() {
                v.push((u, r.as_str()));
            }
        }
        v.extend(self.tasks.iter().filter(|r| !r.is_empty()).map(|r| ("tasks", r.as_str())));
        if !self.fallback.is_empty() {
            v.push(("fallback", self.fallback.as_str()));
        }
        v
    }
    pub fn json(&self) -> Value {
        json!({ "chat": self.chat, "images": self.images, "dictation": self.dictation, "tasks": self.tasks, "fallback": self.fallback })
    }
    pub fn describe(&self) -> String {
        self.refs().iter().map(|(u, r)| format!("{u} {r}")).collect::<Vec<_>>().join(", ")
    }
    /// The usages that point at provider `pid`.
    pub fn used_by(&self, pid: &str) -> Vec<&'static str> {
        let mut v: Vec<&'static str> = self.refs().iter().filter(|(_, r)| split_ref(r).is_some_and(|(p, _)| p == pid)).map(|(u, _)| *u).collect();
        v.dedup();
        v
    }
}

/// `<provider id>:<model>`: the provider is before the first colon (a model
/// may have colons: `qwen3:14b`).
pub fn split_ref(r: &str) -> Option<(&str, &str)> {
    let (p, m) = r.split_once(':')?;
    (!p.is_empty() && !m.is_empty()).then_some((p, m))
}

/// A provider's id: lowercase letters, digits and dashes, 1 to 32 (its key's
/// variable is LLM_KEY_<ID>: no two ids give the same name). "endpoint" is
/// the older own endpoint's vault entry.
pub fn valid_id(id: &str) -> Result<()> {
    let ok = !id.is_empty() && id.len() <= 32 && !id.starts_with('-') && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if !ok || id == "endpoint" {
        bail!("ai id: {id:?}: lowercase letters, digits and dashes, 1 to 32 (not \"endpoint\")");
    }
    Ok(())
}

/// https, or plain http to a private address (a model the team runs next
/// to wagudesk or over its VPN, endpoint_check::private_host). No trailing
/// slash.
pub fn valid_url(u: &str) -> Result<String> {
    let u = u.trim();
    let plain_ok = u.strip_prefix("http://").is_some_and(endpoint_check::private_host);
    let https_ok = u.strip_prefix("https://").is_some_and(|r| !r.is_empty() && !r.starts_with('/') && !r.split(['/', '?', '#']).next().unwrap_or("").contains('@'));
    if !(https_ok || plain_ok) || u.contains(char::is_whitespace) || u.len() > 300 || u.contains(['{', '}', '<', '>']) {
        bail!("ai url: {u:?}: https://… (plain http only to a private address)");
    }
    Ok(u.trim_end_matches('/').to_string())
}

impl TeamProvider {
    pub fn preset(&self) -> Result<&'static Preset> {
        providers::preset(&self.kind).with_context(|| format!("ai kind: {:?}: one of {}", self.kind, providers::kinds()))
    }
    fn opt(o: &Option<String>) -> Option<&str> {
        o.as_deref().map(str::trim).filter(|s| !s.is_empty())
    }
    /// Checks every field; the base URL it resolves to.
    pub fn validate(&self) -> Result<String> {
        valid_id(&self.id)?;
        let p = self.preset()?;
        if let Some(r) = Self::opt(&self.region) {
            if !p.needs_region {
                bail!("ai region: only for bedrock");
            }
            let ok = r.len() <= 30 && r.split('-').count() >= 3 && r.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
            if !ok {
                bail!("ai region: {r:?}: an AWS region (e.g. eu-central-1)");
            }
        }
        if let Some(v) = Self::opt(&self.api_version) {
            if !p.api_version {
                bail!("ai version: only for azure");
            }
            if v.len() > 40 || !v.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.') {
                bail!("ai version: {v:?}: e.g. 2024-10-21");
            }
        }
        self.base_url()
    }
    /// The base URL: `url`, else the preset's (Bedrock: with its region).
    pub fn base_url(&self) -> Result<String> {
        let p = self.preset()?;
        if let Some(u) = Self::opt(&self.url) {
            return valid_url(u);
        }
        if p.needs_url || p.base_url.is_empty() {
            bail!("ai url: {} needs its URL ({})", p.label, p.url_hint);
        }
        if p.needs_region {
            let r = Self::opt(&self.region).context("ai region: bedrock needs its region (e.g. eu-central-1)")?;
            return Ok(p.base_url.replace("{region}", r));
        }
        Ok(p.base_url.to_string())
    }
    /// LLM_KEY_<ID>: the id upper-cased, every character outside A-Z0-9 `_`.
    pub fn env_name(&self) -> String {
        key_var(&self.id)
    }
    /// The contract's entry (no key).
    pub fn json(&self) -> Result<Value> {
        Ok(json!({ "id": self.id, "kind": self.kind, "url": self.base_url()?, "region": Self::opt(&self.region), "api_version": Self::opt(&self.api_version) }))
    }
    pub fn protocol(&self) -> Protocol {
        self.preset().map(|p| p.protocol).unwrap_or(Protocol::OpenAi)
    }
}

pub fn key_var(id: &str) -> String {
    format!("LLM_KEY_{}", id.to_ascii_uppercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect::<String>())
}

/// A model's name in a reference: no space, 200 at most.
fn valid_model(m: &str) -> bool {
    !m.is_empty() && m.len() <= 200 && !m.contains(char::is_whitespace) && !m.contains(',') && !m.chars().any(|c| c.is_control())
}

/// The providers and usages of customer.toml [llm], checked: ids unique and
/// valid, kinds known, URLs allowed, every usage on a registered provider,
/// a chat model whenever another usage is set.
pub fn validate(providers: &[TeamProvider], usage: Option<&Usage>) -> Result<()> {
    for (i, p) in providers.iter().enumerate() {
        p.validate()?;
        if providers[..i].iter().any(|q| q.id == p.id) {
            bail!("ai id: {:?} is there twice", p.id);
        }
    }
    let Some(u) = usage else { return Ok(()) };
    if u.tasks.len() > 12 {
        bail!("ai usage: tasks: 12 models at most");
    }
    for (name, r) in u.refs() {
        let (pid, m) = split_ref(r).with_context(|| format!("ai usage: {name}: {r:?} is not <provider>:<model>"))?;
        if !providers.iter().any(|p| p.id == pid) {
            bail!("ai usage: {name}: no provider {pid:?}");
        }
        if !valid_model(m) {
            bail!("ai usage: {name}: invalid model {m:?}");
        }
    }
    if u.chat.is_empty() && !u.refs().is_empty() {
        bail!("ai usage: the chat model is required");
    }
    Ok(())
}

// ---- customer.toml ---------------------------------------------------------

/// A change of the team's AI configuration.
pub enum Edit<'a> {
    /// Add or replace (same id) a provider.
    Provider(&'a TeamProvider),
    Remove(&'a str),
    Usage(&'a Usage),
    /// Back to wagudesk's credit: [llm.usage] removed, providers kept.
    Wagudesk,
}

fn opt_str(t: &mut toml_edit::Table, k: &str, v: &Option<String>) {
    match v.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(s) => t[k] = toml_edit::value(s),
        None => {
            t.remove(k);
        }
    }
}

/// customer.toml with the change (formatting and comments kept), checked
/// as a whole, or why not.
pub fn edit(text: &str, e: &Edit) -> Result<String> {
    let mut doc: toml_edit::DocumentMut = text.parse().context("customer.toml")?;
    let cf: crate::CustomerFile = toml::from_str(text).context("ai config: customer.toml")?;
    if doc.get("llm").is_none() {
        let mut t = toml_edit::Table::new();
        t.set_implicit(true);
        doc["llm"] = toml_edit::Item::Table(t);
    }
    let llm = doc["llm"].as_table_mut().context("ai config: [llm] is not a table")?;
    match e {
        Edit::Provider(p) => {
            p.validate()?;
            if llm.get("providers").is_none() {
                llm["providers"] = toml_edit::Item::ArrayOfTables(toml_edit::ArrayOfTables::new());
            }
            let arr = llm["providers"].as_array_of_tables_mut().context("ai config: providers is not [[llm.providers]]")?;
            let i = arr.iter().position(|t| t.get("id").and_then(|v| v.as_str()) == Some(p.id.as_str()));
            let t = match i {
                Some(i) => arr.get_mut(i).unwrap(),
                None => {
                    if arr.len() >= 12 {
                        bail!("ai id: 12 providers at most");
                    }
                    let mut t = toml_edit::Table::new();
                    t["id"] = toml_edit::value(p.id.as_str());
                    arr.push(t);
                    arr.get_mut(arr.len() - 1).unwrap()
                }
            };
            t["kind"] = toml_edit::value(p.kind.as_str());
            // As checked: no trailing slash.
            let url = TeamProvider::opt(&p.url).map(valid_url).transpose()?;
            opt_str(t, "url", &url);
            opt_str(t, "region", &p.region);
            opt_str(t, "api_version", &p.api_version);
        }
        Edit::Remove(pid) => {
            if !cf.llm.providers.iter().any(|p| p.id == *pid) {
                bail!("ai noprovider: no provider {pid:?}");
            }
            if let Some(u) = &cf.llm.usage {
                let used = u.used_by(pid);
                if !used.is_empty() {
                    bail!("ai inuse: {pid} is used for {}: choose another provider there first", used.join(", "));
                }
            }
            let arr = llm["providers"].as_array_of_tables_mut().context("ai config: providers is not [[llm.providers]]")?;
            arr.retain(|t| t.get("id").and_then(|v| v.as_str()) != Some(*pid));
            if arr.is_empty() {
                llm.remove("providers");
            }
        }
        Edit::Usage(u) => {
            if !cf.llm.byok {
                bail!("ai notallowed: the team's own AI providers are not allowed for this team (a superadmin turns « BYOK autorisé » on)");
            }
            if u.chat.is_empty() {
                bail!("ai usage: the chat model is required");
            }
            let mut t = toml_edit::Table::new();
            t["chat"] = toml_edit::value(u.chat.as_str());
            t["images"] = toml_edit::value(u.images.as_str());
            t["dictation"] = toml_edit::value(u.dictation.as_str());
            let mut a = toml_edit::Array::new();
            for x in &u.tasks {
                a.push(x.as_str());
            }
            t["tasks"] = toml_edit::value(a);
            t["fallback"] = toml_edit::value(u.fallback.as_str());
            llm["usage"] = toml_edit::Item::Table(t);
        }
        Edit::Wagudesk => {
            if llm.remove("usage").is_none() {
                bail!("ai nochange: the team already uses wagudesk's credit");
            }
        }
    }
    let out = doc.to_string();
    let after: crate::CustomerFile = toml::from_str(&out).context("ai config: customer.toml after the change")?;
    validate(&after.llm.providers, after.llm.usage.as_ref())?;
    Ok(out)
}

// ---- the checks' state -----------------------------------------------------

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn checks_path(ctx: &Ctx, id: &str) -> std::path::PathBuf {
    ctx.cdir(id).join("llm-checks.json")
}

/// `{providers: {<pid>: {at, ok, error, models}}, models: {<pid>:<model>: {at, tools, vision, audio, error}}}`.
pub fn checks(ctx: &Ctx, id: &str) -> Value {
    let v: Value = fs::read_to_string(checks_path(ctx, id)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
    if v.is_object() { v } else { json!({ "providers": {}, "models": {} }) }
}

fn save_checks(ctx: &Ctx, id: &str, v: &Value) {
    let _ = fs::write(checks_path(ctx, id), serde_json::to_string_pretty(v).unwrap_or_default());
}

/// A provider changed (key, URL): its models' checks no longer hold.
fn forget(ctx: &Ctx, id: &str, pid: &str) {
    let mut c = checks(ctx, id);
    if let Some(p) = c["providers"].as_object_mut() {
        p.remove(pid);
    }
    if let Some(m) = c["models"].as_object_mut() {
        m.retain(|k, _| split_ref(k).is_none_or(|(p, _)| p != pid));
    }
    save_checks(ctx, id, &c);
}

fn note_provider(ctx: &Ctx, id: &str, pid: &str, r: &Result<Option<usize>>) {
    let mut c = checks(ctx, id);
    let e = match r {
        Ok(n) => json!({ "at": now(), "ok": true, "models": n }),
        Err(e) => json!({ "at": now(), "ok": false, "error": format!("{e:#}") }),
    };
    if !c["providers"].is_object() {
        c["providers"] = json!({});
    }
    c["providers"][pid] = e;
    save_checks(ctx, id, &c);
}

fn note_model(ctx: &Ctx, id: &str, r: &str, field: &str, v: Value, error: Option<String>) {
    let mut c = checks(ctx, id);
    if !c["models"].is_object() {
        c["models"] = json!({});
    }
    let m = &mut c["models"][r];
    if !m.is_object() {
        *m = json!({});
    }
    m["at"] = json!(now());
    m[field] = v;
    if field == "tools" {
        m["error"] = json!(error);
    }
    save_checks(ctx, id, &c);
}

fn known(ctx: &Ctx, id: &str, r: &str, field: &str) -> Option<bool> {
    checks(ctx, id)["models"][r][field].as_bool()
}

// ---- the team's configuration ----------------------------------------------

/// The team's providers and usages when they are in use.
pub struct Active {
    pub providers: Vec<TeamProvider>,
    pub usage: Usage,
}

impl Active {
    pub fn provider(&self, r: &str) -> Option<(&TeamProvider, String)> {
        let (pid, m) = split_ref(r)?;
        self.providers.iter().find(|p| p.id == pid).map(|p| (p, m.to_string()))
    }
}

/// Where the agent's keys file is (customer.env LLM_KEYS_ENV).
pub fn keys_file(ctx: &Ctx, id: &str, remote: bool) -> String {
    if remote { format!("{}/customers/{id}/llm-keys.env", ctx.cfg.deploy.dir) } else { ctx.cdir(id).join("llm-keys.env").display().to_string() }
}

impl Ctx {
    /// The vault's entry of a provider's key.
    pub fn provider_key_path(&self, id: &str, pid: &str) -> String {
        self.secret(id, &format!("llm/{pid}"))
    }
    /// A provider's key ("" without one: a local server).
    pub fn provider_key(&self, id: &str, pid: &str) -> String {
        secrets::get(&self.provider_key_path(id, pid)).unwrap_or_default().trim().to_string()
    }
    /// The team's providers in use (`[llm] byok` and a chat model), checked;
    /// None: wagudesk's credit (or the older own key / endpoint). An invalid
    /// configuration is an error: nothing deployed with it.
    pub fn team_llm(&self, id: &str) -> Result<Option<Active>> {
        if !self.ws(id).join("customer.toml").exists() {
            return Ok(None);
        }
        let cf = self.customer_file(id)?;
        validate(&cf.llm.providers, cf.llm.usage.as_ref()).with_context(|| format!("{id}: customer.toml [llm]"))?;
        match cf.llm.usage {
            Some(u) if cf.llm.byok && !u.chat.is_empty() => Ok(Some(Active { providers: cf.llm.providers, usage: u })),
            _ => Ok(None),
        }
    }
    /// The team's providers in use, an invalid configuration as none (the
    /// deploy checks it first, team_llm).
    pub fn team_llm_on(&self, id: &str) -> Option<Active> {
        self.team_llm(id).ok().flatten()
    }
    /// The contract's customer.env part: AGENT_LLM_PROVIDERS (no key),
    /// AGENT_LLM_USAGE, VISION_PROVIDER, LLM_KEYS_ENV; empty when not in use.
    pub fn team_llm_vars(&self, id: &str, remote: bool) -> Vec<(&'static str, String)> {
        let keys = ("LLM_KEYS_ENV", keys_file(self, id, remote));
        let Some(a) = self.team_llm_on(id) else {
            return vec![("AGENT_LLM_PROVIDERS", String::new()), ("AGENT_LLM_USAGE", String::new()), ("VISION_PROVIDER", String::new()), keys];
        };
        let list: Vec<Value> = a.providers.iter().filter_map(|p| p.json().ok()).collect();
        let vision = a.provider(&a.usage.images).and_then(|(p, m)| {
            let mut v = p.json().ok()?;
            v["model"] = json!(m);
            Some(v.to_string())
        });
        vec![("AGENT_LLM_PROVIDERS", Value::Array(list).to_string()), ("AGENT_LLM_USAGE", a.usage.json().to_string()), ("VISION_PROVIDER", vision.unwrap_or_default()), keys]
    }
    /// llm-keys.env (0600): LLM_KEY_<ID>=… for each provider in use; empty
    /// otherwise.
    pub fn team_llm_keys(&self, id: &str) -> String {
        let Some(a) = self.team_llm_on(id) else { return String::new() };
        a.providers.iter().map(|p| format!("{}={}\n", p.env_name(), self.provider_key(id, &p.id))).collect()
    }
    /// VISION_API_KEY (secrets.env): the images usage's provider key.
    pub fn team_vision_key(&self, id: &str) -> String {
        self.team_llm_on(id).and_then(|a| a.provider(&a.usage.images).map(|(p, _)| self.provider_key(id, &p.id))).unwrap_or_default()
    }
    /// The LLM slot when the team's providers are in use: the chat
    /// provider's URL and model (LLM_OWN=1: no cost counted, the chat names
    /// it), images through the images usage ("none" without).
    pub fn team_llm_slot(&self, id: &str) -> Option<(Vec<(&'static str, String)>, String)> {
        let a = self.team_llm_on(id)?;
        let (p, model) = a.provider(&a.usage.chat)?;
        let url = p.base_url().ok()?;
        let vision = a.provider(&a.usage.images).filter(|(q, _)| q.id == p.id).map(|(_, m)| m).unwrap_or_else(|| "none".into());
        // A local server without a key: compose wants LLM_API_KEY set.
        let key = Some(self.provider_key(id, &p.id)).filter(|k| !k.is_empty()).unwrap_or_else(|| "none".into());
        Some((vec![("LLM_BASE_URL", url), ("LLM_MODEL", model), ("VISION_MODEL", vision), ("LLM_OWN", "1".into())], key))
    }
    /// VOICE_MODEL with the team's providers: the dictation model when it is
    /// on the chat provider (the agent's single client before Lot 2), else "".
    pub fn team_voice_model(&self, id: &str) -> Option<String> {
        let a = self.team_llm_on(id)?;
        let chat = split_ref(&a.usage.chat)?.0;
        Some(split_ref(&a.usage.dictation).filter(|(p, _)| *p == chat).map(|(_, m)| m.to_string()).unwrap_or_default())
    }
}

/// What the team page shows: allowed, in use, the providers (never a key:
/// whether one is kept), the usages, the last checks, the presets.
pub fn view(ctx: &Ctx, id: &str, cf: &crate::CustomerFile) -> Value {
    let c = checks(ctx, id);
    let usage = cf.llm.usage.clone().unwrap_or_default();
    let list: Vec<Value> = cf
        .llm
        .providers
        .iter()
        .map(|p| {
            let url = p.base_url().unwrap_or_default();
            json!({ "id": p.id, "kind": p.kind, "label": p.preset().map(|x| x.label).unwrap_or("?"), "url": url, "url_set": p.url, "host": endpoint_check::host_of(&url),
                    "region": p.region, "api_version": p.api_version, "key_set": secrets::exists(&ctx.provider_key_path(id, &p.id)),
                    "check": c["providers"].get(&p.id).cloned().unwrap_or(Value::Null), "used_by": usage.used_by(&p.id) })
        })
        .collect();
    let error = validate(&cf.llm.providers, cf.llm.usage.as_ref()).err().map(|e| format!("{e:#}"));
    json!({ "allowed": cf.llm.byok, "active": cf.llm.byok && error.is_none() && !usage.chat.is_empty(),
            "providers": list, "usage": cf.llm.usage.as_ref().map(Usage::json), "models": c["models"], "error": error,
            "presets": providers::presets_json() })
}

fn provider_of(cf: &crate::CustomerFile, pid: &str) -> Result<TeamProvider> {
    cf.llm.providers.iter().find(|p| p.id == pid).cloned().with_context(|| format!("ai noprovider: no provider {pid:?}"))
}

fn target<'a>(p: &'a TeamProvider, url: &'a str, key: &'a str) -> Target<'a> {
    Target { protocol: p.protocol(), url, key, api_version: TeamProvider::opt(&p.api_version) }
}

/// The provider's models, through the server with its stored key: id and
/// what is known of it (the listing's hints, then the team's checks).
pub fn models(ctx: &Ctx, id: &str, pid: &str) -> Result<Value> {
    let cf = ctx.customer_file(id)?;
    let p = provider_of(&cf, pid)?;
    let url = p.base_url()?;
    let key = ctx.provider_key(id, pid);
    let listed = endpoint_check::list_models(&target(&p, &url, &key)).map_err(|e| anyhow::anyhow!("ai list: {e:#}"))?;
    let c = checks(ctx, id);
    let mut out: Vec<Value> = vec![];
    for entry in listed.iter().flatten() {
        let Some(m) = providers::model_id(&p.kind, entry) else { continue };
        if out.iter().any(|x| x["id"] == json!(m)) {
            continue;
        }
        let mut caps = providers::hints(&p.kind, &m, entry);
        let k = c["models"].get(format!("{pid}:{m}")).cloned().unwrap_or(Value::Null);
        caps.tools = k["tools"].as_bool().or(caps.tools);
        caps.vision = k["vision"].as_bool().or(caps.vision);
        caps.audio = k["audio"].as_bool().or(caps.audio);
        let mut v = caps.json();
        v["id"] = json!(m);
        v["checked"] = json!(k.is_object());
        out.push(v);
    }
    out.sort_by(|a, b| a["id"].as_str().cmp(&b["id"].as_str()));
    Ok(json!({ "provider": pid, "listed": listed.is_some(), "models": out }))
}

/// The key given on stdin (one line), "" when none.
fn read_key() -> Result<String> {
    let mut k = String::new();
    std::io::stdin().read_to_string(&mut k)?;
    let k = k.trim().to_string();
    if k.len() > 4096 || k.contains(char::is_whitespace) || k.contains('\0') {
        bail!("ai key: one line without spaces, 4096 characters at most");
    }
    Ok(k)
}

fn apply(ctx: &Ctx, id: &str, remote_stack: bool) -> Result<()> {
    if remote_stack {
        remote::push_llm(ctx, id)
    } else {
        println!("  local stack: `wgd up {id}` applies it");
        Ok(())
    }
}

/// Not applied: customer.toml as it was (another commit), then the error.
fn undo(ctx: &Ctx, id: &str, by: &str, old: String, e: anyhow::Error) -> anyhow::Error {
    if let Err(u) = team::commit_customer(ctx, id, by, "ai: back as it was (not applied)", |_| Ok(old)) {
        println!("  {id}: customer.toml could not be put back: {u:#}");
    }
    e.context("not applied: back as it was")
}

/// `wgd ai <id> provider-set <pid> …` (its key on stdin; empty with
/// `keep_key`: the one kept stays): checked (the models listed with the
/// key), the key in the vault, customer.toml by a commit; applied when the
/// team uses it.
pub fn provider_set(ctx: &Ctx, id: &str, p: &TeamProvider, keep_key: bool, by: &str, remote_stack: bool) -> Result<String> {
    let cf = ctx.customer_file(id)?;
    if !cf.llm.byok {
        bail!("ai notallowed: the team's own AI providers are not allowed for this team (a superadmin turns « BYOK autorisé » on)");
    }
    let url = p.validate()?;
    let preset = p.preset()?;
    let path = ctx.provider_key_path(id, &p.id);
    let before = secrets::get_full(&path).ok();
    let given = read_key()?;
    let key = if !given.is_empty() {
        given.clone()
    } else if keep_key && before.is_some() {
        ctx.provider_key(id, &p.id)
    } else if !preset.needs_key {
        String::new()
    } else {
        bail!("ai key: {} needs a key", preset.label);
    };
    // Reachable, the key accepted (when it lists its models).
    let listed = endpoint_check::list_models(&target(p, &url, &key)).map(|l| l.map(|v| v.len()));
    if let Err(e) = &listed {
        note_provider(ctx, id, &p.id, &Err(anyhow::anyhow!("{e:#}")));
        bail!("ai list: {e:#}");
    }
    if !given.is_empty() {
        secrets::put(&path, &key)?;
    } else if !keep_key && before.is_some() {
        secrets::remove(&path)?;
    }
    let restore = || {
        let _ = match &before {
            Some(k) => secrets::put(&path, k),
            None => secrets::remove(&path),
        };
    };
    let old = match team::commit_customer(ctx, id, by, &format!("ai: provider {} ({})", p.id, p.kind), |t| edit(t, &Edit::Provider(p))) {
        Ok(o) => o,
        Err(e) => {
            restore();
            return Err(e);
        }
    };
    forget(ctx, id, &p.id);
    note_provider(ctx, id, &p.id, &listed);
    let n = listed.as_ref().ok().copied().flatten();
    println!("  {id}: provider {} ({}, {}) checked{} and kept; its key never shown again", p.id, preset.label, endpoint_check::host_of(&url), n.map(|n| format!(": {n} models listed")).unwrap_or_default());
    if ctx.team_llm_on(id).is_some_and(|a| !a.usage.used_by(&p.id).is_empty()) {
        if let Err(e) = apply(ctx, id, remote_stack) {
            restore();
            return Err(undo(ctx, id, by, old, e));
        }
    }
    Ok(format!("{} ({}, {})", p.id, p.kind, endpoint_check::host_of(&url)))
}

/// `wgd ai <id> provider-remove <pid>`: refused while a usage points to it;
/// customer.toml by a commit, its key out of the vault.
pub fn provider_remove(ctx: &Ctx, id: &str, pid: &str, by: &str) -> Result<String> {
    team::commit_customer(ctx, id, by, &format!("ai: provider {pid} removed"), |t| edit(t, &Edit::Remove(pid)))?;
    let path = ctx.provider_key_path(id, pid);
    if secrets::exists(&path) {
        secrets::remove(&path)?;
    }
    forget(ctx, id, pid);
    println!("  {id}: provider {pid} removed, its key too");
    Ok(pid.to_string())
}

/// What a model can do, checked with the provider (tool call, image, audio
/// for an OpenAI-compatible one) and noted.
fn check_model(ctx: &Ctx, id: &str, p: &TeamProvider, model: &str, what: &[&str]) -> Result<()> {
    let url = p.base_url()?;
    let key = ctx.provider_key(id, &p.id);
    let t = target(p, &url, &key);
    let r = format!("{}:{model}", p.id);
    for w in what {
        match *w {
            "tools" => {
                let res = endpoint_check::check_tools(&t, model);
                note_model(ctx, id, &r, "tools", json!(res.is_ok()), res.as_ref().err().map(|e| format!("{e:#}")));
                res?;
            }
            "vision" => note_model(ctx, id, &r, "vision", json!(endpoint_check::check_vision(&t, model)), None),
            _ => note_model(ctx, id, &r, "audio", json!(endpoint_check::check_audio(&t, model)), None),
        }
    }
    Ok(())
}

/// `wgd ai <id> test <pid> [--model m]`: the provider (its models listed
/// with the key) and, with a model, what it can do. Nothing changes.
pub fn test(ctx: &Ctx, id: &str, pid: &str, model: Option<&str>) -> Result<String> {
    let cf = ctx.customer_file(id)?;
    let p = provider_of(&cf, pid)?;
    let url = p.base_url()?;
    let key = ctx.provider_key(id, pid);
    let listed = endpoint_check::list_models(&target(&p, &url, &key)).map(|l| l.map(|v| v.len()));
    note_provider(ctx, id, pid, &listed);
    let n = listed.map_err(|e| anyhow::anyhow!("ai list: {e:#}"))?;
    println!("  {id}: {pid} answers{}", n.map(|n| format!(": {n} models listed")).unwrap_or_else(|| " (no model list)".into()));
    let Some(m) = model.filter(|m| !m.is_empty()) else { return Ok(pid.to_string()) };
    if !valid_model(m) {
        bail!("ai usage: invalid model {m:?}");
    }
    let tools = check_model(ctx, id, &p, m, &["tools"]);
    check_model(ctx, id, &p, m, &["vision", "audio"])?;
    let r = format!("{pid}:{m}");
    let yn = |f: &str| if known(ctx, id, &r, f) == Some(true) { "yes" } else { "no" };
    let line = format!("{r}: tool calls {}, images {}, audio {}", if tools.is_ok() { "yes" } else { "no" }, yn("vision"), yn("audio"));
    println!("  {id}: {line}");
    if let Err(e) = tools {
        println!("  {id}: {e:#}");
    }
    Ok(line)
}

/// `wgd ai <id> usage …`: every reference on a registered provider, the
/// capabilities each usage needs checked first (tool calls for chat, tasks
/// and fallback; images; audio for dictation; a check already passed is
/// not run again), customer.toml by a commit, applied: the agent on the
/// team's providers, wagudesk's credit off.
pub fn usage(ctx: &Ctx, id: &str, u: &Usage, by: &str, remote_stack: bool) -> Result<String> {
    let cf = ctx.customer_file(id)?;
    let text = fs::read_to_string(ctx.ws(id).join("customer.toml"))?;
    edit(&text, &Edit::Usage(u))?;
    let need = |name: &str| match name {
        "images" => "vision",
        "dictation" => "audio",
        _ => "tools",
    };
    for (name, r) in u.refs() {
        let (pid, m) = split_ref(r).context("ai usage")?;
        let p = provider_of(&cf, pid)?;
        let w = need(name);
        if known(ctx, id, r, w) == Some(true) {
            continue;
        }
        match w {
            "tools" => check_model(ctx, id, &p, m, &["tools"]).map_err(|e| anyhow::anyhow!("ai tools: {name}: {e:#}"))?,
            "vision" => {
                check_model(ctx, id, &p, m, &["vision"])?;
                if known(ctx, id, r, "vision") != Some(true) {
                    bail!("ai vision: images: the model {m} did not read the test image: choose a model that reads images, or none");
                }
            }
            _ => {
                check_model(ctx, id, &p, m, &["audio"])?;
                if known(ctx, id, r, "audio") != Some(true) {
                    bail!("ai audio: dictation: the model {m} does not take audio: choose an audio model, or none");
                }
            }
        }
        println!("  {id}: {name}: {r} checked");
    }
    let old = team::commit_customer(ctx, id, by, &format!("ai: usage {}", u.describe()), |t| edit(t, &Edit::Usage(u)))?;
    println!("  {id}: the team's AI providers in use ({}): no wagudesk credit", u.describe());
    apply(ctx, id, remote_stack).map_err(|e| undo(ctx, id, by, old, e))?;
    Ok(u.describe())
}

/// `wgd ai <id> wagudesk`: back to wagudesk's models and credit; the team's
/// providers and keys kept, unused.
pub fn wagudesk(ctx: &Ctx, id: &str, by: &str, remote_stack: bool) -> Result<String> {
    let old = team::commit_customer(ctx, id, by, "ai: back to wagudesk's credit", |t| edit(t, &Edit::Wagudesk))?;
    println!("  {id}: back on wagudesk's models and credit (the team's providers kept, unused)");
    apply(ctx, id, remote_stack).map_err(|e| undo(ctx, id, by, old, e))?;
    Ok(String::new())
}

/// An action from the CLI or a task: done, then recorded either way.
pub fn cmd(ctx: &Ctx, id: &str, action: &str, by: &str, r: Result<String>) -> Result<()> {
    let detail = r.as_ref().map(|d| d.clone()).unwrap_or_default();
    team::record(ctx, id, by, action, &detail, r.as_ref().map(|_| ()).map_err(|e| format!("{e:#}")));
    r.map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = "# Acme\n[customer]\nid = \"acme\"\nname = \"Acme\"\n\n[llm]\nbyok = true\n";

    fn prov(id: &str, kind: &str, url: Option<&str>) -> TeamProvider {
        TeamProvider { id: id.into(), kind: kind.into(), url: url.map(str::to_string), ..Default::default() }
    }

    #[test]
    fn ids_urls_kinds() {
        assert!(valid_id("mistral").is_ok() && valid_id("my-local2").is_ok());
        for no in ["", "Mistral", "a_b", "-x", "endpoint", &"x".repeat(33)] {
            assert!(valid_id(no).is_err(), "{no}");
        }
        assert_eq!(key_var("my-local2"), "LLM_KEY_MY_LOCAL2");
        assert_eq!(valid_url("https://api.example.ai/v1/").unwrap(), "https://api.example.ai/v1");
        assert!(valid_url("http://10.8.0.5:11434/v1").is_ok());
        assert!(valid_url("http://api.example.ai/v1").unwrap_err().to_string().starts_with("ai url:"));
        assert!(valid_url("https://user@evil.example/v1").is_err() && valid_url("ftp://x").is_err() && valid_url("https://").is_err());
        assert_eq!(prov("m", "mistral", None).base_url().unwrap(), "https://api.mistral.ai/v1");
        assert!(prov("l", "openai-compatible", None).validate().unwrap_err().to_string().starts_with("ai url:"));
        assert!(prov("x", "nope", None).validate().unwrap_err().to_string().starts_with("ai kind:"));
        let b = TeamProvider { region: Some("eu-central-1".into()), ..prov("b", "bedrock", None) };
        assert_eq!(b.base_url().unwrap(), "https://bedrock-runtime.eu-central-1.amazonaws.com/openai/v1");
        assert!(prov("b", "bedrock", None).validate().is_err());
        assert!(TeamProvider { region: Some("eu-central-1".into()), ..prov("m", "mistral", None) }.validate().is_err());
        let az = TeamProvider { api_version: Some("2024-10-21".into()), ..prov("az", "azure", Some("https://acme.openai.azure.com")) };
        assert!(az.validate().is_ok());
        assert_eq!(az.json().unwrap()["api_version"], "2024-10-21");
        assert_eq!(prov("m", "mistral", None).json().unwrap(), json!({"id": "m", "kind": "mistral", "url": "https://api.mistral.ai/v1", "region": null, "api_version": null}));
        assert_eq!(split_ref("local:qwen3:14b"), Some(("local", "qwen3:14b")));
        assert_eq!(split_ref(":x"), None);
    }

    #[test]
    fn edits() {
        let t = edit(BASE, &Edit::Provider(&prov("mistral", "mistral", None))).unwrap();
        assert!(t.starts_with("# Acme") && t.contains("[[llm.providers]]\nid = \"mistral\"\nkind = \"mistral\""), "{t}");
        let t = edit(&t, &Edit::Provider(&prov("local", "openai-compatible", Some("http://10.8.0.5:11434/v1")))).unwrap();
        // Replaced in place, same id.
        let t2 = edit(&t, &Edit::Provider(&prov("local", "openai-compatible", Some("http://10.8.0.6:11434/v1")))).unwrap();
        assert!(t2.contains("10.8.0.6") && !t2.contains("10.8.0.5") && t2.matches("[[llm.providers]]").count() == 2);
        let u = Usage { chat: "mistral:mistral-large-latest".into(), tasks: vec!["local:qwen3:14b".into()], fallback: "local:qwen3:14b".into(), ..Default::default() };
        let t3 = edit(&t2, &Edit::Usage(&u)).unwrap();
        let cf: crate::CustomerFile = toml::from_str(&t3).unwrap();
        assert_eq!(cf.llm.usage.as_ref().unwrap(), &u);
        assert!(cf.llm.byok);
        // Removing a provider in use: refused; an unknown one too.
        assert!(edit(&t3, &Edit::Remove("local")).unwrap_err().to_string().starts_with("ai inuse:"));
        assert!(edit(&t3, &Edit::Remove("nope")).unwrap_err().to_string().starts_with("ai noprovider:"));
        // A usage on an unknown provider, or without chat.
        let bad = Usage { chat: "nope:x".into(), ..Default::default() };
        assert!(edit(&t3, &Edit::Usage(&bad)).unwrap_err().to_string().starts_with("ai usage:"));
        assert!(edit(&t3, &Edit::Usage(&Usage { images: "mistral:p".into(), ..Default::default() })).is_err());
        // Back to wagudesk: usage gone, providers kept; then local removable.
        let t4 = edit(&t3, &Edit::Wagudesk).unwrap();
        assert!(!t4.contains("[llm.usage]") && t4.contains("id = \"local\""));
        assert!(edit(&t4, &Edit::Wagudesk).unwrap_err().to_string().starts_with("ai nochange:"));
        let t5 = edit(&t4, &Edit::Remove("local")).unwrap();
        assert!(!t5.contains("local") && t5.contains("mistral"));
        // Not allowed: no usage.
        let off = t3.replace("byok = true", "byok = false");
        assert!(edit(&off, &Edit::Usage(&u)).unwrap_err().to_string().starts_with("ai notallowed:"));
        // Unknown fields are refused, as in [agent].
        assert!(toml::from_str::<crate::CustomerFile>(&format!("{BASE}\n[[llm.providers]]\nid = \"m\"\nkind = \"mistral\"\nkey = \"sk-x\"\n")).is_err());
        assert!(toml::from_str::<crate::CustomerFile>(&format!("{BASE}\n[llm.usage]\nchat = \"m:x\"\nvoice = \"\"\n")).is_err());
        // Without [llm] at all.
        let t6 = edit("[customer]\nid = \"acme\"\nname = \"Acme\"\n", &Edit::Provider(&prov("o", "openai", None))).unwrap();
        assert!(toml::from_str::<crate::CustomerFile>(&t6).unwrap().llm.providers.len() == 1);
    }

    #[test]
    fn usage_refs() {
        let u = Usage { chat: "a:x".into(), images: "b:y".into(), dictation: String::new(), tasks: vec!["a:z".into(), "b:w".into()], fallback: "a:x".into() };
        assert_eq!(u.used_by("a"), vec!["chat", "tasks", "fallback"]);
        assert_eq!(u.used_by("b"), vec!["images", "tasks"]);
        assert!(u.used_by("c").is_empty());
        assert_eq!(u.json()["tasks"][1], "b:w");
        assert!(validate(&[prov("a", "openai", None), prov("a", "mistral", None)], None).unwrap_err().to_string().contains("twice"));
    }
}
