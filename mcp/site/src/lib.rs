//! mcp-site — wagudesk MCP server for a customer's Hugo site.
//!
//! Auth: every /mcp request needs `Authorization: Bearer <token>`; the
//! SHA-256 of the token must be in MCP_USERS_FILE (written by `wgd
//! connect-mcp`: [{sha256, login, email, role}], re-read on each request).
//! The matching user is the caller of the tools (who edits, who may publish).
//! Tools: the site editor (see repo.rs: proposals, previews, publication)
//! and whoami (diagnostic). The code itself (files, branches, git) is
//! mcp-git's: this server reads and commits through its internal API and
//! is the check of every commit of the workspace (/internal/check).
//!
//! CLI (used by `wgd` through docker exec): `mcp-site build-live` (build
//! every site of main into a new live release), `mcp-site sites` (their
//! names, one per line).

mod audit;
mod favicon;
mod gitapi;
mod internal;
mod photos;
mod repo;
mod shot;
mod vision;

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
    repo::Who { login: c.login.clone(), email: c.email.clone(), role: c.role.clone() }
}

#[derive(Deserialize, JsonSchema)]
struct OverviewArgs {
    /// Show the site as in this open proposal instead of the live site.
    #[serde(default)]
    proposal: Option<String>,
    /// Which of the team's sites (default "main"; listed by site_overview
    /// when there are several). A proposal's own site otherwise.
    #[serde(default)]
    site: Option<String>,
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
    /// Which of the team's sites (default "main"; a proposal's own otherwise).
    #[serde(default)]
    site: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct StartArgs {
    /// Short title of the change, in the customer's words
    /// (e.g. "Nouveau prix pour Louise").
    title: String,
    /// The site it changes (default "main"; site_overview lists the team's
    /// sites). One proposal = one site.
    #[serde(default)]
    site: Option<String>,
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
struct ImageArgs {
    /// The image: the project path of a chat attachment exactly as shown
    /// with it (/workspace/attachments/…), a photo of the site
    /// (/images/photo.jpg as in the pages, or static/images/…), or a public
    /// image on the web by its full address (https://…), or a page_screenshot
    /// (/screenshots/….png).
    path: String,
    /// What to look for (e.g. "le total TTC et la date de cette facture");
    /// omit for a full description with every visible text transcribed.
    #[serde(default)]
    question: Option<String>,
    /// For a site photo: the proposal to read it from (default: the live site).
    #[serde(default)]
    proposal: Option<String>,
    /// For a site photo: which site (default "main"; a proposal's own otherwise).
    #[serde(default)]
    site: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct PhotoArgs {
    /// Proposal id (proposal_start): the photo goes into its site.
    proposal: String,
    /// The chat attachment: its project path exactly as shown with it
    /// (/workspace/attachments/<thread>/<file>).
    attachment: String,
    /// File name for the site, lowercase with dashes, without extension
    /// (e.g. "bague-louise"); default: from the attachment's name.
    #[serde(default)]
    name: Option<String>,
}

/// A name for the site from an attachment's file (`<8 hex>-<name>.<ext>`,
/// or `<message id>-<n>.<ext>` for a pasted image): its name part, or "photo".
fn photo_name(attachment: &str) -> String {
    let file = attachment.rsplit('/').next().unwrap_or_default();
    let stem = file.rsplit_once('.').map_or(file, |(s, _)| s);
    let stem = match stem.split_once('-') {
        Some((h, rest)) if h.len() == 8 && h.chars().all(|c| c.is_ascii_hexdigit()) => rest,
        _ => stem,
    };
    if stem.chars().all(|c| c.is_ascii_hexdigit() || c == '-' || c == '_') {
        "photo".into()
    } else {
        stem.into()
    }
}

#[derive(Deserialize, JsonSchema)]
struct HistoryArgs {
    /// Which of the team's sites (default "main").
    #[serde(default)]
    site: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct PageCheckArgs {
    /// Which of the team's sites (default "main").
    #[serde(default)]
    site: Option<String>,
    /// The page on that site: a path ("/", "/a-propos/", "/css/main.css",
    /// a query allowed) or its full address on the site. Default "/".
    #[serde(default)]
    path: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct ScreenshotArgs {
    /// Which of the team's sites (default "main").
    #[serde(default)]
    site: Option<String>,
    /// The page on that site: a path ("/", "/a-propos/", a query allowed)
    /// or its full address on the site. Default "/".
    #[serde(default)]
    path: Option<String>,
    /// Viewport width in pixels, 320 to 1920 (default 1280; 390 for a phone).
    #[serde(default)]
    width: Option<u32>,
    /// Viewport height in pixels, 200 to 2400 (default 800; 844 for a phone).
    #[serde(default)]
    height: Option<u32>,
    /// What to look for in the picture (e.g. "le menu tient-il sur une
    /// ligne ?"): the vision model answers right away. Omit to get only the
    /// screenshot's path, for image_read.
    #[serde(default)]
    question: Option<String>,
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
        let mut tool_router = Self::tool_router();
        // The server's renderer, for teams with the module only (shot.rs).
        if shot::service().is_none() {
            tool_router.remove_route("page_screenshot");
        }
        Self { tool_router }
    }

    #[tool(description = "Map of the customer's website: every page and product with its path, title, price and status, plus the open change proposals; when the team has several sites, their list too (one at a time: `site`). Start here before reading or changing anything.")]
    async fn site_overview(&self, Parameters(a): Parameters<OverviewArgs>) -> Result<String, String> {
        op(|c| repo::overview(c, a.site.as_deref(), a.proposal.as_deref()))
    }

    #[tool(description = "Read one page of the website (front matter + text) exactly as stored, or the site settings (hugo.toml).")]
    async fn site_read(&self, Parameters(a): Parameters<ReadArgs>) -> Result<String, String> {
        op(|c| repo::read(c, a.site.as_deref(), a.proposal.as_deref(), &a.path))
    }

    #[tool(description = "Start a change proposal: a private draft of one website of the team (`site`, default main) where page_edit / piece_upsert / page_delete apply. Nothing is visible to visitors until it is published. Returns the proposal id.")]
    async fn proposal_start(
        &self,
        Extension(parts): Extension<http::request::Parts>,
        Parameters(a): Parameters<StartArgs>,
    ) -> Result<String, String> {
        let c = caller(&parts)?;
        op(|cfg| repo::start(cfg, &who(&c), &a.title, a.site.as_deref()))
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

    #[tool(description = "Publish a proposal on the live website. Admins only, after the preview, when an admin decides (the chat asks them to confirm the call).")]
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

    #[tool(description = "The last changes published on a live website (who, when, what), to find one to undo.")]
    async fn site_history(&self, Parameters(a): Parameters<HistoryArgs>) -> Result<String, String> {
        op(|c| repo::history(c, a.site.as_deref()))
    }

    #[tool(description = "Check a page of one of the team's live websites as visitors get it: HTTP status, every response header (Content-Security-Policy, cache, content type, redirects…) and size. Read only, no proposal needed; the team's own sites only (not previews, not other addresses). It does not render the page (page_screenshot does, when the team has it).")]
    async fn page_check(&self, Extension(parts): Extension<http::request::Parts>, Parameters(a): Parameters<PageCheckArgs>) -> Result<String, String> {
        let c = caller(&parts)?;
        let site = a.site.unwrap_or_else(|| repo::MAIN.to_string());
        // The site must exist on main (its address comes from SITE_URL).
        let base = op(|cfg| {
            if !repo::valid_site(&site) || !repo::sites(cfg)?.contains(&site) {
                anyhow::bail!("no site `{site}` (site_overview lists the team's sites)");
            }
            Ok(cfg.site_url(&site))
        })?;
        let url = audit::page_url(&base, a.path.as_deref().unwrap_or("/")).map_err(|e| format!("{e:#}"))?;
        tracing::info!(login = %c.login, %url, "page_check");
        let connect = std::env::var("SITE_CONNECT").ok();
        tokio::task::spawn_blocking(move || audit::check(&url, connect.as_deref()))
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| format!("{e:#}"))
    }

    #[tool(description = "Take a screenshot of a page of one of the team's live websites, as a visitor's browser shows it (scripts run), at the size asked (e.g. 1280 x 800 for a computer, 390 x 844 for a phone). Read only, no proposal; the team's own sites only (not previews, not other addresses); only what the page loads from the team's sites is shown (other hosts are refused, and listed). Returns the screenshot's path (/screenshots/….png): look at it with image_read and a precise question, or ask the question here directly.")]
    async fn page_screenshot(&self, Extension(parts): Extension<http::request::Parts>, Parameters(a): Parameters<ScreenshotArgs>) -> Result<String, String> {
        let c = caller(&parts)?;
        let site = a.site.unwrap_or_else(|| repo::MAIN.to_string());
        let (base, work) = op(|cfg| {
            if !repo::valid_site(&site) || !repo::sites(cfg)?.contains(&site) {
                anyhow::bail!("no site `{site}` (site_overview lists the team's sites)");
            }
            Ok((cfg.site_url(&site), cfg.work.clone()))
        })?;
        let url = audit::page_url(&base, a.path.as_deref().unwrap_or("/")).map_err(|e| format!("{e:#}").replace("page_check reads", "page_screenshot shows"))?;
        let (w, h) = (a.width.unwrap_or(1280), a.height.unwrap_or(800));
        if !(320..=1920).contains(&w) || !(200..=2400).contains(&h) {
            return Err("width 320 to 1920, height 200 to 2400 (pixels)".into());
        }
        tracing::info!(login = %c.login, %url, w, h, "page_screenshot");
        let u = url.clone();
        let (png, notes) = tokio::task::spawn_blocking(move || shot::take(&u, w, h)).await.map_err(|e| e.to_string())?.map_err(|e| format!("{e:#}"))?;
        let path = shot::save(&work, &png).map_err(|e| format!("cannot keep the screenshot: {e:#}"))?;
        let (pw, ph) = shot::size(&png).unwrap_or((w, h));
        let mut out = vec![format!("Screenshot of {url} at {pw} x {ph}: {path}")];
        if !notes.is_empty() {
            out.push(format!("Renderer: {notes}"));
        }
        match a.question.filter(|q| !q.trim().is_empty()) {
            Some(q) => {
                let answer = tokio::task::spawn_blocking(move || vision::describe("shot.png", &png, Some(&q))).await.map_err(|e| e.to_string())?;
                match answer {
                    Ok(t) => out.push(format!("What it shows: {t}")),
                    Err(e) => out.push(format!("(the vision model could not look at it: {e:#}; try image_read on {path})")),
                }
            }
            None => out.push(format!("Look at it with image_read (path \"{path}\") and a precise question.")),
        }
        Ok(out.join("\n"))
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

    #[tool(description = "Put a photo the user attached in the chat into the website, in a proposal: it is copied under static/images/ of the proposal's site and the path to use in the pages comes back (e.g. /images/bague-louise.jpg, for piece_upsert's image or images, or a page's text). Images only (jpg, png, webp, gif, avif), 5 MB at most. Nothing is visible to visitors until the proposal is published.")]
    async fn photo_upload(&self, Extension(parts): Extension<http::request::Parts>, Parameters(a): Parameters<PhotoArgs>) -> Result<String, String> {
        let c = caller(&parts)?;
        let f = vision::attachment(&a.attachment)
            .map_err(|e| format!("{e:#}"))?
            .ok_or_else(|| format!("`{}` is not a chat attachment: give its path /workspace/attachments/<thread>/<file> exactly as shown with it", a.attachment))?;
        let bytes = tokio::fs::read(&f).await.map_err(|e| format!("cannot read the attachment: {e}"))?;
        let ext = photos::sniff(&bytes).map_err(|e| format!("{e:#}"))?;
        let name = a.name.filter(|n| !n.trim().is_empty()).unwrap_or_else(|| photo_name(&a.attachment));
        let name = name.trim().rsplit_once('.').filter(|(_, x)| x.len() <= 5).map_or(name.trim(), |(s, _)| s).to_string();
        tracing::info!(login = %c.login, proposal = %a.proposal, bytes = bytes.len(), "photo_upload");
        op(|cfg| repo::add_image(cfg, &who(&c), &a.proposal, &name, ext, &bytes))
    }

    #[tool(description = "See an image: what it shows and every text on it, as text. Use it for any image the user attaches in the chat (photo, scan, receipt, invoice, screenshot: give its project path /workspace/attachments/… exactly as shown with the attachment; read_file cannot open images), for the site's photos (/images/… as in the pages, or static/images/…; e.g. to write their alt text) for a public image on the web (its full https:// address) and for a page_screenshot (/screenshots/….png). Ask a precise question to get precise details.")]
    async fn image_read(&self, Extension(parts): Extension<http::request::Parts>, Parameters(a): Parameters<ImageArgs>) -> Result<String, String> {
        let c = caller(&parts)?;
        let web = {
            let p = a.path.trim().to_ascii_lowercase();
            p.starts_with("http://") || p.starts_with("https://")
        };
        let (name, bytes) = if web {
            let url = a.path.clone();
            tokio::task::spawn_blocking(move || photos::fetch(&url)).await.map_err(|e| e.to_string())?.map_err(|e| {
                format!("{e:#}. image_read reads public web images (http/https), the site's own photos (/images/…, static/…) and chat attachments (/workspace/attachments/…).")
            })?
        } else if a.path.trim().contains("://") || a.path.trim().starts_with("data:") {
            return Err("image_read reads public web images by their http(s) address, the site's own photos (/images/…, static/…) and chat attachments (/workspace/attachments/…), nothing else.".into());
        } else {
            match vision::attachment(&a.path).map_err(|e| format!("{e:#}"))? {
                Some(f) => {
                    let b = tokio::fs::read(&f).await.map_err(|e| format!("cannot read the attachment: {e}"))?;
                    (f.display().to_string(), b)
                }
                // A page_screenshot of this stack (/screenshots/…).
                None => match shot::file(&repo::Cfg::from_env().work, &a.path).map_err(|e| format!("{e:#}"))? {
                    Some(f) => ("screenshot.png".to_string(), tokio::fs::read(&f).await.map_err(|e| format!("cannot read the screenshot: {e}"))?),
                    None => op(|cfg| repo::media(cfg, a.site.as_deref(), a.proposal.as_deref(), &a.path))?,
                },
            }
        };
        tracing::info!(login = %c.login, image = %name, bytes = bytes.len(), "image_read");
        let q = a.question;
        tokio::task::spawn_blocking(move || vision::describe(&name, &bytes, q.as_deref()))
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| format!("{e:#}"))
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

#[tool_handler(router = self.tool_router)]
impl ServerHandler for Site {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
    }
}

#[tokio::main]
pub async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();
    // Operator commands (wgd, through docker exec).
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("build-live") => {
            println!("live site built: {}", repo::build_live(&repo::Cfg::from_env())?);
            return Ok(());
        }
        Some("sites") => {
            for s in repo::sites(&repo::Cfg::from_env())? {
                println!("{s}");
            }
            return Ok(());
        }
        Some(other) => anyhow::bail!("unknown command `{other}` (build-live, sites, or none to serve)"),
        None => {}
    }
    let listen = std::env::var("LISTEN").unwrap_or_else(|_| "0.0.0.0:8000".into());
    let mut config = StreamableHttpServerConfig::default();
    // Host header: the name inside the stack (the agent), or local names for tests.
    config.allowed_hosts = vec!["mcp-site".into(), "mcp-site:8000".into(), "localhost".into(), "127.0.0.1".into()];
    let service = StreamableHttpService::new(|| Ok(Site::new()), Arc::new(LocalSessionManager::default()), config);
    let app = axum::Router::new()
        .route_service("/mcp", service)
        .layer(middleware::from_fn(auth))
        // After the layer: not bearer-checked. /health open; /internal/check
        // for mcp-git with the stack's internal key (the public edge refuses
        // /internal/).
        .route("/health", axum::routing::get(|| async { "ok" }))
        .route("/internal/check", axum::routing::post(internal::check).layer(axum::extract::DefaultBodyLimit::max(512 << 20)));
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

#[cfg(test)]
mod tests {
    #[test]
    fn photo_name_from_an_attachment() {
        assert_eq!(super::photo_name("/workspace/attachments/t/1a2b3c4d-Bague_Louise.jpg"), "Bague_Louise");
        assert_eq!(super::photo_name("/workspace/attachments/t/8f0e4a2c-1b3d-4e5f-9a7b-0c1d2e3f4a5b-0.png"), "photo");
        assert_eq!(super::photo_name("x"), "x");
    }
}
