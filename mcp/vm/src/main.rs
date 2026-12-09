//! mcp-vm — wagudesk MCP server: a code workspace in the user's own browser.
//!
//! The workspace is a throwaway Linux VM (unkernel, a fixed Alpine image)
//! that runs in the user's chat page (IronClaw's WebUI, through the gateway:
//! `vm.js` + `frame.html`). This server relays the assistant's tool calls to
//! that page over a WebSocket and returns the answers. Nothing runs here, and
//! nothing is kept: every `vm_use` starts a fresh machine.
//!
//! - `/mcp`     MCP (streamable HTTP) for IronClaw. Auth as mcp-site: a
//!              bearer per user, its SHA-256 in MCP_USERS_FILE
//!              ([{sha256, login, email, role}], re-read on each request).
//! - `/bridge`  WebSocket of the user's page, reached through the gateway
//!              only: it sets `X-Wgd-User` (the signed-in login) and, when
//!              BRIDGE_KEY is set here, `X-Wgd-Bridge-Key`.
//! - `/health`  open.

mod hub;

use hub::Hub;
use rmcp::{
    handler::server::{router::tool::ToolRouter, tool::Extension, wrapper::Parameters},
    model::{ServerCapabilities, ServerConfig},
    tool, tool_handler, tool_router,
    transport::streamable_http_server::{
        session::local::LocalSessionManager, StreamableHttpServerConfig, StreamableHttpService,
    },
    ServerHandler,
};
use std::sync::Arc;
use std::time::Duration;

use axum::{
    extract::{Request, State, WebSocketUpgrade},
    http::{HeaderMap, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

/// The authenticated caller, put in the request extensions by `auth`.
#[derive(Debug, Clone, Deserialize)]
pub struct Caller {
    pub login: String,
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

/// The page's WebSocket, through the gateway (which signed the user in).
async fn bridge(State(hub): State<Arc<Hub>>, headers: HeaderMap, ws: WebSocketUpgrade) -> Response {
    if let Ok(key) = std::env::var("BRIDGE_KEY") {
        let got = headers.get("x-wgd-bridge-key").and_then(|v| v.to_str().ok()).unwrap_or("");
        if key.is_empty() || got.as_bytes() != key.as_bytes() {
            return (StatusCode::FORBIDDEN, "gateway only").into_response();
        }
    }
    let login = headers.get("x-wgd-user").and_then(|v| v.to_str().ok()).map(str::trim).unwrap_or("");
    if login.is_empty() {
        return (StatusCode::UNAUTHORIZED, "no signed-in user").into_response();
    }
    let login = login.to_string();
    // Files the assistant writes come through here: room for them.
    ws.max_message_size(8 << 20).on_upgrade(move |socket| hub.serve(login, socket))
}

#[derive(Clone)]
struct Vm {
    hub: Arc<Hub>,
    #[allow(dead_code)]
    tool_router: ToolRouter<Self>,
}

fn caller(parts: &http::request::Parts) -> Result<Caller, String> {
    parts.extensions.get::<Caller>().cloned().ok_or_else(|| "unauthenticated caller".to_string())
}

/// Alpine package names only (they end up in an `apk add` command line).
fn valid_package(p: &str) -> bool {
    !p.is_empty()
        && p.len() <= 100
        && p.chars().next().is_some_and(|c| c.is_ascii_alphanumeric())
        && p.chars().all(|c| c.is_ascii_alphanumeric() || "._+-".contains(c))
}

#[derive(Deserialize, JsonSchema)]
struct UseArgs {
    /// Extra Alpine packages to install (apk), e.g. ["nodejs", "npm"]. Already there: bash, git, openssh-client, ripgrep, hugo, less, nano.
    #[serde(default)]
    packages: Vec<String>,
    /// A git repository to clone into ~/work (https URL of a public repository).
    #[serde(default)]
    repo: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct ExecArgs {
    /// The command, run with `bash -c` as the user `user` (passwordless sudo). stdout and stderr are merged.
    command: String,
    /// Working directory (default: ~/work if it exists, else ~).
    #[serde(default)]
    cwd: Option<String>,
    /// Seconds before the command is stopped (default 120, at most 600).
    #[serde(default)]
    timeout_s: Option<u64>,
}

#[derive(Deserialize, JsonSchema)]
struct PathArgs {
    /// File path, absolute or relative to ~/work (or ~).
    path: String,
}

#[derive(Deserialize, JsonSchema)]
struct WriteArgs {
    /// File path, absolute or relative to ~/work (or ~). Parent directories are created.
    path: String,
    /// The whole new content of the file (text).
    content: String,
}

#[derive(Deserialize, JsonSchema)]
struct ReplaceArgs {
    /// File path, absolute or relative to ~/work (or ~).
    path: String,
    /// The exact passage to replace, copied from vm_read: it must appear exactly once.
    old: String,
    /// The new passage.
    new: String,
}

#[derive(Deserialize, JsonSchema)]
struct NoArgs {}

fn text(v: Value) -> String {
    match v {
        Value::String(s) => s,
        other => other.to_string(),
    }
}

#[tool_router]
impl Vm {
    fn new(hub: Arc<Hub>) -> Self {
        Self { hub, tool_router: Self::tool_router() }
    }

    async fn call(&self, parts: &http::request::Parts, op: &str, args: Value, timeout: Duration) -> Result<String, String> {
        let c = caller(parts)?;
        tracing::info!(login = c.login, op, "call");
        self.hub.call(&c.login, op, args, timeout).await.map(text)
    }

    #[tool(description = "Start a fresh code workspace: a Linux machine (Alpine, aarch64) running in the user's own browser, in their chat page. Any previous machine is thrown away first: NOTHING is kept between two vm_use (or when the user closes or reloads the page), so commit and push your work before finishing. Optionally installs extra Alpine packages and clones a public git repository into ~/work. The user can watch it with the Terminal button of the chat page.")]
    async fn vm_use(&self, Extension(parts): Extension<http::request::Parts>, Parameters(a): Parameters<UseArgs>) -> Result<String, String> {
        if let Some(bad) = a.packages.iter().find(|p| !valid_package(p)) {
            return Err(format!("not an Alpine package name: {bad:?}"));
        }
        if let Some(r) = &a.repo {
            if !r.starts_with("https://") || r.chars().any(|c| c.is_whitespace() || c == '\'' || c == '"') {
                return Err("repo must be an https:// git URL".into());
            }
        }
        self.call(&parts, "use", json!({ "packages": a.packages, "repo": a.repo }), Duration::from_secs(600)).await
    }

    #[tool(description = "Run a shell command in the code workspace (bash -c, as `user`, sudo without password). Returns the exit code and the output (stdout and stderr merged, long output cut in the middle). Use it for git, builds, tests, searches (rg), listing files.")]
    async fn vm_exec(&self, Extension(parts): Extension<http::request::Parts>, Parameters(a): Parameters<ExecArgs>) -> Result<String, String> {
        let t = a.timeout_s.unwrap_or(120).clamp(1, 600);
        self.call(&parts, "exec", json!({ "command": a.command, "cwd": a.cwd, "timeoutMs": t * 1000 }), Duration::from_secs(t + 15)).await
    }

    #[tool(description = "Read a text file of the code workspace (at most 256 KiB).")]
    async fn vm_read(&self, Extension(parts): Extension<http::request::Parts>, Parameters(a): Parameters<PathArgs>) -> Result<String, String> {
        self.call(&parts, "read", json!({ "path": a.path }), Duration::from_secs(60)).await
    }

    #[tool(description = "Create a file in the code workspace, or replace it entirely. Prefer vm_replace to change part of an existing file.")]
    async fn vm_write(&self, Extension(parts): Extension<http::request::Parts>, Parameters(a): Parameters<WriteArgs>) -> Result<String, String> {
        self.call(&parts, "write", json!({ "path": a.path, "content": a.content }), Duration::from_secs(60)).await
    }

    #[tool(description = "Replace one exact passage of a file in the code workspace. `old` must be copied exactly from vm_read and appear exactly once.")]
    async fn vm_replace(&self, Extension(parts): Extension<http::request::Parts>, Parameters(a): Parameters<ReplaceArgs>) -> Result<String, String> {
        self.call(&parts, "replace", json!({ "path": a.path, "old": a.old, "new": a.new }), Duration::from_secs(60)).await
    }

    #[tool(description = "Stop the code workspace and throw it away (everything not pushed is lost).")]
    async fn vm_stop(&self, Extension(parts): Extension<http::request::Parts>, Parameters(_): Parameters<NoArgs>) -> Result<String, String> {
        self.call(&parts, "stop", json!({}), Duration::from_secs(30)).await
    }

    #[tool(description = "Whether the user's chat page is connected (needed for the code workspace) and the state of its machine.")]
    async fn vm_status(&self, Extension(parts): Extension<http::request::Parts>, Parameters(_): Parameters<NoArgs>) -> Result<String, String> {
        let c = caller(&parts)?;
        Ok(match self.hub.status(&c.login) {
            None => hub::NO_TAB.to_string(),
            Some((state, text)) => format!("page connected; machine: {state}{}", if text.is_empty() { String::new() } else { format!(" ({text})") }),
        })
    }
}

#[tool_handler]
impl ServerHandler for Vm {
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
    let hub = Arc::new(Hub::default());
    let mut config = StreamableHttpServerConfig::default();
    // Host header: the public name through the edge (PUBLIC_HOSTS, comma
    // separated), or local names for tests.
    let mut hosts: Vec<String> = vec!["mcp-vm".into(), "mcp-vm:8000".into(), "localhost".into(), "127.0.0.1".into()];
    if let Ok(p) = std::env::var("PUBLIC_HOSTS") {
        hosts.extend(p.split(',').map(|h| h.trim().to_string()).filter(|h| !h.is_empty()));
    }
    config.allowed_hosts = hosts;
    let service = {
        let hub = hub.clone();
        StreamableHttpService::new(move || Ok(Vm::new(hub.clone())), Arc::new(LocalSessionManager::default()), config)
    };
    let app = axum::Router::new()
        .route_service("/mcp", service)
        .layer(middleware::from_fn(auth))
        // After the layer: /bridge (gateway auth) and /health are not bearer-checked.
        .route("/bridge", axum::routing::get(bridge))
        .route("/health", axum::routing::get(|| async { "ok" }))
        .with_state(hub);
    let addr: std::net::SocketAddr = listen.parse()?;
    match (std::env::var("TLS_CERT"), std::env::var("TLS_KEY")) {
        (Ok(cert), Ok(key)) => {
            #[allow(deprecated)]
            let _ = rustls::crypto::ring::default_provider().install_default();
            let tls = axum_server::tls_rustls::RustlsConfig::from_pem_file(cert, key).await?;
            tracing::info!("mcp-vm listening on https://{addr}");
            axum_server::bind_rustls(addr, tls).serve(app.into_make_service()).await?;
        }
        _ => {
            tracing::info!("mcp-vm listening on http://{addr} (no TLS_CERT/TLS_KEY)");
            axum_server::bind(addr).serve(app.into_make_service()).await?;
        }
    }
    Ok(())
}
