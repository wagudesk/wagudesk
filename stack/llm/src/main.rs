//! wgd-llm: the teams' OpenRouter keys, one service per server.
//!
//! It alone holds OpenRouter's management key (never in a team's stack: it
//! can make and change every key). Each team's mcp-llm reaches it on the
//! team's Docker network (<net>.251) with the team's service key; the
//! request must come from that network too.
//!
//! - Extra credit, kept until used: the key's monthly limit (OpenRouter
//!   resets the usage on the 1st, UTC) is the team's monthly amount plus
//!   what is left of its extra credit. At each new month, what the team
//!   spent last month beyond its monthly amount comes off the extra.
//! - Model: one OpenRouter preset per team (@preset/<PRESET_PREFIX><id>,
//!   IronClaw's model), set to one of the curated models (wagudesk.toml
//!   [[llm.openrouter.models]]); the first is the default.
//!
//! API (header X-Wgd-Llm-Key: the team's service key):
//! - `GET /v1/status`: limit, used, left, extra left, model, the models.
//! - `POST /v1/credit` {usd, by}: extra credit (at most max_credit_usd).
//! - `POST /v1/model` {name, by}: the team's model.
//! - `GET /health`.
//!
//! Every change is logged (journald -> Grafana: what was added, by whom).
//!
//! Files: LLM_CONFIG (written by wgd, re-read when it changes):
//! {customers: {<id>: {key_sha256, net, hash, monthly_usd}}, models: [...],
//! max_credit_usd}; LLM_STATE_DIR/state.json (ours: per team the month,
//! the key's total usage at its start, the extra left, the model, history).
//! Env: OPENROUTER_MANAGEMENT_KEY, OPENROUTER_URL (tests), PRESET_PREFIX,
//! LLM_LISTEN.

use anyhow::{Context, Result, bail};
use axum::Router;
use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::Mutex;

// ---------- configuration (from wgd) ----------

#[derive(Deserialize, Clone, Default)]
struct Config {
    #[serde(default)]
    customers: BTreeMap<String, Team>,
    #[serde(default)]
    models: Vec<Model>,
    #[serde(default = "default_max")]
    max_credit_usd: f64,
}
fn default_max() -> f64 {
    50.0
}

#[derive(Deserialize, Clone)]
struct Team {
    key_sha256: String,
    /// The team's network prefix ("172.30.2"): requests come from there.
    net: String,
    /// The OpenRouter key's hash (its id for the management API).
    hash: String,
    monthly_usd: f64,
}

#[derive(Deserialize, Serialize, Clone, PartialEq)]
struct Model {
    /// Short name the tools use ("deepseek", "sonnet").
    name: String,
    label: String,
    /// OpenRouter model id.
    model: String,
    #[serde(default)]
    providers: Vec<String>,
    #[serde(default)]
    allow_fallbacks: bool,
    #[serde(default)]
    reasoning: bool,
    #[serde(default)]
    note: String,
}

impl Model {
    fn preset(&self) -> Value {
        let mut body = json!({ "model": self.model });
        if !self.providers.is_empty() {
            body["provider"] = json!({ "only": self.providers, "allow_fallbacks": self.allow_fallbacks });
        }
        if self.reasoning {
            body["reasoning"] = json!({ "enabled": true });
        }
        body
    }
}

// ---------- our state ----------

#[derive(Deserialize, Serialize, Clone, Default)]
struct TeamState {
    /// "YYYY-MM" the figures below are for.
    month: String,
    /// The key's total usage (USD) when that month started.
    base_total: f64,
    /// Extra credit left at the start of that month.
    extra_left: f64,
    /// The chosen model's name ("" = the default).
    #[serde(default)]
    model: String,
    /// The preset body last sent (sent again when it differs).
    #[serde(default)]
    preset_applied: String,
    #[serde(default)]
    history: Vec<Value>,
}

// ---------- the service ----------

struct App {
    config_path: String,
    state_path: String,
    api: String,
    mk: String,
    prefix: String,
    http: reqwest::Client,
    /// Config (with its file's modification time) and state, under one lock:
    /// changes are rare, one at a time.
    inner: Mutex<Inner>,
}

struct Inner {
    cfg: Config,
    cfg_mtime: Option<SystemTime>,
    state: BTreeMap<String, TeamState>,
}

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// "YYYY-MM" (UTC) of a Unix time (civil-from-days, H. Hinnant).
fn month_of(secs: u64) -> String {
    let z = (secs / 86400) as i64 + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    format!("{y:04}-{m:02}")
}

fn round2(x: f64) -> f64 {
    (x * 100.0).round() / 100.0
}

/// The key's figures from OpenRouter.
#[derive(Default)]
struct KeyInfo {
    limit: Option<f64>,
    limit_reset: String,
    usage: f64,
    usage_monthly: f64,
}

impl App {
    async fn call(&self, method: reqwest::Method, path: &str, body: Option<Value>) -> Result<Value> {
        let mut r = self.http.request(method.clone(), format!("{}{path}", self.api)).bearer_auth(&self.mk).timeout(Duration::from_secs(20));
        if let Some(b) = body {
            r = r.json(&b);
        }
        let resp = r.send().await.with_context(|| format!("OpenRouter {method} {path}"))?;
        let code = resp.status();
        let v: Value = resp.json().await.unwrap_or(Value::Null);
        if !code.is_success() {
            bail!("OpenRouter {method} {path}: {code} {}", v.pointer("/error/message").and_then(Value::as_str).unwrap_or(""));
        }
        Ok(v)
    }

    async fn key(&self, hash: &str) -> Result<KeyInfo> {
        let v = self.call(reqwest::Method::GET, &format!("/keys/{hash}"), None).await?;
        let d = v.get("data").cloned().unwrap_or(Value::Null);
        let f = |k: &str| d.get(k).and_then(Value::as_f64);
        Ok(KeyInfo {
            limit: f("limit"),
            limit_reset: d.get("limit_reset").and_then(Value::as_str).unwrap_or("").to_string(),
            usage: f("usage").unwrap_or(0.0),
            usage_monthly: f("usage_monthly").unwrap_or(0.0),
        })
    }

    /// The config file again when it changed (wgd replaces it atomically).
    fn reload(&self, inner: &mut Inner) {
        let mtime = std::fs::metadata(&self.config_path).and_then(|m| m.modified()).ok();
        if mtime.is_some() && mtime == inner.cfg_mtime {
            return;
        }
        match std::fs::read_to_string(&self.config_path).map_err(anyhow::Error::from).and_then(|s| Ok(serde_json::from_str::<Config>(&s)?)) {
            Ok(c) => {
                tracing::info!(teams = c.customers.len(), models = c.models.len(), "config loaded");
                inner.cfg = c;
                inner.cfg_mtime = mtime;
            }
            Err(e) => tracing::warn!("config {}: {e:#} (keeping the previous one)", self.config_path),
        }
    }

    fn save(&self, inner: &Inner) -> Result<()> {
        let tmp = format!("{}.tmp", self.state_path);
        std::fs::write(&tmp, serde_json::to_vec_pretty(&inner.state)?)?;
        std::fs::rename(&tmp, &self.state_path)?;
        Ok(())
    }

    fn model_of<'a>(cfg: &'a Config, st: &TeamState) -> Option<&'a Model> {
        cfg.models.iter().find(|m| m.name == st.model).or_else(|| cfg.models.first())
    }

    /// One team brought in line: a new month settled (extra consumed), the
    /// key's limit = monthly + extra left, the preset = the chosen model.
    async fn reconcile(&self, inner: &mut Inner, id: &str) -> Result<KeyInfo> {
        let team = inner.cfg.customers.get(id).cloned().context("unknown team")?;
        let mut k = self.key(&team.hash).await?;
        let month = month_of(now_secs());
        let mut st = inner.state.get(id).cloned().unwrap_or_default();
        // The total at the start of this month: usage_monthly is this month's.
        let start_total = k.usage - k.usage_monthly;
        if st.month.is_empty() {
            st.month = month.clone();
            st.base_total = start_total;
        } else if st.month != month {
            let spent = (start_total - st.base_total).max(0.0);
            let from_extra = (spent - team.monthly_usd).max(0.0).min(st.extra_left);
            tracing::info!(team = id, last_month = st.month, spent = round2(spent), from_extra = round2(from_extra), extra_left = round2(st.extra_left - from_extra), "new month");
            st.extra_left = round2(st.extra_left - from_extra).max(0.0);
            st.month = month.clone();
            st.base_total = start_total;
        }
        let want = round2(team.monthly_usd + st.extra_left);
        if k.limit.map(round2) != Some(want) || k.limit_reset != "monthly" {
            self.call(reqwest::Method::PATCH, &format!("/keys/{}", team.hash), Some(json!({ "limit": want, "limit_reset": "monthly" }))).await?;
            tracing::info!(team = id, limit = want, "key limit set");
            k.limit = Some(want);
            k.limit_reset = "monthly".into();
        }
        if let Some(m) = Self::model_of(&inner.cfg, &st) {
            let body = m.preset();
            let s = body.to_string();
            if st.preset_applied != s {
                self.call(reqwest::Method::POST, &format!("/presets/{}{id}/chat/completions", self.prefix), Some(body)).await?;
                tracing::info!(team = id, model = m.model, "preset set");
                st.preset_applied = s;
            }
        }
        inner.state.insert(id.to_string(), st);
        self.save(inner)?;
        Ok(k)
    }

    async fn reconcile_all(&self) {
        let mut inner = self.inner.lock().await;
        self.reload(&mut inner);
        let ids: Vec<String> = inner.cfg.customers.keys().cloned().collect();
        for id in ids {
            if let Err(e) = self.reconcile(&mut inner, &id).await {
                tracing::warn!(team = id, "reconcile: {e:#}");
            }
        }
    }

    fn status_json(cfg: &Config, team: &Team, st: &TeamState, k: &KeyInfo) -> Value {
        let limit = k.limit.unwrap_or(team.monthly_usd + st.extra_left);
        // Extra credit used this month: what goes beyond the monthly amount.
        let extra_now = (st.extra_left - (k.usage_monthly - team.monthly_usd).max(0.0)).max(0.0);
        let current = Self::model_of(cfg, st);
        json!({
            "monthly_usd": team.monthly_usd,
            "limit": round2(limit),
            "used_month": round2(k.usage_monthly),
            "remaining": round2((limit - k.usage_monthly).max(0.0)),
            "extra_left": round2(extra_now),
            "month": st.month,
            "model": current.map(|m| json!({ "name": m.name, "label": m.label, "model": m.model })),
            "models": cfg.models.iter().map(|m| json!({ "name": m.name, "label": m.label, "model": m.model, "note": m.note, "current": Some(&m.name) == current.map(|c| &c.name) })).collect::<Vec<_>>(),
            "max_credit_usd": cfg.max_credit_usd,
        })
    }
}

// ---------- requests ----------

type Shared = Arc<App>;

fn err(code: StatusCode, msg: impl Into<String>) -> Response {
    (code, json!({ "error": msg.into() }).to_string()).into_response()
}

/// The team: its service key, from its own network.
fn team_of(inner: &Inner, headers: &HeaderMap, peer: &SocketAddr) -> Result<String, Response> {
    let key = headers.get("x-wgd-llm-key").and_then(|v| v.to_str().ok()).unwrap_or("");
    if key.len() < 32 {
        return Err(err(StatusCode::UNAUTHORIZED, "service key required"));
    }
    let digest = hex::encode(Sha256::digest(key.as_bytes()));
    let Some((id, team)) = inner.cfg.customers.iter().find(|(_, t)| t.key_sha256 == digest) else {
        tracing::warn!(%peer, "unknown service key");
        return Err(err(StatusCode::UNAUTHORIZED, "unknown service key"));
    };
    let ip = peer.ip().to_string();
    if !ip.starts_with(&format!("{}.", team.net)) {
        tracing::warn!(team = id, %peer, "service key from another network");
        return Err(err(StatusCode::FORBIDDEN, "not from the team's network"));
    }
    Ok(id.clone())
}

async fn status(State(app): State<Shared>, ConnectInfo(peer): ConnectInfo<SocketAddr>, headers: HeaderMap) -> Response {
    let mut inner = app.inner.lock().await;
    app.reload(&mut inner);
    let id = match team_of(&inner, &headers, &peer) {
        Ok(id) => id,
        Err(r) => return r,
    };
    match app.reconcile(&mut inner, &id).await {
        Ok(k) => {
            let team = &inner.cfg.customers[&id];
            Json(App::status_json(&inner.cfg, team, &inner.state[&id], &k)).into_response()
        }
        Err(e) => {
            tracing::warn!(team = id, "status: {e:#}");
            err(StatusCode::BAD_GATEWAY, "OpenRouter unreachable")
        }
    }
}

use axum::Json;

#[derive(Deserialize)]
struct CreditReq {
    usd: f64,
    by: String,
}

async fn credit(State(app): State<Shared>, ConnectInfo(peer): ConnectInfo<SocketAddr>, headers: HeaderMap, Json(req): Json<CreditReq>) -> Response {
    let mut inner = app.inner.lock().await;
    app.reload(&mut inner);
    let id = match team_of(&inner, &headers, &peer) {
        Ok(id) => id,
        Err(r) => return r,
    };
    let max = inner.cfg.max_credit_usd;
    if !(req.usd.is_finite() && req.usd >= 1.0 && req.usd <= max) {
        return err(StatusCode::UNPROCESSABLE_ENTITY, format!("usd: from 1 to {max}"));
    }
    let usd = round2(req.usd);
    // Settle the month first, then add.
    if let Err(e) = app.reconcile(&mut inner, &id).await {
        tracing::warn!(team = id, "credit: {e:#}");
        return err(StatusCode::BAD_GATEWAY, "OpenRouter unreachable");
    }
    let st = inner.state.get_mut(&id).expect("reconciled");
    st.extra_left = round2(st.extra_left + usd);
    st.history.push(json!({ "at": now_secs(), "credit_usd": usd, "by": req.by }));
    tracing::info!(team = id, usd, by = req.by, extra_left = st.extra_left, "extra credit added");
    match app.reconcile(&mut inner, &id).await {
        Ok(k) => {
            let team = &inner.cfg.customers[&id];
            Json(App::status_json(&inner.cfg, team, &inner.state[&id], &k)).into_response()
        }
        Err(e) => {
            // Kept in our state: the next reconcile sets the limit.
            tracing::warn!(team = id, "credit: limit not set yet: {e:#}");
            err(StatusCode::BAD_GATEWAY, "credit recorded; OpenRouter unreachable, the limit follows within 15 minutes")
        }
    }
}

#[derive(Deserialize)]
struct ModelReq {
    name: String,
    by: String,
}

async fn model(State(app): State<Shared>, ConnectInfo(peer): ConnectInfo<SocketAddr>, headers: HeaderMap, Json(req): Json<ModelReq>) -> Response {
    let mut inner = app.inner.lock().await;
    app.reload(&mut inner);
    let id = match team_of(&inner, &headers, &peer) {
        Ok(id) => id,
        Err(r) => return r,
    };
    if !inner.cfg.models.iter().any(|m| m.name == req.name) {
        let names: Vec<&str> = inner.cfg.models.iter().map(|m| m.name.as_str()).collect();
        return err(StatusCode::UNPROCESSABLE_ENTITY, format!("model {:?}: one of {}", req.name, names.join(", ")));
    }
    let st = inner.state.entry(id.clone()).or_default();
    st.model = req.name.clone();
    st.history.push(json!({ "at": now_secs(), "model": req.name, "by": req.by }));
    tracing::info!(team = id, model = req.name, by = req.by, "model chosen");
    match app.reconcile(&mut inner, &id).await {
        Ok(k) => {
            let team = &inner.cfg.customers[&id];
            Json(App::status_json(&inner.cfg, team, &inner.state[&id], &k)).into_response()
        }
        Err(e) => {
            tracing::warn!(team = id, "model: {e:#}");
            err(StatusCode::BAD_GATEWAY, "model recorded; OpenRouter unreachable, it applies within 15 minutes")
        }
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();
    let env = |k: &str, d: &str| std::env::var(k).ok().filter(|v| !v.is_empty()).unwrap_or_else(|| d.to_string());
    let mk = env("OPENROUTER_MANAGEMENT_KEY", "");
    if mk.is_empty() {
        bail!("OPENROUTER_MANAGEMENT_KEY is not set");
    }
    let state_dir = env("LLM_STATE_DIR", "/var/lib/wgd-llm");
    let state_path = format!("{state_dir}/state.json");
    let state = match std::fs::read_to_string(&state_path) {
        Ok(s) => serde_json::from_str(&s).context("state.json")?,
        Err(_) => BTreeMap::new(),
    };
    let app = Arc::new(App {
        config_path: env("LLM_CONFIG", "/etc/wgd-llm/config.json"),
        state_path,
        api: env("OPENROUTER_URL", "https://openrouter.ai/api/v1").trim_end_matches('/').to_string(),
        mk,
        prefix: env("PRESET_PREFIX", "wagudesk-team-"),
        http: reqwest::Client::builder().user_agent("wagudesk-llm").build()?,
        inner: Mutex::new(Inner { cfg: Config::default(), cfg_mtime: None, state }),
    });
    // Every team brought in line at start, when the config changes (checked
    // every 10 s: a new team gets its preset before its first message) and
    // every 15 minutes (a new month settled).
    let bg = app.clone();
    tokio::spawn(async move {
        let mut last_full = 0u64;
        loop {
            let changed = {
                let inner = bg.inner.lock().await;
                std::fs::metadata(&bg.config_path).and_then(|m| m.modified()).ok() != inner.cfg_mtime
            };
            if changed || now_secs() - last_full >= 900 {
                bg.reconcile_all().await;
                last_full = now_secs();
            }
            tokio::time::sleep(Duration::from_secs(10)).await;
        }
    });
    let router = Router::new()
        .route("/v1/status", get(status))
        .route("/v1/credit", post(credit))
        .route("/v1/model", post(model))
        .route("/health", get(|| async { "ok" }))
        .with_state(app);
    let listen = env("LLM_LISTEN", "0.0.0.0:8000");
    let listener = tokio::net::TcpListener::bind(&listen).await?;
    tracing::info!("wgd-llm listening on http://{listen}");
    axum::serve(listener, router.into_make_service_with_connect_info::<SocketAddr>()).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::month_of;
    #[test]
    fn months() {
        assert_eq!(month_of(0), "1970-01");
        assert_eq!(month_of(1796861683), "2026-12"); // 2026-12-10
        assert_eq!(month_of(1798761599), "2026-12"); // 2026-12-31 23:59:59
        assert_eq!(month_of(1798761600), "2027-01");
        assert_eq!(month_of(951782400), "2000-02"); // 2000-02-29
    }
}
