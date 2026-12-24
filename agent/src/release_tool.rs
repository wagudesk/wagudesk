//! Releasing wagudesk from the chat (docs/developers/self-development.md,
//! Lot 4): `wagudesk_release(commit)` starts the workflow `release.yml` of
//! wagudesk's own repository on the CI runner of the production server,
//! after a superadmin's yes; `wagudesk_release_status(commit)` and the
//! card follow its run.
//!
//! - Listed only when the team develops wagudesk (AGENT_DEVELOP=on, set by
//!   wgd from customer.toml `[agent] develop`), the GitHub access is on
//!   (github.rs: the token file), and the member is a wagudesk superadmin
//!   (AGENT_SUPERADMINS, by e-mail, as api.rs `/me`). Each call checks all
//!   three again: a tool not listed is never enough of a lock.
//! - The repository: AGENT_RELEASE_REPO (default `wagudesk/wagudesk`); the
//!   workflow: `release.yml`, its job `release`.
//! - The gate (tools.rs ALWAYS_ASK) shows the server's preview (GET
//!   /api/v1/release/preview), never the model's words: the commit (short
//!   SHA, message, author), whether it is on `main`, its checks (all green
//!   required; the release job's own check runs left out: a failed release
//!   of that commit does not block the next one), the commit in production
//!   and the commits since, and what is deployed.
//! - The commit in production: the input of the newest **successful**
//!   run of `release.yml` (its run name is `release <commit>`, set by the
//!   workflow; GitHub's runs API gives it as `display_title`). Releases
//!   from the operator's machine (`wgd release`) do not appear there: then
//!   the preview says the commit in production is not known.
//! - At run time: on `main` and green checked again, then
//!   `POST /repos/{repo}/actions/workflows/release.yml/dispatches`
//!   `{ref: "main", inputs: {commit}}` (the token needs Actions: write,
//!   cp/src/gh_app.rs for teams with `[agent] develop`). The run is found
//!   by its run name, created after the dispatch.
//! - Journaled (journal.rs): « Mise en production », kind `github`.
//! - The token stays here (github.rs): read from AGENT_GITHUB_TOKEN_FILE on
//!   each call, never in an answer, a log or the model's context.

use crate::api::who;
use crate::github::{self, CheckState, Checks};
use crate::{App, Member};
use axum::{
    extract::{Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};
use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;

/// The built-in tools of this module (builtin.rs; hidden unless `listed`).
pub const TOOLS: &[&str] = &["wagudesk_release", "wagudesk_release_status"];

pub const WORKFLOW: &str = "release.yml";
/// The workflow's job: its check runs on the commit are not the commit's tests.
pub const JOB: &str = "release";
/// Commits shown since the one in production.
const SINCE_SHOWN: usize = 20;
/// How long the dispatch's run is looked for (GitHub lists it within seconds).
const FIND_TRIES: u32 = 6;

/// Why something was not done: for the model (English) and the page (French).
#[derive(Debug, Clone, PartialEq)]
pub struct Refusal {
    pub en: String,
    pub fr: String,
}

fn no(en: impl Into<String>, fr: impl Into<String>) -> Refusal {
    Refusal { en: en.into(), fr: fr.into() }
}

/// The team develops wagudesk (customer.toml `[agent] develop`, through wgd).
pub fn develop_on() -> bool {
    std::env::var("AGENT_DEVELOP").is_ok_and(|v| v.trim() == "on")
}

pub fn is_superadmin(app: &App, m: &Member) -> bool {
    !m.email.is_empty() && app.superadmins.iter().any(|e| e.eq_ignore_ascii_case(&m.email))
}

/// Whether this member has the release tools now (tools.rs).
pub fn listed(app: &App, login: &str) -> bool {
    develop_on() && github::active(app).is_some() && app.members.get().iter().any(|m| m.login == login && is_superadmin(app, m))
}

/// The same, with the reason for who has not.
fn allowed(app: &App, m: &Member) -> Result<(), Refusal> {
    if !develop_on() {
        return Err(no("releasing wagudesk is not enabled for this team", "la mise en production de wagudesk n'est pas activée pour cette équipe"));
    }
    if github::active(app).is_none() {
        return Err(no("the GitHub access is not set up on the server (no token)", "l'accès à GitHub n'est pas installé sur le serveur"));
    }
    if !is_superadmin(app, m) {
        return Err(no(
            "only a wagudesk superadmin may release wagudesk: tell the user so, and do not try another way",
            "réservé aux superadmins de wagudesk",
        ));
    }
    Ok(())
}

pub fn repo() -> String {
    std::env::var("AGENT_RELEASE_REPO").ok().map(|s| s.trim().to_string()).filter(|r| r.split_once('/').is_some_and(|(o, n)| ok_name(o) && ok_name(n))).unwrap_or_else(|| "wagudesk/wagudesk".into())
}

fn ok_name(s: &str) -> bool {
    !s.is_empty() && s.len() <= 100 && s != "." && s != ".." && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
}

/// A full commit SHA (40 lowercase hex), as the workflow's input wants it.
pub fn valid_commit(c: &str) -> bool {
    c.len() == 40 && c.chars().all(|x| x.is_ascii_digit() || ('a'..='f').contains(&x))
}

/// The run name the workflow gives itself (`run-name`).
#[cfg(test)]
pub fn run_name(commit: &str) -> String {
    format!("release {commit}")
}

/// The commit of a run name ("release <sha>"), if it is one.
pub fn commit_of(title: &str) -> Option<String> {
    let c = title.trim().strip_prefix("release ")?.trim();
    valid_commit(c).then(|| c.to_string())
}

fn short(c: &str) -> String {
    c.chars().take(7).collect()
}

fn first_line(s: &str) -> String {
    s.lines().next().unwrap_or("").chars().take(200).collect()
}

/// The token never leaves in a text.
fn hide(s: &str, token: &str) -> String {
    if token.len() >= 8 { s.replace(token, "[jeton masqué]") } else { s.to_string() }
}

/// GitHub, with the server's token (github.rs's file, read on each call).
struct Gh {
    api: String,
    token: String,
    repo: String,
    http: reqwest::Client,
}

impl Gh {
    fn new() -> Result<Self, Refusal> {
        let file = std::env::var("AGENT_GITHUB_TOKEN_FILE").unwrap_or_default();
        let token = std::fs::read_to_string(file.trim()).map(|s| s.trim().to_string()).unwrap_or_default();
        if token.is_empty() {
            return Err(no("the GitHub access is not set up on the server (no token)", "l'accès à GitHub n'est pas installé sur le serveur"));
        }
        let api = std::env::var("AGENT_GITHUB_API").ok().filter(|s| !s.trim().is_empty()).unwrap_or_else(|| "https://api.github.com".into());
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(20))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| no(format!("http client: {e}"), "erreur interne"))?;
        Ok(Self { api: api.trim_end_matches('/').to_string(), token, repo: repo(), http })
    }

    async fn call(&self, method: Method, path: &str, query: &[(&str, &str)], body: Option<Value>) -> Result<(u16, Value), Refusal> {
        let mut req = self
            .http
            .request(method, format!("{}/repos/{}{path}", self.api, self.repo))
            .bearer_auth(&self.token)
            .header("accept", "application/vnd.github+json")
            .header("x-github-api-version", "2022-11-28")
            .header("user-agent", "wgd-agent")
            .query(query);
        if let Some(b) = body {
            req = req.json(&b);
        }
        let r = req.send().await.map_err(|e| no(format!("GitHub unreachable: {}", hide(&e.to_string(), &self.token)), "GitHub est injoignable"))?;
        let status = r.status().as_u16();
        let text = hide(&r.text().await.unwrap_or_default(), &self.token);
        let v = serde_json::from_str(&text).unwrap_or(Value::String(text));
        if status == 401 || status == 403 {
            let m = message(&v);
            return Err(no(
                format!("GitHub refused the access ({status}: {m}): the server's GitHub access lacks a right on {} (contents, checks, actions); tell the user to ask wagudesk's operator", self.repo),
                format!("GitHub refuse l'accès ({status}) : l'accès du serveur n'a pas les droits nécessaires sur {}", self.repo),
            ));
        }
        Ok((status, v))
    }

    async fn get(&self, path: &str, query: &[(&str, &str)]) -> Result<Value, Refusal> {
        let (s, v) = self.call(Method::GET, path, query, None).await?;
        if s == 404 || s == 422 {
            return Err(no(format!("GitHub {s} on {path}: {}", message(&v)), format!("GitHub {s} : {}", message(&v))));
        }
        if s != 200 {
            return Err(no(format!("GitHub {s}: {}", message(&v)), format!("GitHub {s} : {}", message(&v))));
        }
        Ok(v)
    }
}

fn message(v: &Value) -> String {
    v.get("message").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| v.as_str().unwrap_or("").chars().take(200).collect()).chars().take(300).collect()
}

#[derive(Serialize, Clone, Debug)]
pub struct Commit {
    pub sha: String,
    pub short: String,
    pub message: String,
    pub author: String,
    pub url: String,
}

fn commit_from(v: &Value) -> Commit {
    let sha = v["sha"].as_str().unwrap_or("").to_string();
    Commit {
        short: short(&sha),
        message: first_line(v.pointer("/commit/message").and_then(Value::as_str).unwrap_or("")),
        author: v.pointer("/commit/author/name").and_then(Value::as_str).or(v.pointer("/author/login").and_then(Value::as_str)).unwrap_or("").to_string(),
        url: v["html_url"].as_str().unwrap_or("").to_string(),
        sha,
    }
}

/// Everything the gate shows, and whether it may go.
#[derive(Serialize, Clone, Debug)]
pub struct Preview {
    pub repo: String,
    pub commit: Commit,
    pub on_main: bool,
    pub checks: Checks,
    /// The commit in production (the last successful release run's), if known.
    pub production: Option<Commit>,
    /// From production to this commit: ahead (new commits), identical,
    /// behind (a step back), diverged, unknown (no production known).
    pub direction: String,
    pub since: Vec<Commit>,
    pub since_total: usize,
    /// What the workflow deploys, in order.
    pub steps: Vec<&'static str>,
    /// Why it would be refused (French), none: it may go.
    pub refusal: Option<String>,
    #[serde(skip)]
    refusal_en: Option<String>,
}

pub const STEPS: &[&str] = &["wgd-cp", "wgd-auth", "documentation", "chaque équipe déployée sur le serveur"];

/// The checks without the release job's own runs, and their overall state.
pub fn without_release(c: Checks) -> Checks {
    let items: Vec<github::Check> = c.items.into_iter().filter(|i| i.name != JOB).collect();
    let state = github::overall(items.iter().map(|i| i.state));
    Checks { state, label: state.fr(), items }
}

/// Why a commit may not be released (en, fr): not on main, checks not green.
pub fn refusal(on_main: bool, checks: CheckState) -> Option<Refusal> {
    if !on_main {
        return Some(no(
            "this commit is not on `main`: only a commit of `main` is released (merged after review first)",
            "ce commit n'est pas sur main : seul un commit de main est mis en production",
        ));
    }
    match checks {
        CheckState::Success => None,
        CheckState::Absent => Some(no("this commit has no check (no test reported): nothing is released without green checks", "aucun test n'a été signalé sur ce commit : rien n'est mis en production sans tests au vert")),
        CheckState::Failure => Some(no("a check of this commit FAILED: nothing is released without every check green", "un test de ce commit a échoué : rien n'est mis en production sans tous les tests au vert")),
        CheckState::Running | CheckState::Pending => Some(no("the checks of this commit are not finished: wait until every one is green, then ask again", "les tests de ce commit ne sont pas terminés : attendre qu'ils soient tous au vert")),
    }
}

async fn preview(app: &App, commit: &str) -> Result<Preview, Refusal> {
    let commit = commit.trim();
    if !valid_commit(commit) {
        return Err(no("commit: the full SHA of a commit of main (40 hexadecimal characters, lowercase)", "commit : le SHA complet d'un commit (40 caractères hexadécimaux)"));
    }
    let gh = Gh::new()?;
    let c = commit_from(&gh.get(&format!("/commits/{commit}"), &[]).await.map_err(|r| no(format!("no commit {commit} in {}: {}", gh.repo, r.en), format!("pas de commit {} dans {}", short(commit), gh.repo)))?);
    // compare commit...main: main is ahead of it (or it is main) when it is on main.
    let cmp = gh.get(&format!("/compare/{commit}...main"), &[("per_page", "1")]).await?;
    let on_main = matches!(cmp["status"].as_str(), Some("ahead" | "identical"));
    let g = github::active(app).ok_or_else(|| no("the GitHub access is not set up on the server (no token)", "l'accès à GitHub n'est pas installé sur le serveur"))?;
    let checks = without_release(g.checks(&gh.repo, commit).await.map_err(|r| no(r.en, r.fr))?);
    // The commit in production: the newest successful release run's.
    let runs = gh.get(&format!("/actions/workflows/{WORKFLOW}/runs"), &[("status", "success"), ("per_page", "20")]).await.unwrap_or(Value::Null);
    let prod = runs["workflow_runs"].as_array().into_iter().flatten().find_map(|r| commit_of(r["display_title"].as_str().unwrap_or("")));
    let (mut production, mut direction, mut since, mut since_total) = (None, "unknown".to_string(), Vec::new(), 0);
    if let Some(p) = prod {
        if let Ok(v) = gh.get(&format!("/compare/{p}...{commit}"), &[("per_page", "100")]).await {
            direction = v["status"].as_str().unwrap_or("unknown").to_string();
            let all: Vec<Commit> = v["commits"].as_array().into_iter().flatten().map(commit_from).collect();
            since_total = v["total_commits"].as_u64().map_or(all.len(), |n| n as usize);
            // Newest first.
            since = all.into_iter().rev().take(SINCE_SHOWN).collect();
            production = Some(v.get("base_commit").map(commit_from).filter(|c| !c.sha.is_empty()).unwrap_or(Commit { short: short(&p), sha: p, message: String::new(), author: String::new(), url: String::new() }));
        }
    }
    let r = refusal(on_main, checks.state);
    Ok(Preview {
        repo: gh.repo,
        commit: c,
        on_main,
        checks,
        production,
        direction,
        since,
        since_total,
        steps: STEPS.to_vec(),
        refusal: r.as_ref().map(|r| r.fr.clone()),
        refusal_en: r.map(|r| r.en),
    })
}

/// A run of the workflow, as the card shows it.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Run {
    pub id: u64,
    pub commit: String,
    /// queued | in_progress | success | failure
    pub state: String,
    pub label: String,
    pub url: String,
    /// The step running now (in progress), or the one that failed.
    pub step: Option<String>,
    pub created_at: String,
}

/// A run's state from GitHub's status and conclusion: (state, label).
pub fn run_state(status: &str, conclusion: Option<&str>) -> (&'static str, &'static str) {
    match status {
        "completed" => match conclusion.unwrap_or("") {
            "success" => ("success", "réussie"),
            "cancelled" => ("failure", "annulée"),
            "" => ("in_progress", "en cours"),
            _ => ("failure", "échouée"),
        },
        "in_progress" => ("in_progress", "en cours"),
        _ => ("queued", "en file d'attente"),
    }
}

fn run_from(v: &Value) -> Option<Run> {
    let commit = commit_of(v["display_title"].as_str().unwrap_or(""))?;
    let (state, label) = run_state(v["status"].as_str().unwrap_or(""), v["conclusion"].as_str());
    Some(Run {
        id: v["id"].as_u64()?,
        commit,
        state: state.into(),
        label: label.into(),
        url: v["html_url"].as_str().unwrap_or("").to_string(),
        step: None,
        created_at: v["created_at"].as_str().unwrap_or("").to_string(),
    })
}

/// The newest run of the workflow for this commit (any commit: None),
/// created at or after `since` (RFC 3339, compared as text: GitHub's format).
async fn find_run(gh: &Gh, commit: Option<&str>, since: Option<&str>) -> Result<Option<Run>, Refusal> {
    let v = gh.get(&format!("/actions/workflows/{WORKFLOW}/runs"), &[("event", "workflow_dispatch"), ("per_page", "30")]).await?;
    let mut run = v["workflow_runs"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(run_from)
        .filter(|r| commit.is_none_or(|c| r.commit == c))
        .filter(|r| since.is_none_or(|s| r.created_at.as_str() >= s))
        .max_by(|a, b| a.created_at.cmp(&b.created_at).then(a.id.cmp(&b.id)));
    if let Some(r) = run.as_mut() {
        if r.state != "queued" {
            if let Ok(j) = gh.get(&format!("/actions/runs/{}/jobs", r.id), &[]).await {
                let steps: Vec<&Value> = j["jobs"].as_array().into_iter().flatten().flat_map(|j| j["steps"].as_array().into_iter().flatten()).collect();
                let pick = if r.state == "failure" {
                    steps.iter().find(|s| matches!(s["conclusion"].as_str(), Some("failure" | "cancelled" | "timed_out")))
                } else {
                    steps.iter().find(|s| s["status"].as_str() == Some("in_progress"))
                };
                r.step = pick.and_then(|s| s["name"].as_str()).map(str::to_string);
            }
        }
    }
    Ok(run)
}

fn run_text(r: &Run) -> String {
    let what = match r.state.as_str() {
        "success" => "succeeded: wagudesk is in production at this commit".to_string(),
        "failure" => format!("{} ({}){}: the release stopped at the first failure; the job's summary on GitHub says which step and what is left undone", if r.label == "annulée" { "CANCELLED" } else { "FAILED" }, r.label, r.step.as_deref().map(|s| format!(" at step « {s} »")).unwrap_or_default()),
        "in_progress" => format!("in progress{}", r.step.as_deref().map(|s| format!(" (step « {s} »)")).unwrap_or_default()),
        _ => "queued (waiting for the runner)".to_string(),
    };
    format!("Release of {} (commit {}): {what}.\nWorkflow run: {}", short(&r.commit), r.commit, r.url)
}

// ---------- the tools (builtin.rs) ----------

/// wagudesk_release: after the superadmin's yes (the gate).
pub async fn tool_release(app: &App, who: &Member, commit: &str) -> Result<String, String> {
    allowed(app, who).map_err(|r| r.en)?;
    let commit = commit.trim().to_ascii_lowercase();
    // Checked again now: main may have moved, a check may have failed since the gate.
    let p = preview(app, &commit).await.map_err(|r| r.en)?;
    if let Some(r) = p.refusal_en {
        return Err(format!("not released: {r}"));
    }
    let gh = Gh::new().map_err(|r| r.en)?;
    // GitHub's own clock for created_at: a margin for the two clocks.
    let since = (chrono::Utc::now() - chrono::Duration::seconds(120)).format("%Y-%m-%dT%H:%M:%SZ").to_string();
    let (s, v) = gh.call(Method::POST, &format!("/actions/workflows/{WORKFLOW}/dispatches"), &[], Some(json!({ "ref": "main", "inputs": { "commit": commit } }))).await.map_err(|r| r.en)?;
    if s != 204 {
        return Err(format!("GitHub refused to start the release workflow ({s}: {}); nothing was started", message(&v)));
    }
    tracing::info!(login = who.login, commit, repo = gh.repo, "wagudesk_release: workflow dispatched");
    let mut run = None;
    for i in 0..FIND_TRIES {
        run = find_run(&gh, Some(&commit), Some(&since)).await.ok().flatten();
        if run.is_some() {
            break;
        }
        if i + 1 < FIND_TRIES {
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    }
    let prod = p.production.as_ref().map(|c| format!("{} → {}", c.short, p.commit.short)).unwrap_or_else(|| "commit in production not known".into());
    Ok(format!(
        "Release started: commit {} (« {} », {}) on main, every check green ({prod}, {} commit(s)).\n{}\nThe user follows it on a card (« Actualiser »); wagudesk_release_status reads it. Report the result when asked; never start it again while it runs.",
        p.commit.short,
        p.commit.message,
        p.commit.author,
        p.since_total,
        match &run {
            Some(r) => run_text(r),
            None => format!("Release of {} (commit {}): queued, its run not listed by GitHub yet.", p.commit.short, commit),
        }
    ))
}

/// wagudesk_release_status: the newest release run (of a commit, or any).
pub async fn tool_status(app: &App, who: &Member, commit: Option<&str>) -> Result<String, String> {
    allowed(app, who).map_err(|r| r.en)?;
    let commit = commit.map(|c| c.trim().to_ascii_lowercase()).filter(|c| !c.is_empty());
    if let Some(c) = &commit {
        if !valid_commit(c) {
            return Err("commit: the full SHA (40 hexadecimal characters)".into());
        }
    }
    let gh = Gh::new().map_err(|r| r.en)?;
    match find_run(&gh, commit.as_deref(), None).await.map_err(|r| r.en)? {
        Some(r) => Ok(run_text(&r)),
        None => Ok(match commit {
            Some(c) => format!("No release run for commit {c} yet."),
            None => "No release run yet.".into(),
        }),
    }
}

// ---------- the page's API ----------

pub fn router(app: Arc<App>) -> Router {
    Router::new().route("/api/v1/release/preview", get(preview_view)).route("/api/v1/release/run", get(run_view)).with_state(app)
}

fn err(code: StatusCode, msg: &str) -> Response {
    (code, Json(json!({ "error": msg }))).into_response()
}

#[derive(Deserialize)]
struct CommitQ {
    #[serde(default)]
    commit: String,
}

fn gate(app: &App, h: &HeaderMap) -> Result<Member, Response> {
    let m = who(app, h)?;
    allowed(app, &m).map_err(|r| err(if is_superadmin(app, &m) { StatusCode::CONFLICT } else { StatusCode::FORBIDDEN }, &r.fr))?;
    Ok(m)
}

/// The gate's preview (a refusal inside it: what it would say).
async fn preview_view(State(app): State<Arc<App>>, h: HeaderMap, Query(q): Query<CommitQ>) -> Response {
    if let Err(r) = gate(&app, &h) {
        return r;
    }
    match preview(&app, &q.commit.to_ascii_lowercase()).await {
        Ok(p) => Json(p).into_response(),
        Err(r) => err(StatusCode::UNPROCESSABLE_ENTITY, &r.fr),
    }
}

/// The card: the newest run for the commit (null: none yet).
async fn run_view(State(app): State<Arc<App>>, h: HeaderMap, Query(q): Query<CommitQ>) -> Response {
    if let Err(r) = gate(&app, &h) {
        return r;
    }
    let c = q.commit.trim().to_ascii_lowercase();
    if !valid_commit(&c) {
        return err(StatusCode::BAD_REQUEST, "commit : le SHA complet");
    }
    let gh = match Gh::new() {
        Ok(g) => g,
        Err(r) => return err(StatusCode::CONFLICT, &r.fr),
    };
    match find_run(&gh, Some(&c), None).await {
        Ok(run) => Json(json!({ "repo": gh.repo, "commit": c, "short": short(&c), "run": run })).into_response(),
        Err(r) => err(StatusCode::BAD_GATEWAY, &r.fr),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commits_and_names() {
        let c = "0123456789abcdef0123456789abcdef01234567";
        assert!(valid_commit(c) && !valid_commit(&c.to_uppercase()) && !valid_commit(&c[..39]) && !valid_commit("main"));
        assert_eq!(commit_of(&run_name(c)), Some(c.to_string()));
        assert_eq!(commit_of("release main"), None);
        assert_eq!(commit_of("ci"), None);
    }

    #[test]
    fn states_and_refusals() {
        assert_eq!(run_state("queued", None).0, "queued");
        assert_eq!(run_state("waiting", None).0, "queued");
        assert_eq!(run_state("in_progress", None).0, "in_progress");
        assert_eq!(run_state("completed", Some("success")), ("success", "réussie"));
        assert_eq!(run_state("completed", Some("failure")), ("failure", "échouée"));
        assert_eq!(run_state("completed", Some("cancelled")), ("failure", "annulée"));
        assert!(refusal(false, CheckState::Success).is_some_and(|r| r.en.contains("not on `main`")));
        assert!(refusal(true, CheckState::Failure).is_some_and(|r| r.en.contains("FAILED")));
        assert!(refusal(true, CheckState::Running).is_some());
        assert!(refusal(true, CheckState::Absent).is_some());
        assert_eq!(refusal(true, CheckState::Success), None);
    }

    #[test]
    fn release_job_left_out() {
        let ck = |name: &str, state| github::Check { name: name.into(), state, label: state.fr(), url: None };
        let c = Checks { state: CheckState::Failure, label: "", items: vec![ck("cargo", CheckState::Success), ck(JOB, CheckState::Failure)] };
        let c = without_release(c);
        assert_eq!((c.state, c.items.len()), (CheckState::Success, 1));
    }
}
