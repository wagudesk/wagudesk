//! mcp-site — wagudesk MCP server for a customer's Hugo site.
//!
//! Auth: every /mcp request needs `Authorization: Bearer <token>`; the
//! SHA-256 of the token must be in MCP_USERS_FILE (written by `wgd
//! connect-mcp`: [{sha256, login, email, role}], re-read on each request).
//! The matching user is the caller of the tools (who edits, who may publish).
//! Tools: the site editor (see repo.rs: proposals, previews, publication)
//! and whoami (diagnostic).
//!
//! CLI (used by `wgd` through docker exec): `mcp-site sync <git remote>`
//! (clone / fast-forward the workspace with the deploy key),
//! `mcp-site build-live` (build main into a new live release).

mod repo;
mod internal;

use rmcp::{
    handler::server::{router::tool::ToolRouter, tool::Extension},
    model::{ServerCapabilities, ServerConfig},
    tool, tool_handler, tool_router,
    transport::streamable_http_server::{
        session::local::LocalSessionManager, StreamableHttpServerConfig, StreamableHttpService,
    },
    ServerHandler,
};
use std::sync::Arc;

use axum::{
    extract::Request,
    http::StatusCode,
    middleware::{self, Next},
    response::{IntoResponse, Response},
};
use rmcp::handler::server::wrapper::Parameters;
use schemars::JsonSchema;
use serde::Deserialize;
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

#[derive(Debug, Clone)]
struct Site {
    #[allow(dead_code)]
    tool_router: ToolRouter<Self>,
}

/// One git/hugo operation at a time (worktrees, merges, builds).
static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn caller(parts: &http::request::Parts) -> Result<Caller, String> {
    parts.extensions.get::<Caller>().cloned().ok_or_else(|| "unauthenticated caller".to_string())
}

/// Run a blocking site operation under the lock; errors become tool errors
/// (is_error) with the whole cause chain, for the model to act on.
fn op<T>(f: impl FnOnce(&repo::Cfg) -> anyhow::Result<T>) -> Result<T, String> {
    tokio::task::block_in_place(|| {
        let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        f(&repo::Cfg::from_env()).map_err(|e| format!("{e:#}"))
    })
}

fn is_admin(c: &Caller) -> bool {
    c.role == "admin" || c.role == "owner"
}

fn who(c: &Caller) -> repo::Who {
    repo::Who { login: c.login.clone(), email: c.email.clone() }
}

#[derive(Deserialize, JsonSchema)]
struct OverviewArgs {
    /// Show the site as in this open proposal instead of the live site.
    #[serde(default)]
    proposal: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct ReadArgs {
    /// Page path as listed by site_overview (e.g. "a-propos.md",
    /// "creations/collier/josephine.md", "creations/collier" for the
    /// collection page), or "hugo.toml" for the site settings.
    path: String,
    /// Read it as in this open proposal (default: the live site).
    #[serde(default)]
    proposal: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct StartArgs {
    /// Short title of the change, in the customer's words
    /// (e.g. "Nouveau prix pour Louise").
    title: String,
}

#[derive(Deserialize, JsonSchema)]
struct ProposalArgs {
    /// Proposal id, as returned by proposal_start.
    proposal: String,
}

#[derive(Deserialize, JsonSchema)]
struct EditArgs {
    /// Proposal id (proposal_start).
    proposal: String,
    /// Page path as listed by site_overview (e.g. "a-propos.md").
    path: String,
    /// Front matter fields to set, e.g. {"title": "…", "lead": "…"}; a null
    /// value removes the field. Other fields are kept.
    #[serde(default)]
    set: Option<serde_json::Value>,
    /// Front matter fields to remove.
    #[serde(default)]
    unset: Vec<String>,
    /// New Markdown body (the text under the front matter), replacing the
    /// old one entirely; omit to keep it.
    #[serde(default)]
    body: Option<String>,
    /// Create the page if it does not exist (then `title` is required).
    #[serde(default)]
    create: bool,
    /// One line saying what changed and why (history), in French.
    #[serde(default)]
    summary: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct PieceArgs {
    /// Proposal id (proposal_start).
    proposal: String,
    /// Collection folder under creations/ (e.g. "bague-en-or"), as listed
    /// by site_overview.
    collection: String,
    /// File name of the piece, lowercase with dashes (e.g. "louise"); an
    /// existing one is updated, a new one is created.
    slug: String,
    /// Fields to set: title, price (CHF, number), image (URL),
    /// images (list of URLs), materials, sold_out (bool), unique_piece
    /// (bool), weight (order in the collection); null removes a field.
    #[serde(default)]
    set: Option<serde_json::Value>,
    /// Description text (Markdown), replacing the old one; omit to keep it.
    #[serde(default)]
    body: Option<String>,
    /// One line saying what changed (history), in French.
    #[serde(default)]
    summary: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct FileListArgs {
    /// As in this open proposal (default: the live site).
    #[serde(default)]
    proposal: Option<String>,
    /// Only this directory, e.g. "layouts" or "assets/css".
    #[serde(default)]
    dir: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct ReplaceArgs {
    /// Proposal id (proposal_start).
    proposal: String,
    /// File path relative to the site, as listed by file_list
    /// (e.g. "assets/css/main.css", "layouts/home.html").
    path: String,
    /// Exact text to replace, copied from file_read (must appear once).
    old: String,
    /// The replacement text.
    new: String,
    /// One line saying what changed and why (history), in French.
    #[serde(default)]
    summary: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct WriteArgs {
    /// Proposal id (proposal_start).
    proposal: String,
    /// File path relative to the site (e.g. "assets/js/animations.js").
    path: String,
    /// The whole new content of the file.
    content: String,
    /// One line saying what changed and why (history), in French.
    #[serde(default)]
    summary: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct FileDeleteArgs {
    /// Proposal id (proposal_start).
    proposal: String,
    /// File path relative to the site.
    path: String,
    /// One line saying why (history), in French.
    #[serde(default)]
    summary: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct SrcGetArgs {
    /// As in this open proposal (default: the live site).
    #[serde(default)]
    proposal: Option<String>,
    /// Files to read (relative to the site).
    #[serde(default)]
    paths: Vec<String>,
    /// Or every text file of one directory (e.g. "layouts").
    #[serde(default)]
    dir: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct SrcApplyArgs {
    /// Proposal id (proposal_start).
    proposal: String,
    /// The changes, applied in order (at most 40).
    changes: Vec<repo::Change>,
    /// One line saying what the batch does and why (history), in French.
    #[serde(default)]
    summary: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct LoadFromVmArgs {
    /// Proposal id (proposal_start).
    proposal: String,
    /// The export id vm_export_tar gave (an archive of the site's folder in the code workspace).
    export_id: String,
    /// Also delete the site's editable files that are not in the archive (default false: only writes).
    #[serde(default)]
    delete_missing: bool,
    /// One line saying what the change does and why (history), in French.
    #[serde(default)]
    summary: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct RevertArgs {
    /// Commit of the change to undo, as listed by site_history.
    commit: String,
}

#[derive(Deserialize, JsonSchema)]
struct DeleteArgs {
    /// Proposal id (proposal_start).
    proposal: String,
    /// Page path as listed by site_overview.
    path: String,
}

#[tool_router]
impl Site {
    fn new() -> Self {
        Self { tool_router: Self::tool_router() }
    }

    #[tool(description = "Map of the customer's website: every page and product with its path, title, price and status, plus the open change proposals. Start here before reading or changing anything.")]
    async fn site_overview(&self, Parameters(a): Parameters<OverviewArgs>) -> Result<String, String> {
        op(|c| repo::overview(c, a.proposal.as_deref()))
    }

    #[tool(description = "Read one page of the website (front matter + text) exactly as stored, or the site settings (hugo.toml).")]
    async fn site_read(&self, Parameters(a): Parameters<ReadArgs>) -> Result<String, String> {
        op(|c| repo::read(c, a.proposal.as_deref(), &a.path))
    }

    #[tool(description = "Start a change proposal: a private draft of the website where page_edit / piece_upsert / page_delete apply. Nothing is visible to visitors until it is published. Returns the proposal id.")]
    async fn proposal_start(
        &self,
        Extension(parts): Extension<http::request::Parts>,
        Parameters(a): Parameters<StartArgs>,
    ) -> Result<String, String> {
        let c = caller(&parts)?;
        op(|cfg| repo::start(cfg, &who(&c), &a.title))
    }

    #[tool(description = "Change a page in a proposal: set or remove front matter fields and/or replace its text. Each call is saved in the proposal's history. Read the page first (site_read) to know its fields.")]
    async fn page_edit(
        &self,
        Extension(parts): Extension<http::request::Parts>,
        Parameters(a): Parameters<EditArgs>,
    ) -> Result<String, String> {
        let c = caller(&parts)?;
        let set = repo::object(a.set, "set").map_err(|e| e.to_string())?;
        op(|cfg| {
            repo::edit(
                cfg,
                &who(&c),
                &a.proposal,
                repo::Edit { path: a.path, set, unset: a.unset, body: a.body, summary: a.summary, create: a.create },
            )
        })
    }

    #[tool(description = "Add or update a product (piece of jewellery) in a collection, in a proposal: price, photos, materials, sold out, description.")]
    async fn piece_upsert(
        &self,
        Extension(parts): Extension<http::request::Parts>,
        Parameters(a): Parameters<PieceArgs>,
    ) -> Result<String, String> {
        let c = caller(&parts)?;
        let set = repo::object(a.set, "set").map_err(|e| e.to_string())?;
        let col = a.collection.trim().trim_start_matches("creations/").trim_matches('/').to_string();
        let slug = a.slug.trim().trim_end_matches(".md").to_string();
        if col.is_empty() || col.contains('/') || slug.is_empty() || !slug.chars().all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-') {
            return Err("collection: one folder name (e.g. \"collier\"); slug: lowercase letters, digits and dashes (e.g. \"louise\")".into());
        }
        if let Some(p) = set.get("price") {
            if !(p.is_number() || p.is_null()) {
                return Err("price must be a number in CHF, without currency (e.g. 640)".into());
            }
        }
        op(|cfg| {
            if !repo::collection_exists(cfg, &a.proposal, &col)? {
                anyhow::bail!("no collection `creations/{col}`; see site_overview (or create its _index.md with page_edit, create: true)");
            }
            repo::edit(
                cfg,
                &who(&c),
                &a.proposal,
                repo::Edit {
                    path: format!("creations/{col}/{slug}.md"),
                    set,
                    unset: Vec::new(),
                    body: a.body,
                    summary: a.summary,
                    create: true,
                },
            )
        })
    }

    #[tool(description = "Delete a page or product in a proposal (to hide a sold piece without deleting it, prefer piece_upsert with sold_out: true).")]
    async fn page_delete(
        &self,
        Extension(parts): Extension<http::request::Parts>,
        Parameters(a): Parameters<DeleteArgs>,
    ) -> Result<String, String> {
        let c = caller(&parts)?;
        op(|cfg| repo::delete(cfg, &who(&c), &a.proposal, &a.path))
    }

    #[tool(description = "Build a preview of a proposal and return its link (a private, unguessable address) with the list of changes. Show the link to the user before any publication.")]
    async fn proposal_preview(&self, Parameters(a): Parameters<ProposalArgs>) -> Result<String, String> {
        op(|cfg| repo::preview(cfg, &a.proposal))
    }

    #[tool(description = "Publish a proposal on the live website. Admins only, and only after the user explicitly said yes to the preview.")]
    async fn proposal_publish(
        &self,
        Extension(parts): Extension<http::request::Parts>,
        Parameters(a): Parameters<ProposalArgs>,
    ) -> Result<String, String> {
        let c = caller(&parts)?;
        if !is_admin(&c) {
            return Err(format!(
                "{} is not an admin: only an admin can publish. Keep the proposal and its preview link for an admin to approve.",
                c.login
            ));
        }
        op(|cfg| repo::publish(cfg, &who(&c), &a.proposal))
    }

    #[tool(description = "Abandon a proposal: its draft and preview are deleted; the live website is unchanged. Its author or an admin only.")]
    async fn proposal_discard(
        &self,
        Extension(parts): Extension<http::request::Parts>,
        Parameters(a): Parameters<ProposalArgs>,
    ) -> Result<String, String> {
        let c = caller(&parts)?;
        op(|cfg| repo::discard(cfg, &who(&c), is_admin(&c), &a.proposal))
    }

    #[tool(description = "List the prepared proposals (by anyone) waiting for an admin: title, author, age, kind (content or design), changed files, preview link and whether it is up to date. Use it when an admin asks what is waiting, before choosing one to publish or discard.")]
    async fn proposal_list(&self) -> Result<String, String> {
        op(repo::list_detailed)
    }

    #[tool(description = "List the website's files (templates, CSS, JS, settings, pages) with their sizes, to find what to change for a design change. Optionally only one directory (e.g. \"layouts\").")]
    async fn file_list(&self, Parameters(a): Parameters<FileListArgs>) -> Result<String, String> {
        op(|cfg| repo::file_list(cfg, a.proposal.as_deref(), a.dir.as_deref()))
    }

    #[tool(description = "Read a text file of the website (template, CSS, JS, hugo.toml…), as live or as in a proposal. Always read a file before changing it.")]
    async fn file_read(&self, Parameters(a): Parameters<ReadArgs>) -> Result<String, String> {
        op(|cfg| repo::file_read(cfg, a.proposal.as_deref(), &a.path))
    }

    #[tool(description = "Replace one exact passage of a website file in a proposal (templates, CSS, JS, settings). `old` must be copied exactly from file_read and appear once. Prefer this to file_write for changes in existing files. The site is rebuilt to check it; an error says what to fix.")]
    async fn file_replace(
        &self,
        Extension(parts): Extension<http::request::Parts>,
        Parameters(a): Parameters<ReplaceArgs>,
    ) -> Result<String, String> {
        let c = caller(&parts)?;
        op(|cfg| repo::file_replace(cfg, &who(&c), &a.proposal, &a.path, &a.old, &a.new, a.summary))
    }

    #[tool(description = "Create a website file, or replace it entirely, in a proposal: a new template (layouts/…), stylesheet (assets/css/…), script (assets/js/…). Scripts, styles and fonts must be in the site itself: resources from other sites are blocked. The site is rebuilt to check it.")]
    async fn file_write(
        &self,
        Extension(parts): Extension<http::request::Parts>,
        Parameters(a): Parameters<WriteArgs>,
    ) -> Result<String, String> {
        let c = caller(&parts)?;
        op(|cfg| repo::file_write(cfg, &who(&c), &a.proposal, &a.path, &a.content, a.summary))
    }

    #[tool(description = "Delete a website file (template, CSS, JS) in a proposal. The site is rebuilt to check nothing still needs it.")]
    async fn file_delete(
        &self,
        Extension(parts): Extension<http::request::Parts>,
        Parameters(a): Parameters<FileDeleteArgs>,
    ) -> Result<String, String> {
        let c = caller(&parts)?;
        op(|cfg| repo::file_delete(cfg, &who(&c), &a.proposal, &a.path, a.summary))
    }

    #[tool(description = "Read several website files at once, to understand the theme before a redesign or any change touching several files. Default: the whole theme (layouts/, assets/, hugo.toml). Or give `paths`, or one `dir`. Large results are cut: the rest is listed.")]
    async fn src_get(&self, Parameters(a): Parameters<SrcGetArgs>) -> Result<String, String> {
        op(|cfg| repo::src_get(cfg, a.proposal.as_deref(), &a.paths, a.dir.as_deref()))
    }

    #[tool(description = "Apply several file changes in a proposal at once, all or nothing: each change is write (whole file), replace (one exact passage, as the file is at that point of the batch) or delete. Everything is checked first, then one commit and one build; if the site would not build, nothing is applied and the error says why. Use it for a redesign or any change spanning several files (e.g. a new partial and the templates that use it).")]
    async fn src_apply(
        &self,
        Extension(parts): Extension<http::request::Parts>,
        Parameters(a): Parameters<SrcApplyArgs>,
    ) -> Result<String, String> {
        let c = caller(&parts)?;
        op(|cfg| repo::src_apply(cfg, &who(&c), &a.proposal, a.changes, a.summary))
    }

    #[tool(description = "Load the site as edited in the code workspace (server \"Espace de code\") into a proposal: first vm_export_tar the site's folder there (the one with hugo.toml), then give its export_id here. Every editable text file that differs is written in one commit, checked and built like src_apply (all or nothing); images and other binaries are skipped and listed. delete_missing also deletes files absent from the archive.")]
    async fn load_from_vm(
        &self,
        Extension(parts): Extension<http::request::Parts>,
        Parameters(a): Parameters<LoadFromVmArgs>,
    ) -> Result<String, String> {
        let c = caller(&parts)?;
        let tgz = internal::fetch_export(&c.login, &a.export_id).await?;
        op(|cfg| repo::load_tar(cfg, &who(&c), &a.proposal, &tgz, a.delete_missing, a.summary))
    }

    #[tool(description = "The last changes published on the live website (who, when, what), to find one to undo.")]
    async fn site_history(&self) -> Result<String, String> {
        op(repo::history)
    }

    #[tool(description = "Prepare a proposal that undoes a past publication (commit from site_history). It is previewed and published like any proposal.")]
    async fn publication_revert(
        &self,
        Extension(parts): Extension<http::request::Parts>,
        Parameters(a): Parameters<RevertArgs>,
    ) -> Result<String, String> {
        let c = caller(&parts)?;
        op(|cfg| repo::revert(cfg, &who(&c), &a.commit))
    }

    #[tool(description = "Diagnostic: who is calling (login, role) and what the assistant platform sends.")]
    async fn whoami(&self, Extension(parts): Extension<http::request::Parts>) -> String {
        let mut out = Vec::new();
        match parts.extensions.get::<Caller>() {
            Some(c) => out.push(format!("caller: {} <{}> role={}", c.login, c.email, c.role)),
            None => out.push("caller: unknown".into()),
        }
        for (k, v) in parts.headers.iter() {
            let v = v.to_str().unwrap_or("<bin>");
            let shown = if k == "authorization" || k == "cookie" {
                format!("<redacted, {} bytes>", v.len())
            } else {
                v.to_string()
            };
            out.push(format!("{k}: {shown}"));
        }
        let s = out.join("\n");
        tracing::info!(target: "probe", "whoami headers:\n{s}");
        s
    }
}

#[tool_handler]
impl ServerHandler for Site {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
    }
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();
    // Operator commands (wgd, through docker exec).
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("sync") => {
            let remote = args.get(1).ok_or_else(|| anyhow::anyhow!("usage: mcp-site sync <git remote>"))?;
            println!("workspace: {}", repo::sync(&repo::Cfg::from_env(), remote)?);
            return Ok(());
        }
        Some("build-live") => {
            println!("live site built: {}", repo::build_live(&repo::Cfg::from_env())?);
            return Ok(());
        }
        Some(other) => anyhow::bail!("unknown command `{other}` (sync <remote>, build-live, or none to serve)"),
        None => {}
    }
    let listen = std::env::var("LISTEN").unwrap_or_else(|_| "0.0.0.0:8000".into());
    let mut config = StreamableHttpServerConfig::default();
    // Host header: the public name through the edge (PUBLIC_HOSTS, comma
    // separated), or local names for tests.
    let mut hosts: Vec<String> = vec!["mcp-site".into(), "mcp-site:8000".into(), "localhost".into(), "127.0.0.1".into()];
    if let Ok(p) = std::env::var("PUBLIC_HOSTS") {
        hosts.extend(p.split(',').map(|h| h.trim().to_string()).filter(|h| !h.is_empty()));
    }
    config.allowed_hosts = hosts;
    let service = StreamableHttpService::new(|| Ok(Site::new()), Arc::new(LocalSessionManager::default()), config);
    let app = axum::Router::new()
        .route_service("/mcp", service)
        .layer(middleware::from_fn(auth))
        // After the layer: not bearer-checked. /health open; /internal/ for
        // the code workspace (mcp-vm) with the stack's internal key (the
        // public edge refuses /internal/).
        .route("/health", axum::routing::get(|| async { "ok" }))
        .route("/internal/site.tgz", axum::routing::get(internal::site_tgz));
    let addr: std::net::SocketAddr = listen.parse()?;
    match (std::env::var("TLS_CERT"), std::env::var("TLS_KEY")) {
        (Ok(cert), Ok(key)) => {
            // ring: no aws-lc build deps (cmake/clang) in the alpine builder.
            #[allow(deprecated)]
            let _ = rustls::crypto::ring::default_provider().install_default();
            let tls = axum_server::tls_rustls::RustlsConfig::from_pem_file(cert, key).await?;
            tracing::info!("mcp-site listening on https://{addr}");
            axum_server::bind_rustls(addr, tls).serve(app.into_make_service()).await?;
        }
        _ => {
            tracing::info!("mcp-site listening on http://{addr} (no TLS_CERT/TLS_KEY)");
            axum_server::bind(addr).serve(app.into_make_service()).await?;
        }
    }
    Ok(())
}
