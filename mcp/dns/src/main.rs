//! mcp-dns — wagudesk MCP server: the customer's DNS zones.
//!
//! Its own container, beside mcp-site, mcp-compta and mcp-mail. Provider:
//! Infomaniak (ik.rs; DNS_PROVIDER names it, for others later).
//!
//! - Only the customer's zones (DNS_ZONES), even when the token sees more.
//! - Reads for everyone; writes (add, change, delete a record) for admins
//!   only, in two calls: without `code` the tool answers with exactly what
//!   will change and a code (a digest of the change and of the record as it
//!   is now); the user says yes; the same call with that code and
//!   `confirmed: true` applies it. Anything different gives another code.
//! - Never: NS, SOA, DS, DNSKEY records, nor the names in DNS_PROTECTED
//!   ("desk.wagu.lu", "*.desk.wagu.lu": what wagudesk itself runs on).
//!
//! - `/mcp`    MCP (streamable HTTP) for the agent (wgd-agent), also behind the public edge
//!             (`mcp-<id>.<domain>/dns/mcp`). Auth as mcp-site: a bearer
//!             per user, its SHA-256 in MCP_USERS_FILE.
//! - `/health` open.

mod ik;

use ik::{Infomaniak, Record};
use rmcp::{
    ServerHandler,
    handler::server::{router::tool::ToolRouter, tool::Extension, wrapper::Parameters},
    model::{ServerCapabilities, ServerConfig},
    tool, tool_handler, tool_router,
    transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService, session::local::LocalSessionManager},
};
use std::sync::Arc;

use axum::{
    extract::Request,
    http::StatusCode,
    middleware::{self, Next},
    response::{IntoResponse, Response},
};
use schemars::JsonSchema;
use serde::Deserialize;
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

/// Record types the assistant may write.
const WRITABLE: &[&str] = &["A", "AAAA", "CNAME", "MX", "TXT", "SRV", "CAA"];

struct Settings {
    zones: Vec<String>,
    protected: Vec<String>,
}

impl Settings {
    fn from_env() -> Self {
        let list = |k: &str| -> Vec<String> {
            std::env::var(k).unwrap_or_default().split(',').map(|s| s.trim().trim_end_matches('.').to_ascii_lowercase()).filter(|s| !s.is_empty()).collect()
        };
        Settings { zones: list("DNS_ZONES"), protected: list("DNS_PROTECTED") }
    }

    fn zone(&self, z: Option<&str>) -> Result<String, String> {
        match z.map(|z| z.trim().trim_end_matches('.').to_ascii_lowercase()).filter(|z| !z.is_empty()) {
            Some(z) if self.zones.contains(&z) => Ok(z),
            Some(z) => Err(format!("{z} is not one of this team's zones ({})", self.zones.join(", "))),
            None if self.zones.len() == 1 => Ok(self.zones[0].clone()),
            None if self.zones.is_empty() => Err("no DNS zone is set up for this team (the wagudesk operator adds them)".into()),
            None => Err(format!("which zone? zone: one of {}", self.zones.join(", "))),
        }
    }

    /// "desk.wagu.lu" protects that name; "*.desk.wagu.lu" every name under it.
    fn protected(&self, fqdn: &str) -> bool {
        self.protected.iter().any(|p| match p.strip_prefix("*.") {
            Some(base) => fqdn.ends_with(&format!(".{base}")),
            None => fqdn == p,
        })
    }
}

/// "www" | "@" | "" | "www.example.com" -> the API's relative name ("." for the apex) and the full name.
fn name_in(zone: &str, name: &str) -> Result<(String, String), String> {
    let n = name.trim().trim_end_matches('.').to_ascii_lowercase();
    let rel = if n.is_empty() || n == "@" || n == zone {
        String::new()
    } else if let Some(r) = n.strip_suffix(&format!(".{zone}")) {
        r.to_string()
    } else {
        n
    };
    if !rel.is_empty() && !rel.split('.').all(|l| !l.is_empty() && l.len() <= 63 && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '*')) {
        return Err(format!("name {name:?}: letters, digits, - and _ (labels separated by dots), or @ for the zone itself"));
    }
    Ok(if rel.is_empty() { (".".into(), zone.to_string()) } else { (rel.clone(), format!("{rel}.{zone}")) })
}

fn fqdn(zone: &str, r: &Record) -> String {
    if r.source == "." || r.source.is_empty() { zone.to_string() } else { format!("{}.{zone}", r.source) }
}

fn line(zone: &str, r: &Record) -> String {
    format!("#{} {} {} {} (ttl {})", r.id, fqdn(zone, r), r.kind, r.target, r.ttl)
}

/// The code for exactly this change, given the record as it is now.
fn code(parts: &[&str]) -> String {
    let mut h = Sha256::new();
    for p in parts {
        h.update(p.as_bytes());
        h.update([0u8]);
    }
    hex::encode(h.finalize())[..8].to_string()
}

#[derive(Deserialize, JsonSchema)]
struct ListArgs {
    /// Zone (domain), e.g. "example.com"; optional when the team has one.
    #[serde(default)]
    zone: Option<String>,
    /// Only this name ("www", "@" for the domain itself).
    #[serde(default)]
    name: Option<String>,
    /// Only this type (A, AAAA, CNAME, MX, TXT, …).
    #[serde(default, rename = "type")]
    kind: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct AddArgs {
    #[serde(default)]
    zone: Option<String>,
    /// Name in the zone: "www", "@" for the domain itself, "_dmarc", …
    name: String,
    /// A, AAAA, CNAME, MX, TXT, SRV or CAA.
    #[serde(rename = "type")]
    kind: String,
    /// The value: an IP, a host name, "10 mail.example.com" for MX, the text for TXT.
    target: String,
    /// Seconds (60 to 86400, default 3600).
    #[serde(default)]
    ttl: Option<u32>,
    /// The code the previous call (without code) gave for exactly this change.
    #[serde(default)]
    code: Option<String>,
    /// true only after the user said yes to the change shown.
    #[serde(default)]
    confirmed: bool,
}

#[derive(Deserialize, JsonSchema)]
struct UpdateArgs {
    #[serde(default)]
    zone: Option<String>,
    /// The record's id (#… in dns_records).
    id: u64,
    /// New value (default: unchanged).
    #[serde(default)]
    target: Option<String>,
    /// New TTL in seconds (default: unchanged).
    #[serde(default)]
    ttl: Option<u32>,
    #[serde(default)]
    code: Option<String>,
    #[serde(default)]
    confirmed: bool,
}

#[derive(Deserialize, JsonSchema)]
struct DeleteArgs {
    #[serde(default)]
    zone: Option<String>,
    /// The record's id (#… in dns_records).
    id: u64,
    #[serde(default)]
    code: Option<String>,
    #[serde(default)]
    confirmed: bool,
}

#[derive(Clone)]
struct Dns {
    api: Arc<Infomaniak>,
    settings: Arc<Settings>,
    #[allow(dead_code)]
    tool_router: ToolRouter<Self>,
}

enum Gate {
    Go,
    Ask(String),
}

#[tool_router]
impl Dns {
    fn new(api: Arc<Infomaniak>, settings: Arc<Settings>) -> Self {
        Self { api, settings, tool_router: Self::tool_router() }
    }

    /// Writes: admins only, then the code/confirmed exchange.
    fn gate(&self, parts: &http::request::Parts, what: &str, change: &str, k: &str, given: Option<&str>, confirmed: bool) -> Result<Gate, String> {
        let c = caller(parts)?;
        if c.role != "admin" {
            return Err(format!("only an admin of the team may change the DNS ({} is {})", c.login, c.role));
        }
        let given = given.map(str::trim).unwrap_or("");
        if given == k && confirmed {
            tracing::info!(login = c.login, what, change, "dns write");
            return Ok(Gate::Go);
        }
        let why = if given.is_empty() {
            "Nothing changed yet."
        } else if given != k {
            "Nothing changed: the change (or the record) differs from the one the code was given for."
        } else {
            "Nothing changed: confirmed is not true."
        };
        Ok(Gate::Ask(format!(
            "{why} Show the user this change exactly and ask for an explicit yes:\n\n{change}\n\nThen call {what} again with the same fields, code: \"{k}\" and confirmed: true. DNS changes reach visitors within the TTL; a wrong record can take a site or the mail down."
        )))
    }

    async fn record(&self, zone: &str, id: u64) -> Result<Record, String> {
        self.api.records(zone).await?.into_iter().find(|r| r.id == id).ok_or_else(|| format!("no record #{id} in {zone} (dns_records lists them)"))
    }

    fn writable(&self, zone: &str, r_fqdn: &str, kind: &str) -> Result<(), String> {
        if !WRITABLE.contains(&kind) {
            return Err(format!("{kind} records are not changed from the assistant (only {})", WRITABLE.join(", ")));
        }
        if self.settings.protected(r_fqdn) {
            return Err(format!("{r_fqdn} is protected (wagudesk runs on it): the operator changes it, not the assistant"));
        }
        let _ = zone;
        Ok(())
    }

    #[tool(description = "DNS: the team's zones (domains) this assistant manages, and their record count.")]
    async fn dns_zones(&self) -> Result<String, String> {
        if self.settings.zones.is_empty() {
            return Ok("no DNS zone is set up for this team (the wagudesk operator adds them)".into());
        }
        let mut out = Vec::new();
        for z in &self.settings.zones {
            match self.api.records(z).await {
                Ok(r) => out.push(format!("{z}: {} records", r.len())),
                Err(e) => out.push(format!("{z}: {e}")),
            }
        }
        if !self.settings.protected.is_empty() {
            out.push(format!("protected (not changed from here): {}", self.settings.protected.join(", ")));
        }
        Ok(out.join("\n"))
    }

    #[tool(description = "DNS: the records of a zone (id, full name, type, value, TTL), optionally only one name or type.")]
    async fn dns_records(&self, Parameters(a): Parameters<ListArgs>) -> Result<String, String> {
        let zone = self.settings.zone(a.zone.as_deref())?;
        let want = a.name.as_deref().filter(|n| !n.trim().is_empty()).map(|n| name_in(&zone, n)).transpose()?;
        let kind = a.kind.as_deref().map(|k| k.trim().to_ascii_uppercase()).filter(|k| !k.is_empty());
        let mut recs: Vec<Record> = self
            .api
            .records(&zone)
            .await?
            .into_iter()
            .filter(|r| want.as_ref().is_none_or(|(_, f)| &fqdn(&zone, r) == f))
            .filter(|r| kind.as_ref().is_none_or(|k| &r.kind == k))
            .collect();
        recs.sort_by(|a, b| (a.source.split('.').rev().collect::<Vec<_>>(), &a.kind).cmp(&(b.source.split('.').rev().collect::<Vec<_>>(), &b.kind)));
        if recs.is_empty() {
            return Ok(format!("{zone}: no record matches"));
        }
        let mut out = format!("{zone}: {} record(s)\n", recs.len());
        for r in &recs {
            out.push_str(&line(&zone, r));
            if self.settings.protected(&fqdn(&zone, r)) || !WRITABLE.contains(&r.kind.as_str()) {
                out.push_str("  [read-only]");
            }
            out.push('\n');
        }
        Ok(out)
    }

    #[tool(description = "DNS, admins only: add a record (A, AAAA, CNAME, MX, TXT, SRV, CAA). Two calls: first without code (nothing changes; the answer is the exact change and a code); show it, ask for an explicit yes; then the same call with code and confirmed: true.")]
    async fn dns_add(&self, Extension(parts): Extension<http::request::Parts>, Parameters(a): Parameters<AddArgs>) -> Result<String, String> {
        let zone = self.settings.zone(a.zone.as_deref())?;
        let (rel, full) = name_in(&zone, &a.name)?;
        let kind = a.kind.trim().to_ascii_uppercase();
        self.writable(&zone, &full, &kind)?;
        let target = a.target.trim().to_string();
        if target.is_empty() {
            return Err("target is empty".into());
        }
        let ttl = a.ttl.unwrap_or(3600);
        if !(60..=86400).contains(&ttl) {
            return Err("ttl: 60 to 86400 seconds".into());
        }
        let existing: Vec<Record> = self.api.records(&zone).await?.into_iter().filter(|r| fqdn(&zone, r) == full).collect();
        if kind == "CNAME" && !existing.is_empty() {
            return Err(format!("{full} already has records ({}): a CNAME must be alone on its name", existing.iter().map(|r| r.kind.as_str()).collect::<Vec<_>>().join(", ")));
        }
        if let Some(c) = existing.iter().find(|r| r.kind == "CNAME") {
            return Err(format!("{full} is a CNAME (#{}): no other record on that name", c.id));
        }
        let mut change = format!("Add to {zone}: {full} {kind} {target} (ttl {ttl})");
        let same: Vec<String> = existing.iter().filter(|r| r.kind == kind).map(|r| line(&zone, r)).collect();
        if !same.is_empty() {
            change.push_str(&format!("\nAlready there, kept: {}", same.join("; ")));
        }
        let k = code(&["add", &zone, &full, &kind, &target, &ttl.to_string()]);
        match self.gate(&parts, "dns_add", &change, &k, a.code.as_deref(), a.confirmed)? {
            Gate::Ask(t) => Ok(t),
            Gate::Go => {
                let r = self.api.create(&zone, &rel, &kind, &target, ttl).await?;
                Ok(format!("Added: {}", line(&zone, &r)))
            }
        }
    }

    #[tool(description = "DNS, admins only: change a record's value or TTL (id from dns_records). Same two calls as dns_add: without code first, then code and confirmed: true after the user's yes.")]
    async fn dns_update(&self, Extension(parts): Extension<http::request::Parts>, Parameters(a): Parameters<UpdateArgs>) -> Result<String, String> {
        let zone = self.settings.zone(a.zone.as_deref())?;
        let r = self.record(&zone, a.id).await?;
        let full = fqdn(&zone, &r);
        self.writable(&zone, &full, &r.kind)?;
        let target = a.target.as_deref().map(str::trim).filter(|t| !t.is_empty()).unwrap_or(&r.target).to_string();
        let ttl = a.ttl.unwrap_or(r.ttl);
        if !(60..=86400).contains(&ttl) {
            return Err("ttl: 60 to 86400 seconds".into());
        }
        if target == r.target && ttl == r.ttl {
            return Ok(format!("Nothing to change: {}", line(&zone, &r)));
        }
        let change = format!("Change in {zone}: {full} {}\n  before: {} (ttl {})\n  after:  {target} (ttl {ttl})", r.kind, r.target, r.ttl);
        let k = code(&["update", &zone, &r.id.to_string(), &r.target, &r.ttl.to_string(), &target, &ttl.to_string()]);
        match self.gate(&parts, "dns_update", &change, &k, a.code.as_deref(), a.confirmed)? {
            Gate::Ask(t) => Ok(t),
            Gate::Go => {
                self.api.update(&zone, r.id, &target, ttl).await?;
                let now = self.record(&zone, r.id).await?;
                Ok(format!("Changed: {}", line(&zone, &now)))
            }
        }
    }

    #[tool(description = "DNS, admins only: delete a record (id from dns_records). Same two calls as dns_add: without code first, then code and confirmed: true after the user's yes.")]
    async fn dns_delete(&self, Extension(parts): Extension<http::request::Parts>, Parameters(a): Parameters<DeleteArgs>) -> Result<String, String> {
        let zone = self.settings.zone(a.zone.as_deref())?;
        let r = self.record(&zone, a.id).await?;
        let full = fqdn(&zone, &r);
        self.writable(&zone, &full, &r.kind)?;
        let change = format!("Delete from {zone}: {}", line(&zone, &r));
        let k = code(&["delete", &zone, &r.id.to_string(), &r.kind, &r.target, &r.ttl.to_string()]);
        match self.gate(&parts, "dns_delete", &change, &k, a.code.as_deref(), a.confirmed)? {
            Gate::Ask(t) => Ok(t),
            Gate::Go => {
                self.api.delete(&zone, r.id).await?;
                Ok(format!("Deleted: {}", line(&zone, &r)))
            }
        }
    }
}

#[tool_handler]
impl ServerHandler for Dns {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
    }
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();
    let listen = std::env::var("LISTEN").unwrap_or_else(|_| "0.0.0.0:8000".into());
    let provider = std::env::var("DNS_PROVIDER").unwrap_or_else(|_| "infomaniak".into());
    if provider != "infomaniak" {
        anyhow::bail!("DNS_PROVIDER {provider:?}: only infomaniak for now");
    }
    let base = std::env::var("DNS_API_URL").ok().filter(|u| !u.is_empty()).unwrap_or_else(|| "https://api.infomaniak.com".into());
    let api = Arc::new(Infomaniak::new(&base, &std::env::var("DNS_TOKEN").unwrap_or_default()));
    let settings = Arc::new(Settings::from_env());
    if !api.configured() || settings.zones.is_empty() {
        tracing::warn!("no DNS_TOKEN or DNS_ZONES: the tools answer \"not connected\"");
    } else {
        tracing::info!("zones: {} (protected: {})", settings.zones.join(", "), settings.protected.join(", "));
    }
    let mut config = StreamableHttpServerConfig::default();
    let mut hosts: Vec<String> = vec!["mcp-dns".into(), "mcp-dns:8000".into(), "localhost".into(), "127.0.0.1".into()];
    hosts.extend(std::env::var("PUBLIC_HOSTS").unwrap_or_default().split(',').map(|h| h.trim().to_string()).filter(|h| !h.is_empty()));
    config.allowed_hosts = hosts;
    let service = StreamableHttpService::new(move || Ok(Dns::new(api.clone(), settings.clone())), Arc::new(LocalSessionManager::default()), config);
    let app = axum::Router::new()
        .route_service("/mcp", service)
        .layer(middleware::from_fn(auth))
        .route("/health", axum::routing::get(|| async { "ok" }));
    let listener = tokio::net::TcpListener::bind(&listen).await?;
    tracing::info!("mcp-dns listening on http://{listen}");
    axum::serve(listener, app).await?;
    Ok(())
}
