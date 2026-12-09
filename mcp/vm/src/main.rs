//! mcp-vm — wagudesk MCP server: a code workspace in the user's own browser.
//!
//! The workspace is a Linux VM (unkernel, a fixed Alpine image) that runs in the user's chat page (IronClaw's WebUI, through the gateway:
//! `vm.js` + `frame.html`). This server relays the assistant's tool calls to
//! that page over a WebSocket and returns the answers. Nothing runs here and
//! nothing of it is stored here: its files stay in the user's browser (OPFS)
//! until they reset it; the base image is cached there too (sw.js).
//!
//! - `/mcp`     MCP (streamable HTTP) for IronClaw. Auth as mcp-site: a
//!              bearer per user, its SHA-256 in MCP_USERS_FILE
//!              ([{sha256, login, email, role}], re-read on each request).
//!              The only path the public edge exposes.
//! - `/bridge`  WebSocket of the user's page; `/wisp/` the VM's network (WISP,
//!              under an egress policy); both through the gateway only: it
//!              signs the user in, sets `X-Wgd-User` and the shared
//!              `X-Wgd-Bridge-Key` (BRIDGE_KEY here; checked when non-empty).
//!              In the VM, `git.internal` is mcp-git (gitlink.rs, vm_git_clone).
//! - `/health`  open.
//! - anything else: the page's files (VM_ROOT: vm.js, frame.html, unkernel,
//!   xterm, the image), cross-origin isolated, with the frame's own CSP.

mod gitlink;
mod hub;
mod policy;
mod wisp;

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
use tower_http::{services::ServeDir, set_header::SetResponseHeaderLayer};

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

#[derive(Clone)]
struct AppState {
    hub: Arc<Hub>,
    egress: Arc<policy::Egress>,
    /// git.internal (mcp-git), when GIT_URL is set.
    git: Option<Arc<gitlink::GitRoute>>,
}

/// Requests that must come through the gateway carry its key (when set).
fn from_gateway(headers: &HeaderMap) -> bool {
    match std::env::var("BRIDGE_KEY") {
        Ok(key) if !key.is_empty() => {
            let got = headers.get("x-wgd-bridge-key").and_then(|v| v.to_str().ok()).unwrap_or("");
            // Length first, then every byte: no early exit on the content.
            got.len() == key.len() && got.bytes().zip(key.bytes()).fold(0u8, |a, (x, y)| a | (x ^ y)) == 0
        }
        _ => true,
    }
}

/// The `Origin` (if any) names this very host: a WebSocket from another site is refused.
fn same_origin(headers: &HeaderMap) -> bool {
    let Some(origin) = headers.get(http::header::ORIGIN) else { return true };
    let Some(host) = headers.get(http::header::HOST).and_then(|h| h.to_str().ok()) else { return false };
    let Ok(origin) = origin.to_str() else { return false };
    let Some((_, rest)) = origin.split_once("://") else { return false };
    rest.trim_end_matches('/').eq_ignore_ascii_case(host)
}

/// The VM's network: its TCP connections, under the egress policy.
async fn wisp_upgrade(State(st): State<AppState>, headers: HeaderMap, ws: WebSocketUpgrade) -> Response {
    if !from_gateway(&headers) || !same_origin(&headers) {
        return (StatusCode::FORBIDDEN, "gateway only").into_response();
    }
    let internal = st.git.clone().map(|g| g as Arc<dyn wisp::Internal>);
    let session = wisp::Session { egress: st.egress.clone(), internal };
    ws.on_upgrade(move |socket| wisp::serve(socket, session))
}

/// The page's WebSocket, through the gateway (which signed the user in).
async fn bridge(State(st): State<AppState>, headers: HeaderMap, ws: WebSocketUpgrade) -> Response {
    if !from_gateway(&headers) || !same_origin(&headers) {
        return (StatusCode::FORBIDDEN, "gateway only").into_response();
    }
    let hub = st.hub.clone();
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
struct CloneArgs {
    /// A repository of the team (server Git: repo_list), e.g. "workspace" (the website).
    repo: String,
    /// The branch to work on (default: the repository's default branch). For the website: wagu/<proposal id>.
    #[serde(default)]
    branch: Option<String>,
    /// Folder under ~/work (default: the repository's name). If it is already a clone, its access is renewed and it is fetched.
    #[serde(default)]
    folder: Option<String>,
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

    #[tool(description = "Start (or reuse) the code workspace: a Linux machine (Alpine, aarch64) running in the user's own browser, in their chat page. If it already runs it is reused as it is. Its files (~/work, installed packages) are kept in the user's browser between sessions and page reloads, until the user presses \"Réinitialiser\"; running programs do not survive a reload. Kept only in that browser: commit and push your work before finishing. Optionally installs extra Alpine packages and clones a public git repository (into ~/work, or ~/work/<name> when ~/work is not empty; the team's own repositories: vm_git_clone). The user can watch it with the Terminal button of the chat page.")]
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

    #[tool(description = "Clone one of the team's repositories (server Git: repo_list) into ~/work/<folder> of the code workspace, on a branch, with git access as the user: commit there, then `git push` saves the work in the team's repository, under its rules (protected branches; for the website, its branch wagu/<proposal id> must still build: a push that breaks the site is refused with the reason). Hugo is installed: `hugo` in sites/main builds the site to check. The access lasts 8 hours: call it again on the same folder to renew it (also fetches).")]
    async fn vm_git_clone(&self, Extension(parts): Extension<http::request::Parts>, Parameters(a): Parameters<CloneArgs>) -> Result<String, String> {
        let c = caller(&parts)?;
        let safe = |s: &str, extra: &str| !s.is_empty() && s.len() <= 100 && !s.starts_with(['-', '.', '/']) && !s.contains("..") && s.chars().all(|ch| ch.is_ascii_alphanumeric() || extra.contains(ch));
        if !safe(&a.repo, "-_") {
            return Err(format!("not a repository name: {:?}", a.repo));
        }
        let branch = a.branch.unwrap_or_default();
        if !branch.is_empty() && !safe(&branch, "-_./") {
            return Err(format!("not a branch name: {branch:?}"));
        }
        let folder = a.folder.unwrap_or_else(|| a.repo.clone());
        if !safe(&folder, "-_./") {
            return Err(format!("folder: a path under ~/work, e.g. \"site\" (got {folder:?})"));
        }
        // What lands in a shell command: checked above, or made of safe characters here.
        let name: String = c.login.chars().filter(|ch| ch.is_ascii_alphanumeric() || "._-".contains(*ch)).collect();
        let email: String = c.email.chars().filter(|ch| ch.is_ascii_alphanumeric() || "._-+@".contains(*ch)).collect();
        let token = gitlink::token(&c.login, &c.email, &c.role, &a.repo).await?;
        let (host, ip, repo) = (gitlink::GIT_HOST, gitlink::GIT_INTERNAL_IP, &a.repo);
        let command = format!(
            "set -e\n\
             grep -q ' {host}$' /etc/hosts || echo '{ip} {host}' | sudo tee -a /etc/hosts >/dev/null\n\
             mkdir -p ~/work && cd ~/work\n\
             H='Authorization: Bearer {token}'\n\
             if [ -d '{folder}/.git' ]; then cd '{folder}'; git config http.extraHeader \"$H\"; git fetch -q --prune origin; echo 'access renewed, fetched'\n\
             else git -c http.extraHeader=\"$H\" clone -q 'http://{host}/r/{repo}' '{folder}'; cd '{folder}'; git config http.extraHeader \"$H\"; echo 'cloned into ~/work/{folder}'; fi\n\
             git config user.name '{name}'; git config user.email '{email}'; git config push.default current\n\
             if [ -n '{branch}' ]; then git switch -q '{branch}' 2>/dev/null || git switch -q -c '{branch}' --track 'origin/{branch}'; fi\n\
             git status -sb | head -1; git log -1 --format='last commit: %h %an: %s'"
        );
        let out = self.call(&parts, "exec", json!({ "command": command, "cwd": "/tmp", "timeoutMs": 300_000 }), Duration::from_secs(315)).await?;
        let out = out.replace(&token, "<token>");
        if out.starts_with("exit 0") { Ok(out) } else { Err(out) }
    }

    #[tool(description = "Stop the code workspace machine. Its files stay in the user's browser: the next vm_use starts it again with them.")]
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

const FRAME_CSP: &str = "default-src 'self'; script-src 'self' 'wasm-unsafe-eval' blob:; worker-src 'self' blob:; \
    connect-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; font-src 'self' data:; \
    object-src 'none'; base-uri 'none'; form-action 'none'; frame-ancestors 'self'";

/// What the VM may never reach besides private ranges: this server itself.
/// Inside a container `own_addresses` only sees the container's (private)
/// addresses, while traffic to the server's public address comes back to
/// the host: deny the addresses of this server's public names
/// (PUBLIC_HOSTS, resolved now) and WISP_DENY (comma-separated CIDRs).
async fn egress_deny(public_hosts: &[String]) -> Vec<ipnet::IpNet> {
    let mut deny = policy::own_addresses();
    for h in public_hosts {
        let name = h.split(':').next().unwrap_or(h);
        match tokio::net::lookup_host((name, 443)).await {
            Ok(addrs) => deny.extend(addrs.map(|a| ipnet::IpNet::from(a.ip()))),
            Err(e) => tracing::warn!("egress: cannot resolve {name}: {e}"),
        }
    }
    for c in std::env::var("WISP_DENY").unwrap_or_default().split(',').map(str::trim).filter(|c| !c.is_empty()) {
        match c.parse::<ipnet::IpNet>().or_else(|_| c.parse::<std::net::IpAddr>().map(ipnet::IpNet::from)) {
            Ok(n) => deny.push(n),
            Err(_) => tracing::warn!("WISP_DENY: not a CIDR: {c}"),
        }
    }
    tracing::info!("egress: private ranges and {:?} denied", deny);
    deny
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
    let public_hosts: Vec<String> = std::env::var("PUBLIC_HOSTS")
        .unwrap_or_default()
        .split(',')
        .map(|h| h.trim().to_string())
        .filter(|h| !h.is_empty())
        .collect();
    hosts.extend(public_hosts.iter().cloned());
    config.allowed_hosts = hosts;
    let service = {
        let hub = hub.clone();
        StreamableHttpService::new(move || Ok(Vm::new(hub.clone())), Arc::new(LocalSessionManager::default()), config)
    };
    let egress = Arc::new(policy::Egress { allow_private: false, deny: egress_deny(&public_hosts).await });
    let git = gitlink::git_addr().map(|addr| {
        tracing::info!("git.internal -> {addr}");
        Arc::new(gitlink::GitRoute { addr })
    });
    let root = std::env::var("VM_ROOT").unwrap_or_else(|_| "/srv/vm".into());
    let header = |name: &'static str, value: &'static str| {
        SetResponseHeaderLayer::overriding(http::HeaderName::from_static(name), http::HeaderValue::from_static(value))
    };
    let app = axum::Router::new()
        .route_service("/mcp", service)
        .layer(middleware::from_fn(auth))
        // After the layer: these are not bearer-checked (gateway, or open).
        .route("/bridge", axum::routing::get(bridge))
        .route("/wisp/", axum::routing::get(wisp_upgrade))
        .route("/health", axum::routing::get(|| async { "ok" }))
        .fallback_service(ServeDir::new(root))
        .with_state(AppState { hub, egress, git })
        // Shared memory for the VM's CPUs: cross-origin isolated, like the WebUI page.
        .layer(header("cross-origin-opener-policy", "same-origin"))
        .layer(header("cross-origin-embedder-policy", "require-corp"))
        .layer(header("cross-origin-resource-policy", "same-origin"))
        .layer(header("x-content-type-options", "nosniff"))
        // The frame's policy: everything from here; WebAssembly (unkernel's
        // JIT) and its blob: workers; embedded by the WebUI only.
        .layer(header("content-security-policy", FRAME_CSP));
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
