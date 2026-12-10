//! mcp-llm — wagudesk MCP server: the team's LLM (OpenRouter).
//!
//! Its own container in each stack. No management key here: the team's own
//! key reads its figures (OpenRouter `GET /key`), and changes go to the
//! server's wgd-llm (WGD_LLM_URL, on the team's network, with the team's
//! service key WGD_LLM_KEY), which holds the management key.
//!
//! - Everyone: the usage this month (limit, used, left, extra credit left)
//!   and the models the team may use (curated by the operator, prices).
//! - Admins only, in two calls (as mcp-dns): add extra credit (kept until
//!   used: the monthly credit comes first), change the team's model.
//!   Without `code` the tool answers with exactly what will change and a
//!   code; the user says yes; the same call with that code and
//!   `confirmed: true` applies it.
//!
//! - `/mcp`    MCP (streamable HTTP) for the agent (wgd-agent), inside the stack only.
//!             Auth as mcp-site: a bearer per user, its SHA-256 in MCP_USERS_FILE.
//! - `/internal/credit` for the gateway (the chat page's credit): INTERNAL_KEY.
//! - `/health` open.

use rmcp::{
    ServerHandler,
    handler::server::{router::tool::ToolRouter, tool::Extension, wrapper::Parameters},
    model::{ServerCapabilities, ServerConfig},
    tool, tool_handler, tool_router,
    transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService, session::local::LocalSessionManager},
};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::{
    extract::Request,
    http::{HeaderMap, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

/// The authenticated caller, put in the request extensions by `auth`.
#[derive(Debug, Clone, Deserialize)]
pub struct Caller {
    pub login: String,
    #[allow(dead_code)]
    pub email: String,
    pub role: String,
}

#[derive(Deserialize)]
struct UserRecord {
    sha256: String,
    #[serde(flatten)]
    caller: Caller,
}

fn users_file() -> String {
    std::env::var("MCP_USERS_FILE").unwrap_or_else(|_| "/etc/wgd/users.json".into())
}

/// Fail closed: no file, unreadable file or unknown token -> 401.
async fn auth(mut req: Request, next: Next) -> Response {
    let bearer = req
        .headers()
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::trim)
        .filter(|t| !t.is_empty());
    let Some(bearer) = bearer else {
        return (StatusCode::UNAUTHORIZED, "bearer required").into_response();
    };
    let digest = hex::encode(Sha256::digest(bearer.as_bytes()));
    let users: Vec<UserRecord> = match std::fs::read_to_string(users_file()) {
        Ok(s) => serde_json::from_str(&s).unwrap_or_default(),
        Err(_) => Vec::new(),
    };
    match users.into_iter().find(|u| u.sha256 == digest) {
        Some(u) => {
            req.extensions_mut().insert(u.caller);
            next.run(req).await
        }
        None => {
            tracing::warn!("rejected an unknown bearer");
            (StatusCode::UNAUTHORIZED, "unknown bearer").into_response()
        }
    }
}

fn caller(parts: &http::request::Parts) -> Result<Caller, String> {
    parts.extensions.get::<Caller>().cloned().ok_or_else(|| "unauthenticated caller".to_string())
}

/// The code for exactly this change, given the state it applies to.
fn code(parts: &[&str]) -> String {
    let mut h = Sha256::new();
    for p in parts {
        h.update(p.as_bytes());
        h.update([0u8]);
    }
    hex::encode(h.finalize())[..8].to_string()
}

fn usd(x: f64) -> String {
    format!("{x:.2} USD")
}

// ---------- the backends ----------

struct Backend {
    http: reqwest::Client,
    /// OpenRouter (the team's key: its own figures; the public model list).
    base: String,
    key: String,
    /// wgd-llm (empty: no changes from here, e.g. a local stack).
    central: String,
    central_key: String,
    prices: Mutex<Option<(Instant, Value)>>,
    credit: Mutex<Option<(Instant, String)>>,
}

impl Backend {
    fn openrouter(&self) -> bool {
        self.base.starts_with("https://openrouter.ai/") || std::env::var("LLM_ALLOW_ANY_BASE").is_ok_and(|v| v == "1")
    }

    async fn get_json(&self, r: reqwest::RequestBuilder, what: &str) -> Result<Value, String> {
        let resp = r.timeout(Duration::from_secs(20)).send().await.map_err(|e| {
            tracing::warn!("{what}: {e}");
            format!("{what} unreachable")
        })?;
        let code = resp.status();
        let v: Value = resp.json().await.unwrap_or(Value::Null);
        if !code.is_success() {
            let msg = v.get("error").and_then(|e| e.as_str().map(String::from).or_else(|| e.get("message").and_then(Value::as_str).map(String::from))).unwrap_or_default();
            return Err(format!("{what}: {code} {msg}").trim().to_string());
        }
        Ok(v)
    }

    /// The key's own figures (GET /key with the team's key).
    async fn own_key(&self) -> Result<Value, String> {
        if !self.openrouter() || self.key.is_empty() {
            return Err("this team's LLM is not on OpenRouter: no usage to show".into());
        }
        let v = self.get_json(self.http.get(format!("{}/key", self.base)).bearer_auth(&self.key), "OpenRouter").await?;
        Ok(v.get("data").cloned().unwrap_or(Value::Null))
    }

    async fn central(&self, method: reqwest::Method, path: &str, body: Option<Value>) -> Result<Value, String> {
        if self.central.is_empty() {
            return Err("credit and model changes are not available for this team (no wgd-llm: ask the wagudesk operator)".into());
        }
        let mut r = self.http.request(method, format!("{}{path}", self.central)).header("x-wgd-llm-key", &self.central_key);
        if let Some(b) = body {
            r = r.json(&b);
        }
        self.get_json(r, "wgd-llm").await
    }

    /// Prices per million tokens (input, output) of a model, from
    /// OpenRouter's public list (1 h cache).
    async fn price(&self, model: &str) -> Option<(f64, f64)> {
        let cached = self.prices.lock().unwrap_or_else(|e| e.into_inner()).as_ref().filter(|(at, _)| at.elapsed() < Duration::from_secs(3600)).map(|(_, v)| v.clone());
        let list = match cached {
            Some(v) => v,
            None => {
                let v = self.get_json(self.http.get(format!("{}/models", self.base)), "OpenRouter").await.ok()?;
                *self.prices.lock().unwrap_or_else(|e| e.into_inner()) = Some((Instant::now(), v.clone()));
                v
            }
        };
        let m = list.get("data")?.as_array()?.iter().find(|m| m.get("id").and_then(Value::as_str) == Some(model))?;
        let p = |k: &str| m.pointer(&format!("/pricing/{k}")).and_then(|v| v.as_str().and_then(|s| s.parse::<f64>().ok()).or_else(|| v.as_f64()));
        Some((p("prompt")? * 1e6, p("completion")? * 1e6))
    }

    /// For the gateway: the figures the chat page shows (60 s cache).
    async fn credit_json(&self) -> Result<Option<String>, String> {
        if !self.openrouter() || self.key.is_empty() {
            return Ok(None);
        }
        if let Some((at, body)) = self.credit.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            if at.elapsed() < Duration::from_secs(60) {
                return Ok(Some(body.clone()));
            }
        }
        let d = self.own_key().await?;
        let f = |k: &str| d.get(k).and_then(Value::as_f64);
        let extra = if self.central.is_empty() {
            None
        } else {
            self.central(reqwest::Method::GET, "/v1/status", None).await.ok().and_then(|s| s.get("extra_left").and_then(Value::as_f64))
        };
        let body = json!({
            "limit": f("limit"),
            "remaining": f("limit_remaining"),
            "used_month": f("usage_monthly"),
            "extra_left": extra,
            "reset": d.get("limit_reset").and_then(Value::as_str),
            "resets_at": d.pointer("/effective_budget/resets_at").and_then(Value::as_str),
        })
        .to_string();
        *self.credit.lock().unwrap_or_else(|e| e.into_inner()) = Some((Instant::now(), body.clone()));
        Ok(Some(body))
    }

    fn forget_credit(&self) {
        *self.credit.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

// ---------- the tools ----------

#[derive(Deserialize, JsonSchema)]
struct CreditArgs {
    /// The pack to buy (its name, from llm_usage).
    #[serde(default)]
    pack: Option<String>,
    /// Superadmins only: extra credit in USD, without paying.
    #[serde(default)]
    usd: Option<f64>,
    /// The code the previous call (without code) gave for exactly this change.
    #[serde(default)]
    code: Option<String>,
    /// true on the confirming call, after the change was shown (the chat asks the user to confirm it).
    #[serde(default)]
    confirmed: bool,
}

#[derive(Deserialize, JsonSchema)]
struct ModelArgs {
    /// The model's short name, from llm_models (e.g. "deepseek").
    model: String,
    #[serde(default)]
    code: Option<String>,
    #[serde(default)]
    confirmed: bool,
}

#[derive(Clone)]
struct Llm {
    b: Arc<Backend>,
    #[allow(dead_code)]
    tool_router: ToolRouter<Self>,
}

enum Gate {
    Go(Caller),
    Ask(String),
}

fn gate(parts: &http::request::Parts, what: &str, change: &str, k: &str, given: Option<&str>, confirmed: bool, warn: &str, superadmin: bool) -> Result<Gate, String> {
    let c = caller(parts)?;
    if c.role != "admin" && !superadmin {
        return Err(format!("only an admin of the team may change this ({} is {}); an admin can do it from the chat", c.login, c.role));
    }
    let given = given.map(str::trim).unwrap_or("");
    if given == k && confirmed {
        return Ok(Gate::Go(c));
    }
    let why = if given.is_empty() {
        "Nothing changed yet."
    } else if given != k {
        "Nothing changed: the change (or the current state) differs from the one the code was given for."
    } else {
        "Nothing changed: confirmed is not true."
    };
    Ok(Gate::Ask(format!(
        "{why} Show the user this change exactly:\n\n{change}\n\nThen call {what} again with the same fields, code: \"{k}\" and confirmed: true (the chat asks the user to confirm that call; don't also ask in text). {warn}"
    )))
}

fn status_text(s: &Value) -> String {
    if s.get("byok").and_then(Value::as_bool) == Some(true) {
        return "The team uses its own OpenRouter key (BYOK): its credit and spending are on its own OpenRouter account, not managed by wagudesk; \
                no extra credit to buy here, and the model is fixed (an admin turns BYOK off on the team page to choose again)."
            .to_string();
    }
    let f = |k: &str| s.get(k).and_then(Value::as_f64).unwrap_or(0.0);
    let mut out = format!(
        "LLM credit this month ({}): {} left of {} (used {}).\nMonthly credit: {}; extra credit left: {} (kept until used; the monthly credit is used first).",
        s.get("month").and_then(Value::as_str).unwrap_or("?"),
        usd(f("remaining")),
        usd(f("limit")),
        usd(f("used_month")),
        usd(f("monthly_usd")),
        usd(f("extra_left")),
    );
    if let Some(m) = s.get("model").filter(|m| !m.is_null()) {
        out.push_str(&format!("\nModel: {} ({})", m.get("label").and_then(Value::as_str).unwrap_or("?"), m.get("model").and_then(Value::as_str).unwrap_or("?")));
    }
    let packs = s.get("packs").and_then(Value::as_array).cloned().unwrap_or_default();
    if !packs.is_empty() {
        out.push_str(&format!("\nExtra credit packs (an admin buys one with llm_add_credit): {}", pack_list(&packs)));
    }
    let pending = s.get("pending_payments").and_then(Value::as_u64).unwrap_or(0);
    if pending > 0 {
        out.push_str(&format!("\nPayment pages opened and not paid yet: {pending} (a paid one is added within a minute)."));
    }
    out
}

#[tool_router]
impl Llm {
    fn new(b: Arc<Backend>) -> Self {
        Self { b, tool_router: Self::tool_router() }
    }

    #[tool(description = "LLM: the team's AI credit this month (limit, used, left, extra credit left) and the model in use.")]
    async fn llm_usage(&self) -> Result<String, String> {
        if !self.b.central.is_empty() {
            if let Ok(s) = self.b.central(reqwest::Method::GET, "/v1/status", None).await {
                return Ok(status_text(&s));
            }
        }
        let d = self.b.own_key().await?;
        let f = |k: &str| d.get(k).and_then(Value::as_f64).unwrap_or(0.0);
        Ok(format!(
            "LLM credit: {} left of {} ({}), used this month {}.",
            usd(f("limit_remaining")),
            usd(f("limit")),
            d.get("limit_reset").and_then(Value::as_str).unwrap_or("no reset"),
            usd(f("usage_monthly"))
        ))
    }

    #[tool(description = "LLM: the models this team may use (short name, label, price per million tokens in and out, notes); the current one is marked.")]
    async fn llm_models(&self) -> Result<String, String> {
        let s = self.b.central(reqwest::Method::GET, "/v1/status", None).await?;
        let models = s.get("models").and_then(Value::as_array).cloned().unwrap_or_default();
        if models.is_empty() {
            return Ok("no model list is set up for this team (the wagudesk operator sets it)".into());
        }
        let mut out = String::from("Models (price per million tokens: input / output):\n");
        for m in &models {
            let g = |k: &str| m.get(k).and_then(Value::as_str).unwrap_or("");
            let price = match self.b.price(g("model")).await {
                Some((i, o)) => format!("{i:.2} / {o:.2} USD"),
                None => "price unknown".into(),
            };
            out.push_str(&format!(
                "- {}{}: {} ({}), {price}{}\n",
                g("name"),
                if m.get("current").and_then(Value::as_bool) == Some(true) { " [current]" } else { "" },
                g("label"),
                g("model"),
                if g("note").is_empty() { String::new() } else { format!(". {}", g("note")) }
            ));
        }
        out.push_str("An admin changes it with llm_use_model; it applies to the next messages, no restart.");
        Ok(out)
    }

    #[tool(description = "LLM, admins only: switch the team's model (one of llm_models). Two calls: first without code (nothing changes; the answer is the exact change and a code); show it; then the same call with code and confirmed: true (the chat asks the user to confirm that call: don't also ask in text).")]
    async fn llm_use_model(&self, Extension(parts): Extension<http::request::Parts>, Parameters(a): Parameters<ModelArgs>) -> Result<String, String> {
        caller(&parts)?;
        let s = self.b.central(reqwest::Method::GET, "/v1/status", None).await?;
        let models = s.get("models").and_then(Value::as_array).cloned().unwrap_or_default();
        let want = a.model.trim().to_ascii_lowercase();
        let Some(m) = models.iter().find(|m| m.get("name").and_then(Value::as_str) == Some(want.as_str())) else {
            let names: Vec<&str> = models.iter().filter_map(|m| m.get("name").and_then(Value::as_str)).collect();
            return Err(format!("model {:?}: one of {}", a.model, names.join(", ")));
        };
        let cur = s.pointer("/model/name").and_then(Value::as_str).unwrap_or("");
        let label = m.get("label").and_then(Value::as_str).unwrap_or("");
        let id = m.get("model").and_then(Value::as_str).unwrap_or("");
        if cur == want {
            return Ok(format!("Already in use: {label} ({id})."));
        }
        let price = match self.b.price(id).await {
            Some((i, o)) => format!(" Price per million tokens: {i:.2} USD in, {o:.2} USD out."),
            None => String::new(),
        };
        let change = format!(
            "The team's model: {} -> {label} ({id}).{price}",
            s.pointer("/model/label").and_then(Value::as_str).unwrap_or("?")
        );
        let k = code(&["model", &want, cur]);
        match gate(&parts, "llm_use_model", &change, &k, a.code.as_deref(), a.confirmed, "It applies to everyone in the team, from the next message; a dearer model uses the credit faster.", false)? {
            Gate::Ask(t) => Ok(t),
            Gate::Go(c) => {
                let s = self.b.central(reqwest::Method::POST, "/v1/model", Some(json!({ "name": want, "by": c.login }))).await?;
                tracing::info!(login = c.login, model = want, "model changed");
                Ok(format!("Done: the team now uses {label} ({id}), from the next message.\n\n{}", status_text(&s)))
            }
        }
    }

    #[tool(description = "LLM, admins only: buy extra AI credit for the team, kept until used, on top of the monthly credit. Give `pack` (the packs are in llm_usage). Two calls: first without code (nothing happens; the answer is the exact purchase and a code); show it; then the same call with code and confirmed: true (the chat asks the user to confirm that call: don't also ask in text), which returns a Stripe payment link (valid one hour) to give the user. The credit is added as soon as the payment is confirmed. (wagudesk's superadmins add `usd` without paying.)")]
    async fn llm_add_credit(&self, Extension(parts): Extension<http::request::Parts>, Parameters(a): Parameters<CreditArgs>) -> Result<String, String> {
        let c = caller(&parts)?;
        let s = self.b.central(reqwest::Method::GET, &format!("/v1/status?email={}", urlencode(&c.email)), None).await?;
        let f = |k: &str| s.get(k).and_then(Value::as_f64).unwrap_or(0.0);
        let packs = s.get("packs").and_then(Value::as_array).cloned().unwrap_or_default();
        let pack = a.pack.as_deref().map(|p| p.trim().to_ascii_lowercase()).filter(|p| !p.is_empty());
        let pack = match pack {
            Some(p) => Some(packs.iter().find(|x| x.get("name").and_then(Value::as_str) == Some(p.as_str())).cloned().ok_or_else(|| format!("pack {p:?}: one of {}", pack_list(&packs)))?),
            None => None,
        };
        // wagudesk's superadmins: free, any amount up to the maximum.
        if s.get("free_credit").and_then(Value::as_bool) == Some(true) {
            let max = s.get("max_credit_usd").and_then(Value::as_f64).unwrap_or(50.0);
            let amount = a.usd.or_else(|| pack.as_ref().and_then(|p| p.get("credit_usd").and_then(Value::as_f64))).ok_or("usd: how much (superadmin: no payment)")?;
            if !(amount.is_finite() && amount >= 1.0 && amount <= max) {
                return Err(format!("usd: from 1 to {max} at a time"));
            }
            let amount = (amount * 100.0).round() / 100.0;
            let change = format!(
                "Add {} of extra AI credit to the team, free (superadmin {}).\n  now: {} left this month, extra credit {}\n  after: {} left this month, extra credit {}",
                usd(amount),
                c.email,
                usd(f("remaining")),
                usd(f("extra_left")),
                usd(f("remaining") + amount),
                usd(f("extra_left") + amount)
            );
            // Bound to the state too: once added, the same code does not add again.
            let k = code(&["credit", &format!("{amount:.2}"), &format!("{:.2}", f("limit")), &format!("{:.2}", f("extra_left"))]);
            return match gate(&parts, "llm_add_credit", &change, &k, a.code.as_deref(), a.confirmed, "No payment: superadmins only.", true)? {
                Gate::Ask(t) => Ok(t),
                Gate::Go(c) => {
                    let s = self.b.central(reqwest::Method::POST, "/v1/credit", Some(json!({ "usd": amount, "by": c.login, "email": c.email }))).await?;
                    self.b.forget_credit();
                    tracing::info!(login = c.login, usd = amount, "free extra credit added");
                    Ok(format!("Done: {} added.\n\n{}", usd(amount), status_text(&s)))
                }
            };
        }
        let Some(pack) = pack else {
            if packs.is_empty() {
                return Err("no credit pack is on sale yet (the wagudesk operator sets them)".into());
            }
            return Err(format!("which pack? pack: one of {}", pack_list(&packs)));
        };
        let g = |k: &str| pack.get(k).and_then(Value::as_f64).unwrap_or(0.0);
        let name = pack.get("name").and_then(Value::as_str).unwrap_or("");
        let change = format!(
            "Buy the pack \"{name}\": {} of extra AI credit for {:.2} CHF, paid on Stripe's secure page (card, TWINT…).\n  now: {} left this month, extra credit {}\n  once paid: {} left this month, extra credit {}",
            usd(g("credit_usd")),
            g("price_chf"),
            usd(f("remaining")),
            usd(f("extra_left")),
            usd(f("remaining") + g("credit_usd")),
            usd(f("extra_left") + g("credit_usd"))
        );
        let k = code(&["buy", name, &format!("{:.2}", g("price_chf")), &format!("{:.2}", g("credit_usd"))]);
        match gate(&parts, "llm_add_credit", &change, &k, a.code.as_deref(), a.confirmed, "The yes only opens the payment page: nothing is charged until the user pays there.", false)? {
            Gate::Ask(t) => Ok(t),
            Gate::Go(c) => {
                let r = self.b.central(reqwest::Method::POST, "/v1/checkout", Some(json!({ "pack": name, "by": c.login, "email": c.email }))).await?;
                let url = r.get("url").and_then(Value::as_str).unwrap_or("");
                tracing::info!(login = c.login, pack = name, "checkout opened");
                Ok(format!(
                    "Payment page (valid one hour): {url}\n\nGive this link to the user as is. Once the payment is confirmed, {} of credit is added within a minute (llm_usage shows it, and the credit at the top of the chat). Nothing is added if the page is closed without paying.",
                    usd(g("credit_usd"))
                ))
            }
        }
    }
}

fn pack_list(packs: &[Value]) -> String {
    packs
        .iter()
        .map(|p| {
            format!(
                "{} ({} for {:.2} CHF)",
                p.get("name").and_then(Value::as_str).unwrap_or("?"),
                usd(p.get("credit_usd").and_then(Value::as_f64).unwrap_or(0.0)),
                p.get("price_chf").and_then(Value::as_f64).unwrap_or(0.0)
            )
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn urlencode(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

#[tool_handler]
impl ServerHandler for Llm {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
    }
}

// ---------- the gateway's credit ----------

fn internal_ok(headers: &HeaderMap) -> bool {
    let Some(k) = std::env::var("INTERNAL_KEY").ok().filter(|k| k.len() >= 32) else { return false };
    let got = headers.get("x-wgd-internal-key").and_then(|v| v.to_str().ok()).unwrap_or("");
    got.len() == k.len() && got.bytes().zip(k.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// `GET /internal/credit`, for the gateway (the chat page shows it). Only
/// the figures, never the key. 404 when the LLM is not OpenRouter.
async fn credit(axum::extract::State(b): axum::extract::State<Arc<Backend>>, headers: HeaderMap) -> Response {
    if !internal_ok(&headers) {
        return (StatusCode::FORBIDDEN, "internal only").into_response();
    }
    match b.credit_json().await {
        Ok(Some(body)) => ([(axum::http::header::CONTENT_TYPE, "application/json")], body).into_response(),
        Ok(None) => (StatusCode::NOT_FOUND, "no credit to show: the LLM is not OpenRouter").into_response(),
        Err(e) => {
            tracing::warn!("credit: {e}");
            (StatusCode::BAD_GATEWAY, "OpenRouter unreachable").into_response()
        }
    }
}

#[tokio::main]
pub async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();
    let env = |k: &str| std::env::var(k).unwrap_or_default().trim().to_string();
    let listen = std::env::var("LISTEN").unwrap_or_else(|_| "0.0.0.0:8000".into());
    let b = Arc::new(Backend {
        http: reqwest::Client::builder().user_agent("wagudesk-mcp-llm").build()?,
        base: Some(env("LLM_BASE_URL")).filter(|u| !u.is_empty()).unwrap_or_else(|| "https://openrouter.ai/api/v1".into()).trim_end_matches('/').to_string(),
        key: env("LLM_API_KEY"),
        central: env("WGD_LLM_URL").trim_end_matches('/').to_string(),
        central_key: env("WGD_LLM_KEY"),
        prices: Mutex::new(None),
        credit: Mutex::new(None),
    });
    if b.central.is_empty() {
        tracing::warn!("no WGD_LLM_URL: usage only, no credit or model changes");
    }
    let mut config = StreamableHttpServerConfig::default();
    config.allowed_hosts = vec!["mcp-llm".into(), "mcp-llm:8000".into(), "localhost".into(), "127.0.0.1".into()];
    let tb = b.clone();
    let service = StreamableHttpService::new(move || Ok(Llm::new(tb.clone())), Arc::new(LocalSessionManager::default()), config);
    let app = axum::Router::new()
        .route_service("/mcp", service)
        .layer(middleware::from_fn(auth))
        .route("/internal/credit", axum::routing::get(credit).with_state(b))
        .route("/health", axum::routing::get(|| async { "ok" }));
    let listener = tokio::net::TcpListener::bind(&listen).await?;
    tracing::info!("mcp-llm listening on http://{listen}");
    axum::serve(listener, app).await?;
    Ok(())
}
