//! Git over HTTP ("smart" protocol, stateless RPC) for the code workspace:
//! the VM clones and pushes here, inside the stack's network (mcp-vm's
//! egress policy lets the VM reach this server's port, nothing else).
//! Every request carries a token issued for one user and some repositories
//! (`Authorization: Bearer <token>`, or basic auth with it as password).
//!
//! GET  /r/<repo>/info/refs?service=git-upload-pack|git-receive-pack
//! POST /r/<repo>/git-upload-pack
//! POST /r/<repo>/git-receive-pack
//!
//! Pushes go through the hooks (mcp-git hook pre-receive / post-receive):
//! the same rules as the tools (protected branches, writers, the
//! repository's check), then the branches are mirrored on GitHub.

use crate::repos::{Repos, Token};
use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
};
use base64::Engine;
use serde::Deserialize;
use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::sync::Arc;

fn bearer(headers: &HeaderMap) -> Option<String> {
    let v = headers.get(header::AUTHORIZATION)?.to_str().ok()?.trim();
    if let Some(t) = v.strip_prefix("Bearer ") {
        return Some(t.trim().to_string());
    }
    let raw = base64::engine::general_purpose::STANDARD.decode(v.strip_prefix("Basic ")?.trim()).ok()?;
    let s = String::from_utf8(raw).ok()?;
    s.split_once(':').map(|(_, p)| p.to_string())
}

fn unauthorized() -> Response {
    (StatusCode::UNAUTHORIZED, [(header::WWW_AUTHENTICATE, "Basic realm=\"wagudesk git\"")], "a code workspace token is required").into_response()
}

fn access(rs: &Repos, headers: &HeaderMap, repo: &str) -> Result<Token, Response> {
    let t = bearer(headers).and_then(|t| rs.token(&t)).ok_or_else(unauthorized)?;
    if !t.repos.iter().any(|r| r == repo) || rs.get(repo).is_err() {
        return Err((StatusCode::NOT_FOUND, "no such repository for this token").into_response());
    }
    Ok(t)
}

/// Run git upload-pack / receive-pack in stateless RPC mode.
fn rpc(rs: &Repos, repo: &str, service: &str, advertise: bool, input: &[u8], t: &Token) -> anyhow::Result<Vec<u8>> {
    let r = rs.get(repo)?;
    let mut c = Command::new("git");
    let hooks = crate::repos::env_or("GIT_HOOKS_DIR", "/etc/mcp-git/hooks");
    c.args(["-c", &format!("core.hooksPath={hooks}"), service, "--stateless-rpc"]);
    if advertise {
        c.arg("--advertise-refs");
    }
    c.arg(&r.dir);
    // What the hooks need: who pushes, to which repository.
    c.env("MCP_GIT_REPO", repo).env("MCP_GIT_LOGIN", &t.login).env("MCP_GIT_EMAIL", &t.email).env("MCP_GIT_ROLE", &t.role);
    c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = c.spawn()?;
    let mut si = child.stdin.take().expect("stdin");
    let data = input.to_vec();
    let writer = std::thread::spawn(move || {
        let _ = si.write_all(&data);
    });
    let out = child.wait_with_output()?;
    let _ = writer.join();
    if !out.status.success() && out.stdout.is_empty() {
        anyhow::bail!("{service}: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(out.stdout)
}

fn pkt(line: &str) -> Vec<u8> {
    format!("{:04x}{line}", line.len() + 4).into_bytes()
}

#[derive(Deserialize)]
pub struct RefsQ {
    service: String,
}

pub async fn info_refs(State(rs): State<Arc<Repos>>, Path(repo): Path<String>, Query(q): Query<RefsQ>, headers: HeaderMap) -> Response {
    if !matches!(q.service.as_str(), "git-upload-pack" | "git-receive-pack") {
        return (StatusCode::FORBIDDEN, "smart HTTP only").into_response();
    }
    let t = match access(&rs, &headers, &repo) {
        Ok(t) => t,
        Err(r) => return r,
    };
    let service = q.service.clone();
    let r = tokio::task::spawn_blocking(move || rpc(&rs, &repo, service.trim_start_matches("git-"), true, &[], &t)).await;
    match r {
        Ok(Ok(body)) => {
            let mut out = pkt(&format!("# service={}\n", q.service));
            out.extend_from_slice(b"0000");
            out.extend_from_slice(&body);
            ([(header::CONTENT_TYPE, format!("application/x-{}-advertisement", q.service)), (header::CACHE_CONTROL, "no-cache".into())], out).into_response()
        }
        Ok(Err(e)) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

pub async fn service(State(rs): State<Arc<Repos>>, Path((repo, svc)): Path<(String, String)>, headers: HeaderMap, body: Bytes) -> Response {
    if !matches!(svc.as_str(), "git-upload-pack" | "git-receive-pack") {
        return StatusCode::NOT_FOUND.into_response();
    }
    let t = match access(&rs, &headers, &repo) {
        Ok(t) => t,
        Err(r) => return r,
    };
    // git gzips big requests.
    let input = if headers.get(header::CONTENT_ENCODING).is_some_and(|v| v == "gzip") {
        let mut d = Vec::new();
        if flate2::read::GzDecoder::new(&body[..]).take(512 << 20).read_to_end(&mut d).is_err() {
            return (StatusCode::BAD_REQUEST, "bad gzip body").into_response();
        }
        d
    } else {
        body.to_vec()
    };
    let name = svc.clone();
    let r = tokio::task::spawn_blocking(move || rpc(&rs, &repo, name.trim_start_matches("git-"), false, &input, &t)).await;
    match r {
        Ok(Ok(out)) => ([(header::CONTENT_TYPE, format!("application/x-{svc}-result")), (header::CACHE_CONTROL, "no-cache".into())], out).into_response(),
        Ok(Err(e)) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}
