//! Web Push (audit 5C): the notifications (notify.rs) on the member's
//! phone or computer too, even with wagudesk closed. Each device the
//! member turns it on for (the page « Notifications ») is a subscription
//! (wgd_agent.push_subs: its push service's endpoint and keys, the statuses
//! it wants); a notification goes to each, encrypted (RFC 8291) and signed
//! with this agent's VAPID key (RFC 8292: made once, kept in
//! wgd_agent.push_vapid).
//!
//! - Endpoints: https on the browsers' push services only, default port,
//!   no redirect followed (no request to anywhere a page names: PUSH_HOSTS
//!   adds others, comma-separated).
//! - What a push says: the task's title and its state (« Finie »,
//!   « Échec », « Attend votre confirmation »), never its outcome text (a
//!   locked phone shows it); a tap opens its thread.
//! - A subscription the push service says is gone (404, 410): deleted.
//! - An endpoint belongs to one login: another one takes it over only with
//!   the same keys (p256dh, auth: only the browser that subscribed has
//!   them), not with the endpoint alone. At most MAX_DEVICES per login (the
//!   oldest goes). Sent only to current members (one removed from the team
//!   gets nothing); the page drops its device before signing out.

use crate::App;
use anyhow::{Context, Result};
use axum::{
    Json, Router,
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use base64::Engine as _;
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::Row;
use std::sync::Arc;
use web_push_native::{Auth, WebPushBuilder, jwt_simple::algorithms::ES256KeyPair, p256::PublicKey};

const B64: base64::engine::GeneralPurpose = base64::engine::general_purpose::URL_SAFE_NO_PAD;
/// The browsers' push services (Chrome/Edge, Firefox, Safari, Windows).
const HOSTS: &[&str] = &["fcm.googleapis.com", "android.googleapis.com", "push.services.mozilla.com", "push.apple.com", "notify.windows.com"];
const STATUSES: &[&str] = &["done", "failed", "waiting", "interrupted"];
/// Devices kept per login: one more and the oldest goes.
const MAX_DEVICES: i64 = 10;

pub const SCHEMA: &str = r#"
create table if not exists wgd_agent.push_vapid (
  id int primary key default 1 check (id = 1),
  private_key text not null,
  created_at timestamptz not null default now()
);
create table if not exists wgd_agent.push_subs (
  endpoint text primary key,
  login text not null,
  p256dh text not null,
  auth text not null,
  statuses text[] not null default '{done,failed,waiting,interrupted}',
  label text,
  created_at timestamptz not null default now(),
  last_ok timestamptz
);
create index if not exists push_subs_login on wgd_agent.push_subs (login);
"#;

/// This agent's VAPID key pair: read, or made and kept (the first start).
async fn keys(app: &App) -> Result<ES256KeyPair> {
    if let Some(k) = sqlx::query_scalar::<_, String>("select private_key from wgd_agent.push_vapid where id = 1").fetch_optional(app.db.pool()).await? {
        return ES256KeyPair::from_bytes(&B64.decode(k.trim())?).map_err(|e| anyhow::anyhow!("VAPID key: {e}"));
    }
    let k = ES256KeyPair::generate();
    sqlx::query("insert into wgd_agent.push_vapid (id, private_key) values (1, $1) on conflict (id) do nothing").bind(B64.encode(k.to_bytes())).execute(app.db.pool()).await?;
    // Another start may have made one at the same time: theirs wins.
    let kept: String = sqlx::query_scalar("select private_key from wgd_agent.push_vapid where id = 1").fetch_one(app.db.pool()).await?;
    ES256KeyPair::from_bytes(&B64.decode(kept.trim())?).map_err(|e| anyhow::anyhow!("VAPID key: {e}"))
}

/// The public key as browsers take it (applicationServerKey): the
/// uncompressed point (jwt-simple gives it compressed).
fn public_b64(k: &ES256KeyPair) -> String {
    use web_push_native::p256::elliptic_curve::sec1::ToSec1Point;
    let pk = PublicKey::from_sec1_bytes(&k.public_key().to_bytes()).expect("our own key");
    B64.encode(pk.to_sec1_point(false).as_bytes())
}

/// An endpoint we may post to: https, on a push service. PUSH_HOSTS adds
/// hosts (comma-separated); one written `http://host` takes plain http
/// (a test's fake push service, never in production).
fn endpoint_ok(endpoint: &str) -> bool {
    endpoint_ok_with(endpoint, &std::env::var("PUSH_HOSTS").unwrap_or_default())
}

fn endpoint_ok_with(endpoint: &str, extra: &str) -> bool {
    let Ok(u) = reqwest::Url::parse(endpoint) else { return false };
    let host = u.host_str().unwrap_or("").to_ascii_lowercase();
    let matches = |h: &str| host == h || host.ends_with(&format!(".{h}"));
    let extra: Vec<String> = extra.split(',').map(|s| s.trim().to_ascii_lowercase()).filter(|s| !s.is_empty()).collect();
    match u.scheme() {
        // The default port only: a push service listens on 443.
        "https" if u.port().is_some_and(|p| p != 443) => false,
        "https" => HOSTS.iter().any(|h| matches(h)) || extra.iter().any(|h| matches(h.trim_start_matches("http://"))),
        "http" => extra.iter().filter_map(|h| h.strip_prefix("http://")).any(|h| host == h),
        _ => false,
    }
}

/// What a push says for a notification (no outcome text: a locked phone shows it).
pub fn payload(title: Option<&str>, status: &str, thread: uuid::Uuid) -> Value {
    let what = match status {
        "done" => "Finie",
        "failed" => "Échec",
        "waiting" => "Attend votre confirmation",
        "interrupted" => "Interrompue",
        // A shared thread (docs/BACKLOG.md 09).
        "shared" => "Partagée avec vous",
        "follow" => "Vous en avez le suivi",
        // An admin shared a team task's runs as its owner, or took an invitation back.
        "share_admin" => "Partage géré par une admin",
        s => s,
    };
    json!({ "title": title.unwrap_or("Tâche").trim_start_matches("↳ ").to_string(), "body": what, "url": format!("t/{thread}"), "tag": thread.to_string() })
}

/// To each of `login`'s devices that wants `status`, in the background;
/// a status the devices do not choose (a share: `shared`, `follow`) to all.
pub fn send(app: Arc<App>, login: String, status: String, body: Value) {
    tokio::spawn(async move {
        let only = STATUSES.contains(&status.as_str()).then_some(status.as_str());
        if let Err(e) = send_now(&app, &login, only, &body).await {
            tracing::warn!(login, "push: {e:#}");
        }
    });
}

/// `status`: to the devices that want it; None: to all (the test). To a
/// current member only, each device at the same time.
async fn send_now(app: &App, login: &str, status: Option<&str>, body: &Value) -> Result<()> {
    if !app.members.get().iter().any(|m| m.login == login) {
        return Ok(());
    }
    let subs = sqlx::query("select endpoint, p256dh, auth from wgd_agent.push_subs where login = $1 and ($2::text is null or $2 = any(statuses))").bind(login).bind(status).fetch_all(app.db.pool()).await?;
    if subs.is_empty() {
        return Ok(());
    }
    let k = keys(app).await?;
    let subject = std::env::var("AGENT_AUTH_URL").ok().filter(|s| s.starts_with("https://")).unwrap_or_else(|| "https://wagudesk.ch".into());
    // No redirect: only the push service's own answer counts.
    let client = reqwest::Client::builder().timeout(std::time::Duration::from_secs(15)).redirect(reqwest::redirect::Policy::none()).build()?;
    let text = body.to_string();
    let (client, k, subject, text) = (&client, &k, &subject, &text);
    let one = |r: sqlx::postgres::PgRow| async move {
        let endpoint: String = r.get("endpoint");
        let built = (|| -> Result<http::Request<Vec<u8>>> {
            let ua = PublicKey::from_sec1_bytes(&B64.decode(r.get::<String, _>("p256dh").trim())?).context("p256dh")?;
            let auth = Auth::try_from(B64.decode(r.get::<String, _>("auth").trim())?.as_slice()).map_err(|_| anyhow::anyhow!("auth"))?;
            Ok(WebPushBuilder::new(endpoint.parse()?, ua, auth).with_vapid(k, subject).build(text.clone())?)
        })();
        let req = match built {
            Ok(r) => r,
            Err(e) => {
                tracing::warn!(endpoint, "push: unusable subscription, deleted: {e:#}");
                let _ = sqlx::query("delete from wgd_agent.push_subs where endpoint = $1").bind(&endpoint).execute(app.db.pool()).await;
                return;
            }
        };
        let (parts, bytes) = req.into_parts();
        let mut rb = client.post(endpoint.as_str()).body(bytes);
        for (name, value) in parts.headers.iter() {
            rb = rb.header(name.as_str(), value.as_bytes());
        }
        // TTL: the builder's (12 h).
        match rb.header("Urgency", if status == Some("waiting") { "high" } else { "normal" }).send().await {
            Ok(resp) if resp.status().is_success() => {
                let _ = sqlx::query("update wgd_agent.push_subs set last_ok = now() where endpoint = $1").bind(&endpoint).execute(app.db.pool()).await;
            }
            Ok(resp) if resp.status() == reqwest::StatusCode::NOT_FOUND || resp.status() == reqwest::StatusCode::GONE => {
                tracing::info!(login, "push: subscription gone, deleted");
                let _ = sqlx::query("delete from wgd_agent.push_subs where endpoint = $1").bind(&endpoint).execute(app.db.pool()).await;
            }
            Ok(resp) => tracing::warn!(login, status = %resp.status(), "push: refused"),
            Err(e) => tracing::warn!(login, "push: {e}"),
        }
    };
    futures::future::join_all(subs.into_iter().map(one)).await;
    Ok(())
}

pub fn router(app: Arc<App>) -> Router {
    Router::new()
        .route("/api/v1/push", get(info))
        .route("/api/v1/push/subscribe", post(subscribe))
        .route("/api/v1/push/unsubscribe", post(unsubscribe))
        .route("/api/v1/push/test", post(test))
        .with_state(app)
}

fn err(code: StatusCode, msg: &str) -> Response {
    (code, Json(json!({ "error": msg }))).into_response()
}

/// GET /api/v1/push?endpoint=: the VAPID public key (the page subscribes
/// with it) and, for this device's endpoint, what it gets.
async fn info(State(app): State<Arc<App>>, h: HeaderMap, axum::extract::Query(q): axum::extract::Query<std::collections::HashMap<String, String>>) -> Response {
    let m = match crate::api::who(&app, &h) {
        Ok(m) => m,
        Err(r) => return r,
    };
    let k = match keys(&app).await {
        Ok(k) => k,
        Err(e) => {
            tracing::error!("push keys: {e:#}");
            return err(StatusCode::INTERNAL_SERVER_ERROR, "erreur interne");
        }
    };
    let mine = match q.get("endpoint") {
        Some(e) => sqlx::query_scalar::<_, Vec<String>>("select statuses from wgd_agent.push_subs where endpoint = $1 and login = $2").bind(e).bind(&m.login).fetch_optional(app.db.pool()).await.ok().flatten(),
        None => None,
    };
    let devices: i64 = sqlx::query_scalar("select count(*) from wgd_agent.push_subs where login = $1").bind(&m.login).fetch_one(app.db.pool()).await.unwrap_or(0);
    Json(json!({ "key": public_b64(&k), "this": mine, "devices": devices })).into_response()
}

#[derive(Deserialize)]
struct Sub {
    endpoint: String,
    p256dh: String,
    auth: String,
    #[serde(default)]
    statuses: Option<Vec<String>>,
    #[serde(default)]
    label: Option<String>,
}

/// POST /api/v1/push/subscribe: this device gets the member's notifications
/// (the statuses it picked); again with other statuses: changed.
async fn subscribe(State(app): State<Arc<App>>, h: HeaderMap, Json(s): Json<Sub>) -> Response {
    let m = match crate::api::who(&app, &h) {
        Ok(m) => m,
        Err(r) => return r,
    };
    if !endpoint_ok(&s.endpoint) {
        return err(StatusCode::BAD_REQUEST, "ce service de notifications n'est pas pris en charge");
    }
    let keys_ok = B64.decode(s.p256dh.trim()).ok().and_then(|b| PublicKey::from_sec1_bytes(&b).ok()).is_some() && B64.decode(s.auth.trim()).is_ok_and(|b| b.len() == 16);
    if !keys_ok {
        return err(StatusCode::BAD_REQUEST, "clés de l'abonnement illisibles");
    }
    let statuses: Vec<String> = s.statuses.unwrap_or_else(|| STATUSES.iter().map(|s| s.to_string()).collect()).into_iter().filter(|x| STATUSES.contains(&x.as_str())).collect();
    if statuses.is_empty() {
        // On with no state would say « activées » and send nothing.
        return err(StatusCode::BAD_REQUEST, "choisissez au moins un état");
    }
    let label: Option<String> = s.label.map(|l| l.chars().take(80).collect());
    let r = sqlx::query(
        "insert into wgd_agent.push_subs (endpoint, login, p256dh, auth, statuses, label) values ($1, $2, $3, $4, $5, $6)
         on conflict (endpoint) do update set login = excluded.login, p256dh = excluded.p256dh, auth = excluded.auth, statuses = excluded.statuses, label = excluded.label
         where push_subs.login = excluded.login or (push_subs.p256dh = excluded.p256dh and push_subs.auth = excluded.auth)",
    )
    .bind(&s.endpoint)
    .bind(&m.login)
    .bind(s.p256dh.trim())
    .bind(s.auth.trim())
    .bind(&statuses)
    .bind(&label)
    .execute(app.db.pool())
    .await;
    match r {
        // Another login's endpoint, with other keys: not taken over.
        Ok(r) if r.rows_affected() == 0 => err(StatusCode::CONFLICT, "cet appareil est abonné pour un autre compte"),
        Ok(_) => {
            // The oldest devices beyond MAX_DEVICES go (never this one).
            let _ = sqlx::query(
                "delete from wgd_agent.push_subs where login = $1 and endpoint <> $2 and endpoint not in
                 (select endpoint from wgd_agent.push_subs where login = $1 and endpoint <> $2 order by created_at desc limit $3)",
            )
            .bind(&m.login)
            .bind(&s.endpoint)
            .bind(MAX_DEVICES - 1)
            .execute(app.db.pool())
            .await;
            tracing::info!(login = m.login, ?statuses, "push: device subscribed");
            Json(json!({ "ok": true, "statuses": statuses })).into_response()
        }
        Err(e) => {
            tracing::error!("push subscribe: {e:#}");
            err(StatusCode::INTERNAL_SERVER_ERROR, "erreur interne")
        }
    }
}

#[derive(Deserialize)]
struct Unsub {
    endpoint: String,
}

/// POST /api/v1/push/unsubscribe: this device no more (the member's own only).
async fn unsubscribe(State(app): State<Arc<App>>, h: HeaderMap, Json(u): Json<Unsub>) -> Response {
    let m = match crate::api::who(&app, &h) {
        Ok(m) => m,
        Err(r) => return r,
    };
    match sqlx::query("delete from wgd_agent.push_subs where endpoint = $1 and login = $2").bind(&u.endpoint).bind(&m.login).execute(app.db.pool()).await {
        Ok(r) => Json(json!({ "ok": true, "removed": r.rows_affected() })).into_response(),
        Err(e) => {
            tracing::error!("push unsubscribe: {e:#}");
            err(StatusCode::INTERNAL_SERVER_ERROR, "erreur interne")
        }
    }
}

/// POST /api/v1/push/test: a test notification to the member's devices.
async fn test(State(app): State<Arc<App>>, h: HeaderMap) -> Response {
    let m = match crate::api::who(&app, &h) {
        Ok(m) => m,
        Err(r) => return r,
    };
    let body = json!({ "title": "WaguDesk", "body": "Les notifications arrivent sur cet appareil.", "url": "activite?vue=notifications", "tag": "test" });
    match sqlx::query("select endpoint from wgd_agent.push_subs where login = $1").bind(&m.login).fetch_all(app.db.pool()).await {
        Ok(rows) if rows.is_empty() => err(StatusCode::CONFLICT, "aucun appareil abonné"),
        Ok(rows) => {
            let login = m.login.clone();
            tokio::spawn(async move {
                if let Err(e) = send_now(&app, &login, None, &body).await {
                    tracing::warn!(login, "push test: {e:#}");
                }
            });
            Json(json!({ "ok": true, "devices": rows.len() })).into_response()
        }
        Err(e) => {
            tracing::error!("push test: {e:#}");
            err(StatusCode::INTERNAL_SERVER_ERROR, "erreur interne")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn push_services_only() {
        assert!(endpoint_ok("https://fcm.googleapis.com/fcm/send/abc"));
        assert!(endpoint_ok("https://updates.push.services.mozilla.com/wpush/v2/x"));
        assert!(endpoint_ok("https://web.push.apple.com/QK"));
        assert!(!endpoint_ok("http://fcm.googleapis.com/fcm/send/abc"), "https only");
        assert!(!endpoint_ok("https://evil.example/fcm.googleapis.com"));
        assert!(!endpoint_ok("https://fcm.googleapis.com.evil.example/x"));
        assert!(!endpoint_ok("https://127.0.0.1/x"));
        assert!(endpoint_ok("https://fcm.googleapis.com:443/fcm/send/abc"));
        assert!(!endpoint_ok("https://fcm.googleapis.com:8443/fcm/send/abc"), "the default port only");
        assert!(endpoint_ok_with("http://127.0.0.1:9/push/1", "http://127.0.0.1"), "a test's fake push service");
        assert!(!endpoint_ok_with("http://127.0.0.1:9/push/1", "127.0.0.1"), "http only when written http://");
    }

    #[test]
    fn a_push_says_no_outcome() {
        let t = uuid::Uuid::nil();
        let p = payload(Some("↳ Fournisseur A"), "failed", t);
        assert_eq!(p["title"], "Fournisseur A");
        assert_eq!(p["body"], "Échec");
        assert_eq!(p["url"], format!("t/{t}"));
        assert_eq!(payload(None, "waiting", t)["body"], "Attend votre confirmation", "« vous », as the UI");
    }

    #[test]
    fn a_vapid_key_and_a_request() {
        let k = ES256KeyPair::generate();
        assert_eq!(public_b64(&k).len(), 87, "65 bytes uncompressed, base64url");
        let ua = ES256KeyPair::generate();
        let ua_pub = PublicKey::from_sec1_bytes(&ua.public_key().to_bytes()).unwrap();
        let req = WebPushBuilder::new("https://fcm.googleapis.com/fcm/send/x".parse().unwrap(), ua_pub, Auth::try_from([7u8; 16].as_slice()).unwrap()).with_vapid(&k, "https://wagudesk.ch").build("{}").unwrap();
        assert!(req.headers().get("authorization").is_some_and(|v| v.to_str().unwrap().starts_with("vapid t=")));
        assert_eq!(req.headers().get("content-encoding").unwrap(), "aes128gcm");
    }
}
