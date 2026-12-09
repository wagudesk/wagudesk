//! The link with the code workspace (mcp-vm), inside the stack's network.
//! Both servers share INTERNAL_KEY (set by wgd); without it, no exchange.
//!
//! - `GET /internal/site.tgz?proposal=<id>` here: the site as a .tar.gz,
//!   for `vm_import_site` (mcp-vm loads it into the user's VM).
//! - mcp-vm's `GET /internal/export/<id>`: an archive made by
//!   `vm_export_tar`, fetched by `load_from_vm` as the same user.

use axum::{
    extract::Query,
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use std::time::Duration;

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

#[derive(Deserialize)]
pub struct SiteQuery {
    #[serde(default)]
    proposal: Option<String>,
}

pub async fn site_tgz(headers: HeaderMap, Query(q): Query<SiteQuery>) -> Response {
    if !authorized(&headers) {
        return (StatusCode::FORBIDDEN, "internal only").into_response();
    }
    let user = headers.get("x-wgd-user").and_then(|v| v.to_str().ok()).unwrap_or("?").to_string();
    let proposal = q.proposal.filter(|p| !p.is_empty() && p != "main");
    tracing::info!(user, proposal = proposal.as_deref().unwrap_or("main"), "site archive for the code workspace");
    match super::op(|cfg| super::repo::site_tgz(cfg, proposal.as_deref())) {
        Ok(bytes) => ([(header::CONTENT_TYPE, "application/gzip")], bytes).into_response(),
        Err(e) => (StatusCode::UNPROCESSABLE_ENTITY, e).into_response(),
    }
}

/// An archive of the code workspace (vm_export_tar), as this user.
pub async fn fetch_export(login: &str, id: &str) -> Result<Vec<u8>, String> {
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err("export_id: the id vm_export_tar gave (letters and digits)".into());
    }
    let Some(k) = key() else {
        return Err("the code workspace is not set up on this stack (no internal key): it is a wagudesk module, ask the operator".into());
    };
    let base = std::env::var("VM_URL").unwrap_or_else(|_| "http://mcp-vm:8000".into());
    let http = reqwest::Client::builder().timeout(Duration::from_secs(60)).build().map_err(|e| e.to_string())?;
    let r = http
        .get(format!("{}/internal/export/{id}", base.trim_end_matches('/')))
        .header("x-wgd-internal-key", k)
        .header("x-wgd-user", login)
        .send()
        .await
        .map_err(|e| format!("the code workspace server cannot be reached: {}", e.without_url()))?;
    let status = r.status();
    let body = r.bytes().await.map_err(|e| e.without_url().to_string())?;
    if !status.is_success() {
        return Err(format!("export {id}: {}", String::from_utf8_lossy(&body).trim()));
    }
    if body.len() > super::repo::MAX_TGZ {
        return Err("the archive is too big".into());
    }
    Ok(body.to_vec())
}
