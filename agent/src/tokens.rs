//! Personal access tokens (docs/BACKLOG.md 19): a member drives her own
//! conversations from a terminal, a script or an editor (scripts/wgd-chat),
//! without a browser.
//!
//! Behind AGENT_API_TOKENS (customer.toml [modules] api, off by default):
//! without it, no token is made and none is accepted.
//!
//! - Made, listed and revoked on the page « Accès API » (GET, POST
//!   /api/v1/tokens, DELETE /api/v1/tokens/{id}), signed in only: a token
//!   never manages tokens. Shown once (`wgdp_` + 64 hex); only its SHA-256
//!   is kept, with a name, its last 4 characters, an expiry (TOKEN_DAYS,
//!   DAYS_MAX at most), when it was last used. TOKENS_MAX live per member.
//! - Used through the gateway only (stack/gateway/Caddyfile: a request to
//!   /api/v1/ with `Authorization: Bearer wgdp_…` skips the sign-in, the
//!   gateway adds its key): `guard` checks the token, then the request goes
//!   on as its member (X-Wgd-User), through the same handlers as the page,
//!   with the same rights (api.rs `who`: still a member; her threads, those
//!   shared with her). Never more: only the routes of SCOPE (her threads,
//!   send, follow, answer a confirmation, stop, the tasks), nothing an
//!   admin page offers, even to an admin.
//! - Revoked (by her, or her leaving the team): refused at once. Made and
//!   revoked: in the journal of sensitive actions (journal.rs, kind `api`).

use crate::{App, Member};
use axum::{
    Json, Router,
    extract::{Path, Request, State},
    http::{HeaderMap, HeaderValue, Method, StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Response},
    routing::{delete, get},
};
use chrono::{DateTime, Duration, Utc};
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::Row;
use std::sync::{Arc, OnceLock};
use uuid::Uuid;

pub const SCHEMA: &str = r#"
create table if not exists wgd_agent.api_tokens (
  id uuid primary key,
  login text not null,
  name text not null,
  sha256 text not null unique,
  hint text not null,
  created_at timestamptz not null default now(),
  expires_at timestamptz not null,
  last_used_at timestamptz,
  revoked_at timestamptz,
  revoked_by text
);
create index if not exists api_tokens_login on wgd_agent.api_tokens (login);
"#;

pub const PREFIX: &str = "wgdp_";
/// Set by `guard` on a request made with a token (its id); any other
/// request has it removed first.
pub const VIA: &str = "x-wgd-token";
/// The default lifetime, and the longest (days).
pub const TOKEN_DAYS: i64 = 30;
pub const DAYS_MAX: i64 = 90;
/// Live tokens per member.
pub const TOKENS_MAX: i64 = 10;
const NAME_MAX: usize = 60;
/// How often the tokens of members gone from the team are revoked (s).
const SWEEP: u64 = 30;

/// What a token reaches: (method, path under /api/v1/, `*` one segment).
pub const SCOPE: &[(&str, &str)] = &[
    ("GET", "me"),
    ("GET", "threads"),
    ("PUT", "threads/*"),
    ("GET", "threads/*"),
    ("POST", "threads/*/messages"),
    ("GET", "threads/*/events"),
    ("POST", "threads/*/gates/*"),
    ("POST", "threads/*/cancel"),
    ("GET", "tasks"),
    ("GET", "events"),
];

/// AGENT_API_TOKENS: 1, on, true or yes (read once).
pub fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("AGENT_API_TOKENS").is_ok_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "on" | "true" | "yes")))
}

/// Whether a token may make this request (SCOPE).
pub fn in_scope(method: &Method, path: &str) -> bool {
    let Some(rest) = path.strip_prefix("/api/v1/") else { return false };
    let segs: Vec<&str> = rest.split('/').collect();
    SCOPE.iter().any(|(m, p)| {
        let want: Vec<&str> = p.split('/').collect();
        *m == method.as_str() && want.len() == segs.len() && want.iter().zip(&segs).all(|(w, s)| !s.is_empty() && (*w == "*" || w == s))
    })
}

fn sha256_hex(s: &str) -> String {
    ring::digest::digest(&ring::digest::SHA256, s.as_bytes()).as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

/// A new token: `wgdp_` and 32 random bytes in hex.
fn fresh() -> anyhow::Result<String> {
    use ring::rand::{SecureRandom, SystemRandom};
    let mut b = [0u8; 32];
    SystemRandom::new().fill(&mut b).map_err(|_| anyhow::anyhow!("no randomness"))?;
    Ok(format!("{PREFIX}{}", b.iter().map(|b| format!("{b:02x}")).collect::<String>()))
}

/// The shape a token has (anything else is not looked up).
pub fn well_formed(t: &str) -> bool {
    t.strip_prefix(PREFIX).is_some_and(|h| h.len() == 64 && h.bytes().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()))
}

fn err(code: StatusCode, msg: &str) -> Response {
    (code, Json(json!({ "error": msg }))).into_response()
}

fn internal(e: impl std::fmt::Display) -> Response {
    tracing::error!("tokens: {e}");
    err(StatusCode::INTERNAL_SERVER_ERROR, "erreur interne")
}

/// Every request: a token's (`Authorization: Bearer wgdp_…`) becomes its
/// member's (X-Wgd-User), within SCOPE; the others go on untouched (VIA
/// removed: only this sets it).
pub async fn guard(State(app): State<Arc<App>>, mut req: Request, next: Next) -> Response {
    req.headers_mut().remove(VIA);
    let token = req.headers().get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()).and_then(|v| v.strip_prefix("Bearer ")).map(str::trim).filter(|t| t.starts_with(PREFIX)).map(str::to_string);
    let Some(token) = token else { return next.run(req).await };
    // From the gateway only (the stack's key), as a signed-in request.
    if !crate::api::from_gateway(&app, req.headers()) {
        tracing::warn!("token without the gateway's key");
        return err(StatusCode::UNAUTHORIZED, "passerelle requise");
    }
    if !enabled() {
        return err(StatusCode::FORBIDDEN, "l'accès API n'est pas ouvert pour cette équipe");
    }
    if !in_scope(req.method(), req.uri().path()) {
        return err(StatusCode::FORBIDDEN, "pas accessible avec un jeton personnel : à faire depuis la page");
    }
    let found = if well_formed(&token) { use_token(&app, &token).await } else { Ok(None) };
    let (id, login) = match found {
        Ok(Some(x)) => x,
        Ok(None) => {
            tracing::warn!("unknown, expired or revoked token");
            return err(StatusCode::UNAUTHORIZED, "jeton inconnu, expiré ou révoqué");
        }
        Err(e) => return internal(e),
    };
    // Gone from the team: the token is revoked (a return would not revive it).
    if !app.members.get().iter().any(|m| m.login == login) {
        revoke_departed(&app, &[login.clone()]).await;
        return err(StatusCode::FORBIDDEN, "pas membre de l'équipe");
    }
    let h = req.headers_mut();
    h.remove(header::AUTHORIZATION);
    h.remove(header::COOKIE);
    match (HeaderValue::from_str(&login), HeaderValue::from_str(&id.to_string())) {
        (Ok(l), Ok(i)) => {
            h.insert("x-wgd-user", l);
            h.insert(VIA, i);
        }
        _ => return err(StatusCode::FORBIDDEN, "pas membre de l'équipe"),
    }
    next.run(req).await
}

/// The live token's (id, login), its use noted (at most once a minute).
async fn use_token(app: &App, token: &str) -> anyhow::Result<Option<(Uuid, String)>> {
    let r = sqlx::query(
        "update wgd_agent.api_tokens set last_used_at = case when last_used_at is null or last_used_at < now() - interval '1 minute' then now() else last_used_at end
         where sha256 = $1 and revoked_at is null and expires_at > now() returning id, login",
    )
    .bind(sha256_hex(token))
    .fetch_optional(app.db.pool())
    .await?;
    Ok(r.map(|r| (r.get("id"), r.get("login"))))
}

pub fn router(app: Arc<App>) -> Router {
    Router::new().route("/api/v1/tokens", get(list).post(create)).route("/api/v1/tokens/{id}", delete(revoke)).with_state(app)
}

/// The member, signed in on the page (never with a token), the feature on.
fn owner(app: &App, h: &HeaderMap) -> Result<Member, Response> {
    if h.contains_key(VIA) {
        return Err(err(StatusCode::FORBIDDEN, "un jeton ne gère pas les jetons : à faire depuis la page"));
    }
    let m = crate::api::who(app, h)?;
    if !enabled() {
        return Err(err(StatusCode::NOT_FOUND, "l'accès API n'est pas ouvert pour cette équipe"));
    }
    Ok(m)
}

fn row_json(r: &sqlx::postgres::PgRow) -> Value {
    let revoked: Option<DateTime<Utc>> = r.get("revoked_at");
    let expires: DateTime<Utc> = r.get("expires_at");
    let state = if revoked.is_some() { "revoked" } else if expires <= Utc::now() { "expired" } else { "active" };
    json!({
        "id": r.get::<Uuid, _>("id"), "name": r.get::<String, _>("name"), "hint": r.get::<String, _>("hint"),
        "created_at": r.get::<DateTime<Utc>, _>("created_at"), "expires_at": expires, "last_used_at": r.get::<Option<DateTime<Utc>>, _>("last_used_at"),
        "revoked_at": revoked, "revoked_by": r.get::<Option<String>, _>("revoked_by"), "state": state,
    })
}

/// GET /api/v1/tokens: mine, the live ones first, then those ended in
/// the last 30 days; what a token reaches.
async fn list(State(app): State<Arc<App>>, h: HeaderMap) -> Response {
    let m = match owner(&app, &h) {
        Ok(m) => m,
        Err(r) => return r,
    };
    let rows = match sqlx::query(
        "select * from wgd_agent.api_tokens where login = $1 and coalesce(revoked_at, expires_at) > now() - interval '30 days'
         order by (revoked_at is null and expires_at > now()) desc, created_at desc",
    )
    .bind(&m.login)
    .fetch_all(app.db.pool())
    .await
    {
        Ok(r) => r,
        Err(e) => return internal(e),
    };
    let scope: Vec<String> = SCOPE.iter().map(|(m, p)| format!("{m} /api/v1/{}", p.replace('*', "{id}"))).collect();
    Json(json!({ "tokens": rows.iter().map(row_json).collect::<Vec<_>>(), "days": TOKEN_DAYS, "days_max": DAYS_MAX, "max": TOKENS_MAX, "scope": scope })).into_response()
}

#[derive(Deserialize)]
struct CreateReq {
    name: String,
    days: Option<i64>,
}

/// POST /api/v1/tokens {name, days}: the token, shown this once.
async fn create(State(app): State<Arc<App>>, h: HeaderMap, Json(req): Json<CreateReq>) -> Response {
    let m = match owner(&app, &h) {
        Ok(m) => m,
        Err(r) => return r,
    };
    let name = req.name.trim();
    if name.is_empty() || name.chars().count() > NAME_MAX || name.chars().any(char::is_control) {
        return err(StatusCode::UNPROCESSABLE_ENTITY, "nom : 1 à 60 caractères");
    }
    let days = req.days.unwrap_or(TOKEN_DAYS);
    if !(1..=DAYS_MAX).contains(&days) {
        return err(StatusCode::UNPROCESSABLE_ENTITY, &format!("durée : de 1 à {DAYS_MAX} jours"));
    }
    let live: i64 = match sqlx::query_scalar("select count(*) from wgd_agent.api_tokens where login = $1 and revoked_at is null and expires_at > now()").bind(&m.login).fetch_one(app.db.pool()).await {
        Ok(n) => n,
        Err(e) => return internal(e),
    };
    if live >= TOKENS_MAX {
        return err(StatusCode::CONFLICT, &format!("{TOKENS_MAX} jetons actifs au plus : révoquez-en un d'abord"));
    }
    let token = match fresh() {
        Ok(t) => t,
        Err(e) => return internal(e),
    };
    let id = Uuid::new_v4();
    let hint = token[token.len() - 4..].to_string();
    let expires = Utc::now() + Duration::days(days);
    let r = sqlx::query("insert into wgd_agent.api_tokens (id, login, name, sha256, hint, expires_at) values ($1, $2, $3, $4, $5, $6) returning *")
        .bind(id)
        .bind(&m.login)
        .bind(name)
        .bind(sha256_hex(&token))
        .bind(&hint)
        .bind(expires)
        .fetch_one(app.db.pool())
        .await;
    let row = match r {
        Ok(r) => r,
        Err(e) => return internal(e),
    };
    let tz = crate::schedule::tz();
    let target = format!("« {name} » (…{hint}), expire le {}", expires.with_timezone(&tz).format("%d.%m.%Y"));
    crate::journal::note(&app, "api", "api_token_create", "Création d'un jeton d'accès API", &target, &id.to_string(), &m.login, Some(&m.login), None).await;
    tracing::info!(login = m.login, token = %id, days, "API token made");
    let mut v = row_json(&row);
    v["token"] = json!(token);
    (StatusCode::CREATED, Json(v)).into_response()
}

/// DELETE /api/v1/tokens/{id}: one of mine, refused from now on.
async fn revoke(State(app): State<Arc<App>>, h: HeaderMap, Path(id): Path<String>) -> Response {
    let m = match owner(&app, &h) {
        Ok(m) => m,
        Err(r) => return r,
    };
    let Ok(id) = Uuid::parse_str(&id) else { return err(StatusCode::BAD_REQUEST, "identifiant : un UUID") };
    let r = sqlx::query("update wgd_agent.api_tokens set revoked_at = now(), revoked_by = $2 where id = $1 and login = $2 and revoked_at is null returning *")
        .bind(id)
        .bind(&m.login)
        .fetch_optional(app.db.pool())
        .await;
    match r {
        Ok(Some(row)) => {
            let target = format!("« {} » (…{})", row.get::<String, _>("name"), row.get::<String, _>("hint"));
            crate::journal::note(&app, "api", "api_token_revoke", "Révocation d'un jeton d'accès API", &target, &id.to_string(), &m.login, Some(&m.login), None).await;
            tracing::info!(login = m.login, token = %id, "API token revoked");
            Json(row_json(&row)).into_response()
        }
        Ok(None) => err(StatusCode::NOT_FOUND, "jeton inconnu ou déjà révoqué"),
        Err(e) => internal(e),
    }
}

/// The live tokens of `logins` (gone from the team): revoked, journaled.
async fn revoke_departed(app: &App, logins: &[String]) {
    let r = sqlx::query("update wgd_agent.api_tokens set revoked_at = now(), revoked_by = 'départ' where login = any($1) and revoked_at is null and expires_at > now() returning id, login, name, hint")
        .bind(logins)
        .fetch_all(app.db.pool())
        .await;
    match r {
        Ok(rows) => {
            for r in rows {
                let (id, login): (Uuid, String) = (r.get("id"), r.get("login"));
                let target = format!("« {} » (…{})", r.get::<String, _>("name"), r.get::<String, _>("hint"));
                crate::journal::note(app, "api", "api_token_revoke", "Révocation d'un jeton d'accès API", &target, &id.to_string(), &login, None, Some("Révoqué automatiquement : la personne ne fait plus partie de l'équipe.")).await;
                tracing::info!(login, token = %id, "API token revoked: not a member any more");
            }
        }
        Err(e) => tracing::warn!("tokens of departed members: {e:#}"),
    }
}

/// The tokens of the members gone from the team, revoked every SWEEP s
/// (never on an empty list of members: a file not read yet).
pub fn spawn(app: Arc<App>) {
    tokio::spawn(async move {
        let mut t = tokio::time::interval(std::time::Duration::from_secs(SWEEP));
        loop {
            t.tick().await;
            let logins: Vec<String> = app.members.get().iter().map(|m| m.login.clone()).collect();
            if logins.is_empty() {
                continue;
            }
            let gone: Vec<String> = match sqlx::query_scalar("select distinct login from wgd_agent.api_tokens where revoked_at is null and expires_at > now() and login <> all($1)").bind(&logins).fetch_all(app.db.pool()).await {
                Ok(g) => g,
                Err(e) => {
                    tracing::warn!("tokens of departed members: {e:#}");
                    continue;
                }
            };
            if !gone.is_empty() {
                revoke_departed(&app, &gone).await;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scope() {
        let get = Method::GET;
        let post = Method::POST;
        let id = "0b4b0c2e-6f7c-4a43-9c8e-111111111111";
        assert!(in_scope(&get, "/api/v1/me"));
        assert!(in_scope(&get, "/api/v1/threads"));
        assert!(in_scope(&Method::PUT, &format!("/api/v1/threads/{id}")));
        assert!(in_scope(&post, &format!("/api/v1/threads/{id}/messages")));
        assert!(in_scope(&get, &format!("/api/v1/threads/{id}/events")));
        assert!(in_scope(&post, &format!("/api/v1/threads/{id}/gates/call_1")));
        assert!(in_scope(&get, "/api/v1/tasks"));
        // Never the tokens themselves, an admin's pages, a deletion, a share, the chat page.
        assert!(!in_scope(&get, "/api/v1/tokens"));
        assert!(!in_scope(&post, "/api/v1/tokens"));
        assert!(!in_scope(&Method::DELETE, &format!("/api/v1/tokens/{id}")));
        assert!(!in_scope(&Method::DELETE, &format!("/api/v1/threads/{id}")));
        assert!(!in_scope(&Method::PUT, "/api/v1/permissions"));
        assert!(!in_scope(&get, "/api/v1/journal"));
        assert!(!in_scope(&get, "/api/v1/connectors"));
        assert!(!in_scope(&Method::PUT, &format!("/api/v1/threads/{id}/shares/max")));
        assert!(!in_scope(&post, &format!("/api/v1/threads/{id}/files")));
        assert!(!in_scope(&get, "/"));
        assert!(!in_scope(&get, "/mcp/agent"));
        // No empty segment, no extra one.
        assert!(!in_scope(&Method::PUT, "/api/v1/threads/"));
        assert!(!in_scope(&post, &format!("/api/v1/threads/{id}/gates/")));
        assert!(!in_scope(&get, "/api/v1/me/x"));
        assert!(!in_scope(&post, "/api/v1/me"));
    }

    #[test]
    fn tokens() {
        let t = fresh().unwrap();
        assert!(well_formed(&t) && t.len() == 69, "{t}");
        assert_ne!(fresh().unwrap(), t);
        assert!(!well_formed("wgdp_abc") && !well_formed(&t.to_uppercase()) && !well_formed(&format!("{t}0")));
        assert_eq!(sha256_hex("abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        // Found by the secrets filter (never in what the model reads).
        assert!(wgd_secrets::secret(&format!("token {t}")).is_some());
    }
}
