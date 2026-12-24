//! The superadmin's view of a team: its operations, state, backups and
//! deletion, through wgd-cp (cp/src/serve_ops.rs). Superadmins only.
//!
//! - `GET /api/ops/<id>/state`: containers, agent, last deploy, images, AI
//!   key (read only); `GET /api/ops/<id>/backups`: its backups.
//! - `POST /api/team/<id>/ops/<action>` (the team page's token, from
//!   api::team_act): `run/<deploy|sync-users|connect-mcp|persona|sites|pull>`,
//!   `backup`, `restore` {backup, confirm}, `delete` {confirm}; each a task
//!   of wgd-cp, followed on the page like the others. `confirm`: the team's
//!   id typed again (wgd-cp checks it too).

use crate::{App, St, enc, session};
use axum::Json;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};

fn reply(status: u16, v: Value) -> Response {
    let mut r = (StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY), Json(v)).into_response();
    r.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    r
}

fn err(status: u16, code: &str) -> Response {
    reply(status, json!({ "error": code }))
}

/// wgd-cp: (status, JSON); None when unreachable or not set up.
async fn cp(app: &App, method: reqwest::Method, path: &str, body: Option<Value>) -> Option<(u16, Value)> {
    let (url, key) = app.cp.as_ref()?;
    let mut r = app.http.request(method, format!("{url}{path}")).header("x-wgd-cp-key", key);
    if let Some(b) = body {
        r = r.json(&b);
    }
    let resp = r.send().await.map_err(|e| tracing::warn!("wgd-cp: {e}")).ok()?;
    let code = resp.status().as_u16();
    let v: Value = resp.json().await.unwrap_or(Value::Null);
    if code >= 400 {
        tracing::warn!("wgd-cp {path}: {code} {v}");
    }
    Some((code, v))
}

/// wgd-cp's refusal as a fixed code (ui/auth/src/lib/opsMessages.js).
fn code_of(status: u16, v: &Value) -> (u16, &'static str) {
    let m = v.get("error").and_then(Value::as_str).unwrap_or("");
    match status {
        409 => (409, "busy"),
        403 => (403, "superadmin"),
        404 => (404, "unknown"),
        422 if m.starts_with("confirmation") => (422, "confirm"),
        422 if m.starts_with("backup") => (422, "backup"),
        422 if m.starts_with("operation") => (422, "op"),
        502 if m.starts_with("backups") => (502, "backups"),
        _ => (502, "cp"),
    }
}

/// GET /api/ops/<id>/<state|backups>.
pub async fn get(State(app): St, h: HeaderMap, Path((id, what)): Path<(String, String)>) -> Response {
    let Some(s) = session(&app, &h) else { return err(401, "signin") };
    let users = app.users.get();
    if !users.is_superadmin(&s.e) {
        tracing::warn!(email = s.e, team = id, "team operations refused: not a superadmin");
        return err(403, "superadmin");
    }
    if !users.customers.contains_key(&id) {
        return err(404, "unknown");
    }
    if what != "state" && what != "backups" {
        return err(404, "action");
    }
    match cp(&app, reqwest::Method::GET, &format!("/v1/teams/{}/{what}?by={}", enc(&id), enc(&s.e)), None).await {
        Some((200, v)) => reply(200, v),
        Some((code, v)) => {
            let (c, e) = code_of(code, &v);
            err(c, e)
        }
        None => err(502, "cp"),
    }
}

/// POST /api/team/<id>/ops/<action>: `email` may manage the team and its
/// token is checked (api::team_act); a superadmin only here.
pub async fn act(app: &App, id: &str, email: &str, action: &str, b: &Value) -> Response {
    if !app.users.get().is_superadmin(email) {
        tracing::warn!(email, team = id, action, "team operation refused: not a superadmin");
        return err(403, "superadmin");
    }
    let s = |k: &str| b.get(k).and_then(Value::as_str).unwrap_or("").trim().to_string();
    let (path, body) = match action.split_once('/') {
        Some(("run", op)) => (format!("/ops/{}", enc(op)), json!({ "by": email })),
        None if action == "backup" => ("/backups/run".to_string(), json!({ "by": email })),
        None if action == "restore" => ("/backups/restore".to_string(), json!({ "by": email, "backup": s("backup"), "confirm": s("confirm") })),
        None if action == "delete" => ("/delete".to_string(), json!({ "by": email, "confirm": s("confirm") })),
        _ => return err(404, "action"),
    };
    tracing::info!(email, team = id, action, backup = s("backup"), "superadmin page: team operation");
    match cp(app, reqwest::Method::POST, &format!("/v1/teams/{}{path}", enc(id)), Some(body)).await {
        Some((202, v)) => reply(202, json!({ "task": v.get("task").and_then(Value::as_u64).unwrap_or(0) })),
        Some((code, v)) => {
            let (c, e) = code_of(code, &v);
            err(c, e)
        }
        None => err(502, "cp"),
    }
}
