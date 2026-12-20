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
//! - `/vm/*`       the frame's files (AGENT_VM_DIR: frame.html, ops.js,
//!                 unkernel, xterm, the image), with the frame's own CSP.
//! - `/api/v1/threads/{id}/files/<uuid>` the files the assistant hands the
//!                 user (vm_get, vm/files.rs): their thread's owner only;
//!                 served through the chat's files route (crate::files).
//!
//! Binary files cross the bridge as base64 in its JSON frames, at most
//! FILE_MAX each way (vm_put, vm_get).

pub(crate) mod files;
mod gitlink;
mod hub;
pub(crate) mod jobs;
pub(crate) mod policy;
mod wisp;

use crate::{App, Member};
use axum::{
    extract::{Query, Request, State, WebSocketUpgrade},
    http::{HeaderMap, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    Router,
};
use rmcp::{
    handler::server::{router::tool::ToolRouter, tool::Extension, wrapper::Parameters},
    model::{ServerCapabilities, ServerConfig},
    model::RequestMetaObject,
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
use uuid::Uuid;

/// vm_put and vm_get: at most this many bytes per file.
pub const FILE_MAX: usize = 16 << 20;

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
    /// The server's machines (vm-runner), for the tasks nobody watches.
    runner: Arc<hub::Runner>,
    /// What the runner shows (`x-wgd-runner-key`); None: no runner.
    runner_key: Option<String>,
    /// Conversations may use the server machine (AGENT_VM_SERVER_CHAT=on,
    /// with a runner; docs/BACKGROUND.md §6b).
    server_chat: bool,
    /// Per conversation: the machine its last `vm_*` call used, to tell the
    /// model when the user switched it.
    last_host: std::sync::Mutex<std::collections::HashMap<Uuid, Host>>,
}

/// Where a call's machine is: the member's page, or the server (hub.rs).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Host {
    Tab,
    Server,
}

impl Host {
    fn parse(s: &str) -> Option<Host> {
        match s {
            "tab" => Some(Host::Tab),
            "server" => Some(Host::Server),
            _ => None,
        }
    }
    fn as_str(self) -> &'static str {
        match self {
            Host::Tab => "tab",
            Host::Server => "server",
        }
    }
}

/// The machine of a call (docs/BACKGROUND.md D3, §6b): a task nobody
/// watches (scheduled, background) always the server's; a conversation its
/// page's, or, when the team may (`server_chat`), its own choice, else its
/// owner's default.
fn choose(kind: Option<&str>, thread: Option<&str>, default: Option<&str>, server_chat: bool) -> Host {
    match kind {
        Some("scheduled" | "background") => Host::Server,
        _ if !server_chat => Host::Tab,
        _ => thread.and_then(Host::parse).or_else(|| default.and_then(Host::parse)).unwrap_or(Host::Tab),
    }
}

/// What the model is told on the first call after the user switched a
/// conversation's machine.
fn switch_note(to: Host) -> &'static str {
    match to {
        Host::Server => "NOTE: the user switched this conversation to the SERVER machine. Its files are not those of the browser machine used so far (exchange through git, or vm_put/vm_get); look in ~/work before you start, and vm_use if it is not started.\n\n",
        Host::Tab => "NOTE: the user switched this conversation to the machine in their BROWSER. Its files are not those of the server machine used so far (exchange through git, or vm_put/vm_get); look in ~/work before you start, and vm_use if it is not started.\n\n",
    }
}

impl Workspace {
    /// From the environment: AGENT_VM (on), AGENT_VM_DIR (default /srv/vm),
    /// GIT_URL, INTERNAL_KEY (gitlink.rs), PUBLIC_HOSTS and WISP_DENY (what
    /// the VM may never reach, besides private ranges), RUNNER_KEY (the
    /// vm-runner's, 32 characters at least; unset: no server machines).
    /// None when off.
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
        let chat = std::env::var("AGENT_VM_SERVER_CHAT").ok().as_deref().map(str::trim) == Some("on");
        let runner_key = std::env::var("RUNNER_KEY").ok().map(|k| k.trim().to_string()).filter(|k| {
            if !k.is_empty() && k.len() < 32 {
                tracing::warn!("RUNNER_KEY: under 32 characters, ignored (no server machines)");
            }
            k.len() >= 32
        });
        if chat && runner_key.is_none() {
            tracing::warn!("AGENT_VM_SERVER_CHAT=on without RUNNER_KEY: ignored (no server machines)");
        }
        Some(Arc::new(Self {
            hub: Arc::new(hub::Hub::default()),
            egress,
            git,
            root: std::env::var("AGENT_VM_DIR").ok().filter(|s| !s.is_empty()).map_or_else(|| PathBuf::from("/srv/vm"), PathBuf::from),
            mcp_url: format!("http://127.0.0.1:{port}/mcp/vm"),
            runner: Arc::default(),
            server_chat: chat && runner_key.is_some(),
            runner_key,
            last_host: Default::default(),
        }))
    }

    /// Conversations may use the server machine (docs/BACKGROUND.md §6b).
    pub fn server_chat(&self) -> bool {
        self.server_chat
    }

    /// Record the machine of a conversation's call; the note for the model
    /// when it is not the one its previous call used.
    fn note_switch(&self, thread: Uuid, host: Host) -> Option<&'static str> {
        let mut m = self.last_host.lock().unwrap();
        if m.len() > 10_000 {
            m.clear();
        }
        match m.insert(thread, host) {
            Some(before) if before != host => Some(switch_note(host)),
            _ => None,
        }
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
    let app_jobs = app.clone();
    use axum::http::{HeaderName, HeaderValue};
    use tower_http::{services::ServeDir, set_header::SetResponseHeaderLayer};
    let header = |name: &'static str, value: &'static str| SetResponseHeaderLayer::overriding(HeaderName::from_static(name), HeaderValue::from_static(value));
    let mut config = StreamableHttpServerConfig::default();
    config.allowed_hosts = vec!["127.0.0.1".into(), "localhost".into()];
    let service = {
        let (app, ws) = (app.clone(), ws.clone());
        StreamableHttpService::new(move || Ok(Tools::new(app.clone(), ws.clone())), Arc::new(LocalSessionManager::default()), config)
    };
    let mcp = Router::new().route_service("/mcp/vm", service).layer(middleware::from_fn_with_state(app.clone(), auth));
    // The page's view of the member's server machine (« Machine serveur »).
    let server = Router::new()
        .route("/api/v1/vm/server", axum::routing::get(server_info))
        .route("/api/v1/vm/server/reset", axum::routing::post(server_reset))
        .route("/api/v1/vm/server/op", axum::routing::post(server_op))
        .route("/api/v1/vm/host", axum::routing::get(host_get).put(host_put))
        .with_state(app.clone());
    let page = Router::new()
        .route("/vm/bridge", axum::routing::get(bridge))
        .route("/vm/wisp/", axum::routing::get(wisp_upgrade))
        .route("/vm/runner", axum::routing::get(runner_upgrade))
        .route("/vm/server/console", axum::routing::get(console_upgrade))
        .with_state(app)
        .nest_service("/vm", ServeDir::new(&ws.root))
        // Shared memory for the VM's CPUs: cross-origin isolated, like the page.
        .layer(header("cross-origin-opener-policy", "same-origin"))
        .layer(header("cross-origin-embedder-policy", "require-corp"))
        .layer(header("cross-origin-resource-policy", "same-origin"))
        .layer(header("x-content-type-options", "nosniff"))
        .layer(header("x-frame-options", "SAMEORIGIN"))
        .layer(header("cache-control", "no-cache"))
        // The frame's policy: everything from here; WebAssembly (unkernel's
        // JIT) and its blob: workers; embedded by the chat page only.
        .layer(header("content-security-policy", FRAME_CSP));
    mcp.merge(page).merge(server).merge(jobs::router(app_jobs))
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
    // Files come back through here (vm_get, base64): room for them.
    let max = FILE_MAX / 3 * 4 + (1 << 20);
    ws.max_message_size(max).max_frame_size(max).on_upgrade(move |socket| hub.serve(m.login, socket))
}

/// The VM's network: its TCP connections, under the egress policy.
async fn wisp_upgrade(State(app): State<Arc<App>>, headers: HeaderMap, ws: WebSocketUpgrade) -> Response {
    let vm = app.vm.as_ref().expect("routes only when on");
    // A member's page, or the vm-runner (its machines' network, the same policy).
    if !runner_key_ok(vm, &headers) {
        if let Err(r) = signed_in(&app, &headers) {
            return r;
        }
    }
    let internal = vm.git.clone().map(|g| g as Arc<dyn wisp::Internal>);
    let session = wisp::Session { egress: vm.egress.clone(), internal };
    ws.on_upgrade(move |socket| wisp::serve(socket, session))
}

/// The vm-runner's key, compared in constant time (no key set: never).
fn runner_key_ok(vm: &Workspace, headers: &HeaderMap) -> bool {
    let Some(key) = vm.runner_key.as_deref() else { return false };
    let given = headers.get("x-wgd-runner-key").and_then(|v| v.to_str().ok()).unwrap_or("");
    given.len() == key.len() && given.bytes().zip(key.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// The vm-runner's WebSocket (on the stack's network; its key, not a member).
async fn runner_upgrade(State(app): State<Arc<App>>, headers: HeaderMap, ws: WebSocketUpgrade) -> Response {
    let vm = app.vm.as_ref().expect("routes only when on");
    if !runner_key_ok(vm, &headers) {
        return (StatusCode::UNAUTHORIZED, "runner key required").into_response();
    }
    let runner = vm.runner.clone();
    let max = FILE_MAX / 3 * 4 + (1 << 20);
    ws.max_message_size(max).max_frame_size(max).on_upgrade(move |socket| runner.serve(socket))
}

#[derive(Deserialize)]
struct ConsoleQuery {
    cols: Option<u16>,
    rows: Option<u16>,
}

/// The page's console of the member's server machine (docs/BACKGROUND.md
/// §6b): the member signed in, from this very site, when the team may use
/// the server machine in conversations.
async fn console_upgrade(State(app): State<Arc<App>>, headers: HeaderMap, Query(q): Query<ConsoleQuery>, ws: WebSocketUpgrade) -> Response {
    let m = match signed_in(&app, &headers) {
        Ok(m) => m,
        Err(r) => return r,
    };
    let vm = app.vm.as_ref().expect("routes only when on");
    if !vm.server_chat {
        return (StatusCode::NOT_FOUND, "no server machine in conversations").into_response();
    }
    let runner = vm.runner.clone();
    let (cols, rows) = (q.cols.unwrap_or(80).clamp(20, 500), q.rows.unwrap_or(24).clamp(5, 200));
    ws.max_message_size(256 << 10).on_upgrade(move |socket| runner.console(m.login, socket, cols, rows))
}

#[derive(Clone)]
struct Tools {
    app: Arc<App>,
    hub: Arc<hub::Hub>,
    ws: Arc<Workspace>,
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
struct PutArgs {
    /// Where it goes in the machine: absolute, or relative to ~/work. Parent directories are created; an existing file is replaced.
    path: String,
    /// A file the user attached in the chat: its path as given in the conversation, /workspace/attachments/<thread>/<file>.
    #[serde(default)]
    attachment: Option<String>,
    /// Or the file's bytes, base64 (standard alphabet).
    #[serde(default)]
    base64: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct GetArgs {
    /// The file in the machine: absolute, or relative to ~/work.
    path: String,
    /// The name the user downloads it as (default: the file's own name).
    #[serde(default)]
    name: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct BgArgs {
    /// What it does, in a few words (vm_job lists the jobs with it).
    description: String,
    /// The command, run with `bash -c` as `user`.
    command: String,
    /// The output file (default ~/.wgd/jobs/<id>/out.log); relative: to ~/work. Replaced if it exists.
    #[serde(default)]
    outpath: Option<String>,
    /// Seconds before it is stopped (default 300, at most 3600).
    #[serde(default)]
    timeout_s: Option<u64>,
    /// A regular expression (grep -E): vm_job then returns only the matching lines, e.g. "error|warning|FAIL".
    #[serde(default)]
    filter: Option<String>,
    /// Working directory (default ~/work).
    #[serde(default)]
    cwd: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct JobArgs {
    /// The job's id (vm_exec_background's answer). None: the list of jobs.
    #[serde(default)]
    id: Option<String>,
    /// How many of the last lines of output (default 40, at most 500).
    #[serde(default)]
    lines: Option<u32>,
    /// Another filter for this look (grep -E); default: the job's own.
    #[serde(default)]
    filter: Option<String>,
    /// Stop the job if it still runs.
    #[serde(default)]
    stop: bool,
}

/// The name a downloaded file gets: `name`, else the path's last part; no
/// separators, quotes or control characters, 120 characters at most.
fn file_name(name: &str, path: &str) -> String {
    let n = if name.trim().is_empty() { path.trim_end_matches('/').rsplit('/').next().unwrap_or("") } else { name };
    let n: String = n.chars().map(|c| if c.is_control() || "/\\\"".contains(c) { '_' } else { c }).take(120).collect();
    let n = n.trim().trim_start_matches('.').trim();
    if n.is_empty() { "fichier".into() } else { n.to_string() }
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
    fn new(app: Arc<App>, ws: Arc<Workspace>) -> Self {
        Self { app, hub: ws.hub.clone(), ws, tool_router: Self::tool_router() }
    }

    /// Where this call's machine is, with its conversation (`choose`): a
    /// task nobody watches (scheduled, background) always on the server,
    /// even with the page open (two disks taken at random would make no
    /// sense); a conversation, its page's, or the server when the team may
    /// and the conversation (or its owner's default) says so.
    async fn host(&self, login: &str, meta: &RequestMetaObject) -> (Host, Option<Uuid>) {
        let t = self.app.calls.thread(login, meta);
        if t.is_none() && !self.ws.server_chat {
            return (Host::Tab, None);
        }
        match self.app.db.vm_choice(t, login).await {
            Ok((kind, thread, default)) => (choose(kind.as_deref(), thread.as_deref(), default.as_deref(), self.ws.server_chat), t),
            Err(e) => {
                tracing::warn!(?t, "vm host: {e:#}");
                (Host::Tab, t)
            }
        }
    }

    /// One operation on the given machine (tab or server).
    async fn route_on(&self, host: Host, login: &str, op: &str, args: Value, timeout: Duration) -> Result<Value, String> {
        match host {
            Host::Tab => self.hub.call(login, op, args, timeout).await,
            Host::Server if self.ws.runner_key.is_none() => Err(hub::NO_RUNNER.into()),
            Host::Server => self.ws.runner.call(login, op, args, timeout).await,
        }
    }

    /// One operation on the machine of this call; with the note for the
    /// model when the user switched the conversation's machine since its
    /// previous call.
    async fn route(&self, login: &str, meta: &RequestMetaObject, op: &str, args: Value, timeout: Duration) -> (Option<&'static str>, Result<Value, String>) {
        let (host, thread) = self.host(login, meta).await;
        let note = thread.and_then(|t| self.ws.note_switch(t, host));
        (note, self.route_on(host, login, op, args, timeout).await)
    }

    /// The caller and the thread this call comes from (tools::Calls).
    fn thread(&self, parts: &Parts, meta: &RequestMetaObject) -> Result<(Member, Uuid), String> {
        let c = caller(parts)?;
        let thread = self.app.calls.thread(&c.login, meta);
        thread.map(|t| (c, t)).ok_or_else(|| "this call is not part of a conversation: vm_get works from the chat only".to_string())
    }

    async fn call(&self, parts: &Parts, meta: &RequestMetaObject, op: &str, args: Value, timeout: Duration) -> Result<String, String> {
        let c = caller(parts)?;
        tracing::info!(login = c.login, op, "vm call");
        let (note, r) = self.route(&c.login, meta, op, args, timeout).await;
        let with = |s: String| note.map_or_else(|| s.clone(), |n| format!("{n}{s}"));
        r.map(text).map(with).map_err(with)
    }

    #[tool(description = "Start (or reuse) the code workspace: a Linux machine (Alpine, aarch64) running in the user's own browser, in their chat page (a scheduled or background task: a machine on the server instead, with its own files per member, kept between tasks; its first answer says which). If it already runs it is reused as it is. Its files (~/work, installed packages) are kept in the user's browser between sessions and page reloads, until the user presses \"Réinitialiser\"; running programs do not survive a reload. Kept only in that browser: commit and push your work before finishing. Optionally installs extra Alpine packages and clones a public git repository (into ~/work, or ~/work/<name> when ~/work is not empty; the team's own repositories: vm_git_clone). The user can watch it with the Terminal button of the chat page.")]
    async fn vm_use(&self, Extension(parts): Extension<Parts>, meta: RequestMetaObject, Parameters(a): Parameters<UseArgs>) -> Result<String, String> {
        if let Some(bad) = a.packages.iter().find(|p| !valid_package(p)) {
            return Err(format!("not an Alpine package name: {bad:?}"));
        }
        if let Some(r) = &a.repo {
            if !r.starts_with("https://") || r.chars().any(|c| c.is_whitespace() || c == '\'' || c == '"') {
                return Err("repo must be an https:// git URL".into());
            }
        }
        self.call(&parts, &meta, "use", json!({ "packages": a.packages, "repo": a.repo }), Duration::from_secs(600)).await
    }

    #[tool(description = "Run a shell command in the code workspace (bash -c, as `user`, sudo without password). Returns the exit code and the output (stdout and stderr merged, long output cut in the middle). Use it for git, builds, tests, searches (rg), listing files.")]
    async fn vm_exec(&self, Extension(parts): Extension<Parts>, meta: RequestMetaObject, Parameters(a): Parameters<ExecArgs>) -> Result<String, String> {
        let t = a.timeout_s.unwrap_or(120).clamp(1, 600);
        self.call(&parts, &meta, "exec", json!({ "command": a.command, "cwd": a.cwd, "timeoutMs": t * 1000 }), Duration::from_secs(t + 15)).await
    }

    #[tool(description = "Read a text file of the code workspace (at most 256 KiB).")]
    async fn vm_read(&self, Extension(parts): Extension<Parts>, meta: RequestMetaObject, Parameters(a): Parameters<PathArgs>) -> Result<String, String> {
        self.call(&parts, &meta, "read", json!({ "path": a.path }), Duration::from_secs(60)).await
    }

    #[tool(description = "Create a file in the code workspace, or replace it entirely. Prefer vm_replace to change part of an existing file.")]
    async fn vm_write(&self, Extension(parts): Extension<Parts>, meta: RequestMetaObject, Parameters(a): Parameters<WriteArgs>) -> Result<String, String> {
        self.call(&parts, &meta, "write", json!({ "path": a.path, "content": a.content }), Duration::from_secs(60)).await
    }

    #[tool(description = "Replace one exact passage of a file in the code workspace. `old` must be copied exactly from vm_read and appear exactly once.")]
    async fn vm_replace(&self, Extension(parts): Extension<Parts>, meta: RequestMetaObject, Parameters(a): Parameters<ReplaceArgs>) -> Result<String, String> {
        self.call(&parts, &meta, "replace", json!({ "path": a.path, "old": a.old, "new": a.new }), Duration::from_secs(60)).await
    }

    #[tool(description = "Clone one of the team's repositories (server Git: repo_list) into ~/work/<folder> of the code workspace, on a branch, with git access as the user: commit there, then `git push` saves the work in the team's repository, under its rules (protected branches; for the website, its branch wagu/<proposal id> must still build: a push that breaks the site is refused with the reason). Hugo is installed: `hugo` in sites/main builds the site to check. The access lasts 8 hours: call it again on the same folder to renew it (also fetches).")]
    async fn vm_git_clone(&self, Extension(parts): Extension<Parts>, meta: RequestMetaObject, Parameters(a): Parameters<CloneArgs>) -> Result<String, String> {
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
        let out = self.call(&parts, &meta, "exec", json!({ "command": command, "cwd": "/tmp", "timeoutMs": 300_000 }), Duration::from_secs(315)).await?;
        let out = out.replace(&token, "<token>");
        if out.starts_with("exit 0") {
            Ok(out)
        } else {
            Err(out)
        }
    }

    #[tool(description = "Put a binary file into the code workspace: a file the user attached in the chat (`attachment`: its /workspace/attachments/<thread>/<file> path, as given in the conversation) or bytes in base64 (`base64`). At most 16 MiB. For text you write yourself: vm_write.")]
    async fn vm_put(&self, Extension(parts): Extension<Parts>, meta: RequestMetaObject, Parameters(a): Parameters<PutArgs>) -> Result<String, String> {
        use base64::Engine;
        let c = caller(&parts)?;
        let data = match (&a.attachment, &a.base64) {
            (Some(p), None) => {
                if self.app.attach_dir.is_none() {
                    return Err("chat attachments are not available here (AGENT_ATTACH_DIR not set)".into());
                }
                // The attachments of a thread the caller may open (hers, or shared with her: files.rs).
                let file = crate::files::resolve(&self.app, &c.login, p)
                    .await
                    .ok_or_else(|| format!("no such attachment: {p} (a path /workspace/attachments/<thread>/<file>, as given in the conversation)"))?;
                let size = tokio::fs::metadata(&file).await.map_err(|_| format!("no such attachment: {p}"))?.len();
                if size > FILE_MAX as u64 {
                    return Err(format!("too big: {size} bytes (max {FILE_MAX})"));
                }
                base64::engine::general_purpose::STANDARD.encode(tokio::fs::read(&file).await.map_err(|e| format!("attachment unreadable: {e}"))?)
            }
            (None, Some(b)) => {
                let b: String = b.chars().filter(|c| !c.is_ascii_whitespace()).collect();
                match base64::engine::general_purpose::STANDARD.decode(b.as_bytes()) {
                    Ok(bytes) if bytes.len() <= FILE_MAX => b,
                    Ok(bytes) => return Err(format!("too big: {} bytes (max {FILE_MAX})", bytes.len())),
                    Err(e) => return Err(format!("base64: {e}")),
                }
            }
            _ => return Err("give either `attachment` or `base64`".into()),
        };
        self.call(&parts, &meta, "put", json!({ "path": a.path, "data": data }), Duration::from_secs(180)).await
    }

    #[tool(description = "Hand a file of the code workspace to the user: it is copied out of the machine (at most 16 MiB) and kept with this conversation, and you get a download link that only this user can open. Put that link in your answer as given (a Markdown link). For anything the user should get: a build, an export, an archive (zip a folder first).")]
    async fn vm_get(&self, Extension(parts): Extension<Parts>, meta: RequestMetaObject, Parameters(a): Parameters<GetArgs>) -> Result<String, String> {
        use base64::Engine;
        let (c, thread) = self.thread(&parts, &meta)?;
        let name = file_name(a.name.as_deref().unwrap_or(""), &a.path);
        tracing::info!(login = c.login, %thread, op = "get", "vm call");
        let (note, got) = self.route(&c.login, &meta, "get", json!({ "path": a.path }), Duration::from_secs(320)).await;
        let got = got.map_err(|e| format!("{}{e}", note.unwrap_or("")))?;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(got["data"].as_str().unwrap_or("").as_bytes())
            .map_err(|_| "the workspace sent an unreadable file".to_string())?;
        if bytes.len() > FILE_MAX {
            return Err(format!("too big: {} bytes (max {FILE_MAX})", bytes.len()));
        }
        let id = Uuid::new_v4();
        self.app.db.add_file(id, thread, &c.login, &name, &bytes).await.map_err(|e| {
            tracing::error!("vm_get: {e:#}");
            "could not keep the file (server error)".to_string()
        })?;
        Ok(format!(
            "{}Ready for the user ({} bytes): [{}](/api/v1/threads/{thread}/files/{id})\nGive them this link as is, in your answer. Only they can open it; it is kept with this conversation.",
            note.unwrap_or(""),
            bytes.len(),
            name.replace(['[', ']'], "")
        ))
    }

    #[tool(description = "Start a long command in the code workspace without waiting for it (builds, test suites): it runs in the background (bash -c, as `user`), its output (stdout and stderr) goes to a file, and you get a job id at once. Check it later with vm_job (state, exit code, the last lines; with `filter`, only the lines that match). Stopped after `timeout_s`. On the machine in the user's browser, background jobs end if the page is reloaded or closed; on the server machine (a task, or a conversation the user switched to it) they go on with the page closed, within the machine's maximum age, and the user is notified when they end.")]
    async fn vm_exec_background(&self, Extension(parts): Extension<Parts>, meta: RequestMetaObject, Parameters(a): Parameters<BgArgs>) -> Result<String, String> {
        let t = a.timeout_s.unwrap_or(300).clamp(1, 3600);
        if a.description.chars().count() > 200 || a.filter.as_deref().is_some_and(|f| f.len() > 500) {
            return Err("description: 200 characters at most; filter: 500".into());
        }
        let c = caller(&parts)?;
        let id = format!("j{}", &Uuid::new_v4().simple().to_string()[..8]);
        let args = json!({ "id": id, "description": a.description, "command": a.command, "outpath": a.outpath, "timeoutS": t, "filter": a.filter, "cwd": a.cwd });
        tracing::info!(login = c.login, op = "bg", "vm call");
        let (host, thread) = self.host(&c.login, &meta).await;
        let note = thread.and_then(|th| self.ws.note_switch(th, host)).unwrap_or("");
        let out = self.route_on(host, &c.login, "bg", args, Duration::from_secs(45)).await.map_err(|e| format!("{note}{e}"))?;
        if host == Host::Server {
            // The runner says the timeout it kept (its machine's age, RUNNER_MAX_S).
            let kept = out["timeout_s"].as_u64().unwrap_or(t);
            jobs::started(&self.app, &c.login, &id, thread, &a.description, &a.command, kept).await;
            let text = out["text"].as_str().map_or_else(|| text(out.clone()), str::to_string);
            return Ok(format!(
                "{note}{text}\nIt runs on the server machine: it goes on if the user closes the page (until its timeout, {kept} s), they are notified when it ends and see it in Activité (Machine serveur), where its log is kept {} days.\nCheck it with vm_job(id: \"{id}\").",
                jobs::KEEP_DAYS
            ));
        }
        Ok(format!("{note}{}\nCheck it with vm_job(id: \"{id}\").", text(out)))
    }

    #[tool(description = "A background job of the code workspace (vm_exec_background): its state (running, finished with its exit code, timed out) and the last lines of its output (only those matching its filter, or `filter` here). `stop: true` stops it. Without `id`: the list of jobs.")]
    async fn vm_job(&self, Extension(parts): Extension<Parts>, meta: RequestMetaObject, Parameters(a): Parameters<JobArgs>) -> Result<String, String> {
        if a.id.as_deref().is_some_and(|i| i.is_empty() || i.len() > 40 || !i.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')) {
            return Err("id: a job id from vm_exec_background (e.g. j1a2b3c4d)".into());
        }
        let args = json!({ "id": a.id, "lines": a.lines.unwrap_or(40).clamp(1, 500), "filter": a.filter, "stop": a.stop });
        self.call(&parts, &meta, "job", args, Duration::from_secs(45)).await
    }

    #[tool(description = "Stop the code workspace machine. Its files stay in the user's browser: the next vm_use starts it again with them.")]
    async fn vm_stop(&self, Extension(parts): Extension<Parts>, meta: RequestMetaObject, Parameters(_): Parameters<NoArgs>) -> Result<String, String> {
        self.call(&parts, &meta, "stop", json!({}), Duration::from_secs(30)).await
    }

    #[tool(description = "Whether the user's chat page is connected (needed for the code workspace) and the state of its machine.")]
    async fn vm_status(&self, Extension(parts): Extension<Parts>, meta: RequestMetaObject, Parameters(_): Parameters<NoArgs>) -> Result<String, String> {
        let c = caller(&parts)?;
        if self.host(&c.login, &meta).await.0 == Host::Server {
            if self.ws.runner_key.is_none() || !self.ws.runner.connected() {
                return Ok(hub::NO_RUNNER.into());
            }
            return Ok(match self.ws.runner.status(&c.login) {
                None => "this call uses the server machine (not the user's page): not started yet, vm_use starts it".into(),
                Some((state, text)) => format!("server machine: {state}{}", if text.is_empty() { String::new() } else { format!(" ({text})") }),
            });
        }
        Ok(match self.hub.status(&c.login) {
            None => hub::NO_TAB.to_string(),
            Some((state, text, tabs)) => format!(
                "page connected; machine: {state}{}{}",
                if text.is_empty() { String::new() } else { format!(" ({text})") },
                if tabs > 1 { format!(" [{tabs} tabs of the chat page are open: the calls go to the one whose machine runs, else to the one used last]") } else { String::new() }
            ),
        })
    }
}

#[tool_handler]
impl ServerHandler for Tools {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
    }

    // A panicking tool answers with an error (guard.rs).
    async fn call_tool(&self, request: rmcp::model::CallToolRequestParams, context: rmcp::service::RequestContext<rmcp::RoleServer>) -> Result<rmcp::model::CallToolResponse, rmcp::ErrorData> {
        let name = request.name.to_string();
        let tcc = rmcp::handler::server::tool::ToolCallContext::new(self, request, context);
        crate::guard::call(&name, Self::tool_router().call(tcc)).await
    }
}


impl Workspace {
    /// The team has server machines (vm-runner).
    pub fn server_on(&self) -> bool {
        self.runner_key.is_some()
    }
}

/// GET /api/v1/vm/server: the member's server machine (state, disk,
/// background commands), without starting it; {available: false} when
/// the team has none.
async fn server_info(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    let m = match crate::api::who(&app, &headers) {
        Ok(m) => m,
        Err(r) => return r,
    };
    let vm = app.vm.as_ref().expect("routes only when on");
    if !vm.server_on() {
        return axum::Json(json!({ "available": false })).into_response();
    }
    if !vm.runner.connected() {
        return axum::Json(json!({ "available": true, "connected": false })).into_response();
    }
    match vm.runner.call(&m.login, "info", json!({}), Duration::from_secs(20)).await {
        Ok(v) => axum::Json(json!({ "available": true, "connected": true, "machine": v })).into_response(),
        Err(e) => (StatusCode::BAD_GATEWAY, axum::Json(json!({ "error": e }))).into_response(),
    }
}

/// POST /api/v1/vm/server/reset: the member's server machine stopped and
/// its disk deleted (the page asked them first).
async fn server_reset(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    let m = match crate::api::who(&app, &headers) {
        Ok(m) => m,
        Err(r) => return r,
    };
    let vm = app.vm.as_ref().expect("routes only when on");
    if !vm.server_on() {
        return (StatusCode::NOT_FOUND, axum::Json(json!({ "error": "pas de machine serveur pour cette équipe" }))).into_response();
    }
    match vm.runner.call(&m.login, "reset", json!({}), Duration::from_secs(60)).await {
        Ok(v) => {
            tracing::info!(login = m.login, "server machine reset");
            axum::Json(json!({ "ok": true, "message": v })).into_response()
        }
        Err(e) => (StatusCode::BAD_GATEWAY, axum::Json(json!({ "error": e }))).into_response(),
    }
}
/// POST /api/v1/vm/server/op {op, args}: the page's « Fichiers » tab on the
/// member's own server machine (docs/BACKGROUND.md §6b), the operations it
/// uses on the browser's; the machine booted if need be.
async fn server_op(State(app): State<Arc<App>>, headers: HeaderMap, axum::Json(b): axum::Json<Value>) -> Response {
    const OPS: [&str; 6] = ["exec", "get", "ls", "open", "put", "write"];
    let m = match signed_in(&app, &headers) {
        Ok(m) => m,
        Err(r) => return r,
    };
    let vm = app.vm.as_ref().expect("routes only when on");
    if !vm.server_chat {
        return (StatusCode::NOT_FOUND, axum::Json(json!({ "error": "pas de machine serveur dans les conversations pour cette équipe" }))).into_response();
    }
    let op = b["op"].as_str().unwrap_or("");
    if !OPS.contains(&op) {
        return (StatusCode::BAD_REQUEST, axum::Json(json!({ "error": format!("opération inconnue : {op:?}") }))).into_response();
    }
    match vm.runner.call_raw(&m.login, op, b["args"].clone(), Duration::from_secs(320)).await {
        Ok(v) => axum::Json(json!({ "result": v })).into_response(),
        // All the server's machines taken (RUNNER_MAX_VMS): 429, in French.
        Err(e) if e["code"] == "full" => {
            let text = e["text"].as_str().unwrap_or("les machines serveur sont toutes occupées : réessayez dans quelques minutes, ou choisissez « Navigateur » dans le tiroir.");
            let mut c = text.chars();
            let text: String = c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default();
            (StatusCode::TOO_MANY_REQUESTS, axum::Json(json!({ "error": text, "code": "full" }))).into_response()
        }
        Err(e) => (StatusCode::BAD_GATEWAY, axum::Json(json!({ "error": e["error"] }))).into_response(),
    }
}

#[derive(Deserialize)]
struct HostQuery {
    thread: Option<Uuid>,
}

/// The machine of a conversation (or, without one, of a new one) as the
/// page shows it: whether the team may choose, the member's default, the
/// conversation's own choice, the one used, and whether she may change it.
async fn host_view(app: &App, login: &str, thread: Option<Uuid>) -> Result<Value, Response> {
    let vm = app.vm.as_ref().expect("routes only when on");
    let err = |e: anyhow::Error| {
        tracing::error!("vm host: {e:#}");
        (StatusCode::INTERNAL_SERVER_ERROR, axum::Json(json!({ "error": "erreur du serveur" }))).into_response()
    };
    let mut owner = true;
    if let Some(t) = thread {
        match app.db.access(t, login).await.map_err(err)? {
            Some(a) => owner = a.role == crate::store::Role::Owner,
            None => return Err((StatusCode::NOT_FOUND, axum::Json(json!({ "error": "conversation inconnue" }))).into_response()),
        }
    }
    let (kind, own, default) = app.db.vm_choice(thread, login).await.map_err(err)?;
    let used = choose(kind.as_deref(), own.as_deref(), default.as_deref(), vm.server_chat);
    Ok(json!({
        "available": vm.server_chat,
        "default": default.as_deref().and_then(Host::parse).unwrap_or(Host::Tab).as_str(),
        "thread": own.as_deref().and_then(Host::parse).map(Host::as_str),
        "host": used.as_str(),
        "fixed": matches!(kind.as_deref(), Some("scheduled" | "background")),
        "can_change": vm.server_chat && owner && kind.as_deref().is_none_or(|k| k == "chat"),
    }))
}

/// GET /api/v1/vm/host?thread=<id>
async fn host_get(State(app): State<Arc<App>>, headers: HeaderMap, Query(q): Query<HostQuery>) -> Response {
    let m = match crate::api::who(&app, &headers) {
        Ok(m) => m,
        Err(r) => return r,
    };
    match host_view(&app, &m.login, q.thread).await {
        Ok(v) => axum::Json(v).into_response(),
        Err(r) => r,
    }
}

#[derive(Deserialize)]
struct HostPut {
    /// The conversation; none: the member's default.
    thread: Option<Uuid>,
    /// "tab", "server", or null (a conversation: back to the default).
    host: Option<String>,
}

/// PUT /api/v1/vm/host {thread?, host}: a conversation's machine (its owner
/// only), or the member's default.
async fn host_put(State(app): State<Arc<App>>, headers: HeaderMap, axum::Json(b): axum::Json<HostPut>) -> Response {
    let m = match signed_in(&app, &headers) {
        Ok(m) => m,
        Err(r) => return r,
    };
    let vm = app.vm.as_ref().expect("routes only when on");
    if !vm.server_chat {
        return (StatusCode::NOT_FOUND, axum::Json(json!({ "error": "pas de machine serveur dans les conversations pour cette équipe" }))).into_response();
    }
    let host = match b.host.as_deref() {
        None => None,
        Some(h) => match Host::parse(h) {
            Some(h) => Some(h.as_str()),
            None => return (StatusCode::BAD_REQUEST, axum::Json(json!({ "error": "host : \"tab\" ou \"server\"" }))).into_response(),
        },
    };
    let done = match b.thread {
        Some(t) => app.db.set_thread_vm_host(t, &m.login, host).await,
        None => app.db.set_default_vm_host(&m.login, host).await.map(|()| true),
    };
    match done {
        Ok(true) => {
            tracing::info!(login = m.login, thread = ?b.thread, host = ?host, "vm host chosen");
            match host_view(&app, &m.login, b.thread).await {
                Ok(v) => axum::Json(v).into_response(),
                Err(r) => r,
            }
        }
        Ok(false) => (StatusCode::NOT_FOUND, axum::Json(json!({ "error": "conversation inconnue, ou pas la vôtre" }))).into_response(),
        Err(e) => {
            tracing::error!("vm host: {e:#}");
            (StatusCode::INTERNAL_SERVER_ERROR, axum::Json(json!({ "error": "erreur du serveur" }))).into_response()
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn file_name() {
        use super::file_name;
        assert_eq!(file_name("", "build/rapport final.pdf"), "rapport final.pdf");
        assert_eq!(file_name("  ", "/a/b/"), "b");
        assert_eq!(file_name("../évil\"x.txt", "z"), "_évil_x.txt");
        assert_eq!(file_name("", "/"), "fichier");
        assert_eq!(file_name("a\nb", "z"), "a_b");
        assert_eq!(file_name(&"x".repeat(300), "z").len(), 120);
    }

    #[test]
    fn choose_host() {
        use super::{choose, Host};
        // Tasks nobody watches: the server, whatever is chosen.
        assert_eq!(choose(Some("scheduled"), Some("tab"), Some("tab"), true), Host::Server);
        assert_eq!(choose(Some("background"), None, None, false), Host::Server);
        // Without the option: the browser, the choices ignored.
        assert_eq!(choose(Some("chat"), Some("server"), Some("server"), false), Host::Tab);
        assert_eq!(choose(None, None, Some("server"), false), Host::Tab);
        // With it: the conversation's choice, else the default, else the browser.
        assert_eq!(choose(Some("chat"), Some("server"), Some("tab"), true), Host::Server);
        assert_eq!(choose(Some("chat"), Some("tab"), Some("server"), true), Host::Tab);
        assert_eq!(choose(Some("chat"), None, Some("server"), true), Host::Server);
        assert_eq!(choose(None, None, Some("server"), true), Host::Server);
        assert_eq!(choose(Some("chat"), None, None, true), Host::Tab);
        assert_eq!(choose(Some("chat"), Some("bogus"), Some("bogus"), true), Host::Tab);
    }

    #[test]
    fn switch_noted_once() {
        use super::{Host, Workspace};
        let ws = Workspace {
            hub: Default::default(),
            egress: std::sync::Arc::new(super::policy::Egress { allow_private: false, deny: vec![] }),
            git: None,
            root: Default::default(),
            mcp_url: String::new(),
            runner: Default::default(),
            runner_key: None,
            server_chat: true,
            last_host: Default::default(),
        };
        let t = uuid::Uuid::new_v4();
        assert_eq!(ws.note_switch(t, Host::Tab), None, "the first call: nothing to say");
        assert_eq!(ws.note_switch(t, Host::Tab), None);
        assert!(ws.note_switch(t, Host::Server).unwrap().contains("SERVER"));
        assert_eq!(ws.note_switch(t, Host::Server), None, "said once");
        assert!(ws.note_switch(t, Host::Tab).unwrap().contains("BROWSER"));
    }
}
