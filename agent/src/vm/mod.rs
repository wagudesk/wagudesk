//! The code workspace (module `code`): a Linux VM (unkernel, a fixed Alpine
//! image) that runs in the user's chat page, which the assistant drives
//! with the vm_* tools. Nothing runs here and nothing of it is stored here:
//! its files stay in the user's browser (OPFS) until they reset it; the
//! base image is cached there too (sw.js). (Was the mcp-vm server.)
//!
//! - `/mcp/vm`     MCP (streamable HTTP): the vm_* tools. The agent's own
//!                 client calls it on loopback with the member's bearer
//!                 (tools.rs adds it as the server `code`); the gateway
//!                 drops Authorization, so nothing else gets in.
//! - `/vm/bridge`  WebSocket of the user's page (hub.rs): the tool calls go
//!                 there and come back. `/vm/wisp/` the VM's network (WISP,
//!                 under an egress policy; `git.internal` is mcp-git:
//!                 gitlink.rs). Both signed in by the gateway, like the API.
//! - `/vm/*`       the frame's files (AGENT_VM_DIR: frame.html, unkernel,
//!                 xterm, the image), with the frame's own CSP.

mod gitlink;
mod hub;
pub(crate) mod policy;
mod wisp;

use crate::{App, Member};
use axum::{
    extract::{Request, State, WebSocketUpgrade},
    http::{HeaderMap, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    Router,
};
use rmcp::{
    handler::server::{router::tool::ToolRouter, tool::Extension, wrapper::Parameters},
    model::{ServerCapabilities, ServerConfig},
    tool, tool_handler, tool_router,
    transport::streamable_http_server::{session::local::LocalSessionManager, StreamableHttpServerConfig, StreamableHttpService},
    ServerHandler,
};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

/// The workspace's parts, when it is on (AGENT_VM=on).
pub struct Workspace {
    hub: Arc<hub::Hub>,
    egress: Arc<policy::Egress>,
    /// git.internal (mcp-git), when GIT_URL is set.
    git: Option<Arc<gitlink::GitRoute>>,
    /// The frame's files.
    root: PathBuf,
    /// This server's own MCP endpoint, for its client (tools.rs).
    pub mcp_url: String,
}

impl Workspace {
    /// From the environment: AGENT_VM (on), AGENT_VM_DIR (default /srv/vm),
    /// GIT_URL, INTERNAL_KEY (gitlink.rs), PUBLIC_HOSTS and WISP_DENY (what
    /// the VM may never reach, besides private ranges). None when off.
    pub async fn from_env(listen: &str) -> Option<Arc<Self>> {
        if std::env::var("AGENT_VM").ok().as_deref().map(str::trim) != Some("on") {
            return None;
        }
        let public: Vec<String> = std::env::var("PUBLIC_HOSTS").unwrap_or_default().split(',').map(|h| h.trim().to_string()).filter(|h| !h.is_empty()).collect();
        let egress = Arc::new(policy::Egress { allow_private: false, deny: egress_deny(&public).await });
        let git = gitlink::git_addr().map(|addr| {
            tracing::info!("vm: git.internal -> {addr}");
            Arc::new(gitlink::GitRoute { addr })
        });
        let port = listen.rsplit_once(':').map_or("3000", |(_, p)| p);
        Some(Arc::new(Self {
            hub: Arc::new(hub::Hub::default()),
            egress,
            git,
            root: std::env::var("AGENT_VM_DIR").ok().filter(|s| !s.is_empty()).map_or_else(|| PathBuf::from("/srv/vm"), PathBuf::from),
            mcp_url: format!("http://127.0.0.1:{port}/mcp/vm"),
        }))
    }
}

/// What the VM may never reach besides private ranges: this server itself.
/// Inside a container `own_addresses` only sees the container's (private)
/// addresses, while traffic to the server's public address comes back to
/// the host: deny the addresses of its public names (resolved now) and
/// WISP_DENY (comma-separated CIDRs).
pub(crate) async fn egress_deny(public_hosts: &[String]) -> Vec<ipnet::IpNet> {
    let mut deny = policy::own_addresses();
    for h in public_hosts {
        let name = h.split(':').next().unwrap_or(h);
        match tokio::net::lookup_host((name, 443)).await {
            Ok(addrs) => deny.extend(addrs.map(|a| ipnet::IpNet::from(a.ip()))),
            Err(e) => tracing::warn!("vm egress: cannot resolve {name}: {e}"),
        }
    }
    for c in std::env::var("WISP_DENY").unwrap_or_default().split(',').map(str::trim).filter(|c| !c.is_empty()) {
        match c.parse::<ipnet::IpNet>().or_else(|_| c.parse::<std::net::IpAddr>().map(ipnet::IpNet::from)) {
            Ok(n) => deny.push(n),
            Err(_) => tracing::warn!("WISP_DENY: not a CIDR: {c}"),
        }
    }
    tracing::info!("vm egress: private ranges and {:?} denied", deny);
    deny
}

const FRAME_CSP: &str = "default-src 'self'; script-src 'self' 'wasm-unsafe-eval' blob:; worker-src 'self' blob:; \
    connect-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; font-src 'self' data:; \
    object-src 'none'; base-uri 'none'; form-action 'none'; frame-ancestors 'self'";

/// The workspace's routes (none when it is off).
pub fn router(app: Arc<App>) -> Router {
    let Some(ws) = app.vm.clone() else { return Router::new() };
    use axum::http::{HeaderName, HeaderValue};
    use tower_http::{services::ServeDir, set_header::SetResponseHeaderLayer};
    let header = |name: &'static str, value: &'static str| SetResponseHeaderLayer::overriding(HeaderName::from_static(name), HeaderValue::from_static(value));
    let mut config = StreamableHttpServerConfig::default();
    config.allowed_hosts = vec!["127.0.0.1".into(), "localhost".into()];
    let service = {
        let hub = ws.hub.clone();
        StreamableHttpService::new(move || Ok(Tools::new(hub.clone())), Arc::new(LocalSessionManager::default()), config)
    };
    let mcp = Router::new().route_service("/mcp/vm", service).layer(middleware::from_fn_with_state(app.clone(), auth));
    let page = Router::new()
        .route("/vm/bridge", axum::routing::get(bridge))
        .route("/vm/wisp/", axum::routing::get(wisp_upgrade))
        .with_state(app)
        .nest_service("/vm", ServeDir::new(&ws.root))
        // Shared memory for the VM's CPUs: cross-origin isolated, like the page.
        .layer(header("cross-origin-opener-policy", "same-origin"))
        .layer(header("cross-origin-embedder-policy", "require-corp"))
        .layer(header("cross-origin-resource-policy", "same-origin"))
        .layer(header("x-content-type-options", "nosniff"))
        .layer(header("cache-control", "no-cache"))
        // The frame's policy: everything from here; WebAssembly (unkernel's
        // JIT) and its blob: workers; embedded by the chat page only.
        .layer(header("content-security-policy", FRAME_CSP));
    mcp.merge(page)
}

/// The bearer of a member (the one wgd gives them for the MCP servers): the
/// agent's own MCP servers (this one, memory) take only that.
pub(crate) async fn auth(State(app): State<Arc<App>>, mut req: Request, next: Next) -> Response {
    let bearer = req
        .headers()
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::trim)
        .unwrap_or("");
    let same = |a: &str, b: &str| a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0;
    let member = (!bearer.is_empty()).then(|| app.members.get().iter().find(|m| !m.bearer.is_empty() && same(&m.bearer, bearer)).cloned()).flatten();
    match member {
        Some(m) => {
            req.extensions_mut().insert(m);
            next.run(req).await
        }
        None => (StatusCode::UNAUTHORIZED, "bearer required").into_response(),
    }
}

/// The `Origin` (if any) names this very host: a WebSocket from another site is refused.
fn same_origin(headers: &HeaderMap) -> bool {
    let Some(origin) = headers.get(axum::http::header::ORIGIN) else { return true };
    let Some(host) = headers.get(axum::http::header::HOST).and_then(|h| h.to_str().ok()) else { return false };
    let Ok(origin) = origin.to_str() else { return false };
    let Some((_, rest)) = origin.split_once("://") else { return false };
    rest.trim_end_matches('/').eq_ignore_ascii_case(host)
}

/// A member, signed in by the gateway, from this very site.
fn signed_in(app: &App, headers: &HeaderMap) -> Result<Member, Response> {
    if !same_origin(headers) {
        return Err((StatusCode::FORBIDDEN, "same origin only").into_response());
    }
    crate::api::who(app, headers)
}

/// The page's WebSocket: the assistant's calls for this member's machine.
async fn bridge(State(app): State<Arc<App>>, headers: HeaderMap, ws: WebSocketUpgrade) -> Response {
    let m = match signed_in(&app, &headers) {
        Ok(m) => m,
        Err(r) => return r,
    };
    let hub = app.vm.as_ref().expect("routes only when on").hub.clone();
    // Files the assistant writes come through here: room for them.
    ws.max_message_size(8 << 20).on_upgrade(move |socket| hub.serve(m.login, socket))
}

/// The VM's network: its TCP connections, under the egress policy.
async fn wisp_upgrade(State(app): State<Arc<App>>, headers: HeaderMap, ws: WebSocketUpgrade) -> Response {
    if let Err(r) = signed_in(&app, &headers) {
        return r;
    }
    let vm = app.vm.as_ref().expect("routes only when on");
    let internal = vm.git.clone().map(|g| g as Arc<dyn wisp::Internal>);
    let session = wisp::Session { egress: vm.egress.clone(), internal };
    ws.on_upgrade(move |socket| wisp::serve(socket, session))
}

#[derive(Clone)]
struct Tools {
    hub: Arc<hub::Hub>,
    #[allow(dead_code)]
    tool_router: ToolRouter<Self>,
}

fn caller(parts: &axum::http::request::Parts) -> Result<Member, String> {
    parts.extensions.get::<Member>().cloned().ok_or_else(|| "unauthenticated caller".to_string())
}

/// Alpine package names only (they end up in an `apk add` command line).
fn valid_package(p: &str) -> bool {
    !p.is_empty() && p.len() <= 100 && p.chars().next().is_some_and(|c| c.is_ascii_alphanumeric()) && p.chars().all(|c| c.is_ascii_alphanumeric() || "._+-".contains(c))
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

type Parts = axum::http::request::Parts;

#[tool_router]
impl Tools {
    fn new(hub: Arc<hub::Hub>) -> Self {
        Self { hub, tool_router: Self::tool_router() }
    }

    async fn call(&self, parts: &Parts, op: &str, args: Value, timeout: Duration) -> Result<String, String> {
        let c = caller(parts)?;
        tracing::info!(login = c.login, op, "vm call");
        self.hub.call(&c.login, op, args, timeout).await.map(text)
    }

    #[tool(description = "Start (or reuse) the code workspace: a Linux machine (Alpine, aarch64) running in the user's own browser, in their chat page. If it already runs it is reused as it is. Its files (~/work, installed packages) are kept in the user's browser between sessions and page reloads, until the user presses \"Réinitialiser\"; running programs do not survive a reload. Kept only in that browser: commit and push your work before finishing. Optionally installs extra Alpine packages and clones a public git repository (into ~/work, or ~/work/<name> when ~/work is not empty; the team's own repositories: vm_git_clone). The user can watch it with the Terminal button of the chat page.")]
    async fn vm_use(&self, Extension(parts): Extension<Parts>, Parameters(a): Parameters<UseArgs>) -> Result<String, String> {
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
    async fn vm_exec(&self, Extension(parts): Extension<Parts>, Parameters(a): Parameters<ExecArgs>) -> Result<String, String> {
        let t = a.timeout_s.unwrap_or(120).clamp(1, 600);
        self.call(&parts, "exec", json!({ "command": a.command, "cwd": a.cwd, "timeoutMs": t * 1000 }), Duration::from_secs(t + 15)).await
    }

    #[tool(description = "Read a text file of the code workspace (at most 256 KiB).")]
    async fn vm_read(&self, Extension(parts): Extension<Parts>, Parameters(a): Parameters<PathArgs>) -> Result<String, String> {
        self.call(&parts, "read", json!({ "path": a.path }), Duration::from_secs(60)).await
    }

    #[tool(description = "Create a file in the code workspace, or replace it entirely. Prefer vm_replace to change part of an existing file.")]
    async fn vm_write(&self, Extension(parts): Extension<Parts>, Parameters(a): Parameters<WriteArgs>) -> Result<String, String> {
        self.call(&parts, "write", json!({ "path": a.path, "content": a.content }), Duration::from_secs(60)).await
    }

    #[tool(description = "Replace one exact passage of a file in the code workspace. `old` must be copied exactly from vm_read and appear exactly once.")]
    async fn vm_replace(&self, Extension(parts): Extension<Parts>, Parameters(a): Parameters<ReplaceArgs>) -> Result<String, String> {
        self.call(&parts, "replace", json!({ "path": a.path, "old": a.old, "new": a.new }), Duration::from_secs(60)).await
    }

    #[tool(description = "Clone one of the team's repositories (server Git: repo_list) into ~/work/<folder> of the code workspace, on a branch, with git access as the user: commit there, then `git push` saves the work in the team's repository, under its rules (protected branches; for the website, its branch wagu/<proposal id> must still build: a push that breaks the site is refused with the reason). Hugo is installed: `hugo` in sites/main builds the site to check. The access lasts 8 hours: call it again on the same folder to renew it (also fetches).")]
    async fn vm_git_clone(&self, Extension(parts): Extension<Parts>, Parameters(a): Parameters<CloneArgs>) -> Result<String, String> {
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
        if out.starts_with("exit 0") {
            Ok(out)
        } else {
            Err(out)
        }
    }

    #[tool(description = "Stop the code workspace machine. Its files stay in the user's browser: the next vm_use starts it again with them.")]
    async fn vm_stop(&self, Extension(parts): Extension<Parts>, Parameters(_): Parameters<NoArgs>) -> Result<String, String> {
        self.call(&parts, "stop", json!({}), Duration::from_secs(30)).await
    }

    #[tool(description = "Whether the user's chat page is connected (needed for the code workspace) and the state of its machine.")]
    async fn vm_status(&self, Extension(parts): Extension<Parts>, Parameters(_): Parameters<NoArgs>) -> Result<String, String> {
        let c = caller(&parts)?;
        Ok(match self.hub.status(&c.login) {
            None => hub::NO_TAB.to_string(),
            Some((state, text)) => format!("page connected; machine: {state}{}", if text.is_empty() { String::new() } else { format!(" ({text})") }),
        })
    }
}

#[tool_handler]
impl ServerHandler for Tools {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
    }
}
