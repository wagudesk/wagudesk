//! The check of the workspace repository, for mcp-git only (INTERNAL_KEY,
//! inside the stack's network; the public edge refuses /internal/).
//!
//! `POST /internal/check`: body = `git archive` of sites/main at the new
//! commit (.tar.gz), header `x-wgd-check` = base64 JSON {repo, branch,
//! login, changed: [{status, path}]}. 200: accepted; 422: the reason (the
//! assistant or `git push` shows it). Every commit on a proposal branch
//! passes here, from the site tools, the Git tools or the code workspace.

use crate::repo;
use axum::{
    body::Bytes,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use base64::Engine;

fn key() -> Option<String> {
    std::env::var("INTERNAL_KEY").ok().filter(|k| k.len() >= 32)
}

/// Constant time: length first, then every byte.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn authorized(headers: &HeaderMap) -> bool {
    let Some(k) = key() else { return false };
    let got = headers.get("x-wgd-internal-key").and_then(|v| v.to_str().ok()).unwrap_or("");
    same(got, &k)
}

/// Checks one at a time (each is a Hugo build); not under the tools' lock:
/// a tool's commit waits for its own check.
static CHECK_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub async fn check(headers: HeaderMap, body: Bytes) -> Response {
    if !authorized(&headers) {
        return (StatusCode::FORBIDDEN, "internal only").into_response();
    }
    let meta: repo::CheckMeta = match headers
        .get("x-wgd-check")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| base64::engine::general_purpose::STANDARD.decode(v).ok())
        .and_then(|b| serde_json::from_slice(&b).ok())
    {
        Some(m) => m,
        None => return (StatusCode::BAD_REQUEST, "x-wgd-check: base64 JSON expected").into_response(),
    };
    let r = tokio::task::spawn_blocking(move || {
        let _g = CHECK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        repo::check(&repo::Cfg::from_env(), &meta, &body)
    })
    .await;
    match r {
        Ok(Ok(())) => "ok".into_response(),
        Ok(Err(e)) => (StatusCode::UNPROCESSABLE_ENTITY, format!("{e:#}")).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

