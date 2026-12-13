//! mcp-git — wagudesk MCP server: the customer's code repositories.
//!
//! One bare clone per repository (repos.rs), mirrored on GitHub with a
//! deploy key each. The workspace repository holds the website: its
//! branches `wagu/<proposal>` are the site editor's proposals (mcp-site
//! decides what a proposal is, previews and publishes; here they are only
//! branches, with the site's check on every commit).
//!
//! - `/mcp`        the assistant's tools (bearer per user, MCP_USERS_FILE),
//!                 for the agent, inside the stack only.
//! - `/internal/*` the stack's servers (INTERNAL_KEY): internal.rs.
//! - `/r/<repo>/…` git smart HTTP for the code workspace (token): smart.rs.
//! - `/health`     open.
//!
//! CLI: `mcp-git` (serve), `mcp-git sync [repo]` (wgd, after a deploy),
//! `mcp-git hook pre-receive|post-receive` (git receive-pack, hook.rs).

mod hook;
mod internal;
mod repos;
mod smart;

use repos::{MAX_FILE, Repo, Repos, Who, clean_path};
use rmcp::{
    ServerHandler,
    handler::server::{router::tool::ToolRouter, tool::Extension, wrapper::Parameters},
    model::{ServerCapabilities, ServerConfig},
    tool, tool_handler, tool_router,
    transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService, session::local::LocalSessionManager},
};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use axum::{
    extract::Request,
    http::StatusCode,
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use schemars::JsonSchema;
use serde::Deserialize;
use sha2::{Digest, Sha256};

/// At most, read in one call (src_get) or shown (git_diff).
const MAX_GET: usize = 64 * 1024;
const MAX_CHANGES: usize = 40;

/// The authenticated caller, put in the request extensions by `auth`.
#[derive(Debug, Clone, Deserialize)]
pub struct Caller {
    pub login: String,
    #[serde(default)]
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

fn who(parts: &http::request::Parts) -> Result<Who, String> {
    let c = parts.extensions.get::<Caller>().cloned().ok_or_else(|| "unauthenticated caller".to_string())?;
    Ok(Who { login: c.login, email: c.email, role: c.role })
}

// ------------------------------------------------------------------ args

#[derive(Deserialize, JsonSchema)]
struct NoArgs {}

#[derive(Deserialize, JsonSchema)]
struct RepoArgs {
    /// Repository name (repo_list).
    repo: String,
}

#[derive(Deserialize, JsonSchema)]
struct BranchCreateArgs {
    /// Repository name (repo_list).
    repo: String,
    /// The new branch (letters, digits, - _ . /).
    name: String,
    /// Start from this branch or commit (default: the default branch).
    #[serde(default)]
    from: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct LogArgs {
    /// Repository name (repo_list).
    repo: String,
    /// Branch or commit (default: the default branch).
    #[serde(default)]
    rev: Option<String>,
    /// Only the commits touching this file or directory.
    #[serde(default)]
    path: Option<String>,
    /// How many, most recent first (default 20, at most 100).
    #[serde(default)]
    n: Option<u32>,
}

#[derive(Deserialize, JsonSchema)]
struct DiffArgs {
    /// Repository name (repo_list).
    repo: String,
    /// The branch or commit to look at.
    to: String,
    /// Compared with this branch or commit (default: where `to` left the
    /// default branch, i.e. what the branch changes).
    #[serde(default)]
    from: Option<String>,
    /// Only this file or directory.
    #[serde(default)]
    path: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct FileListArgs {
    /// Repository name (repo_list).
    repo: String,
    /// Branch or commit (default: the default branch).
    #[serde(default)]
    rev: Option<String>,
    /// Only this directory, e.g. "sites/main/layouts".
    #[serde(default)]
    dir: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct FileReadArgs {
    /// Repository name (repo_list).
    repo: String,
    /// Branch or commit (default: the default branch).
    #[serde(default)]
    rev: Option<String>,
    /// File path from the repository root, as file_list shows it.
    path: String,
}

#[derive(Deserialize, JsonSchema)]
struct SrcGetArgs {
    /// Repository name (repo_list).
    repo: String,
    /// Branch or commit (default: the default branch).
    #[serde(default)]
    rev: Option<String>,
    /// Files to read (from the repository root).
    #[serde(default)]
    paths: Vec<String>,
    /// Or every text file under one directory.
    #[serde(default)]
    dir: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct WriteArgs {
    /// Repository name (repo_list).
    repo: String,
    /// The branch to commit on (for the website: wagu/<proposal id>).
    branch: String,
    /// File path from the repository root.
    path: String,
    /// The whole new content of the file.
    content: String,
    /// Commit message: what changed and why.
    #[serde(default)]
    message: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct ReplaceArgs {
    /// Repository name (repo_list).
    repo: String,
    /// The branch to commit on (for the website: wagu/<proposal id>).
    branch: String,
    /// File path from the repository root.
    path: String,
    /// Exact text to replace, copied from file_read (must appear once).
    old: String,
    /// The replacement text.
    new: String,
    /// Commit message: what changed and why.
    #[serde(default)]
    message: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct DeleteArgs {
    /// Repository name (repo_list).
    repo: String,
    /// The branch to commit on (for the website: wagu/<proposal id>).
    branch: String,
    /// File path from the repository root.
    path: String,
    /// Commit message: why.
    #[serde(default)]
    message: Option<String>,
}

#[derive(Deserialize, JsonSchema, Clone)]
pub struct Change {
    /// File path from the repository root.
    pub path: String,
    /// "write" (whole content), "replace" (one exact passage) or "delete".
    /// Optional: deduced from the fields given.
    #[serde(default)]
    pub op: Option<String>,
    /// write: the whole new content of the file.
    #[serde(default)]
    pub content: Option<String>,
    /// replace: exact text to replace (unique in the file, as it is at this
    /// point of the batch).
    #[serde(default)]
    pub old: Option<String>,
    /// replace: the replacement text.
    #[serde(default)]
    pub new: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct ApplyArgs {
    /// Repository name (repo_list).
    repo: String,
    /// The branch to commit on (for the website: wagu/<proposal id>).
    branch: String,
    /// The changes, applied in order (at most 40).
    changes: Vec<Change>,
    /// Commit message: what the batch does and why.
    #[serde(default)]
    message: Option<String>,
}

// ----------------------------------------------------------------- server

#[derive(Clone)]
struct Git {
    rs: Arc<Repos>,
    #[allow(dead_code)]
    tool_router: ToolRouter<Self>,
}

fn e(err: anyhow::Error) -> String {
    format!("{err:#}")
}

/// Is this file text we show and edit (UTF-8, no NUL)?
fn is_text(b: &[u8]) -> bool {
    !b.contains(&0) && std::str::from_utf8(b).is_ok()
}

impl Git {
    /// Blocking git work, off the async threads.
    async fn run<T: Send + 'static>(&self, f: impl FnOnce(&Repos) -> anyhow::Result<T> + Send + 'static) -> Result<T, String> {
        let rs = self.rs.clone();
        tokio::task::spawn_blocking(move || f(&rs)).await.map_err(|x| x.to_string())?.map_err(e)
    }
}

/// The state of each touched path after a batch: Some(text) or None (deleted).
fn plan(rs: &Repos, repo: &Repo, head: &str, changes: &[Change]) -> anyhow::Result<BTreeMap<String, Option<String>>> {
    if changes.is_empty() {
        anyhow::bail!("no change given");
    }
    if changes.len() > MAX_CHANGES {
        anyhow::bail!("at most {MAX_CHANGES} changes in one batch");
    }
    let mut state: BTreeMap<String, Option<String>> = BTreeMap::new();
    let mut errors = Vec::new();
    for (i, c) in changes.iter().enumerate() {
        let n = i + 1;
        let path = match clean_path(&c.path) {
            Ok(p) => p,
            Err(x) => {
                errors.push(format!("#{n}: {x:#}"));
                continue;
            }
        };
        let op = c.op.clone().unwrap_or_else(|| {
            if c.old.is_some() {
                "replace".into()
            } else if c.content.is_some() {
                "write".into()
            } else {
                "delete".into()
            }
        });
        let current = match state.get(&path) {
            Some(s) => s.clone(),
            None => match rs.blob(repo, head, &path) {
                Ok(None) => None,
                Ok(Some(b)) if is_text(&b) => Some(String::from_utf8(b).unwrap_or_default()),
                Ok(Some(_)) if op == "replace" => {
                    errors.push(format!("#{n} {path}: not a text file"));
                    continue;
                }
                Ok(Some(_)) => Some(String::new()),
                Err(x) => {
                    errors.push(format!("#{n} {path}: {x:#}"));
                    continue;
                }
            },
        };
        match op.as_str() {
            "write" => {
                let t = c.content.clone().unwrap_or_default();
                if t.len() > MAX_FILE {
                    errors.push(format!("#{n} {path}: over {} KiB", MAX_FILE / 1024));
                    continue;
                }
                state.insert(path, Some(t));
            }
            "replace" => {
                let (Some(old), Some(new)) = (&c.old, &c.new) else {
                    errors.push(format!("#{n} {path}: replace needs old and new"));
                    continue;
                };
                let Some(cur) = current else {
                    errors.push(format!("#{n} {path}: no such file (at this point of the batch)"));
                    continue;
                };
                match cur.matches(old.as_str()).count() {
                    0 => errors.push(format!("#{n} {path}: `old` not found (copy it exactly from file_read)")),
                    1 => {
                        state.insert(path, Some(cur.replacen(old.as_str(), new, 1)));
                    }
                    k => errors.push(format!("#{n} {path}: `old` appears {k} times: include more surrounding text")),
                }
            }
            "delete" => {
                if current.is_none() {
                    errors.push(format!("#{n} {path}: no such file to delete"));
                    continue;
                }
                state.insert(path, None);
            }
            other => errors.push(format!("#{n} {path}: unknown op `{other}` (write, replace, delete)")),
        }
    }
    if !errors.is_empty() {
        anyhow::bail!("nothing was applied ({} problem(s)):\n{}", errors.len(), errors.join("\n"));
    }
    Ok(state)
}

/// Apply a batch on a branch: rules, plan, one commit (checked), pushed.
/// A member's personal repository (user-<login>) holds the assistant's
/// memory of them: what looks like a secret is refused there, as the
/// agent's memory tools do (lib/secrets, docs/MEMORY.md M8): a written
/// passage, the message, a file that would hold one it did not hold.
fn personal_no_secret(rs: &Repos, repo: &Repo, head: &str, changes: &[Change], state: &BTreeMap<String, Option<String>>, message: Option<&str>) -> anyhow::Result<()> {
    let passages = changes.iter().flat_map(|c| [c.content.as_deref(), c.new.as_deref()]).flatten();
    for t in passages.chain(message) {
        if let Some(what) = wgd_secrets::secret(t) {
            anyhow::bail!("{}", repos::secret_refusal(what));
        }
    }
    for (p, after) in state {
        let Some(after) = after else { continue };
        let before = rs.blob(repo, head, p)?.map(|b| String::from_utf8_lossy(&b).into_owned());
        if let Some(what) = wgd_secrets::added(before.as_deref(), after) {
            anyhow::bail!("{p}: {}", repos::secret_refusal(what));
        }
    }
    Ok(())
}

fn apply(rs: &Repos, who: &Who, repo: &str, branch: &str, changes: &[Change], message: Option<String>) -> anyhow::Result<String> {
    let repo = rs.get(repo)?;
    let branch = branch.trim();
    rs.may_write(&repo, who, branch)?;
    let head = rs.branch_head(&repo, branch)?;
    let state = plan(rs, &repo, &head, changes)?;
    if repo.cfg.owner.is_some() {
        personal_no_secret(rs, &repo, &head, changes, &state, message.as_deref())?;
    }
    let list = state.iter().map(|(p, s)| format!("- {}: {p}", if s.is_some() { "written" } else { "deleted" })).collect::<Vec<_>>().join("\n");
    let n = state.len();
    let msg = message.filter(|m| !m.trim().is_empty()).unwrap_or_else(|| format!("Update {n} file(s)"));
    let changes: Vec<(String, Option<Vec<u8>>)> = state.into_iter().map(|(p, s)| (p, s.map(String::into_bytes))).collect();
    match rs.commit(&repo, who, branch, Some(&head), &msg, &changes) {
        Ok(None) => Ok("no change: the files already had this content.".into()),
        Ok(Some(c)) => Ok(format!(
            "committed {} on `{branch}` of `{}` ({n} file(s)){}:\n{list}",
            &c[..12],
            repo.cfg.name,
            if repo.cfg.check.is_some() { ", checked" } else { "" }
        )),
        Err(x) => anyhow::bail!("nothing was saved: {x:#}"),
    }
}

#[tool_router]
impl Git {
    fn new(rs: Arc<Repos>) -> Self {
        Self { rs, tool_router: Self::tool_router() }
    }

    #[tool(description = "The team's code repositories (the website's workspace and others) and your own personal one (user-<login>): what each is, its default branch and who may change which branches. Start here.")]
    async fn repo_list(&self, Extension(parts): Extension<http::request::Parts>, Parameters(_): Parameters<NoArgs>) -> Result<String, String> {
        let w = who(&parts)?;
        self.run(move |rs| {
            let mut out = String::new();
            let mine = rs.personal_of(&w);
            for r in rs.list.iter().chain(mine.iter()) {
                let c = &r.cfg;
                let n = rs.branches(r).map(|b| b.len()).unwrap_or(0);
                out.push_str(&format!("## {}\n", c.name));
                if !c.description.is_empty() {
                    out.push_str(&format!("{}\n", c.description));
                }
                if c.owner.is_some() {
                    out.push_str(&format!("- yours only: default branch {} (you may change it), {n} branch(es)\n", c.default_branch));
                } else {
                    out.push_str(&format!("- default branch: {} (protected), {n} branch(es)\n", c.default_branch));
                }
                if !c.protected.is_empty() {
                    out.push_str(&format!("- also protected: {}\n", c.protected.join(", ")));
                }
                if let Some(b) = &c.branches {
                    out.push_str(&format!("- branches that may change: {b}\n"));
                }
                let mut can = if c.writers == "all" || w.admin() { "you may commit".to_string() } else { "read only for you (admins write)".to_string() };
                if c.create_branches && (c.writers == "all" || w.admin()) {
                    can.push_str(" and create branches");
                }
                out.push_str(&format!("- {can}\n"));
                if c.check.is_some() {
                    out.push_str(&format!(
                        "- every commit is checked by the site{}: a change that breaks the build is refused\n",
                        c.check_path.as_deref().map(|p| format!(" (files under {p})")).unwrap_or_default()
                    ));
                }
                if c.branches.as_deref().is_some_and(|b| b.starts_with("wagu/")) {
                    out.push_str("- the website's proposals are its branches wagu/<proposal id> (server Site: proposal_start, proposal_preview, proposal_publish)\n");
                }
                out.push('\n');
            }
            Ok(if out.is_empty() { "no repository configured".into() } else { out })
        })
        .await
    }

    #[tool(description = "The branches of a repository with their last commit (date, author, subject).")]
    async fn branch_list(&self, Extension(parts): Extension<http::request::Parts>, Parameters(a): Parameters<RepoArgs>) -> Result<String, String> {
        let w = who(&parts)?;
        self.run(move |rs| {
            let repo = rs.get_as(&a.repo, &w)?;
            let mut out = Vec::new();
            for (name, c) in rs.branches(&repo)? {
                let info = rs.git(&repo, &["log", "-1", "--date=format:%Y-%m-%d %H:%M", "--format=%ad %an: %s", &c])?;
                let tag = if name == repo.cfg.default_branch { " (default, protected)" } else if rs.protected(&repo, &name) { " (protected)" } else { "" };
                out.push(format!("- {name}{tag} {} · {info}", &c[..12]));
            }
            Ok(if out.is_empty() { "no branch yet".into() } else { out.join("\n") })
        })
        .await
    }

    #[tool(description = "Create a branch in a repository (where allowed: repo_list), from the default branch or another branch/commit. For the website, start a proposal instead (server Site, proposal_start): its branch is wagu/<proposal id>.")]
    async fn branch_create(&self, Extension(parts): Extension<http::request::Parts>, Parameters(a): Parameters<BranchCreateArgs>) -> Result<String, String> {
        let w = who(&parts)?;
        self.run(move |rs| {
            let repo = rs.get_as(&a.repo, &w)?;
            let name = a.name.trim().to_string();
            rs.may_create(&repo, &w, &name)?;
            let at = rs.create_branch(&repo, &name, a.from.as_deref().unwrap_or(""))?;
            Ok(format!("branch `{name}` created at {} in `{}`", &at[..12], repo.cfg.name))
        })
        .await
    }

    #[tool(description = "History of a branch (or of one file or directory in it): commit, date, author, subject.")]
    async fn git_log(&self, Extension(parts): Extension<http::request::Parts>, Parameters(a): Parameters<LogArgs>) -> Result<String, String> {
        let w = who(&parts)?;
        self.run(move |rs| {
            let repo = rs.get_as(&a.repo, &w)?;
            let at = rs.resolve(&repo, a.rev.as_deref())?;
            let n = a.n.unwrap_or(20).clamp(1, 100).to_string();
            let mut args = vec!["log", "-n", &n, "--date=format:%Y-%m-%d %H:%M", "--format=%h %ad %an: %s", &at];
            let p;
            if let Some(x) = a.path.as_deref().filter(|x| !x.trim().is_empty()) {
                p = clean_path(x)?;
                args.push("--");
                args.push(&p);
            }
            let out = rs.git(&repo, &args)?;
            Ok(if out.is_empty() { "no commit".into() } else { out })
        })
        .await
    }

    #[tool(description = "The changes of a branch (or between two branches/commits) as a unified diff: by default what `to` changes compared with where it left the default branch.")]
    async fn git_diff(&self, Extension(parts): Extension<http::request::Parts>, Parameters(a): Parameters<DiffArgs>) -> Result<String, String> {
        let w = who(&parts)?;
        self.run(move |rs| {
            let repo = rs.get_as(&a.repo, &w)?;
            let to = rs.resolve(&repo, Some(&a.to))?;
            let from = match a.from.as_deref().filter(|f| !f.trim().is_empty()) {
                Some(f) => rs.resolve(&repo, Some(f))?,
                None => {
                    let d = rs.resolve(&repo, None)?;
                    rs.merge_base(&repo, &d, &to).unwrap_or(d)
                }
            };
            let mut args = vec!["diff", "--stat", "-p", "--no-color", &from, &to];
            let p;
            if let Some(x) = a.path.as_deref().filter(|x| !x.trim().is_empty()) {
                p = clean_path(x)?;
                args.push("--");
                args.push(&p);
            }
            let mut out = rs.git(&repo, &args)?;
            if out.is_empty() {
                return Ok(format!("no difference between {} and {}", &from[..12], &to[..12]));
            }
            if out.len() > MAX_GET {
                let mut cut = MAX_GET;
                while !out.is_char_boundary(cut) {
                    cut -= 1;
                }
                out.truncate(cut);
                out.push_str("\n… (cut: give `path` to see one file)");
            }
            Ok(out)
        })
        .await
    }

    #[tool(description = "List the files of a repository (at a branch or commit) with their sizes, optionally only under one directory.")]
    async fn file_list(&self, Extension(parts): Extension<http::request::Parts>, Parameters(a): Parameters<FileListArgs>) -> Result<String, String> {
        let w = who(&parts)?;
        self.run(move |rs| {
            let repo = rs.get_as(&a.repo, &w)?;
            let at = rs.resolve(&repo, a.rev.as_deref())?;
            let files = rs.files(&repo, &at, a.dir.as_deref())?;
            if files.is_empty() {
                return Ok("no file".into());
            }
            let mut out = format!("{} file(s) in `{}` at {}:\n", files.len(), repo.cfg.name, &at[..12]);
            for (p, size) in files.iter().take(2000) {
                out.push_str(&format!("{p} ({size} B)\n"));
            }
            if files.len() > 2000 {
                out.push_str("… (more: give `dir`)\n");
            }
            Ok(out)
        })
        .await
    }

    #[tool(description = "Read a text file of a repository, at a branch or commit (default: the default branch). Always read a file before changing it.")]
    async fn file_read(&self, Extension(parts): Extension<http::request::Parts>, Parameters(a): Parameters<FileReadArgs>) -> Result<String, String> {
        let w = who(&parts)?;
        self.run(move |rs| {
            let repo = rs.get_as(&a.repo, &w)?;
            let at = rs.resolve(&repo, a.rev.as_deref())?;
            let path = clean_path(&a.path)?;
            match rs.blob(&repo, &at, &path)? {
                None => anyhow::bail!("no file `{path}` at {} (file_list)", &at[..12]),
                Some(b) if !is_text(&b) => anyhow::bail!("`{path}` is not a text file ({} B)", b.len()),
                Some(b) if b.len() > MAX_FILE => anyhow::bail!("`{path}` is over {} KiB", MAX_FILE / 1024),
                Some(b) => Ok(String::from_utf8(b).unwrap_or_default()),
            }
        })
        .await
    }

    #[tool(description = "Read several text files at once (by `paths`, or every text file under `dir`), to understand code before a change spanning files. Large results are cut: the rest is listed.")]
    async fn src_get(&self, Extension(parts): Extension<http::request::Parts>, Parameters(a): Parameters<SrcGetArgs>) -> Result<String, String> {
        let w = who(&parts)?;
        self.run(move |rs| {
            let repo = rs.get_as(&a.repo, &w)?;
            let at = rs.resolve(&repo, a.rev.as_deref())?;
            let mut wanted: Vec<String> = Vec::new();
            for p in &a.paths {
                wanted.push(clean_path(p)?);
            }
            if let Some(d) = a.dir.as_deref().filter(|d| !d.trim().is_empty()) {
                wanted.extend(rs.files(&repo, &at, Some(d))?.into_iter().map(|(p, _)| p));
            }
            if wanted.is_empty() {
                anyhow::bail!("give `paths` or `dir`");
            }
            let mut seen = std::collections::HashSet::new();
            wanted.retain(|r| seen.insert(r.clone()));
            let explicit = a.dir.is_none();
            let (mut out, mut left, mut used) = (String::new(), Vec::new(), 0usize);
            for p in wanted {
                let b = match rs.blob(&repo, &at, &p)? {
                    Some(b) => b,
                    None => anyhow::bail!("no file `{p}` (file_list)"),
                };
                if !is_text(&b) {
                    if explicit {
                        left.push(format!("{p} (not text)"));
                    }
                    continue;
                }
                if used + b.len() > MAX_GET {
                    left.push(format!("{p} ({} B)", b.len()));
                    continue;
                }
                used += b.len();
                let t = String::from_utf8(b).unwrap_or_default();
                out.push_str(&format!("===== {p} ({} B) =====\n{t}", t.len()));
                if !t.ends_with('\n') {
                    out.push('\n');
                }
            }
            if !left.is_empty() {
                out.push_str(&format!("===== not included (read them with paths) =====\n{}\n", left.join("\n")));
            }
            Ok(out)
        })
        .await
    }

    #[tool(description = "Create a file, or replace it entirely, on a branch (one commit). For the website: repo of the workspace, branch wagu/<proposal id>, paths under sites/<the proposal's site>/ (sites/main/ by default); the site checks the commit (build) and refuses it if broken.")]
    async fn file_write(&self, Extension(parts): Extension<http::request::Parts>, Parameters(a): Parameters<WriteArgs>) -> Result<String, String> {
        let w = who(&parts)?;
        let c = Change { path: a.path, op: Some("write".into()), content: Some(a.content), old: None, new: None };
        self.run(move |rs| apply(rs, &w, &a.repo, &a.branch, &[c], a.message)).await
    }

    #[tool(description = "Replace one exact passage of a file on a branch (one commit). `old` must be copied exactly from file_read and appear once. Prefer it to file_write for changes in existing files.")]
    async fn file_replace(&self, Extension(parts): Extension<http::request::Parts>, Parameters(a): Parameters<ReplaceArgs>) -> Result<String, String> {
        let w = who(&parts)?;
        let c = Change { path: a.path, op: Some("replace".into()), content: None, old: Some(a.old), new: Some(a.new) };
        self.run(move |rs| apply(rs, &w, &a.repo, &a.branch, &[c], a.message)).await
    }

    #[tool(description = "Delete a file on a branch (one commit).")]
    async fn file_delete(&self, Extension(parts): Extension<http::request::Parts>, Parameters(a): Parameters<DeleteArgs>) -> Result<String, String> {
        let w = who(&parts)?;
        let c = Change { path: a.path, op: Some("delete".into()), content: None, old: None, new: None };
        self.run(move |rs| apply(rs, &w, &a.repo, &a.branch, &[c], a.message)).await
    }

    #[tool(description = "Apply several file changes on a branch at once, all or nothing, as one commit: each change is write (whole file), replace (one exact passage, as the file is at that point of the batch) or delete. Everything is checked first; on a checked repository (the website) the commit is refused if the site would not build. Use it for any change spanning several files.")]
    async fn src_apply(&self, Extension(parts): Extension<http::request::Parts>, Parameters(a): Parameters<ApplyArgs>) -> Result<String, String> {
        let w = who(&parts)?;
        self.run(move |rs| apply(rs, &w, &a.repo, &a.branch, &a.changes, a.message)).await
    }
}

#[tool_handler]
impl ServerHandler for Git {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
    }
}

/// Create the missing repositories, then sync each with GitHub.
fn init_all(rs: &Repos) {
    for r in &rs.list {
        match rs.init(r) {
            Ok(w) => tracing::info!(repo = r.cfg.name, "{w}"),
            Err(x) => tracing::error!(repo = r.cfg.name, "init: {x:#}"),
        }
        match rs.sync(r) {
            Ok(n) => tracing::info!(repo = r.cfg.name, "sync: {n}"),
            Err(x) => tracing::warn!(repo = r.cfg.name, "sync: {x:#}"),
        }
    }
}

pub fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        // Hooks: plain stderr (shown to the pusher), exit code = verdict.
        Some("hook") => {
            let code = hook::run(args.get(1).map(String::as_str).unwrap_or(""))?;
            std::process::exit(code);
        }
        Some("sync") => {
            // Beside a running server (docker exec): it creates the
            // repositories before it listens; wait for it, not race it.
            let port = std::env::var("LISTEN").ok().and_then(|l| l.rsplit_once(':').map(|(_, p)| p.to_string())).unwrap_or_else(|| "8000".into());
            for _ in 0..300 {
                if ureq::get(&format!("http://127.0.0.1:{port}/health")).timeout(Duration::from_secs(2)).call().is_ok() {
                    break;
                }
                std::thread::sleep(Duration::from_secs(1));
            }
            let rs = Repos::load()?;
            let mut failed = false;
            for r in rs.list.iter().filter(|r| args.get(1).is_none_or(|n| *n == r.cfg.name)) {
                rs.init(r)?;
                match rs.sync(r) {
                    Ok(n) => println!("{}: {n}", r.cfg.name),
                    Err(x) => {
                        failed = true;
                        println!("{}: {x:#}", r.cfg.name)
                    }
                }
            }
            std::process::exit(if failed { 1 } else { 0 });
        }
        None | Some("serve") => serve(),
        Some(other) => anyhow::bail!("usage: mcp-git [serve | sync [repo] | hook pre-receive|post-receive] (got {other})"),
    }
}

#[tokio::main]
async fn serve() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();
    let listen = std::env::var("LISTEN").unwrap_or_else(|_| "0.0.0.0:8000".into());
    let rs = Arc::new(Repos::load()?);
    {
        let rs = rs.clone();
        tokio::task::spawn_blocking(move || init_all(&rs)).await?;
    }
    // GitHub may change too (the operator, a merge there): every 10 minutes.
    {
        let rs = rs.clone();
        tokio::spawn(async move {
            let mut t = tokio::time::interval(Duration::from_secs(600));
            t.tick().await;
            loop {
                t.tick().await;
                let rs = rs.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    for r in &rs.list {
                        if let Err(x) = rs.sync(r) {
                            tracing::warn!(repo = r.cfg.name, "sync: {x:#}");
                        }
                    }
                    for name in rs.purge_departed(departed_days()) {
                        tracing::info!("departed member's memory erased: users/.departed/{name}");
                    }
                })
                .await;
            }
        });
    }
    let mut config = StreamableHttpServerConfig::default();
    config.allowed_hosts = vec!["mcp-git".into(), "mcp-git:8000".into(), "localhost".into(), "127.0.0.1".into()];
    let tools_rs = rs.clone();
    let service = StreamableHttpService::new(move || Ok(Git::new(tools_rs.clone())), Arc::new(LocalSessionManager::default()), config);
    let open = axum::Router::new()
        .route("/health", get(|| async { "ok" }))
        .route("/internal/token", post(internal::token))
        .route("/internal/repos", get(internal::repos))
        .route("/internal/{what}", get(internal::get).post(internal::post))
        .route("/r/{repo}/info/refs", get(smart::info_refs))
        .route("/r/{repo}/{svc}", post(smart::service))
        .layer(axum::extract::DefaultBodyLimit::max(256 << 20))
        .with_state(rs);
    let app = axum::Router::new().route_service("/mcp", service).layer(middleware::from_fn(auth)).merge(open);
    let listener = tokio::net::TcpListener::bind(&listen).await?;
    tracing::info!("mcp-git listening on http://{listen}");
    axum::serve(listener, app).await?;
    Ok(())
}

/// Days a departed member's archived memory is kept (MCP_GIT_DEPARTED_DAYS,
/// default 30: docs/MEMORY.md M6).
fn departed_days() -> i64 {
    std::env::var("MCP_GIT_DEPARTED_DAYS").ok().and_then(|v| v.trim().parse().ok()).filter(|d| *d >= 1).unwrap_or(30)
}
