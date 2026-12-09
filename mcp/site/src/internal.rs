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

/// `GET /internal/credit`, for the gateway (the chat page shows it): what is
/// left of the customer's LLM key this month, from OpenRouter's `GET /key`
/// with that key (no management key here). Only the figures, never the
/// key; 60 s cache. 404 when the LLM is not OpenRouter.
pub async fn credit(headers: HeaderMap) -> Response {
    if !authorized(&headers) {
        return (StatusCode::FORBIDDEN, "internal only").into_response();
    }
    match tokio::task::spawn_blocking(credit_json).await {
        Ok(Ok(Some(body))) => ([(axum::http::header::CONTENT_TYPE, "application/json")], body).into_response(),
        Ok(Ok(None)) => (StatusCode::NOT_FOUND, "no credit to show: the LLM is not OpenRouter").into_response(),
        Ok(Err(e)) => {
            tracing::warn!("credit: {e:#}");
            (StatusCode::BAD_GATEWAY, "OpenRouter unreachable").into_response()
        }
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

static CREDIT: std::sync::Mutex<Option<(std::time::Instant, String)>> = std::sync::Mutex::new(None);

fn credit_json() -> anyhow::Result<Option<String>> {
    use serde_json::{json, Value};
    let base = std::env::var("LLM_BASE_URL").unwrap_or_default();
    let key = std::env::var("LLM_API_KEY").unwrap_or_default();
    if !base.starts_with("https://openrouter.ai/") || key.is_empty() {
        return Ok(None);
    }
    if let Some((at, body)) = CREDIT.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        if at.elapsed() < std::time::Duration::from_secs(60) {
            return Ok(Some(body.clone()));
        }
    }
    let v: Value = ureq::get(&format!("{}/key", base.trim_end_matches('/')))
        .set("Authorization", &format!("Bearer {key}"))
        .timeout(std::time::Duration::from_secs(15))
        .call()?
        .into_json()?;
    let d = v.get("data").cloned().unwrap_or(Value::Null);
    let f = |k: &str| d.get(k).and_then(Value::as_f64);
    let body = json!({
        "limit": f("limit"),
        "remaining": f("limit_remaining"),
        "used_month": f("usage_monthly"),
        "reset": d.get("limit_reset").and_then(Value::as_str),
        "resets_at": d.pointer("/effective_budget/resets_at").and_then(Value::as_str),
    })
    .to_string();
    *CREDIT.lock().unwrap_or_else(|e| e.into_inner()) = Some((std::time::Instant::now(), body.clone()));
    Ok(Some(body))
}
