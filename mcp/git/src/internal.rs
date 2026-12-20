//! The internal API, for the stack's own servers only (INTERNAL_KEY): mcp-site
//! (proposals = branches of the workspace, builds, publication) and wgd-agent
//! (the code workspace's git access; the team's and each member's memory:
//! `workspace` and `user-<login>`). Never exposed by the edge. Personal
//! repositories are reached here without an owner check: the agent checks.
//!
//! GET  /internal/rev?repo&rev                 -> commit id (404: none)
//! GET  /internal/archive?repo&rev[&path]       -> .tar.gz
//! GET  /internal/changes?repo&from&to          -> [{status, path}]
//! GET  /internal/log?repo&rev[&first_parent][&n][&range][&path] -> [{commit, date, author, subject, parents, trailers:{Key: value}}]
//!      (path: comma-separated, the commits touching them; literal, no glob)
//! GET  /internal/diff?repo&from&to[&path]      -> unified diff, text (cut at 64 KiB)
//! GET  /internal/branches?repo                 -> [{name, commit}]
//! GET  /internal/file?repo[&rev]&path          -> the file (404: none), x-commit
//! GET  /internal/files?repo[&rev][&path]       -> {commit, files:[{path, size}]} (commit null: empty)
//! GET  /internal/merge-base?repo&from&to     -> commit (404: none)
//! POST /internal/branch      {repo, name, from}
//! POST /internal/branch-delete {repo, name, [expect]} (expect: only if it still points there)
//! POST /internal/commit      {repo, branch, [expect], who, message, changes:[{path, content|null|content_base64}]} -> {commit|null}
//! POST /internal/merge       {repo, branch, [commit], into, who, message} -> {commit} (not applied; commit: that one of the branch)
//! POST /internal/update      {repo, branch, commit, expect} -> {note}
//! POST /internal/revert      {repo, branch, target, who, message} -> {commit}
//! POST /internal/sync        {repo} -> {note}
//! POST /internal/token       {who, repos} -> {token, base}
//! GET  /internal/repos                     -> [{name, github, default_branch, protected, description}]
//!      (the team's repositories, personal ones apart; github: "owner/name"
//!      when mirrored on github.com, else null; protected: the default
//!      branch first. For wgd-agent's pull requests, docs/BACKLOG.md 13)

use crate::repos::{Repos, Who};
use axum::{
    Json,
    extract::{Query, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;

fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

pub fn authorized(headers: &HeaderMap) -> bool {
    let Some(k) = std::env::var("INTERNAL_KEY").ok().filter(|k| k.len() >= 32) else { return false };
    same(headers.get("x-wgd-internal-key").and_then(|v| v.to_str().ok()).unwrap_or(""), &k)
}

fn fail(e: anyhow::Error) -> Response {
    (StatusCode::UNPROCESSABLE_ENTITY, format!("{e:#}")).into_response()
}

/// Run blocking git work off the async threads; errors are 422 with the text.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> anyhow::Result<T> + Send + 'static) -> Result<T, Response> {
    tokio::task::spawn_blocking(f).await.map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response())?.map_err(fail)
}

#[derive(Deserialize)]
pub struct WhoIn {
    login: String,
    #[serde(default)]
    email: String,
    #[serde(default)]
    role: String,
}
impl From<WhoIn> for Who {
    fn from(w: WhoIn) -> Who {
        Who { login: w.login, email: w.email, role: w.role }
    }
}

#[derive(Deserialize)]
pub struct Q {
    repo: String,
    #[serde(default)]
    rev: Option<String>,
    #[serde(default)]
    path: Option<String>,
    #[serde(default)]
    from: Option<String>,
    #[serde(default)]
    to: Option<String>,
    #[serde(default)]
    first_parent: Option<bool>,
    #[serde(default)]
    n: Option<u32>,
    #[serde(default)]
    range: Option<String>,
}

/// A diff is cut there (the page shows it, the agent reads it).
const DIFF_MAX: usize = 64 * 1024;

/// `--` then the paths (comma-separated, each checked), or nothing. Each
/// one literal (`:(literal)`): no glob nor pathspec magic (`*`, `:!x`).
fn paths(p: Option<&str>) -> anyhow::Result<Vec<String>> {
    let list: Vec<&str> = p.unwrap_or("").split(',').map(str::trim).filter(|s| !s.is_empty()).collect();
    if list.is_empty() {
        return Ok(Vec::new());
    }
    let mut out = vec!["--".to_string()];
    for s in list {
        out.push(format!(":(literal){}", crate::repos::clean_path(s)?));
    }
    Ok(out)
}

macro_rules! guard {
    ($h:expr) => {
        if !authorized(&$h) {
            return (StatusCode::FORBIDDEN, "internal only").into_response();
        }
    };
}

pub async fn get(State(rs): State<Arc<Repos>>, headers: HeaderMap, axum::extract::Path(what): axum::extract::Path<String>, Query(q): Query<Q>) -> Response {
    guard!(headers);
    let r = blocking(move || -> anyhow::Result<Response> {
        let repo = rs.get(&q.repo)?;
        Ok(match what.as_str() {
            "rev" => match rs.try_rev(&repo, q.rev.as_deref().unwrap_or("")) {
                Ok(Some(c)) => c.into_response(),
                Ok(None) => (StatusCode::NOT_FOUND, "no such revision").into_response(),
                Err(e) => (StatusCode::SERVICE_UNAVAILABLE, format!("{e:#}")).into_response(),
            },
            "archive" => {
                let c = rs.resolve(&repo, q.rev.as_deref())?;
                ([(header::CONTENT_TYPE, "application/gzip")], rs.archive(&repo, &c, q.path.as_deref())?).into_response()
            }
            "changes" => {
                let (a, b) = (rs.resolve(&repo, q.from.as_deref())?, rs.resolve(&repo, q.to.as_deref())?);
                let ch = rs.changed(&repo, &a, &b)?;
                Json(ch.into_iter().map(|(s, p)| json!({"status": s, "path": p})).collect::<Vec<_>>()).into_response()
            }
            "merge-base" => {
                let (a, b) = (rs.resolve(&repo, q.from.as_deref())?, rs.resolve(&repo, q.to.as_deref())?);
                match rs.merge_base(&repo, &a, &b) {
                    Some(c) => c.into_response(),
                    None => (StatusCode::NOT_FOUND, "no common ancestor").into_response(),
                }
            }
            "file" => {
                let at = rs.resolve(&repo, q.rev.as_deref())?;
                let path = crate::repos::clean_path(q.path.as_deref().unwrap_or(""))?;
                match rs.blob(&repo, &at, &path)? {
                    Some(b) => ([("x-commit", at)], b).into_response(),
                    None => (StatusCode::NOT_FOUND, [("x-commit", at)], "no such file").into_response(),
                }
            }
            "files" => {
                // An empty repository (a personal one never written): nothing
                // yet. Any other failure is one (503), never an empty list:
                // the agent would take every task for gone (#56).
                match rs.resolve(&repo, q.rev.as_deref()) {
                    Ok(at) => {
                        let files = rs.files(&repo, &at, q.path.as_deref().filter(|p| !p.is_empty()))?;
                        Json(json!({ "commit": at, "files": files.into_iter().map(|(p, n)| json!({"path": p, "size": n})).collect::<Vec<_>>() })).into_response()
                    }
                    Err(e) => match rs.has_refs(&repo) {
                        Ok(false) => Json(json!({ "commit": null, "files": [] })).into_response(),
                        Ok(true) => (StatusCode::SERVICE_UNAVAILABLE, format!("{e:#}")).into_response(),
                        Err(e) => (StatusCode::SERVICE_UNAVAILABLE, format!("{e:#}")).into_response(),
                    },
                }
            }
            "branches" => Json(rs.branches(&repo)?.into_iter().map(|(n, c)| json!({"name": n, "commit": c})).collect::<Vec<_>>()).into_response(),
            "log" => {
                let n = q.n.unwrap_or(20).clamp(1, 200).to_string();
                let mut args = vec![
                    "log".to_string(),
                    "-n".into(),
                    n,
                    "--date=format:%Y-%m-%d %H:%M".into(),
                    "--format=%H%x1f%ad%x1f%an%x1f%s%x1f%P%x1f%(trailers:only,unfold,separator=%x1e)".into(),
                ];
                if q.first_parent == Some(true) {
                    args.push("--first-parent".into());
                }
                match q.range.as_deref().filter(|r| !r.is_empty()) {
                    // a..b between two resolved revisions.
                    Some(range) => {
                        let (a, b) = range.split_once("..").ok_or_else(|| anyhow::anyhow!("range a..b"))?;
                        args.push(format!("{}..{}", rs.resolve(&repo, Some(a))?, rs.resolve(&repo, Some(b))?));
                    }
                    None => args.push(rs.resolve(&repo, q.rev.as_deref())?),
                }
                args.extend(paths(q.path.as_deref())?);
                let a: Vec<&str> = args.iter().map(String::as_str).collect();
                let out = rs.git(&repo, &a)?;
                Json(
                    out.lines()
                        .filter_map(|l| {
                            let f: Vec<&str> = l.split('\x1f').collect();
                            // Trailers (Wagu-Thread, Wagu-Revert…): the last value of a key wins.
                            let trailers: serde_json::Map<String, Value> = f
                                .get(5)?
                                .split('\x1e')
                                .filter_map(|t| t.split_once(": ").map(|(k, v)| (k.trim().to_string(), json!(v.trim()))))
                                .collect();
                            (f.len() == 6).then(|| {
                                json!({"commit": f[0], "date": f[1], "author": f[2], "subject": f[3], "parents": f[4].split_whitespace().collect::<Vec<_>>(), "trailers": trailers})
                            })
                        })
                        .collect::<Vec<_>>(),
                )
                .into_response()
            }
            "diff" => {
                let (a, b) = (rs.resolve(&repo, q.from.as_deref())?, rs.resolve(&repo, q.to.as_deref())?);
                let mut args = vec!["diff".to_string(), "--no-color".into(), "--no-renames".into(), "-U3".into(), a, b];
                args.extend(paths(q.path.as_deref())?);
                let a: Vec<&str> = args.iter().map(String::as_str).collect();
                let mut out = rs.git(&repo, &a)?;
                if out.len() > DIFF_MAX {
                    let mut end = DIFF_MAX;
                    while !out.is_char_boundary(end) {
                        end -= 1;
                    }
                    out.truncate(end);
                    out.push_str("\n… (coupé)");
                }
                ([(header::CONTENT_TYPE, "text/plain; charset=utf-8")], out).into_response()
            }
            _ => (StatusCode::NOT_FOUND, "unknown").into_response(),
        })
    })
    .await;
    r.unwrap_or_else(|e| e)
}

pub async fn post(State(rs): State<Arc<Repos>>, headers: HeaderMap, axum::extract::Path(what): axum::extract::Path<String>, Json(b): Json<Value>) -> Response {
    guard!(headers);
    let r = blocking(move || -> anyhow::Result<Value> {
        let s = |k: &str| b.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        let who = || -> anyhow::Result<Who> { Ok(serde_json::from_value::<WhoIn>(b.get("who").cloned().unwrap_or(Value::Null))?.into()) };
        let repo = rs.get(&s("repo"))?;
        Ok(match what.as_str() {
            "branch" => json!({ "commit": rs.create_branch(&repo, &s("name"), &s("from"))? }),
            "branch-delete" => {
                rs.delete_branch(&repo, &s("name"), b.get("expect").and_then(Value::as_str))?;
                json!({})
            }
            "commit" => {
                let mut changes = Vec::new();
                for c in b.get("changes").and_then(Value::as_array).cloned().unwrap_or_default() {
                    let path = c.get("path").and_then(Value::as_str).unwrap_or("").to_string();
                    // A binary file (mcp-site's photo_upload): content_base64.
                    let content = match c.get("content_base64").and_then(Value::as_str) {
                        Some(b) => Some(base64::Engine::decode(&base64::engine::general_purpose::STANDARD, b).map_err(|e| anyhow::anyhow!("{path}: content_base64: {e}"))?),
                        None => c.get("content").and_then(Value::as_str).map(|t| t.as_bytes().to_vec()),
                    };
                    changes.push((path, content));
                }
                json!({ "commit": rs.commit(&repo, &who()?, &s("branch"), Some(&s("expect")), &s("message"), &changes)? })
            }
            "merge" => json!({ "commit": rs.merge(&repo, &who()?, &s("branch"), b.get("commit").and_then(Value::as_str), &s("into"), &s("message"))? }),
            "update" => json!({ "note": rs.update(&repo, &s("branch"), &s("commit"), &s("expect"))? }),
            "revert" => json!({ "commit": rs.revert(&repo, &who()?, &s("branch"), &s("target"), &s("message"))? }),
            "sync" => json!({ "note": rs.sync(&repo)? }),
            _ => anyhow::bail!("unknown operation"),
        })
    })
    .await;
    match r {
        Ok(v) => Json(v).into_response(),
        Err(e) => e,
    }
}

/// A git access for the code workspace: this user, these repositories, 8 h.
pub async fn token(State(rs): State<Arc<Repos>>, headers: HeaderMap, Json(b): Json<Value>) -> Response {
    guard!(headers);
    let who: Who = match serde_json::from_value::<WhoIn>(b.get("who").cloned().unwrap_or(Value::Null)) {
        Ok(w) => w.into(),
        Err(e) => return (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
    };
    let repos: Vec<String> = b.get("repos").and_then(Value::as_array).map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect()).unwrap_or_default();
    for r in &repos {
        if let Err(e) = rs.get_as(r, &who) {
            return (StatusCode::UNPROCESSABLE_ENTITY, format!("{e:#}")).into_response();
        }
    }
    let t = rs.issue_token(&who, repos, Duration::from_secs(8 * 3600));
    Json(json!({ "token": t })).into_response()
}

/// The team's repositories (personal ones apart) and where they live on
/// GitHub: what wgd-agent may open pull requests on (docs/BACKLOG.md 13).
pub async fn repos(State(rs): State<Arc<Repos>>, headers: HeaderMap) -> Response {
    guard!(headers);
    let list: Vec<Value> = rs
        .list
        .iter()
        .filter(|r| r.cfg.owner.is_none())
        .map(|r| {
            let mut protected = vec![r.cfg.default_branch.clone()];
            protected.extend(r.cfg.protected.iter().filter(|p| **p != r.cfg.default_branch).cloned());
            json!({
                "name": r.cfg.name,
                "github": r.cfg.url.as_deref().and_then(crate::repos::github_of),
                "default_branch": r.cfg.default_branch,
                "protected": protected,
                "description": r.cfg.description,
            })
        })
        .collect();
    Json(list).into_response()
}
