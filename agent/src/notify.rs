//! Notifications (docs/BACKLOG.md 01): when a task's run ends (done,
//! failed, interrupted) or waits for a confirmation, the member it ran for
//! gets one line in « Notifications »: status, title, what it came to, a
//! link to the thread. Its confirmations are hers (the gate answers in
//! her name).
//!
//! A shared thread (docs/BACKLOG.md 09): who follows it up (else its
//! owner) is also told when someone else's run of it ends (not that it
//! waits: that confirmation is not hers to give); an invitee is told she
//! was invited (`shared`) or given the follow-up (`follow`). Taken back,
//! her notifications of the thread go with the access.
//!
//! - one per (run, status): the same change told twice is one line; not
//!   for a conversation someone has on screen (its events listened to);
//! - read when opened from the list, when the thread is opened (GET
//!   /threads/{id} by its owner), or all at once;
//! - gone with the thread (deleted, a departed member's purge), and after
//!   NOTIFY_DAYS (30) anyway (schedule.rs' hourly purge);
//! - sent live on the member's events (/api/v1/events: `notification`).

use crate::App;
use anyhow::Result;
use axum::{
    Json, Router,
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::Row;
use std::sync::Arc;
use uuid::Uuid;

/// The statuses told.
pub const TOLD: &[&str] = &["done", "failed", "waiting", "interrupted"];

/// One per (run, status, member): a run of a shared thread may tell two.
pub const SCHEMA: &str = r#"
alter table wgd_agent.notifications drop constraint if exists notifications_run_id_status_key;
create unique index if not exists notifications_run_login on wgd_agent.notifications (run_id, status, login);
"#;
const NOTIFY_DAYS: i32 = 30;
const LIST_MAX: i64 = 50;

fn row(r: &sqlx::postgres::PgRow) -> Value {
    json!({
        "id": r.get::<Uuid, _>("id"), "thread": r.get::<Uuid, _>("thread_id"), "status": r.get::<String, _>("status"),
        "kind": r.get::<String, _>("kind"), "title": r.get::<Option<String>, _>("title"), "summary": r.get::<Option<String>, _>("summary"),
        "at": r.get::<DateTime<Utc>, _>("created_at"), "read": r.get::<Option<DateTime<Utc>>, _>("read_at").is_some(),
        "parent": r.try_get::<Option<Uuid>, _>("parent").ok().flatten(), "parent_title": r.try_get::<Option<String>, _>("parent_title").ok().flatten(),
    })
}

/// A run of `thread` ended with `status`: the member it ran for told,
/// once; in a shared thread, who follows it up too (else its owner) when
/// the run was someone else's.
pub async fn on_finish(app: &Arc<App>, owner: &str, thread: Uuid, run: Uuid, status: &str, title: Option<&str>, kind: &str, summary: Option<&str>) {
    if !TOLD.contains(&status) {
        return;
    }
    // A conversation someone has on screen: seen there already (her page
    // marks one read when it is the thread on screen, tasks.svelte.js).
    if !(kind == "chat" && app.live(thread).tx.receiver_count() > 0) {
        tell(app, owner, thread, run, status, title, kind, summary).await;
    }
    if status == "waiting" {
        return;
    }
    let r = sqlx::query(
        "select t.owner, t.follow, exists (select 1 from wgd_agent.shared_access s where s.thread_id = t.id) as shared,
                exists (select 1 from wgd_agent.shares s where s.thread_id = t.id and s.login = t.follow) as follow_invited
         from wgd_agent.threads t where t.id = $1",
    )
    .bind(thread)
    .fetch_optional(app.db.pool())
    .await;
    match r {
        Ok(Some(r)) => {
            let (t_owner, follow, shared, invited): (String, Option<String>, bool, bool) = (r.get("owner"), r.get("follow"), r.get("shared"), r.get("follow_invited"));
            if let Some(other) = also_told(owner, &t_owner, follow.as_deref(), invited, shared) {
                tracing::info!(%thread, login = other, status, "shared thread: its follow-up told");
                tell(app, &other, thread, run, status, title, kind, summary).await;
            }
        }
        Ok(None) => {}
        Err(e) => tracing::warn!(%thread, "notification (shared): {e:#}"),
    }
}

/// Who else hears of a run's end besides `actor` (whose run it was): in a
/// shared thread, who follows it up (if still the owner or invited), else
/// its owner; nobody when that is `actor` herself or nothing is shared.
pub fn also_told(actor: &str, owner: &str, follow: Option<&str>, follow_invited: bool, shared: bool) -> Option<String> {
    if !shared {
        return None;
    }
    let other = match follow {
        Some(f) if f == owner || follow_invited => f,
        _ => owner,
    };
    (other != actor).then(|| other.to_string())
}

#[cfg(test)]
mod tests {
    use super::also_told;

    #[test]
    fn who_else_is_told() {
        // Not shared: only the member whose run it was.
        assert_eq!(also_told("lea", "ana", None, false, false), None);
        // A participant's run: the owner, or who follows it up.
        assert_eq!(also_told("lea", "ana", None, false, true).as_deref(), Some("ana"));
        assert_eq!(also_told("ana", "ana", Some("max"), true, true).as_deref(), Some("max"));
        assert_eq!(also_told("lea", "ana", Some("max"), true, true).as_deref(), Some("max"));
        // Herself following it up: nobody else.
        assert_eq!(also_told("max", "ana", Some("max"), true, true), None);
        // A follow-up whose invitation went: back to the owner.
        assert_eq!(also_told("lea", "ana", Some("max"), false, true).as_deref(), Some("ana"));
        assert_eq!(also_told("ana", "ana", None, false, true), None);
    }
}

/// One notification to `login` (once per run and status), live on her
/// events and her devices (push.rs: the title and the state, never what
/// it came to).
#[allow(clippy::too_many_arguments)]
pub async fn tell(app: &Arc<App>, login: &str, thread: Uuid, run: Uuid, status: &str, title: Option<&str>, kind: &str, summary: Option<&str>) {
    let owner = login;
    let r = sqlx::query(
        "insert into wgd_agent.notifications (id, login, thread_id, run_id, status, kind, title, summary) values ($1, $2, $3, $4, $5, $6, $7, $8)
         on conflict (run_id, status, login) do nothing returning id, thread_id, status, kind, title, summary, created_at, read_at",
    )
    .bind(Uuid::new_v4())
    .bind(owner)
    .bind(thread)
    .bind(run)
    .bind(status)
    .bind(kind)
    .bind(title)
    .bind(summary)
    .fetch_optional(app.db.pool())
    .await;
    match r {
        Ok(Some(r)) => {
            app.tasks.send_to(owner, "notification", row(&r));
            // On the member's devices too (push.rs), without the outcome text.
            crate::push::send(app.clone(), owner.to_string(), status.to_string(), crate::push::payload(title, status, thread));
            // And on her linked Telegram (telegram.rs): the same, no outcome.
            crate::telegram::notify(app, owner, status, title, thread);
        }
        Ok(None) => {}
        Err(e) => tracing::warn!(%thread, "notification: {e:#}"),
    }
}

/// The member opened the thread (hers or shared with her): her notifications of it are read.
pub async fn read_thread(app: &App, owner: &str, thread: Uuid) {
    match sqlx::query("update wgd_agent.notifications set read_at = now() where login = $1 and thread_id = $2 and read_at is null").bind(owner).bind(thread).execute(app.db.pool()).await {
        Ok(r) if r.rows_affected() > 0 => app.tasks.send_to(owner, "notifications_read", json!({ "thread": thread })),
        Ok(_) => {}
        Err(e) => tracing::warn!(%thread, "notifications read: {e:#}"),
    }
}

/// What these notifications told is settled without the member opening
/// them: `waiting_only`, the « waits for your confirmation » ones (the
/// task went on, or was stopped); else all (a sub-agent's answer its
/// parent read). Marked read, the member's page told.
pub async fn settle(app: &App, threads: &[Uuid], waiting_only: bool) {
    if threads.is_empty() {
        return;
    }
    let r = sqlx::query("update wgd_agent.notifications set read_at = now() where thread_id = any($1) and read_at is null and (not $2 or status = 'waiting') returning login")
        .bind(threads)
        .bind(waiting_only)
        .fetch_all(app.db.pool())
        .await;
    match r {
        Ok(rows) => {
            let mut logins: Vec<String> = rows.iter().map(|r| r.get::<String, _>("login")).collect();
            logins.sort();
            logins.dedup();
            for l in logins {
                app.tasks.send_to(&l, "notifications_read", json!({ "threads": threads }));
            }
        }
        Err(e) => tracing::warn!("notifications settled: {e:#}"),
    }
}

/// Older than NOTIFY_DAYS: gone.
pub async fn purge(app: &App) -> Result<()> {
    let r = sqlx::query("delete from wgd_agent.notifications where created_at < now() - make_interval(days => $1)").bind(NOTIFY_DAYS).execute(app.db.pool()).await?;
    if r.rows_affected() > 0 {
        tracing::info!(notifications = r.rows_affected(), "old notifications deleted");
    }
    Ok(())
}

pub fn router(app: Arc<App>) -> Router {
    Router::new().route("/api/v1/notifications", get(list)).route("/api/v1/notifications/read", post(read)).with_state(app)
}

fn internal(e: impl std::fmt::Display) -> Response {
    tracing::error!("notifications: {e}");
    (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": "erreur interne" }))).into_response()
}

/// GET /api/v1/notifications: the latest, newest first, and how many unread.
async fn list(State(app): State<Arc<App>>, h: HeaderMap) -> Response {
    let m = match crate::api::who(&app, &h) {
        Ok(m) => m,
        Err(r) => return r,
    };
    // With the sub-agents' parent conversation (the page groups them under it).
    let rows = match sqlx::query(
        "select n.id, n.thread_id, n.status, n.kind, n.title, n.summary, n.created_at, n.read_at, t.parent, p.title as parent_title from wgd_agent.notifications n
         left join wgd_agent.threads t on t.id = n.thread_id left join wgd_agent.threads p on p.id = t.parent where n.login = $1 order by n.created_at desc limit $2",
    )
        .bind(&m.login)
        .bind(LIST_MAX)
        .fetch_all(app.db.pool())
        .await
    {
        Ok(r) => r,
        Err(e) => return internal(e),
    };
    let unread: i64 = match sqlx::query_scalar("select count(*) from wgd_agent.notifications where login = $1 and read_at is null").bind(&m.login).fetch_one(app.db.pool()).await {
        Ok(n) => n,
        Err(e) => return internal(e),
    };
    Json(json!({ "notifications": rows.iter().map(row).collect::<Vec<_>>(), "unread": unread })).into_response()
}

#[derive(Deserialize)]
struct Read {
    #[serde(default)]
    ids: Vec<Uuid>,
    #[serde(default)]
    all: bool,
}

/// POST /api/v1/notifications/read {ids} or {all: true}: the member's own only.
async fn read(State(app): State<Arc<App>>, h: HeaderMap, Json(r): Json<Read>) -> Response {
    let m = match crate::api::who(&app, &h) {
        Ok(m) => m,
        Err(r) => return r,
    };
    if !r.all && r.ids.is_empty() {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": "ids, ou all: true" }))).into_response();
    }
    let q = if r.all {
        sqlx::query("update wgd_agent.notifications set read_at = now() where login = $1 and read_at is null").bind(&m.login)
    } else {
        sqlx::query("update wgd_agent.notifications set read_at = now() where login = $1 and read_at is null and id = any($2)").bind(&m.login).bind(&r.ids)
    };
    match q.execute(app.db.pool()).await {
        Ok(n) => {
            app.tasks.send_to(&m.login, "notifications_read", json!({ "ids": r.ids, "all": r.all }));
            Json(json!({ "read": n.rows_affected() })).into_response()
        }
        Err(e) => internal(e),
    }
}
