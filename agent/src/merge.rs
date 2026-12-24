//! Merging a pull request from the chat (docs/developers/self-development.md
//! Lot 3): `github_pr_merge(repo, number, sha)`, for a team that develops
//! (customer.toml `[agent] develop = true`, AGENT_DEVELOP=on, set by the
//! operator) and has pull requests (github.rs: the token file there).
//!
//! - Listed only with both (tools.rs hides it otherwise); never a
//!   sub-agent's (subtasks.rs PARENT_ONLY). The gate always asks
//!   (tools.rs ALWAYS_ASK) and the call is journaled « Merge d'une pull
//!   request » (journal.rs).
//! - The gate shows the server's preview (GET /api/v1/github/merge: the
//!   repository, title, head → base, files, commits, checks and the exact
//!   head commit), never the model's words; `sha` is part of the call the
//!   person approves: the merge happens only if the head is still that
//!   commit.
//! - Refused unless: the member is an admin of the team and a wagudesk
//!   superadmin; the repository is
//!   authorised for pull requests (github.rs); the pull request is open,
//!   into the repository's default branch, from a branch of the same
//!   repository (not a fork), not from a protected branch; its head is
//!   `sha`; every check run and commit status passed (none failing, none
//!   pending; none at all is refused too); GitHub says it is mergeable.
//! - A draft is marked ready first (GraphQL markPullRequestReadyForReview;
//!   no REST call does it); GitHub refusing that: refused, nothing merged.
//! - A squash merge (PUT /pulls/<n>/merge with `sha`: GitHub refuses it
//!   too if the head moved), then the head branch deleted (DELETE
//!   /git/refs/heads/<branch>) unless protected; a deletion GitHub refuses
//!   is said, the merge stays done.
//! - Answers: a refusal's first line in French (the person reads it in the
//!   card and the journal), then the detail for the model.
//! - The token needs Contents: write (cp/src/gh_app.rs DEVELOP_PERMISSIONS,
//!   asked for only for a team that develops); it never pushes.

use crate::api::{is_admin, who};
use crate::github::{active, checks_text, gh_message, glob, no, off, pr_of, CheckState, Checks, Github, Refusal, COMMITS_SHOWN, FILES_SHOWN};
use crate::App;
use axum::{
    extract::{Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};
use reqwest::Method;
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;

/// The tool (builtin.rs).
pub const TOOL: &str = "github_pr_merge";

/// Does the team develop (AGENT_DEVELOP=on, customer.toml [agent] develop)?
pub fn develop() -> bool {
    std::env::var("AGENT_DEVELOP").ok().as_deref().map(str::trim) == Some("on")
}

/// Listed and callable: the team develops and has pull requests now.
pub fn enabled(app: &App) -> bool {
    develop() && active(app).is_some()
}

/// A full commit id (40 hex digits; 64 for SHA-256 repositories).
pub fn valid_sha(s: &str) -> bool {
    (s.len() == 40 || s.len() == 64) && s.chars().all(|c| c.is_ascii_hexdigit())
}

/// A pull request as the merge sees it (GET /repos/o/r/pulls/<n>).
#[derive(Debug, Clone)]
pub struct Merging {
    pub number: u64,
    pub url: String,
    pub title: String,
    pub draft: bool,
    pub state: String,
    pub base: String,
    pub head: String,
    pub head_sha: String,
    /// The head's repository ("" : deleted fork).
    pub head_repo: String,
    pub node_id: String,
    /// None: GitHub has not computed it yet.
    pub mergeable: Option<bool>,
    pub mergeable_state: String,
}

pub fn merging_of(v: &Value) -> Option<Merging> {
    let p = pr_of(v)?;
    let s = |k: &str| v.pointer(k).and_then(Value::as_str).unwrap_or("").to_string();
    Some(Merging {
        number: p.number,
        url: p.url,
        title: p.title,
        draft: p.draft,
        state: p.state,
        base: p.base,
        head: p.head,
        head_sha: p.head_sha,
        head_repo: s("/head/repo/full_name"),
        node_id: s("/node_id"),
        mergeable: v.get("mergeable").and_then(Value::as_bool),
        mergeable_state: s("/mergeable_state"),
    })
}

/// Why this pull request may not be merged now (before the checks and
/// GitHub's mergeability): `sha` None in the preview (nothing to compare).
pub fn refusal(p: &Merging, github: &str, default_branch: &str, protected: &[String], sha: Option<&str>) -> Option<Refusal> {
    let n = p.number;
    match p.state.as_str() {
        "merged" => return Some(no(format!("pull request #{n} is already merged"), format!("la pull request #{n} est déjà fusionnée"))),
        "open" => {}
        _ => return Some(no(format!("pull request #{n} is closed: not merged"), format!("la pull request #{n} est fermée : rien n'a été fusionné"))),
    }
    if p.base != default_branch {
        return Some(no(
            format!("pull request #{n} goes into `{}`, not the default branch `{default_branch}`: only merges into the default branch are done here", p.base),
            format!("la pull request #{n} va vers « {} », pas vers la branche principale « {default_branch} »", p.base),
        ));
    }
    if !p.head_repo.eq_ignore_ascii_case(github) {
        return Some(no(
            format!("pull request #{n} comes from another repository ({}): never merged from here", if p.head_repo.is_empty() { "deleted" } else { &p.head_repo }),
            format!("la pull request #{n} vient d'un autre dépôt : jamais fusionnée d'ici"),
        ));
    }
    if p.head == default_branch || protected.iter().any(|g| glob(g, &p.head)) {
        return Some(no(format!("pull request #{n} comes from the protected branch `{}`", p.head), format!("la pull request #{n} part de la branche protégée « {} »", p.head)));
    }
    if let Some(sha) = sha {
        if !p.head_sha.eq_ignore_ascii_case(sha.trim()) {
            return Some(no(
                format!("the head of pull request #{n} is now {} , not {sha} as confirmed: it moved since; nothing merged. Look again (github_pr_status) and ask again with the new commit", p.head_sha),
                format!("la pull request #{n} a changé depuis la confirmation (dernier commit {}) : rien n'a été fusionné", short(&p.head_sha)),
            ));
        }
    }
    None
}

/// Every check passed: none failing, none pending or running, not none.
pub fn checks_refusal(n: u64, c: &Checks) -> Option<Refusal> {
    match c.state {
        CheckState::Success => None,
        CheckState::Absent => Some(no(
            format!("pull request #{n} has no test reported at all: not merged (every check must have passed)"),
            format!("la pull request #{n} n'a aucun test : rien n'a été fusionné (tous les tests doivent avoir réussi)"),
        )),
        CheckState::Failure => Some(no(format!("a check of pull request #{n} FAILED: not merged\n{}", checks_text(c)), format!("un test de la pull request #{n} a échoué : rien n'a été fusionné"))),
        CheckState::Pending | CheckState::Running => Some(no(
            format!("checks of pull request #{n} are not finished: not merged; wait and look again with github_pr_status\n{}", checks_text(c)),
            format!("les tests de la pull request #{n} ne sont pas terminés : rien n'a été fusionné"),
        )),
    }
}

fn short(sha: &str) -> &str {
    sha.get(..7).unwrap_or(sha)
}

fn fail(r: Refusal) -> String {
    format!("{}\n{}", r.fr, r.en)
}

impl Github {
    /// The pull request, GitHub's mergeability computed (it may take a
    /// moment after a push: asked again up to three times).
    async fn merging(&self, github: &str, number: u64) -> Result<Merging, Refusal> {
        let mut last = None;
        for i in 0..3 {
            if i > 0 {
                tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
            }
            let (s, v) = self.gh(Method::GET, &format!("/repos/{github}/pulls/{number}"), &[], None).await?;
            if s == 404 {
                return Err(no(format!("no pull request #{number} in {github}"), format!("pas de pull request #{number} dans {github}")));
            }
            if s != 200 {
                return Err(no(format!("GitHub {s}: {}", gh_message(&v)), format!("GitHub {s} : {}", gh_message(&v))));
            }
            let p = merging_of(&v).ok_or_else(|| no("GitHub: an unreadable answer", "GitHub : réponse illisible"))?;
            let known = p.mergeable.is_some() || p.state != "open";
            last = Some(p);
            if known {
                break;
            }
        }
        Ok(last.expect("asked at least once"))
    }

    async fn pr_files(&self, github: &str, number: u64) -> (Vec<Value>, usize) {
        let (s, v) = self.gh(Method::GET, &format!("/repos/{github}/pulls/{number}/files"), &[("per_page", "100")], None).await.unwrap_or((0, Value::Null));
        let all: Vec<Value> = if s == 200 { v.as_array().cloned().unwrap_or_default() } else { vec![] };
        let letter = |st: &str| match st {
            "added" => "A",
            "removed" => "D",
            "renamed" => "R",
            _ => "M",
        };
        let n = all.len();
        (all.iter().take(FILES_SHOWN).map(|f| json!({"status": letter(f["status"].as_str().unwrap_or("")), "path": f["filename"].as_str().unwrap_or("")})).collect(), n)
    }

    async fn pr_commits(&self, github: &str, number: u64) -> Vec<Value> {
        let (s, v) = self.gh(Method::GET, &format!("/repos/{github}/pulls/{number}/commits"), &[("per_page", "100")], None).await.unwrap_or((0, Value::Null));
        let all: Vec<Value> = if s == 200 { v.as_array().cloned().unwrap_or_default() } else { vec![] };
        let skip = all.len().saturating_sub(COMMITS_SHOWN);
        all.iter()
            .skip(skip)
            .map(|c| json!({"commit": c["sha"].as_str().unwrap_or("").chars().take(7).collect::<String>(), "subject": c.pointer("/commit/message").and_then(Value::as_str).unwrap_or("").lines().next().unwrap_or("")}))
            .collect()
    }

    /// The gate's preview: everything the merge would do, and why not now.
    pub async fn merge_view(&self, app: &App, repo: &str, number: u64) -> Result<Value, Refusal> {
        let (github, info) = self.authorised(app, repo).await?;
        let p = self.merging(&github, number).await?;
        let checks = self.checks(&github, &p.head_sha).await?;
        let (files, files_total) = self.pr_files(&github, number).await;
        let commits = self.pr_commits(&github, number).await;
        let why = refusal(&p, &github, &info.default_branch, &info.protected, None)
            .or_else(|| checks_refusal(number, &checks))
            .or_else(|| (p.mergeable != Some(true)).then(|| not_mergeable(&p)));
        Ok(json!({
            "repo": info.name, "github": github, "number": p.number, "url": p.url, "title": p.title,
            "base": p.base, "head": p.head, "head_sha": p.head_sha, "draft": p.draft, "state": p.state,
            "mergeable": p.mergeable, "files": files, "files_total": files_total, "commits": commits,
            "checks": checks, "refusal": why.map(|r| r.fr),
            "delete_branch": !(p.head == info.default_branch || info.protected.iter().any(|g| glob(g, &p.head))),
        }))
    }

    /// A draft made ready for review (GraphQL: REST has no call for it).
    async fn mark_ready(&self, p: &Merging) -> Result<(), Refusal> {
        let n = p.number;
        let refused = |m: String| {
            no(
                format!("pull request #{n} is a draft and GitHub refused to mark it ready for review ({m}): not merged. The person can mark it ready on GitHub, then ask again"),
                format!("la pull request #{n} est un brouillon et GitHub a refusé de la passer en « prête » : rien n'a été fusionné"),
            )
        };
        if p.node_id.is_empty() {
            return Err(refused("no node id".into()));
        }
        let q = "mutation($id: ID!) { markPullRequestReadyForReview(input: {pullRequestId: $id}) { pullRequest { isDraft } } }";
        let (s, v) = self.gh(Method::POST, "/graphql", &[], Some(json!({"query": q, "variables": {"id": p.node_id}}))).await.map_err(|r| refused(r.en))?;
        let errors = v.get("errors").and_then(Value::as_array).filter(|a| !a.is_empty());
        if s != 200 || errors.is_some() {
            let m = errors.and_then(|e| e[0]["message"].as_str()).map(str::to_string).unwrap_or_else(|| format!("{s}: {}", gh_message(&v)));
            return Err(refused(m));
        }
        if v.pointer("/data/markPullRequestReadyForReview/pullRequest/isDraft").and_then(Value::as_bool) != Some(false) {
            return Err(refused("still a draft".into()));
        }
        Ok(())
    }
}

fn not_mergeable(p: &Merging) -> Refusal {
    let n = p.number;
    match p.mergeable {
        None => no(format!("GitHub has not yet computed whether pull request #{n} can be merged: try again in a minute"), format!("GitHub n'a pas encore vérifié si la pull request #{n} peut être fusionnée : réessayez dans une minute")),
        _ => no(
            format!("GitHub says pull request #{n} cannot be merged ({}: conflicts with the base, or the branch's rules): not merged", if p.mergeable_state.is_empty() { "unknown" } else { &p.mergeable_state }),
            format!("GitHub indique que la pull request #{n} ne peut pas être fusionnée (conflit ou règles de la branche) : rien n'a été fusionné"),
        ),
    }
}

/// github_pr_merge: after the person's yes (the gate), every rule checked
/// again here.
pub async fn tool_merge(app: &App, who: &crate::Member, repo: &str, number: u64, sha: &str) -> Result<String, String> {
    if !develop() {
        return Err(fail(no("merging pull requests is not turned on for this team", "la fusion de pull requests n'est pas activée pour cette équipe")));
    }
    let g = active(app).ok_or_else(off)?;
    // A wagudesk superadmin who is also an admin of the team (design:
    // docs/developers/self-development.md, the merge and the release).
    if !is_admin(who) || !app.superadmins.iter().any(|e| e.eq_ignore_ascii_case(&who.email)) {
        return Err(fail(no(
            format!("{} is not a wagudesk superadmin admin of this team: merging a pull request is a superadmin's act; not merged", who.login),
            "seul·e une superadmin de wagudesk (admin de l'équipe) peut fusionner une pull request : rien n'a été fusionné",
        )));
    }
    let sha = sha.trim();
    if !valid_sha(sha) {
        return Err(fail(no("sha: the full head commit id (40 hex digits) the person saw, from github_pr_status", "commit de la pull request manquant ou incomplet : rien n'a été fusionné")));
    }
    let (github, info) = g.authorised(app, repo).await.map_err(fail)?;
    let p = g.merging(&github, number).await.map_err(fail)?;
    if let Some(r) = refusal(&p, &github, &info.default_branch, &info.protected, Some(sha)) {
        return Err(fail(r));
    }
    let checks = g.checks(&github, &p.head_sha).await.map_err(fail)?;
    if let Some(r) = checks_refusal(number, &checks) {
        return Err(fail(r));
    }
    if p.mergeable != Some(true) {
        return Err(fail(not_mergeable(&p)));
    }
    let mut readied = false;
    if p.draft {
        g.mark_ready(&p).await.map_err(fail)?;
        readied = true;
        tracing::info!(login = who.login, github, number, "pull request marked ready for review");
    }
    let title = format!("{} (#{number})", p.title);
    let body = json!({ "merge_method": "squash", "sha": p.head_sha, "commit_title": title });
    let (s, v) = g.gh(Method::PUT, &format!("/repos/{github}/pulls/{number}/merge"), &[], Some(body)).await.map_err(fail)?;
    if s != 200 || v.get("merged").and_then(Value::as_bool) != Some(true) {
        let m = gh_message(&v);
        let r = match s {
            409 => no(format!("GitHub refused the merge: the head moved ({m}); nothing merged"), format!("GitHub a refusé la fusion : la pull request a changé entre-temps ; rien n'a été fusionné")),
            405 => no(format!("GitHub refused the merge ({m}): the branch's rules (reviews, checks) or a conflict; nothing merged"), format!("GitHub a refusé la fusion ({m}) : rien n'a été fusionné")),
            _ => no(format!("GitHub {s}: {m}; nothing merged"), format!("GitHub {s} : {m} ; rien n'a été fusionné")),
        };
        let r = if readied { Refusal { en: format!("{} (it was marked ready for review first)", r.en), fr: r.fr } } else { r };
        return Err(fail(r));
    }
    let merged = v.get("sha").and_then(Value::as_str).unwrap_or("").to_string();
    tracing::info!(login = who.login, github, number, head = p.head, merged, "github_pr_merge");
    // The head branch: deleted unless protected (a refusal is said, the merge stays).
    let protected = p.head == info.default_branch || info.protected.iter().any(|g| glob(g, &p.head));
    let branch = if protected {
        format!("Branch `{}` kept (protected).", p.head)
    } else {
        match g.gh(Method::DELETE, &format!("/repos/{github}/git/refs/heads/{}", p.head), &[], None).await {
            Ok((204, _)) => format!("Branch `{}` deleted on GitHub.", p.head),
            Ok((s, v)) => format!("Branch `{}` NOT deleted (GitHub {s}: {}): delete it by hand if needed.", p.head, gh_message(&v)),
            Err(r) => format!("Branch `{}` NOT deleted ({}).", p.head, r.en),
        }
    };
    Ok(format!(
        "Merged pull request #{number} (squash{}): {}\nRepository {} ({github}): {} → {}, commit {} on {}\n{branch}",
        if readied { ", marked ready for review first" } else { "" },
        p.url,
        info.name,
        p.head,
        p.base,
        if merged.is_empty() { "?" } else { merged.get(..12).unwrap_or(&merged) },
        p.base,
    ))
}

// ---------- the page's API ----------

pub fn router(app: Arc<App>) -> Router {
    Router::new().route("/api/v1/github/merge", get(view)).with_state(app)
}

#[derive(Deserialize)]
struct MergeQ {
    repo: String,
    number: u64,
}

fn err(code: StatusCode, msg: &str) -> Response {
    (code, Json(json!({ "error": msg }))).into_response()
}

/// The gate's preview of a merge (whoever may see the conversation's gate:
/// any member; the merge itself is an admin's).
async fn view(State(app): State<Arc<App>>, h: HeaderMap, Query(q): Query<MergeQ>) -> Response {
    if let Err(r) = who(&app, &h) {
        return r;
    }
    if !develop() {
        return err(StatusCode::CONFLICT, "la fusion de pull requests n'est pas activée pour cette équipe");
    }
    let Some(g) = active(&app) else { return err(StatusCode::CONFLICT, "l'accès à GitHub n'est pas installé sur ce serveur") };
    match g.merge_view(&app, &q.repo, q.number).await {
        Ok(v) => Json(v).into_response(),
        Err(r) => err(StatusCode::UNPROCESSABLE_ENTITY, &r.fr),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::github::{Check, CheckState::*};

    fn pr(state: &str, base: &str, head: &str, repo: &str) -> Merging {
        merging_of(&json!({"number": 4, "html_url": "u", "title": "T", "draft": false, "state": state, "merged_at": null, "node_id": "PR_x", "mergeable": true,
            "base": {"ref": base}, "head": {"ref": head, "sha": "a".repeat(40), "repo": {"full_name": repo}}}))
        .unwrap()
    }

    #[test]
    fn refusals() {
        let prot = vec!["main".to_string(), "release/*".to_string()];
        let ok = pr("open", "main", "wagu/x", "o/r");
        assert_eq!(ok.head_repo, "o/r");
        assert!(refusal(&ok, "o/r", "main", &prot, Some(&"a".repeat(40))).is_none());
        assert!(refusal(&ok, "o/r", "main", &prot, None).is_none());
        assert!(refusal(&ok, "o/r", "main", &prot, Some(&"b".repeat(40))).is_some_and(|r| r.en.contains("moved") && r.fr.contains("a changé")));
        assert!(refusal(&pr("closed", "main", "wagu/x", "o/r"), "o/r", "main", &prot, None).is_some_and(|r| r.fr.contains("fermée")));
        let mut merged = ok.clone();
        merged.state = "merged".into();
        assert!(refusal(&merged, "o/r", "main", &prot, None).is_some_and(|r| r.en.contains("already merged")));
        assert!(refusal(&pr("open", "dev", "wagu/x", "o/r"), "o/r", "main", &prot, None).is_some_and(|r| r.en.contains("default branch")));
        assert!(refusal(&pr("open", "main", "wagu/x", "fork/r"), "o/r", "main", &prot, None).is_some_and(|r| r.en.contains("another repository")));
        assert!(refusal(&pr("open", "main", "wagu/x", ""), "o/r", "main", &prot, None).is_some());
        assert!(refusal(&pr("open", "main", "release/2", "o/r"), "o/r", "main", &prot, None).is_some_and(|r| r.en.contains("protected")));
        assert!(valid_sha(&"a".repeat(40)) && !valid_sha("abc1234") && !valid_sha(&"g".repeat(40)));
    }

    #[test]
    fn checks_must_all_pass() {
        let c = |states: &[CheckState]| {
            let items: Vec<Check> = states.iter().map(|s| Check { name: "x".into(), state: *s, label: s.fr(), url: None }).collect();
            let state = crate::github::overall(states.iter().copied());
            Checks { state, label: state.fr(), items }
        };
        assert!(checks_refusal(1, &c(&[Success, Success])).is_none());
        assert!(checks_refusal(1, &c(&[])).is_some_and(|r| r.fr.contains("aucun test")));
        assert!(checks_refusal(1, &c(&[Success, Pending])).is_some_and(|r| r.fr.contains("pas terminés")));
        assert!(checks_refusal(1, &c(&[Success, Running])).is_some_and(|r| r.fr.contains("pas terminés")));
        assert!(checks_refusal(1, &c(&[Success, Failure])).is_some_and(|r| r.fr.contains("échoué")));
    }
}
