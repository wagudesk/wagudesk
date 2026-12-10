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
//!   the agent's model), set to one of the curated models (wagudesk.toml
//!   [[llm.openrouter.models]]); the first is the default.
//!
//! API (header X-Wgd-Llm-Key: the team's service key):
//! - `GET /v1/status`: limit, used, left, extra left, model, the models.
//! - `POST /v1/credit` {usd, by}: extra credit (at most max_credit_usd).
//! - `POST /v1/model` {name, by}: the team's model.
//! - `GET /health`.
//!
//! - `POST /v1/checkout` {pack, by, email}: a Stripe Checkout link for a
//!   pack (stripe.rs); credited when Stripe confirms the payment. Free
//!   extra credit (`/v1/credit`) only for wagudesk's superadmins.
//! - `/v1/admin/teams`, `/v1/admin/credit`, `/v1/admin/model`: wgd-auth's
//!   superadmin page only (LLM_ADMIN_KEY, from wgd-auth's address).
//! - `POST /stripe/events`: Stripe's event destination (signed), public
//!   through the edge (auth.<domain>/stripe/events).
//!
//! Every change is logged (journald -> Grafana: what was added, by whom).
//!
//! Files: LLM_CONFIG (written by wgd, re-read when it changes):
//! {customers: {<id>: {key_sha256, net, hash, monthly_usd}}, models: [...],
//! max_credit_usd}; LLM_STATE_DIR/state.json (ours: per team the month,
//! the key's total usage at its start, the extra left, the model, history).
//! Env: OPENROUTER_MANAGEMENT_KEY, OPENROUTER_URL (tests), PRESET_PREFIX,
//! LLM_LISTEN.

mod stripe;

use anyhow::{Context, Result, bail};
use axum::Router;
use axum::extract::{ConnectInfo, Query, State};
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
    /// wagudesk's superadmins (emails): extra credit without paying.
    #[serde(default)]
    superadmins: Vec<String>,
    /// What a team may buy.
    #[serde(default)]
    packs: Vec<Pack>,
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
    #[serde(default)]
    hash: String,
    /// The team's own OpenRouter key (BYOK, wgd-cp): nothing to manage here
    /// (no limit, credit, packs nor preset); its model is set by wgd.
    #[serde(default)]
    byok: bool,
    monthly_usd: f64,
    /// Shown on the payment page.
    #[serde(default)]
    name: String,
    /// Back there after paying.
    #[serde(default)]
    chat_url: String,
}

#[derive(Deserialize, Serialize, Clone)]
struct Pack {
    name: String,
    credit_usd: f64,
    /// Price in CHF (VAT included, as set by the operator).
    price_chf: f64,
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
    /// Its Stripe account (API v2, customer), once made.
    #[serde(default)]
    stripe_account: String,
    /// Checkout Sessions not settled yet: id -> {pack, by, created}.
    #[serde(default)]
    pending: BTreeMap<String, Value>,
    /// Checkout Sessions credited (never twice).
    #[serde(default)]
    paid: Vec<String>,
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
    stripe: stripe::Stripe,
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
        if team.byok {
            anyhow::bail!("{BYOK}");
        }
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
        let ids: Vec<String> = inner.cfg.customers.iter().filter(|(_, t)| !t.byok).map(|(k, _)| k.clone()).collect();
        for id in ids {
            if let Err(e) = self.reconcile(&mut inner, &id).await {
                tracing::warn!(team = id, "reconcile: {e:#}");
            }
            // Payments an event may not have brought (lost, or wgd-llm down).
            let pending: Vec<String> = inner.state.get(&id).map(|s| s.pending.keys().cloned().collect()).unwrap_or_default();
            for sid in pending {
                if let Err(e) = self.settle(&mut inner, &sid).await {
                    tracing::warn!(team = id, session = sid, "pending payment: {e:#}");
                }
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
            "packs": cfg.packs.iter().map(|p| json!({ "name": p.name, "credit_usd": p.credit_usd, "price_chf": p.price_chf })).collect::<Vec<_>>(),
            "pending_payments": st.pending.len(),
        })
    }

    fn superadmin(cfg: &Config, email: &str) -> bool {
        !email.is_empty() && cfg.superadmins.iter().any(|s| s.eq_ignore_ascii_case(email.trim()))
    }

    /// One Checkout Session, read back from Stripe: credited once when paid
    /// with its pack's exact price; forgotten when expired.
    async fn settle(&self, inner: &mut Inner, sid: &str) -> Result<()> {
        let s = self.stripe.session(sid).await?;
        let g = |p: &str| s.pointer(p).and_then(Value::as_str).unwrap_or("").to_string();
        let team = g("/metadata/team");
        if !inner.state.contains_key(&team) || !inner.cfg.customers.contains_key(&team) {
            bail!("session {sid}: unknown team {team:?}");
        }
        if inner.state[&team].paid.iter().any(|p| p == sid) {
            inner.state.get_mut(&team).expect("team").pending.remove(sid);
            return Ok(());
        }
        if g("/payment_status") == "paid" {
            let pack = inner.cfg.packs.iter().find(|p| p.name == g("/metadata/pack")).cloned();
            let amount = s.get("amount_total").and_then(Value::as_i64).unwrap_or(-1);
            let Some(pack) = pack.filter(|p| (p.price_chf * 100.0).round() as i64 == amount && g("/currency") == "chf") else {
                tracing::error!(team, session = sid, amount, pack = g("/metadata/pack"), "paid session does not match a pack: not credited, check it in Stripe");
                inner.state.get_mut(&team).expect("team").pending.remove(sid);
                self.save(inner)?;
                return Ok(());
            };
            let by = g("/metadata/by");
            let st = inner.state.get_mut(&team).expect("team");
            st.extra_left = round2(st.extra_left + pack.credit_usd);
            st.paid.push(sid.to_string());
            st.pending.remove(sid);
            st.history.push(json!({ "at": now_secs(), "credit_usd": pack.credit_usd, "paid_chf": pack.price_chf, "pack": pack.name, "by": by, "session": sid }));
            tracing::info!(team, session = sid, credit_usd = pack.credit_usd, paid_chf = pack.price_chf, by, extra_left = st.extra_left, "paid credit added");
            self.save(inner)?;
            self.reconcile(inner, &team).await?;
        } else if g("/status") == "expired" {
            inner.state.get_mut(&team).expect("team").pending.remove(sid);
            tracing::info!(team, session = sid, "checkout expired");
            self.save(inner)?;
        }
        Ok(())
    }
}

// ---------- requests ----------

type Shared = Arc<App>;

fn err(code: StatusCode, msg: impl Into<String>) -> Response {
    (code, json!({ "error": msg.into() }).to_string()).into_response()
}

const BYOK: &str = "the team uses its own OpenRouter key (BYOK): no credit nor model to manage here";

fn byok_refusal(inner: &Inner, id: &str) -> Option<Response> {
    inner.cfg.customers.get(id).filter(|t| t.byok).map(|_| err(StatusCode::CONFLICT, BYOK))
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

#[derive(Deserialize)]
struct StatusQuery {
    #[serde(default)]
    email: String,
}

async fn status(State(app): State<Shared>, ConnectInfo(peer): ConnectInfo<SocketAddr>, headers: HeaderMap, Query(q): Query<StatusQuery>) -> Response {
    let mut inner = app.inner.lock().await;
    app.reload(&mut inner);
    let id = match team_of(&inner, &headers, &peer) {
        Ok(id) => id,
        Err(r) => return r,
    };
    if inner.cfg.customers[&id].byok {
        // No figures: the chat shows no credit gauge.
        return Json(json!({ "byok": true })).into_response();
    }
    // Its open payment pages: one paid without an event shows now.
    let pending: Vec<String> = inner.state.get(&id).map(|s| s.pending.keys().cloned().collect()).unwrap_or_default();
    for sid in pending {
        if let Err(e) = app.settle(&mut inner, &sid).await {
            tracing::warn!(team = id, session = sid, "pending payment: {e:#}");
        }
    }
    match app.reconcile(&mut inner, &id).await {
        Ok(k) => {
            let team = &inner.cfg.customers[&id];
            let mut v = App::status_json(&inner.cfg, team, &inner.state[&id], &k);
            v["free_credit"] = Value::from(App::superadmin(&inner.cfg, &q.email));
            Json(v).into_response()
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
    #[serde(default)]
    email: String,
}

async fn credit(State(app): State<Shared>, ConnectInfo(peer): ConnectInfo<SocketAddr>, headers: HeaderMap, Json(req): Json<CreditReq>) -> Response {
    let mut inner = app.inner.lock().await;
    app.reload(&mut inner);
    let id = match team_of(&inner, &headers, &peer) {
        Ok(id) => id,
        Err(r) => return r,
    };
    if let Some(r) = byok_refusal(&inner, &id) {
        return r;
    }
    // Free only for wagudesk's superadmins; a team pays (/v1/checkout).
    if !App::superadmin(&inner.cfg, &req.email) {
        tracing::warn!(team = id, by = req.by, "free credit refused: not a superadmin");
        return err(StatusCode::PAYMENT_REQUIRED, "extra credit is paid: buy a pack (llm_add_credit with pack)");
    }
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
    if let Some(r) = byok_refusal(&inner, &id) {
        return r;
    }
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

#[derive(Deserialize)]
struct CheckoutReq {
    pack: String,
    by: String,
    #[serde(default)]
    email: String,
}

/// A Stripe Checkout link (one hour) for one pack; credited when paid.
async fn checkout(State(app): State<Shared>, ConnectInfo(peer): ConnectInfo<SocketAddr>, headers: HeaderMap, Json(req): Json<CheckoutReq>) -> Response {
    let mut inner = app.inner.lock().await;
    app.reload(&mut inner);
    let id = match team_of(&inner, &headers, &peer) {
        Ok(id) => id,
        Err(r) => return r,
    };
    if let Some(r) = byok_refusal(&inner, &id) {
        return r;
    }
    open_checkout(&app, &mut inner, &id, &req, None).await
}

/// A Checkout Session for team `id`; back to its chat, or to `back` (the
/// team page of wgd-auth) when given.
async fn open_checkout(app: &App, inner: &mut Inner, id: &str, req: &CheckoutReq, back: Option<&str>) -> Response {
    let id = id.to_string();
    if !app.stripe.configured() {
        return err(StatusCode::SERVICE_UNAVAILABLE, "payments are not set up yet (the wagudesk operator sets up Stripe)");
    }
    let Some(pack) = inner.cfg.packs.iter().find(|p| p.name == req.pack).cloned() else {
        let names: Vec<&str> = inner.cfg.packs.iter().map(|p| p.name.as_str()).collect();
        return err(StatusCode::UNPROCESSABLE_ENTITY, format!("pack {:?}: one of {}", req.pack, names.join(", ")));
    };
    let team = inner.cfg.customers[&id].clone();
    let name = if team.name.is_empty() { id.clone() } else { team.name.clone() };
    // The team's Stripe account (API v2), made once; without one if Stripe
    // refuses (Accounts v2 not enabled): Checkout works as a guest.
    let mut account = inner.state.get(&id).map(|s| s.stripe_account.clone()).unwrap_or_default();
    if account.is_empty() {
        match app.stripe.create_customer(&id, &name, &req.email, &format!("wagudesk-team-{id}")).await {
            Ok(a) => {
                tracing::info!(team = id, account = a, "Stripe account made");
                account = a;
            }
            Err(e) => {
                tracing::warn!(team = id, "Stripe account: {e:#} (checkout without one)");
                account = "none".into();
            }
        }
        inner.state.entry(id.clone()).or_default().stripe_account = account.clone();
        if let Err(e) = app.save(&inner) {
            tracing::warn!("state: {e:#}");
        }
    }
    let back = match back {
        Some(b) => b.to_string(),
        None if team.chat_url.is_empty() => "https://wagu.lu/".to_string(),
        None => team.chat_url.clone(),
    };
    let expires = now_secs() + 3600;
    let cents = ((pack.price_chf * 100.0).round() as i64).to_string();
    let label = format!("Crédit IA {} USD — {name}", pack.credit_usd);
    let mut form: Vec<(String, String)> = vec![
        ("mode".into(), "payment".into()),
        ("line_items[0][quantity]".into(), "1".into()),
        ("line_items[0][price_data][currency]".into(), "chf".into()),
        ("line_items[0][price_data][unit_amount]".into(), cents),
        ("line_items[0][price_data][product_data][name]".into(), label.clone()),
        ("success_url".into(), back.clone()),
        ("cancel_url".into(), back),
        ("client_reference_id".into(), id.clone()),
        ("metadata[team]".into(), id.clone()),
        ("metadata[pack]".into(), pack.name.clone()),
        ("metadata[by]".into(), req.by.clone()),
        ("payment_intent_data[description]".into(), label),
        ("payment_intent_data[metadata][team]".into(), id.clone()),
        ("locale".into(), "fr".into()),
        ("submit_type".into(), "pay".into()),
        ("expires_at".into(), expires.to_string()),
    ];
    if account.starts_with("acct_") {
        form.push(("customer_account".into(), account));
    } else if !req.email.is_empty() {
        form.push(("customer_email".into(), req.email.clone()));
    }
    let idem = format!("wagudesk-checkout-{id}-{}-{}", pack.name, now_secs() / 60);
    match app.stripe.checkout(&form, &idem).await {
        Ok(s) => {
            let sid = s.get("id").and_then(Value::as_str).unwrap_or("").to_string();
            let url = s.get("url").and_then(Value::as_str).unwrap_or("").to_string();
            if sid.is_empty() || url.is_empty() {
                return err(StatusCode::BAD_GATEWAY, "Stripe: no session");
            }
            let st = inner.state.entry(id.clone()).or_default();
            st.pending.insert(sid.clone(), json!({ "pack": pack.name, "by": req.by, "created": now_secs() }));
            if let Err(e) = app.save(&inner) {
                tracing::warn!("state: {e:#}");
            }
            tracing::info!(team = id, session = sid, pack = pack.name, by = req.by, "checkout opened");
            Json(json!({ "url": url, "expires_at": expires, "pack": pack.name, "credit_usd": pack.credit_usd, "price_chf": pack.price_chf })).into_response()
        }
        Err(e) => {
            tracing::warn!(team = id, "checkout: {e:#}");
            err(StatusCode::BAD_GATEWAY, "Stripe unreachable or refused the payment page")
        }
    }
}

/// Stripe's event destination (thin events, signed): the related Checkout
/// Session is read back from Stripe and settled. Any other event: 200.
async fn stripe_events(State(app): State<Shared>, headers: HeaderMap, body: axum::body::Bytes) -> Response {
    let sig = headers.get("stripe-signature").and_then(|v| v.to_str().ok()).unwrap_or("");
    if let Err(e) = app.stripe.verify(sig, &body, now_secs()) {
        tracing::warn!("Stripe event refused: {e:#}");
        return err(StatusCode::BAD_REQUEST, "bad signature");
    }
    let ev: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let kind = ev.get("type").and_then(Value::as_str).unwrap_or("");
    let sid = ev.pointer("/related_object/id").and_then(Value::as_str).unwrap_or("");
    if !kind.contains("checkout.session") || !sid.starts_with("cs_") {
        return "ignored".into_response();
    }
    let mut inner = app.inner.lock().await;
    app.reload(&mut inner);
    match app.settle(&mut inner, sid).await {
        Ok(()) => "ok".into_response(),
        Err(e) if e.to_string().contains("unknown team") => {
            tracing::info!(session = sid, "Stripe event for another integration: {e:#}");
            "ignored".into_response()
        }
        Err(e) => {
            // Stripe retries; the 15-minute check catches it too.
            tracing::warn!(session = sid, "Stripe event: {e:#}");
            err(StatusCode::INTERNAL_SERVER_ERROR, "retry later")
        }
    }
}

// ---------- wgd-auth's superadmin page ----------

/// wgd-auth only: LLM_ADMIN_KEY, from LLM_ADMIN_FROM (wgd-auth's address).
fn admin_ok(headers: &HeaderMap, peer: &SocketAddr) -> Result<(), Response> {
    let want = std::env::var("LLM_ADMIN_KEY").unwrap_or_default();
    let from = std::env::var("LLM_ADMIN_FROM").unwrap_or_else(|_| "172.30.250.10".into());
    let got = headers.get("x-wgd-admin-key").and_then(|v| v.to_str().ok()).unwrap_or("");
    let same = want.len() >= 32 && got.len() == want.len() && got.bytes().zip(want.bytes()).fold(0u8, |a, (x, y)| a | (x ^ y)) == 0;
    if !same || peer.ip().to_string() != from {
        tracing::warn!(%peer, "admin request refused");
        return Err(err(StatusCode::FORBIDDEN, "admin only"));
    }
    Ok(())
}

/// Every team: its figures (OpenRouter now), model, payments, history.
#[derive(Deserialize)]
struct TeamsQuery {
    /// One team only (the team page); all when empty.
    #[serde(default)]
    team: String,
}

async fn admin_teams(State(app): State<Shared>, ConnectInfo(peer): ConnectInfo<SocketAddr>, headers: HeaderMap, Query(q): Query<TeamsQuery>) -> Response {
    if let Err(r) = admin_ok(&headers, &peer) {
        return r;
    }
    let mut inner = app.inner.lock().await;
    app.reload(&mut inner);
    let ids: Vec<String> = inner.cfg.customers.keys().filter(|k| q.team.is_empty() || **k == q.team).cloned().collect();
    let mut teams = serde_json::Map::new();
    for id in ids {
        if inner.cfg.customers[&id].byok {
            let hist = inner.state.get(&id).map(|st| st.history.iter().rev().take(30).cloned().collect::<Vec<_>>()).unwrap_or_default();
            teams.insert(id, json!({ "byok": true, "history": hist }));
            continue;
        }
        let v = match app.reconcile(&mut inner, &id).await {
            Ok(k) => {
                let team = &inner.cfg.customers[&id];
                let st = &inner.state[&id];
                let mut v = App::status_json(&inner.cfg, team, st, &k);
                v["paid_count"] = Value::from(st.paid.len());
                v["used_total"] = Value::from(round2(k.usage));
                // Totals over the whole history (the list below is cut).
                let sum = |paid: bool, k: &str| round2(st.history.iter().filter(|h| h.get("paid_chf").is_some() == paid && h.get("credit_usd").is_some()).filter_map(|h| h.get(k).and_then(Value::as_f64)).sum::<f64>() + 0.0); // + 0.0: an empty sum is -0.0
                v["paid_chf_total"] = Value::from(sum(true, "paid_chf"));
                v["bought_usd_total"] = Value::from(sum(true, "credit_usd"));
                v["given_usd_total"] = Value::from(sum(false, "credit_usd"));
                v["stripe_account"] = Value::from(!st.stripe_account.is_empty());
                v["pending"] = Value::from(st.pending.values().cloned().collect::<Vec<_>>());
                v["history"] = Value::from(st.history.iter().rev().take(30).cloned().collect::<Vec<_>>());
                v
            }
            Err(e) => {
                tracing::warn!(team = id, "admin: {e:#}");
                json!({ "error": "OpenRouter unreachable" })
            }
        };
        teams.insert(id, v);
    }
    Json(json!({ "teams": teams, "models": inner.cfg.models, "max_credit_usd": inner.cfg.max_credit_usd })).into_response()
}

#[derive(Deserialize)]
struct AdminCredit {
    team: String,
    usd: f64,
    by: String,
}

/// Free extra credit, from the superadmin page (wgd-auth checked who).
async fn admin_credit(State(app): State<Shared>, ConnectInfo(peer): ConnectInfo<SocketAddr>, headers: HeaderMap, Json(req): Json<AdminCredit>) -> Response {
    if let Err(r) = admin_ok(&headers, &peer) {
        return r;
    }
    let mut inner = app.inner.lock().await;
    app.reload(&mut inner);
    if !inner.cfg.customers.contains_key(&req.team) {
        return err(StatusCode::NOT_FOUND, "unknown team");
    }
    if let Some(r) = byok_refusal(&inner, &req.team) {
        return r;
    }
    let max = inner.cfg.max_credit_usd;
    if !(req.usd.is_finite() && req.usd >= 1.0 && req.usd <= max) {
        return err(StatusCode::UNPROCESSABLE_ENTITY, format!("usd: from 1 to {max}"));
    }
    let usd = round2(req.usd);
    if let Err(e) = app.reconcile(&mut inner, &req.team).await {
        tracing::warn!(team = req.team, "admin credit: {e:#}");
        return err(StatusCode::BAD_GATEWAY, "OpenRouter unreachable");
    }
    let st = inner.state.get_mut(&req.team).expect("reconciled");
    st.extra_left = round2(st.extra_left + usd);
    st.history.push(json!({ "at": now_secs(), "credit_usd": usd, "by": req.by, "free": true }));
    tracing::info!(team = req.team, usd, by = req.by, extra_left = st.extra_left, "free credit (superadmin page)");
    match app.reconcile(&mut inner, &req.team).await {
        Ok(_) => Json(json!({ "ok": true })).into_response(),
        Err(e) => {
            tracing::warn!(team = req.team, "admin credit: limit not set yet: {e:#}");
            err(StatusCode::BAD_GATEWAY, "credit recorded; OpenRouter unreachable, the limit follows within 15 minutes")
        }
    }
}

#[derive(Deserialize)]
struct AdminCheckout {
    team: String,
    pack: String,
    by: String,
    #[serde(default)]
    email: String,
    /// Where Stripe sends the payer back (wgd-auth's team page).
    back: String,
}

/// A pack bought from the team page (wgd-auth checked that `by` is one of
/// the team's admins): as /v1/checkout, back to that page.
async fn admin_checkout(State(app): State<Shared>, ConnectInfo(peer): ConnectInfo<SocketAddr>, headers: HeaderMap, Json(req): Json<AdminCheckout>) -> Response {
    if let Err(r) = admin_ok(&headers, &peer) {
        return r;
    }
    if !(req.back.starts_with("https://") || req.back.starts_with("http://127.0.0.1:")) || req.back.len() > 300 {
        return err(StatusCode::UNPROCESSABLE_ENTITY, "back: an https URL");
    }
    let mut inner = app.inner.lock().await;
    app.reload(&mut inner);
    if !inner.cfg.customers.contains_key(&req.team) {
        return err(StatusCode::NOT_FOUND, "unknown team");
    }
    if let Some(r) = byok_refusal(&inner, &req.team) {
        return r;
    }
    let c = CheckoutReq { pack: req.pack, by: req.by, email: req.email };
    open_checkout(&app, &mut inner, &req.team, &c, Some(&req.back)).await
}

#[derive(Deserialize)]
struct AdminModel {
    team: String,
    name: String,
    by: String,
}

async fn admin_model(State(app): State<Shared>, ConnectInfo(peer): ConnectInfo<SocketAddr>, headers: HeaderMap, Json(req): Json<AdminModel>) -> Response {
    if let Err(r) = admin_ok(&headers, &peer) {
        return r;
    }
    let mut inner = app.inner.lock().await;
    app.reload(&mut inner);
    if !inner.cfg.customers.contains_key(&req.team) {
        return err(StatusCode::NOT_FOUND, "unknown team");
    }
    if let Some(r) = byok_refusal(&inner, &req.team) {
        return r;
    }
    if !inner.cfg.models.iter().any(|m| m.name == req.name) {
        return err(StatusCode::UNPROCESSABLE_ENTITY, "unknown model");
    }
    let st = inner.state.entry(req.team.clone()).or_default();
    st.model = req.name.clone();
    st.history.push(json!({ "at": now_secs(), "model": req.name, "by": req.by }));
    tracing::info!(team = req.team, model = req.name, by = req.by, "model chosen (superadmin page)");
    match app.reconcile(&mut inner, &req.team).await {
        Ok(_) => Json(json!({ "ok": true })).into_response(),
        Err(e) => {
            tracing::warn!(team = req.team, "admin model: {e:#}");
            err(StatusCode::BAD_GATEWAY, "model recorded; OpenRouter unreachable, it applies within 15 minutes")
        }
    }
}

#[tokio::main]
pub async fn main() -> Result<()> {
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
        stripe: stripe::Stripe {
            api: env("STRIPE_URL", "https://api.stripe.com").trim_end_matches('/').to_string(),
            key: env("STRIPE_SECRET_KEY", ""),
            webhook_secret: env("STRIPE_WEBHOOK_SECRET", ""),
            http: reqwest::Client::builder().user_agent("wagudesk-llm").build()?,
        },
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
        .route("/v1/checkout", post(checkout))
        .route("/stripe/events", post(stripe_events))
        .route("/v1/admin/teams", get(admin_teams))
        .route("/v1/admin/credit", post(admin_credit))
        .route("/v1/admin/model", post(admin_model))
        .route("/v1/admin/checkout", post(admin_checkout))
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
