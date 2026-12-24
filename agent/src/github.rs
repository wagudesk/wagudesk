//! Pull requests on GitHub (docs/BACKLOG.md 13): a branch of one of the
//! team's repositories (mcp-git mirrors it on GitHub) opened as a DRAFT
//! pull request after the user's yes, then its link and its checks.
//!
//! - Which repositories: those mcp-git mirrors on github.com
//!   (`/internal/repos`), and among them only those an admin authorised on
//!   the page « Pull requests » (`wgd_agent.github_repos`: the GitHub name
//!   as it was then; mcp-git pointing the repository elsewhere since makes
//!   it unauthorised again).
//! - The base is the repository's default branch; the head is a branch of
//!   it, never the default branch nor a protected one. Nothing is pushed
//!   here (mcp-git pushes the branches) and nothing is merged here: the
//!   merge is merge.rs, only for a team that develops (AGENT_DEVELOP=on).
//! - Opening again on the same branch finds the pull request already open
//!   (no duplicate). GitHub refusing a draft (the repository's plan) is a
//!   refusal: never a ready pull request instead.
//! - Checks: the head commit's check runs and commit statuses, each one
//!   « en attente » (queued), « en cours », « réussi », « échoué »; none at
//!   all: « aucun test ». A failure is never confused with a test not run.
//! - The token stays here: read from AGENT_GITHUB_TOKEN_FILE on each call
//!   (renewed in place), sent to GitHub only, never in a tool's answer nor
//!   in the model's context. compose names `/etc/wgd-agent/github.token`
//!   (the team's AGENT_DIR on the server, `customers/<id>/agent/
//!   github.token`): wgd-cp writes it from wagudesk's GitHub App and renews
//!   it (cp/src/gh_app.rs `renew_agent`), or the operator puts one there.
//!   No such file (or an empty one): no pull requests at all (no tools, no
//!   page, `/me` says `github: false`). Looked at on each use (`on`), not
//!   only at start: the file written later turns the feature on without a
//!   restart, removed turns it off. It needs, on the team's repositories:
//!   Pull requests read and write, Commit statuses read, Checks read when
//!   granted (else the check runs are left out, the statuses shown) (a
//!   fine-grained token, or a GitHub App's installation token).
//!   AGENT_GITHUB_API: GitHub's REST API (default
//!   https://api.github.com; the tests' fake GitHub).
//!
//! Tools (builtin.rs): `github_pr_open` (the gate always asks, tools.rs
//! ALWAYS_ASK; journaled, journal.rs) and `github_pr_status` (reads). The
//! page: the gate's preview and the card (GET /api/v1/github/pr), the
//! admin's choice of repositories (GET /api/v1/github, PUT and DELETE
//! /api/v1/github/repos/{name}).

use crate::api::{is_admin, who};
use crate::App;
use axum::{
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, put},
    Json, Router,
};
use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

pub const SCHEMA: &str = r#"
create table if not exists wgd_agent.github_repos (
  repo text primary key,
  github text not null,
  added_by text not null,
  added_at timestamptz not null default now()
);
"#;

/// The built-in tools of this module (builtin.rs; hidden without GitHub).
pub const TOOLS: &[&str] = &["github_pr_open", "github_pr_status", "github_pr_merge"];

const TITLE_MAX: usize = 200;
const BODY_MAX: usize = 20_000;
/// Files and commits shown in a preview.
pub(crate) const FILES_SHOWN: usize = 50;
pub(crate) const COMMITS_SHOWN: usize = 20;

/// Why something was not done: for the model (English) and the page (French).
#[derive(Debug, Clone, PartialEq)]
pub struct Refusal {
    pub en: String,
    pub fr: String,
}

pub(crate) fn no(en: impl Into<String>, fr: impl Into<String>) -> Refusal {
    Refusal { en: en.into(), fr: fr.into() }
}

/// A repository as mcp-git describes it (`/internal/repos`).
#[derive(Deserialize, Serialize, Clone, Debug)]
pub struct RepoInfo {
    pub name: String,
    #[serde(default)]
    pub github: Option<String>,
    #[serde(default = "main")]
    pub default_branch: String,
    #[serde(default)]
    pub protected: Vec<String>,
    #[serde(default)]
    pub description: String,
}

fn main() -> String {
    "main".into()
}

/// What a pull request is made of: the team's repository, its GitHub
/// name, the base (its default branch) and the head (the branch).
#[derive(Debug, Clone, PartialEq)]
pub struct Target {
    pub repo: String,
    pub github: String,
    pub base: String,
    pub head: String,
}

/// A check's state, and the overall one.
#[derive(Serialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum CheckState {
    /// Queued, requested, waiting: not started yet.
    Pending,
    Running,
    Success,
    Failure,
    /// No check nor status at all.
    #[serde(rename = "none")]
    Absent,
}

impl CheckState {
    pub fn fr(self) -> &'static str {
        match self {
            Self::Pending => "en attente",
            Self::Running => "en cours",
            Self::Success => "réussi",
            Self::Failure => "échoué",
            Self::Absent => "aucun test",
        }
    }

    pub(crate) fn en(self) -> &'static str {
        match self {
            Self::Pending => "pending (not started yet)",
            Self::Running => "running",
            Self::Success => "passed",
            Self::Failure => "FAILED",
            Self::Absent => "no test reported",
        }
    }
}

/// A check run (GitHub Actions and other apps): status queued |
/// in_progress | completed (| waiting | requested | pending), and once
/// completed its conclusion.
pub fn run_state(status: &str, conclusion: Option<&str>) -> CheckState {
    match status {
        "completed" => match conclusion.unwrap_or("") {
            "success" | "neutral" | "skipped" => CheckState::Success,
            // Completed without a conclusion: not known yet.
            "" => CheckState::Pending,
            // failure, cancelled, timed_out, action_required, startup_failure, stale
            _ => CheckState::Failure,
        },
        "in_progress" => CheckState::Running,
        _ => CheckState::Pending,
    }
}

/// A commit status (the older API): pending | success | failure | error.
pub fn status_state(state: &str) -> CheckState {
    match state {
        "success" => CheckState::Success,
        "failure" | "error" => CheckState::Failure,
        _ => CheckState::Pending,
    }
}

/// All of them: one failure fails; else one running runs; else one not
/// started waits; else all passed. None at all: no test.
pub fn overall(states: impl IntoIterator<Item = CheckState>) -> CheckState {
    let v: Vec<CheckState> = states.into_iter().collect();
    if v.is_empty() {
        return CheckState::Absent;
    }
    for s in [CheckState::Failure, CheckState::Running, CheckState::Pending] {
        if v.contains(&s) {
            return s;
        }
    }
    CheckState::Success
}

#[derive(Serialize, Clone, Debug)]
pub struct Check {
    pub name: String,
    pub state: CheckState,
    pub label: &'static str,
    pub url: Option<String>,
}

#[derive(Serialize, Clone, Debug)]
pub struct Checks {
    pub state: CheckState,
    pub label: &'static str,
    pub items: Vec<Check>,
}

#[derive(Serialize, Clone, Debug)]
pub struct Pr {
    pub number: u64,
    pub url: String,
    pub title: String,
    pub draft: bool,
    /// open | closed | merged
    pub state: String,
    pub base: String,
    pub head: String,
    pub head_sha: String,
}

pub(crate) fn pr_of(v: &Value) -> Option<Pr> {
    let s = |p: &str| v.pointer(p).and_then(Value::as_str).unwrap_or("").to_string();
    let merged = v.get("merged_at").is_some_and(|m| !m.is_null());
    Some(Pr {
        number: v.get("number")?.as_u64()?,
        url: s("/html_url"),
        title: s("/title"),
        draft: v.get("draft").and_then(Value::as_bool).unwrap_or(false),
        state: if merged { "merged".into() } else { s("/state") },
        base: s("/base/ref"),
        head: s("/head/ref"),
        head_sha: s("/head/sha"),
    })
}

/// A name GitHub would accept for an owner or a repository.
fn gh_name_ok(s: &str) -> bool {
    !s.is_empty() && s.len() <= 100 && s != "." && s != ".." && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
}

fn valid_github(r: &str) -> bool {
    r.split_once('/').is_some_and(|(o, n)| gh_name_ok(o) && gh_name_ok(n))
}

/// A branch name (mcp-git's rules).
pub(crate) fn valid_branch(b: &str) -> bool {
    !b.is_empty()
        && b.len() <= 100
        && !b.starts_with(['-', '/', '.'])
        && !b.ends_with(['/', '.'])
        && !b.contains("..")
        && !b.contains("//")
        && !b.ends_with(".lock")
        && b.chars().all(|c| c.is_ascii_alphanumeric() || "-_./".contains(c))
}

/// "wagu/*" matches every branch under wagu/ (mcp-git's glob).
pub(crate) fn glob(pattern: &str, name: &str) -> bool {
    match pattern.strip_suffix('*') {
        Some(prefix) => name.starts_with(prefix),
        None => pattern == name,
    }
}

/// Whether a branch may be the head of a pull request of this
/// repository: not its default branch, not a protected one.
pub fn head_refusal(info: &RepoInfo, branch: &str) -> Option<Refusal> {
    if !valid_branch(branch) {
        return Some(no(format!("`{branch}` is not a branch name"), format!("« {branch} » n'est pas un nom de branche")));
    }
    if branch == info.default_branch {
        return Some(no(
            format!("`{branch}` is the base branch of `{}`: a pull request goes from another branch into it, never from it (nothing is pushed or merged here)", info.name),
            format!("« {branch} » est la branche principale de « {} » : une pull request part d'une autre branche vers elle, jamais d'elle-même", info.name),
        ));
    }
    if info.protected.iter().any(|p| glob(p, branch)) {
        return Some(no(format!("`{branch}` of `{}` is protected: not the head of a pull request", info.name), format!("« {branch} » de « {} » est protégée : pas de pull request depuis elle", info.name)));
    }
    None
}

pub struct Github {
    api: String,
    token_file: PathBuf,
    git: String,
    key: String,
    http: reqwest::Client,
    /// The token file there at the last look (logs a change once).
    was_on: AtomicBool,
}

impl Github {
    /// AGENT_GITHUB_TOKEN_FILE (none: no pull requests), AGENT_GITHUB_API,
    /// and mcp-git (GIT_URL, INTERNAL_KEY): the repositories and branches.
    pub fn from_env() -> Option<Arc<Self>> {
        let token_file = std::env::var("AGENT_GITHUB_TOKEN_FILE").ok().filter(|s| !s.trim().is_empty())?;
        // compose always names it (/etc/wgd-agent/github.token); the file
        // may come later (wgd-cp writes it): `on` looks at each use.
        let git = std::env::var("GIT_URL").ok().filter(|u| !u.is_empty());
        let key = std::env::var("INTERNAL_KEY").ok().filter(|k| k.len() >= 32);
        let (Some(git), Some(key)) = (git, key) else {
            tracing::warn!("AGENT_GITHUB_TOKEN_FILE without mcp-git (GIT_URL, INTERNAL_KEY): no pull requests");
            return None;
        };
        let api = std::env::var("AGENT_GITHUB_API").ok().filter(|s| !s.trim().is_empty()).unwrap_or_else(|| "https://api.github.com".into());
        let http = reqwest::Client::builder().timeout(Duration::from_secs(20)).redirect(reqwest::redirect::Policy::none()).build().ok()?;
        let g = Self { api: api.trim_end_matches('/').to_string(), token_file: token_file.into(), git: git.trim_end_matches('/').to_string(), key, http, was_on: AtomicBool::new(false) };
        tracing::info!(api, token_file = %g.token_file.display(), "pull requests on GitHub when the token file is there");
        g.on();
        Some(Arc::new(g))
    }

    /// Is the token there now (a file, not empty)? Looked at on each use:
    /// wgd-cp may write it after the agent started, or remove it.
    pub fn on(&self) -> bool {
        let on = std::fs::metadata(&self.token_file).is_ok_and(|m| m.is_file() && m.len() > 0);
        if self.was_on.swap(on, Ordering::Relaxed) != on {
            if on {
                tracing::info!(token_file = %self.token_file.display(), "GitHub token there: pull requests on");
            } else {
                tracing::info!(token_file = %self.token_file.display(), "no GitHub token: no pull requests");
            }
        }
        on
    }
}

/// The pull requests' access when it is on now (the token file there).
pub fn active(app: &App) -> Option<&Arc<Github>> {
    app.github.as_ref().filter(|g| g.on())
}

impl Github {
    fn token(&self) -> Result<String, Refusal> {
        let t = std::fs::read_to_string(&self.token_file).map(|s| s.trim().to_string()).unwrap_or_default();
        if t.is_empty() {
            return Err(no("the GitHub access is not set up on the server (no token): tell the user to ask wagudesk's operator", "l'accès à GitHub n'est pas installé sur le serveur (pas de jeton) : à demander à l'opérateur wagudesk"));
        }
        Ok(t)
    }

    // ---------- mcp-git ----------

    async fn git_get(&self, what: &str, q: &[(&str, &str)]) -> Result<reqwest::Response, Refusal> {
        self.http
            .get(format!("{}/internal/{what}", self.git))
            .header("x-wgd-internal-key", &self.key)
            .query(q)
            .send()
            .await
            .map_err(|e| no(format!("mcp-git unreachable: {e}"), "le serveur des dépôts est injoignable"))
    }

    async fn git_json(&self, what: &str, q: &[(&str, &str)]) -> Result<Value, Refusal> {
        let r = self.git_get(what, q).await?;
        let ok = r.status().is_success();
        let text = r.text().await.unwrap_or_default();
        if !ok {
            return Err(no(format!("mcp-git: {}", text.trim()), format!("dépôts : {}", text.trim())));
        }
        serde_json::from_str(&text).map_err(|e| no(format!("mcp-git: {e}"), "réponse illisible du serveur des dépôts"))
    }

    async fn git_text(&self, what: &str, q: &[(&str, &str)]) -> Result<Option<String>, Refusal> {
        let r = self.git_get(what, q).await?;
        if r.status() == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        let ok = r.status().is_success();
        let text = r.text().await.unwrap_or_default();
        if !ok {
            return Err(no(format!("mcp-git: {}", text.trim()), format!("dépôts : {}", text.trim())));
        }
        Ok(Some(text.trim().to_string()))
    }

    /// The team's repositories (mcp-git).
    pub async fn repos(&self) -> Result<Vec<RepoInfo>, Refusal> {
        serde_json::from_value(self.git_json("repos", &[]).await?).map_err(|e| no(format!("mcp-git repos: {e}"), "réponse illisible du serveur des dépôts"))
    }

    /// The repositories an admin authorised: (repo, GitHub name then, who, when).
    async fn allowed(app: &App) -> Result<Vec<(String, String, String, chrono::DateTime<chrono::Utc>)>, Refusal> {
        sqlx::query_as("select repo, github, added_by, added_at from wgd_agent.github_repos order by repo")
            .fetch_all(app.db.pool())
            .await
            .map_err(|e| {
                tracing::error!("github_repos: {e:#}");
                no("internal error", "erreur interne")
            })
    }

    /// The pull request's base and head, every rule checked.
    pub async fn target(&self, app: &App, repo: &str, branch: &str) -> Result<(Target, RepoInfo), Refusal> {
        let (repo, branch) = (repo.trim(), branch.trim());
        let (github, info) = self.authorised(app, repo).await?;
        if let Some(r) = head_refusal(&info, branch) {
            return Err(r);
        }
        if self.git_text("rev", &[("repo", repo), ("rev", branch)]).await?.is_none() {
            return Err(no(format!("no branch `{branch}` in `{repo}` (branch_list lists them)"), format!("pas de branche « {branch} » dans « {repo} »")));
        }
        Ok((Target { repo: repo.into(), github, base: info.default_branch.clone(), head: branch.into() }, info))
    }

    /// A team's repository authorised for pull requests: its GitHub name
    /// (as authorised) and what mcp-git says of it.
    pub(crate) async fn authorised(&self, app: &App, repo: &str) -> Result<(String, RepoInfo), Refusal> {
        let repo = repo.trim();
        let repos = self.repos().await?;
        let allowed = Self::allowed(app).await?;
        let names = || allowed.iter().map(|a| a.0.as_str()).collect::<Vec<_>>().join(", ");
        let Some(info) = repos.into_iter().find(|r| r.name == repo) else {
            return Err(no(format!("no repository `{repo}` (authorised for pull requests: {})", or_none(&names())), format!("pas de dépôt « {repo} »")));
        };
        let Some(github) = info.github.clone().filter(|g| valid_github(g)) else {
            return Err(no(format!("`{repo}` is not on GitHub: no pull request possible"), format!("« {repo} » n'est pas sur GitHub")));
        };
        match allowed.iter().find(|a| a.0 == repo) {
            None => {
                return Err(no(
                    format!("`{repo}` is not authorised for pull requests (authorised: {}). An admin of the team authorises it on the page « Pull requests »; do not try another way", or_none(&names())),
                    format!("« {repo} » n'est pas autorisé pour les pull requests : une admin de l'équipe l'autorise sur la page « Pull requests »"),
                ))
            }
            Some(a) if a.1 != github => {
                return Err(no(
                    format!("`{repo}` now points to {github} on GitHub, not {} as authorised: an admin must authorise it again", a.1),
                    format!("« {repo} » pointe maintenant vers {github}, pas {} comme autorisé : une admin doit l'autoriser à nouveau", a.1),
                ))
            }
            Some(_) => {}
        }
        Ok((github, info))
    }

    /// What the branch changes since it left the base: files and commits.
    pub async fn changes(&self, t: &Target) -> Result<(Vec<(String, String)>, Vec<(String, String)>), Refusal> {
        let mb = self.git_text("merge-base", &[("repo", &t.repo), ("from", &t.base), ("to", &t.head)]).await?.unwrap_or_else(|| t.base.clone());
        let ch = self.git_json("changes", &[("repo", &t.repo), ("from", &mb), ("to", &t.head)]).await?;
        let files = ch.as_array().map(|a| a.iter().map(|c| (c["status"].as_str().unwrap_or("M").to_string(), c["path"].as_str().unwrap_or("").to_string())).collect()).unwrap_or_default();
        let range = format!("{mb}..{}", t.head);
        let log = self.git_json("log", &[("repo", &t.repo), ("range", &range), ("n", &COMMITS_SHOWN.to_string())]).await.unwrap_or(Value::Null);
        let commits = log.as_array().map(|a| a.iter().map(|c| (c["commit"].as_str().unwrap_or("").chars().take(7).collect(), c["subject"].as_str().unwrap_or("").to_string())).collect()).unwrap_or_default();
        Ok((files, commits))
    }

    // ---------- GitHub ----------

    pub(crate) async fn gh(&self, method: Method, path: &str, query: &[(&str, &str)], body: Option<Value>) -> Result<(u16, Value), Refusal> {
        let token = self.token()?;
        let mut req = self
            .http
            .request(method, format!("{}{path}", self.api))
            .bearer_auth(&token)
            .header("accept", "application/vnd.github+json")
            .header("x-github-api-version", "2022-11-28")
            .header("user-agent", "wgd-agent")
            .query(query);
        if let Some(b) = body {
            req = req.json(&b);
        }
        let r = req.send().await.map_err(|e| no(format!("GitHub unreachable: {}", hide(&e.to_string(), &token)), "GitHub est injoignable"))?;
        let status = r.status().as_u16();
        let text = hide(&r.text().await.unwrap_or_default(), &token);
        let v = serde_json::from_str(&text).unwrap_or(Value::String(text));
        if status == 401 || status == 403 {
            let m = gh_message(&v);
            return Err(no(format!("GitHub refused the access ({status}: {m}): the server's GitHub access lacks a right on this repository (pull requests, checks); tell the user to ask wagudesk's operator"), format!("GitHub refuse l'accès ({status}) : l'accès du serveur n'a pas les droits sur ce dépôt (pull requests, tests)")));
        }
        Ok((status, v))
    }

    /// The pull requests from this branch, newest first: the open one if
    /// any, else the latest.
    pub async fn find(&self, t: &Target) -> Result<Option<Pr>, Refusal> {
        let owner = t.github.split_once('/').map_or("", |(o, _)| o);
        let head = format!("{owner}:{}", t.head);
        let (s, v) = self.gh(Method::GET, &format!("/repos/{}/pulls", t.github), &[("state", "all"), ("head", &head), ("base", &t.base), ("per_page", "20")], None).await?;
        if s == 404 {
            return Err(no(format!("GitHub: no repository {} (or no access to it)", t.github), format!("GitHub : pas de dépôt {} (ou pas d'accès)", t.github)));
        }
        if s != 200 {
            return Err(no(format!("GitHub {s}: {}", gh_message(&v)), format!("GitHub {s} : {}", gh_message(&v))));
        }
        let prs: Vec<Pr> = v.as_array().map(|a| a.iter().filter_map(pr_of).filter(|p| p.head == t.head).collect()).unwrap_or_default();
        Ok(prs.iter().find(|p| p.state == "open").or(prs.first()).cloned())
    }

    /// A draft pull request from the head into the base, or the one already
    /// open from it (Ok(pr, true): opened now).
    pub async fn open(&self, t: &Target, title: &str, body: &str) -> Result<(Pr, bool), Refusal> {
        if let Some(p) = self.find(t).await?.filter(|p| p.state == "open") {
            return Ok((p, false));
        }
        let req = json!({ "title": title, "head": t.head, "base": t.base, "body": body, "draft": true, "maintainer_can_modify": false });
        let (s, v) = self.gh(Method::POST, &format!("/repos/{}/pulls", t.github), &[], Some(req)).await?;
        if s == 201 {
            let p = pr_of(&v).ok_or_else(|| no("GitHub: an unreadable answer", "GitHub : réponse illisible"))?;
            return Ok((p, true));
        }
        let m = gh_message(&v);
        let low = m.to_lowercase();
        if s == 422 && low.contains("already exists") {
            if let Some(p) = self.find(t).await?.filter(|p| p.state == "open") {
                return Ok((p, false));
            }
        }
        Err(if s == 422 && low.contains("no commits between") {
            no(format!("nothing to propose: `{}` has no change compared with `{}`", t.head, t.base), format!("rien à proposer : « {} » ne change rien par rapport à « {} »", t.head, t.base))
        } else if s == 422 && low.contains("draft") {
            no(format!("GitHub does not allow draft pull requests on {} (its plan): not opened, and never opened as ready instead", t.github), format!("GitHub n'accepte pas les pull requests en brouillon sur {} (son offre) : rien n'a été ouvert", t.github))
        } else if s == 422 && (low.contains("head") || low.contains("invalid")) {
            no(format!("GitHub does not know the branch `{}` yet (mcp-git mirrors it after each change; try again in a minute): {m}", t.head), format!("GitHub ne connaît pas encore la branche « {} » : réessayez dans une minute", t.head))
        } else {
            no(format!("GitHub {s}: {m}"), format!("GitHub {s} : {m}"))
        })
    }

    /// The head commit's checks: check runs and commit statuses.
    pub async fn checks(&self, github: &str, sha: &str) -> Result<Checks, Refusal> {
        let mut items = Vec::new();
        if !sha.is_empty() && sha.chars().all(|c| c.is_ascii_hexdigit()) {
            // The check runs need the App's optional Checks permission
            // (cp/src/gh_app.rs PR_OPTIONAL): refused, the statuses only.
            let (s, v) = self.gh(Method::GET, &format!("/repos/{github}/commits/{sha}/check-runs"), &[("per_page", "100")], None).await.unwrap_or((403, Value::Null));
            if s == 200 {
                for r in v.get("check_runs").and_then(Value::as_array).into_iter().flatten() {
                    let st = run_state(r["status"].as_str().unwrap_or(""), r["conclusion"].as_str());
                    items.push(Check { name: r["name"].as_str().unwrap_or("?").to_string(), state: st, label: st.fr(), url: r["html_url"].as_str().or(r["details_url"].as_str()).map(str::to_string) });
                }
            }
            let (s, v) = self.gh(Method::GET, &format!("/repos/{github}/commits/{sha}/status"), &[], None).await?;
            if s == 200 {
                for r in v.get("statuses").and_then(Value::as_array).into_iter().flatten() {
                    let st = status_state(r["state"].as_str().unwrap_or(""));
                    items.push(Check { name: r["context"].as_str().unwrap_or("?").to_string(), state: st, label: st.fr(), url: r["target_url"].as_str().filter(|u| !u.is_empty()).map(str::to_string) });
                }
            }
        }
        let state = overall(items.iter().map(|c| c.state));
        Ok(Checks { state, label: state.fr(), items })
    }

    /// Everything the page shows: base, head, what the branch changes, and
    /// its pull request with its checks (null: none yet).
    pub async fn view(&self, app: &App, repo: &str, branch: &str) -> Result<Value, Refusal> {
        let (t, _) = self.target(app, repo, branch).await?;
        let (files, commits) = self.changes(&t).await?;
        let pr = self.find(&t).await?;
        let local = self.git_text("rev", &[("repo", &t.repo), ("rev", &t.head)]).await?.unwrap_or_default();
        let pr = match pr {
            Some(p) => {
                let checks = self.checks(&t.github, &p.head_sha).await?;
                let mut v = serde_json::to_value(&p).unwrap_or_default();
                v["checks"] = serde_json::to_value(&checks).unwrap_or_default();
                v["synced"] = json!(local.is_empty() || p.head_sha == local);
                v
            }
            None => Value::Null,
        };
        Ok(json!({
            "repo": t.repo, "github": t.github, "base": t.base, "head": t.head,
            "files": files.iter().take(FILES_SHOWN).map(|(s, p)| json!({"status": s, "path": p})).collect::<Vec<_>>(),
            "files_total": files.len(),
            "commits": commits.iter().map(|(c, s)| json!({"commit": c, "subject": s})).collect::<Vec<_>>(),
            "pr": pr,
        }))
    }
}

fn or_none(s: &str) -> &str {
    if s.is_empty() { "none yet" } else { s }
}

/// GitHub's error message (and its first error's).
pub(crate) fn gh_message(v: &Value) -> String {
    let m = v.get("message").and_then(Value::as_str).unwrap_or("").to_string();
    let first = v.pointer("/errors/0/message").and_then(Value::as_str).or_else(|| v.pointer("/errors/0/code").and_then(Value::as_str)).unwrap_or("");
    let out = if first.is_empty() { m } else { format!("{m}: {first}") };
    let out: String = if out.is_empty() { v.as_str().unwrap_or("").chars().take(200).collect() } else { out };
    out.chars().take(300).collect()
}

/// The token never leaves in a text.
fn hide(s: &str, token: &str) -> String {
    if token.len() >= 8 { s.replace(token, "[jeton masqué]") } else { s.to_string() }
}

fn files_text(files: &[(String, String)]) -> String {
    let mut out: Vec<String> = files.iter().take(FILES_SHOWN).map(|(s, p)| format!("  {s} {p}")).collect();
    if files.len() > FILES_SHOWN {
        out.push(format!("  … and {} more", files.len() - FILES_SHOWN));
    }
    out.join("\n")
}

pub(crate) fn checks_text(c: &Checks) -> String {
    let mut out = format!("Checks: {}", c.state.en());
    if !c.items.is_empty() {
        let n = |s: CheckState| c.items.iter().filter(|x| x.state == s).count();
        out.push_str(&format!(" ({} failed, {} running, {} pending, {} passed)", n(CheckState::Failure), n(CheckState::Running), n(CheckState::Pending), n(CheckState::Success)));
        for x in &c.items {
            out.push_str(&format!("\n- {}: {}{}", x.name, x.state.en(), x.url.as_deref().map(|u| format!(" ({u})")).unwrap_or_default()));
        }
    }
    out
}

fn pr_head(p: &Pr, how: &str) -> String {
    let st = match p.state.as_str() {
        "merged" => "merged",
        "closed" => "closed",
        _ if p.draft => "draft",
        _ => "open, ready for review",
    };
    format!("Pull request #{} ({st}{how}): {}", p.number, p.url)
}

// ---------- the tools (builtin.rs) ----------

pub(crate) fn off() -> String {
    "pull requests on GitHub are not set up for this team (no GitHub access on the server)".into()
}

/// github_pr_open: after the user's yes (the gate).
pub async fn tool_open(app: &App, who: &crate::Member, repo: &str, branch: &str, title: &str, body: Option<&str>) -> Result<String, String> {
    let g = active(app).ok_or_else(off)?;
    let title = title.trim();
    if title.is_empty() || title.chars().count() > TITLE_MAX {
        return Err(format!("title: 1 to {TITLE_MAX} characters"));
    }
    let body = body.unwrap_or("").trim();
    if body.chars().count() > BODY_MAX {
        return Err(format!("body: {BODY_MAX} characters at most"));
    }
    let (t, _) = g.target(app, repo, branch).await.map_err(|r| r.en)?;
    let name = if who.name.is_empty() { who.login.clone() } else { who.name.clone() };
    let body = format!("{body}{}_Brouillon ouvert par l'assistant {} (wagudesk) à la demande de {name}._", if body.is_empty() { "" } else { "\n\n---\n" }, app.name);
    let (p, created) = g.open(&t, title, &body).await.map_err(|r| r.en)?;
    tracing::info!(login = who.login, repo = t.repo, head = t.head, number = p.number, created, "github_pr_open");
    let checks = g.checks(&t.github, &p.head_sha).await.map_err(|r| r.en)?;
    let how = if created { ", opened now" } else { ", already open: not opened twice" };
    Ok(format!(
        "{}\nRepository {} ({}): {} → {}\n{}\nThe user sees it as a card with the link and the checks. Nothing is merged: reviewing and merging happen on GitHub, by people.",
        pr_head(&p, how),
        t.repo,
        t.github,
        t.head,
        t.base,
        checks_text(&checks)
    ))
}

/// github_pr_status: a branch's pull request and its checks, or what it
/// would propose; without a repository, those authorised.
pub async fn tool_status(app: &App, repo: Option<&str>, branch: Option<&str>) -> Result<String, String> {
    let g = active(app).ok_or_else(off)?;
    let repo = repo.map(str::trim).filter(|s| !s.is_empty());
    let Some(repo) = repo else {
        let allowed = Github::allowed(app).await.map_err(|r| r.en)?;
        let infos = g.repos().await.map_err(|r| r.en)?;
        if allowed.is_empty() {
            return Ok("No repository is authorised for pull requests yet: an admin of the team authorises them on the page « Pull requests ».".into());
        }
        let mut out = vec!["Repositories authorised for pull requests (base: their default branch):".to_string()];
        for (r, gh, _, _) in &allowed {
            let base = infos.iter().find(|i| i.name == *r).map_or("?", |i| i.default_branch.as_str());
            out.push(format!("- {r} ({gh}), base {base}"));
        }
        return Ok(out.join("\n"));
    };
    let branch = branch.map(str::trim).filter(|s| !s.is_empty()).ok_or("branch: the branch of the pull request")?;
    let (t, _) = g.target(app, repo, branch).await.map_err(|r| r.en)?;
    match g.find(&t).await.map_err(|r| r.en)? {
        Some(p) => {
            let checks = g.checks(&t.github, &p.head_sha).await.map_err(|r| r.en)?;
            Ok(format!("{}\nRepository {} ({}): {} → {}\nHead commit: {}\n{}", pr_head(&p, ""), t.repo, t.github, t.head, t.base, p.head_sha, checks_text(&checks)))
        }
        None => {
            let (files, commits) = g.changes(&t).await.map_err(|r| r.en)?;
            let mut out = format!("No pull request from `{}` yet. It would go into `{}` of {} ({}).\nChanges since `{}` left `{}`: {} file(s)\n{}", t.head, t.base, t.repo, t.github, t.head, t.base, files.len(), files_text(&files));
            if !commits.is_empty() {
                out.push_str(&format!("\nCommits ({}):\n{}", commits.len(), commits.iter().map(|(c, s)| format!("  {c} {s}")).collect::<Vec<_>>().join("\n")));
            }
            out.push_str("\nTo open it as a draft: github_pr_open (the user confirms it in the page, with this summary).");
            Ok(out)
        }
    }
}

// ---------- the page's API ----------

pub fn router(app: Arc<App>) -> Router {
    Router::new()
        .route("/api/v1/github", get(list))
        .route("/api/v1/github/repos/{name}", put(allow).delete(disallow))
        .route("/api/v1/github/pr", get(pr_view))
        .with_state(app)
}

fn err(code: StatusCode, msg: &str) -> Response {
    (code, Json(json!({ "error": msg }))).into_response()
}

macro_rules! member {
    ($app:expr, $h:expr) => {
        match who(&$app, &$h) {
            Ok(m) => m,
            Err(r) => return r,
        }
    };
}

/// The team's repositories on GitHub and those authorised.
async fn list(State(app): State<Arc<App>>, h: HeaderMap) -> Response {
    let m = member!(app, h);
    let Some(g) = active(&app) else { return Json(json!({ "configured": false, "editable": false, "repos": [] })).into_response() };
    let infos = match g.repos().await {
        Ok(r) => r,
        Err(r) => return err(StatusCode::BAD_GATEWAY, &r.fr),
    };
    let allowed = match Github::allowed(&app).await {
        Ok(a) => a,
        Err(r) => return err(StatusCode::INTERNAL_SERVER_ERROR, &r.fr),
    };
    let repos: Vec<Value> = infos
        .iter()
        .filter(|i| i.github.as_deref().is_some_and(valid_github))
        .map(|i| {
            let a = allowed.iter().find(|a| a.0 == i.name);
            let gh = i.github.clone().unwrap_or_default();
            json!({
                "name": i.name, "github": gh, "base": i.default_branch, "protected": i.protected, "description": i.description,
                "allowed": a.is_some_and(|a| a.1 == gh),
                "changed": a.is_some_and(|a| a.1 != gh),
                "added_by": a.map(|a| crate::api::name_of(&app, &a.2)),
                "added_at": a.map(|a| a.3),
            })
        })
        .collect();
    Json(json!({ "configured": true, "editable": is_admin(&m), "repos": repos })).into_response()
}

/// An admin authorises a repository (its GitHub name as it is now).
async fn allow(State(app): State<Arc<App>>, h: HeaderMap, Path(name): Path<String>) -> Response {
    let m = member!(app, h);
    if !is_admin(&m) {
        return err(StatusCode::FORBIDDEN, "réservé aux admins de l'équipe");
    }
    let Some(g) = active(&app) else { return err(StatusCode::CONFLICT, "l'accès à GitHub n'est pas installé sur ce serveur") };
    let infos = match g.repos().await {
        Ok(r) => r,
        Err(r) => return err(StatusCode::BAD_GATEWAY, &r.fr),
    };
    let Some(gh) = infos.iter().find(|i| i.name == name).and_then(|i| i.github.clone()).filter(|g| valid_github(g)) else {
        return err(StatusCode::NOT_FOUND, "pas de dépôt de l'équipe sur GitHub à ce nom");
    };
    let r = sqlx::query(
        "insert into wgd_agent.github_repos (repo, github, added_by) values ($1, $2, $3)
         on conflict (repo) do update set github = excluded.github, added_by = excluded.added_by, added_at = now()",
    )
    .bind(&name)
    .bind(&gh)
    .bind(&m.login)
    .execute(app.db.pool())
    .await;
    if let Err(e) = r {
        tracing::error!("github_repos: {e:#}");
        return err(StatusCode::INTERNAL_SERVER_ERROR, "erreur interne");
    }
    tracing::info!(login = m.login, repo = name, github = gh, "pull requests authorised");
    list(State(app.clone()), h).await
}

async fn disallow(State(app): State<Arc<App>>, h: HeaderMap, Path(name): Path<String>) -> Response {
    let m = member!(app, h);
    if !is_admin(&m) {
        return err(StatusCode::FORBIDDEN, "réservé aux admins de l'équipe");
    }
    if let Err(e) = sqlx::query("delete from wgd_agent.github_repos where repo = $1").bind(&name).execute(app.db.pool()).await {
        tracing::error!("github_repos: {e:#}");
        return err(StatusCode::INTERNAL_SERVER_ERROR, "erreur interne");
    }
    tracing::info!(login = m.login, repo = name, "pull requests no longer authorised");
    list(State(app.clone()), h).await
}

#[derive(Deserialize)]
struct PrQ {
    repo: String,
    branch: String,
}

/// A branch's pull request as the page shows it (the gate's preview, the card).
async fn pr_view(State(app): State<Arc<App>>, h: HeaderMap, Query(q): Query<PrQ>) -> Response {
    let _m = member!(app, h);
    let Some(g) = active(&app) else { return err(StatusCode::CONFLICT, "l'accès à GitHub n'est pas installé sur ce serveur") };
    match g.view(&app, &q.repo, &q.branch).await {
        Ok(v) => Json(v).into_response(),
        Err(r) => err(StatusCode::UNPROCESSABLE_ENTITY, &r.fr),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_states() {
        use CheckState::*;
        assert_eq!(run_state("queued", None), Pending);
        assert_eq!(run_state("waiting", None), Pending);
        assert_eq!(run_state("in_progress", None), Running);
        assert_eq!(run_state("completed", Some("success")), Success);
        assert_eq!(run_state("completed", Some("skipped")), Success);
        for c in ["failure", "cancelled", "timed_out", "action_required", "startup_failure"] {
            assert_eq!(run_state("completed", Some(c)), Failure, "{c}");
        }
        assert_eq!(status_state("pending"), Pending);
        assert_eq!(status_state("error"), Failure);
        assert_eq!(status_state("success"), Success);
        // A failure is never « not run yet », and nothing at all is « aucun test ».
        assert_eq!(overall([]), Absent);
        assert_eq!(overall([Success, Pending]), Pending);
        assert_eq!(overall([Success, Running, Pending]), Running);
        assert_eq!(overall([Pending, Running, Failure, Success]), Failure);
        assert_eq!(overall([Success, Success]), Success);
        assert_eq!(Absent.fr(), "aucun test");
        assert_eq!(Pending.fr(), "en attente");
        assert_eq!(Failure.fr(), "échoué");
    }

    #[test]
    fn heads() {
        let info = RepoInfo { name: "site".into(), github: Some("o/site".into()), default_branch: "main".into(), protected: vec!["main".into(), "release/*".into()], description: String::new() };
        assert!(head_refusal(&info, "main").is_some_and(|r| r.en.contains("base branch")));
        assert!(head_refusal(&info, "release/1.0").is_some_and(|r| r.en.contains("protected")));
        assert!(head_refusal(&info, "../main").is_some());
        assert!(head_refusal(&info, "-x").is_some());
        assert_eq!(head_refusal(&info, "wagu/new-page"), Option::None);
        let other = RepoInfo { default_branch: "trunk".into(), protected: vec![], ..info };
        assert!(head_refusal(&other, "trunk").is_some());
    }

    #[test]
    fn prs_and_texts() {
        let v = json!({"number": 7, "html_url": "https://github.com/o/r/pull/7", "title": "T", "draft": true, "state": "open", "merged_at": null, "base": {"ref": "main"}, "head": {"ref": "wagu/x", "sha": "abc"}});
        let p = pr_of(&v).unwrap();
        assert_eq!((p.number, p.draft, p.state.as_str(), p.head.as_str()), (7, true, "open", "wagu/x"));
        assert_eq!(pr_head(&p, ", opened now"), "Pull request #7 (draft, opened now): https://github.com/o/r/pull/7");
        let merged = pr_of(&json!({"number": 8, "state": "closed", "merged_at": "2026-12-01T00:00:00Z"})).unwrap();
        assert_eq!(merged.state, "merged");
        assert_eq!(hide("Bearer ghs_secret123 x", "ghs_secret123"), "Bearer [jeton masqué] x");
        assert_eq!(gh_message(&json!({"message": "Validation Failed", "errors": [{"message": "No commits between main and x"}]})), "Validation Failed: No commits between main and x");
        assert!(valid_github("o/r.js") && !valid_github("o") && !valid_github("o/../r") && !valid_github("o/r?x"));
    }
}
