//! The rest of a team's customer.toml from the superadmin page (wgd-cp's
//! /v1/teams/<id>/config, cp/src/serve_config.rs): superadmins only, with
//! the team's token. A child of api.rs (its upstream, tokens and replies).
//!
//! - `GET /api/team/<id>/config`: every section's values (never a secret).
//! - `POST /api/team/<id>/config/<section>` (settings, agent, signin,
//!   password, mail, compta, dns, browser, mqtt, repos): a task of wgd-cp;
//!   `password` with `generate` also answers the password, once.
//!
//! wgd-cp's refusal of a value comes back as `{"error": "config", "detail":
//! <its reason>}` (the page shows it under its own words); a password is
//! never logged.

use super::{St, cp, err, ok, reply, superadmin, team_token_ok, token};
use crate::enc;
use axum::Json;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use serde_json::{Value, json};

const SECTIONS: [&str; 10] = ["settings", "agent", "signin", "password", "mail", "compta", "dns", "browser", "mqtt", "repos"];

fn known(app: &crate::App, id: &str) -> bool {
    app.users.get().customers.contains_key(id)
}

pub async fn get(State(app): St, h: HeaderMap, Path(id): Path<String>) -> Response {
    let email = match superadmin(&app, &h) {
        Ok(e) => e,
        Err(r) => return r,
    };
    if !known(&app, &id) {
        return err(404, "unknown");
    }
    match cp(&app, reqwest::Method::GET, &format!("/v1/teams/{}/config?by={}", enc(&id), enc(&email)), None).await {
        Ok((200, v)) => ok(v),
        Ok((403, _)) => err(403, "denied"),
        _ => err(502, "cp"),
    }
}

pub async fn post(State(app): St, h: HeaderMap, Path((id, section)): Path<(String, String)>, Json(b): Json<Value>) -> Response {
    let email = match superadmin(&app, &h) {
        Ok(e) => e,
        Err(r) => return r,
    };
    if !known(&app, &id) {
        return err(404, "unknown");
    }
    if !team_token_ok(&app, &email, &id, token(&h)) {
        return err(403, "expired");
    }
    if !SECTIONS.contains(&section.as_str()) {
        return err(404, "action");
    }
    let mut body = if b.is_object() { b } else { json!({}) };
    body["by"] = json!(email);
    // Which section and team only: never the values (a password).
    tracing::info!(email, team = id, section, "superadmin page: team configuration");
    match cp(&app, reqwest::Method::POST, &format!("/v1/teams/{}/config/{section}", enc(&id)), Some(body)).await {
        Ok((202, v)) => {
            let mut r = json!({ "task": v.get("task").and_then(Value::as_u64).unwrap_or(0) });
            if let Some(p) = v.get("password").and_then(Value::as_str) {
                r["password"] = json!(p);
            }
            reply(StatusCode::ACCEPTED, r)
        }
        Ok((409, _)) => err(409, "busy"),
        Ok((403, _)) => err(403, "denied"),
        Ok((422, v)) => {
            let m = v.get("error").and_then(Value::as_str).unwrap_or("");
            if m == "nothing changes" {
                return err(422, "nochange");
            }
            reply(StatusCode::UNPROCESSABLE_ENTITY, json!({ "error": "config", "detail": m }))
        }
        _ => err(502, "cp"),
    }
}
