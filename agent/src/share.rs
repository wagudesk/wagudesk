//! Shared conversations (docs/BACKLOG.md 09): a thread's owner invites a
//! member of the team to read it (`read`) or to take part (`write`), gives
//! the follow-up of it to one of them, takes an invitation back; an
//! invitee may leave. Table wgd_agent.shares (store.rs).
//!
//! What can be shared (second lot): a conversation, a scheduled or
//! background task's run (its thread, like a conversation), and a whole
//! scheduled task (schedule.rs `share_task`, table wgd_agent.task_shares:
//! its page, its instructions and every run of it, past and to come, that
//! ran as the member who shared it). A sub-agent is never shared on its
//! own: whoever may open the thread that started it reads it (read only,
//! whatever her right on the parent). Every check reads the view
//! wgd_agent.shared_access (store.rs), which says how (`via`: share,
//! task, parent). A task's run keeps running as its owner (her rights,
//! her memory); a participant's message in it starts a run as her, its
//! gates wait for her; the run's own gates for the owner.
//!
//! What an invitation gives (api.rs, `readable` / `writable`):
//! - `read`: the thread, its messages and tool results, its files (to
//!   download), its events, its notifications; found by her search
//!   (search.rs) and her assistant's (`conversation_search`,
//!   `task_history` with `thread`).
//! - `write`: the same, and writing in it, attaching files to her
//!   messages (files.rs: kept in the thread's directory, each with its
//!   author). Her message starts a run **as her**: her tools and MCP
//!   bearer, her memory and the team's, never the owner's (run.rs
//!   `Session::owner`, tools.rs); it reads the thread's files. Its gates
//!   wait for her (the call runs with her rights), and only her: the
//!   owner's gates wait for the owner, a participant neither answers nor,
//!   by writing, refuses them (409). She may stop her own run, not
//!   another's. She cannot share, give the follow-up, delete the thread,
//!   start sub-agents in it (subtasks.rs checks the parent is the
//!   caller's).
//! - Neither gives the owner's rights, nor any other of her threads.
//!
//! Taken back (by the owner, by the invitee leaving, or the member gone
//! from the team, checked every SWEEP seconds): the row goes; for each
//! thread she may no longer open (`settle`: another share may still give
//! it), her follow-up and her notifications of it go, her open event
//! stream of it ends (`revoked`); where she may no longer write, her run
//! going in it is stopped and a gate waiting for her is refused (the
//! journal says so). Her search no longer finds it. What she wrote stays
//! in the thread, with her name.
//!
//! The API, every route behind the gateway (api.rs `who`); a member who
//! may not open the thread gets 404 as for an unknown one, an invitee who
//! may not do this 403:
//! - GET    /api/v1/threads/{id}/shares            -> the sharing (below)
//! - PUT    /api/v1/threads/{id}/shares/{login}    {role, acknowledged}
//!   (owner; `acknowledged: true` for a new invitation: the page warned
//!   that the thread and its tool results become visible)
//! - DELETE /api/v1/threads/{id}/shares/{login}    (owner, or herself)
//! - PUT    /api/v1/threads/{id}/follow            {login | null} (owner)

use crate::App;
use crate::store::Role;
use axum::{
    Json, Router,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, put},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use uuid::Uuid;

/// How often the members gone from the team lose their invitations (s).
const SWEEP: u64 = 5;

pub fn router(app: Arc<App>) -> Router {
    Router::new()
        .route("/api/v1/threads/{id}/shares", get(list))
        .route("/api/v1/threads/{id}/shares/{login}", put(add).delete(remove))
        .route("/api/v1/threads/{id}/follow", put(follow))
        .with_state(app)
}

fn err(code: StatusCode, msg: &str) -> Response {
    (code, Json(json!({ "error": msg }))).into_response()
}

fn internal(e: impl std::fmt::Display) -> Response {
    tracing::error!("shares: {e}");
    err(StatusCode::INTERNAL_SERVER_ERROR, "erreur interne")
}

/// The member and the thread as she may open it.
async fn seen(app: &App, h: &HeaderMap, id: &str) -> Result<(crate::Member, crate::store::Access), Response> {
    let m = crate::api::who(app, h)?;
    let id = Uuid::parse_str(id).map_err(|_| err(StatusCode::BAD_REQUEST, "identifiant : un UUID"))?;
    match app.db.access(id, &m.login).await {
        Ok(Some(a)) => Ok((m, a)),
        Ok(None) => Err(err(StatusCode::NOT_FOUND, "fil inconnu")),
        Err(e) => Err(internal(e)),
    }
}

const OWNER_ONLY: &str = "réservé à la personne qui a créé la conversation";

/// The sharing as `login` sees it: the owner, who may open it and how, who
/// follows it up, her own right; for the owner, the members she may invite.
async fn sharing(app: &App, login: &str, a: &crate::store::Access) -> Result<Value, anyhow::Error> {
    let shares = app.db.shares(a.thread.id).await?;
    let name = |l: &str| crate::api::name_of(app, l);
    let list: Vec<Value> = shares.iter().map(|s| json!({ "login": s.login, "name": name(&s.login), "role": s.role, "shared_by": s.shared_by, "at": s.at })).collect();
    let owner = a.role == Role::Owner;
    let members: Vec<Value> = if owner {
        app.members.get().iter().filter(|x| x.login != login && !shares.iter().any(|s| s.login == x.login)).map(|x| json!({ "login": x.login, "name": name(&x.login) })).collect()
    } else {
        vec![]
    };
    // A run of a task: the task's page (sharing the whole task is done there).
    let task = crate::schedule::task_of_thread(app, a.thread.id).await.unwrap_or(None).map(|(scope, of, path)| json!({ "scope": scope, "of": of, "path": path }));
    Ok(json!({
        "thread": a.thread.id, "kind": a.thread.kind, "owner": a.owner, "owner_name": name(&a.owner), "role": a.role.as_str(), "via": a.via,
        "follow": a.follow, "follow_name": a.follow.as_deref().map(name), "shares": list, "members": members, "manage": owner && shareable(&a.thread.kind),
        "task": task,
    }))
}

/// What may be shared on its own: a conversation, a task's run; not a
/// sub-agent (read with the thread that started it).
pub fn shareable(kind: &str) -> bool {
    kind != "sub"
}

/// `login` lost (or changed) a share giving `threads`: for each, what she
/// still has decides. Nothing: her follow-up and notifications of it go,
/// and what she was doing in it stops (`cut`, her stream told). Read
/// only: her run in it stops, a gate waiting for her is refused. Still
/// write (another share): nothing.
pub async fn settle(app: &Arc<App>, threads: &[Uuid], login: &str, by: &str) {
    for &t in threads {
        match app.db.access(t, login).await {
            Ok(None) => {
                if let Err(e) = app.db.forget_thread_for(t, login).await {
                    tracing::warn!(thread = %t, "share taken back: {e:#}");
                }
                cut(app, t, login, by, true).await;
            }
            Ok(Some(a)) if a.role == Role::Read => cut(app, t, login, by, false).await,
            Ok(Some(_)) => {}
            Err(e) => tracing::warn!(thread = %t, "share taken back: {e:#}"),
        }
    }
}

async fn list(State(app): State<Arc<App>>, h: HeaderMap, Path(id): Path<String>) -> Response {
    let (m, a) = match seen(&app, &h, &id).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    match sharing(&app, &m.login, &a).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => internal(e),
    }
}

#[derive(Deserialize)]
struct AddReq {
    role: String,
    /// The page warned that the thread and its tool results become visible.
    #[serde(default)]
    acknowledged: bool,
}

/// Invites `login`, or changes her right (the owner only).
async fn add(State(app): State<Arc<App>>, h: HeaderMap, Path((id, login)): Path<(String, String)>, Json(req): Json<AddReq>) -> Response {
    let (m, a) = match seen(&app, &h, &id).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    if a.role != Role::Owner {
        return err(StatusCode::FORBIDDEN, OWNER_ONLY);
    }
    if !shareable(&a.thread.kind) {
        return err(StatusCode::UNPROCESSABLE_ENTITY, "un sous-agent ne se partage pas seul : partagez la conversation qui l'a lancé (il se lit avec elle)");
    }
    let Some(role) = Role::parse(&req.role) else { return err(StatusCode::UNPROCESSABLE_ENTITY, "droit : read ou write") };
    if login == m.login || !app.members.get().iter().any(|x| x.login == login) {
        return err(StatusCode::UNPROCESSABLE_ENTITY, "pas un autre membre de l'équipe");
    }
    let known = match app.db.shares(a.thread.id).await {
        Ok(s) => s.iter().any(|s| s.login == login),
        Err(e) => return internal(e),
    };
    if !known && !req.acknowledged {
        return err(StatusCode::UNPROCESSABLE_ENTITY, "à confirmer : la conversation et les résultats d'outils qu'elle contient seront visibles de cette personne");
    }
    let new = match app.db.share(a.thread.id, &login, role, &m.login).await {
        Ok(n) => n,
        Err(e) => return internal(e),
    };
    tracing::info!(thread = %a.thread.id, owner = m.login, login, role = role.as_str(), new, "shared");
    if new {
        let what = format!("{} vous l'a partagée : {}", crate::api::name_of(&app, &m.login), if role == Role::Write { "participer" } else { "lire" });
        crate::notify::tell(&app, &login, a.thread.id, Uuid::new_v4(), "shared", a.thread.title.as_deref(), &a.thread.kind, Some(&what)).await;
    } else if role == Role::Read {
        // Down to reading (unless a task's share still lets her write): her
        // run going in it stops, a gate waiting for her is refused.
        settle(&app, &[a.thread.id], &login, &m.login).await;
    }
    app.tasks.send_to(&login, "threads", json!({ "thread": a.thread.id }));
    let a = match app.db.access(a.thread.id, &m.login).await {
        Ok(Some(a)) => a,
        Ok(None) => return err(StatusCode::NOT_FOUND, "fil inconnu"),
        Err(e) => return internal(e),
    };
    match sharing(&app, &m.login, &a).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => internal(e),
    }
}

/// Takes an invitation back: the owner, anyone's; an invitee, her own (she leaves).
async fn remove(State(app): State<Arc<App>>, h: HeaderMap, Path((id, login)): Path<(String, String)>) -> Response {
    let (m, a) = match seen(&app, &h, &id).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    if a.role != Role::Owner && login != m.login {
        return err(StatusCode::FORBIDDEN, OWNER_ONLY);
    }
    if login == a.owner {
        return err(StatusCode::UNPROCESSABLE_ENTITY, "la personne qui a créé la conversation la garde");
    }
    match app.db.unshare(a.thread.id, &login).await {
        Ok(true) => {}
        // Opened through its task (or its parent): left or taken back there.
        Ok(false) if login == m.login && a.via.as_deref() == Some("task") => {
            return err(StatusCode::UNPROCESSABLE_ENTITY, "partagée avec toute la tâche : quittez-la depuis la page de la tâche");
        }
        Ok(false) if login == m.login && a.via.as_deref() == Some("parent") => {
            return err(StatusCode::UNPROCESSABLE_ENTITY, "un sous-agent se lit avec la conversation qui l'a lancé : quittez celle-ci");
        }
        Ok(false) => return err(StatusCode::NOT_FOUND, "pas invitée"),
        Err(e) => return internal(e),
    }
    tracing::info!(thread = %a.thread.id, by = m.login, login, "share taken back");
    // The thread and the sub-agents it started (read with it), unless
    // another share (its task's) still gives them.
    let mut threads = vec![a.thread.id];
    threads.extend(app.db.subs_of(a.thread.id).await.unwrap_or_default());
    settle(&app, &threads, &login, &m.login).await;
    if a.role != Role::Owner {
        return Json(json!({ "left": true })).into_response();
    }
    let a = match app.db.access(a.thread.id, &m.login).await {
        Ok(Some(a)) => a,
        Ok(None) => return err(StatusCode::NOT_FOUND, "fil inconnu"),
        Err(e) => return internal(e),
    };
    match sharing(&app, &m.login, &a).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => internal(e),
    }
}

#[derive(Deserialize)]
struct FollowReq {
    login: Option<String>,
}

/// Who follows the thread up: the owner or one of its invitees (null: none said).
async fn follow(State(app): State<Arc<App>>, h: HeaderMap, Path(id): Path<String>, Json(req): Json<FollowReq>) -> Response {
    let (m, a) = match seen(&app, &h, &id).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    if a.role != Role::Owner {
        return err(StatusCode::FORBIDDEN, OWNER_ONLY);
    }
    let who = req.login.map(|l| l.trim().to_string()).filter(|l| !l.is_empty());
    if let Some(l) = &who {
        let invited = match app.db.shares(a.thread.id).await {
            Ok(s) => s.iter().any(|s| &s.login == l),
            Err(e) => return internal(e),
        };
        if l != &a.owner && !invited {
            return err(StatusCode::UNPROCESSABLE_ENTITY, "le suivi va à la personne qui a créé la conversation ou à une personne invitée");
        }
    }
    if let Err(e) = app.db.set_follow(a.thread.id, who.as_deref()).await {
        return internal(e);
    }
    tracing::info!(thread = %a.thread.id, owner = m.login, follow = ?who, "follow-up");
    if let Some(l) = who.as_deref().filter(|l| *l != m.login && a.follow.as_deref() != Some(l)) {
        let what = format!("{} vous en confie le suivi", crate::api::name_of(&app, &m.login));
        crate::notify::tell(&app, l, a.thread.id, Uuid::new_v4(), "follow", a.thread.title.as_deref(), &a.thread.kind, Some(&what)).await;
        app.tasks.send_to(l, "threads", json!({ "thread": a.thread.id }));
    }
    let a = match app.db.access(a.thread.id, &m.login).await {
        Ok(Some(a)) => a,
        Ok(None) => return err(StatusCode::NOT_FOUND, "fil inconnu"),
        Err(e) => return internal(e),
    };
    match sharing(&app, &m.login, &a).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => internal(e),
    }
}

/// What `login` was doing in the thread stops: her run going in it, a
/// gate waiting for her (refused, said by `by`); `gone`: her access went
/// (her event stream of it ends, her lists are told).
async fn cut(app: &Arc<App>, thread: Uuid, login: &str, by: &str, gone: bool) {
    let live = app.live(thread);
    if gone {
        live.send("revoked", json!({ "login": login }));
        app.tasks.send_to(login, "threads", json!({ "thread": thread, "revoked": true }));
        app.tasks.send_to(login, "notifications_read", json!({ "threads": [thread] }));
    }
    if live.running.load(Ordering::SeqCst) {
        if live.actor().as_deref() == Some(login) {
            live.cancel.lock().unwrap().cancel();
        }
        return;
    }
    let owner = match app.db.access(thread, by).await {
        Ok(Some(a)) => a.owner,
        _ => by.to_string(),
    };
    if crate::api::gate_actor(app, thread, &owner).await != login {
        return;
    }
    // Claimed meanwhile: nothing runs while her gates are closed.
    let Some(_c) = live.start_as(by) else { return };
    let why = format!("Pas confirmée : l'accès de {} à la conversation a été retiré.", crate::api::name_of(app, login));
    match crate::api::close_gates(app, thread, by, Some(&why)).await {
        Ok(ids) if !ids.is_empty() => {
            for id in &ids {
                live.send("gate", json!({ "id": id, "answer": "deny" }));
            }
            crate::tasks::set_thread(app, thread, "cancelled", Some("Accès retiré : la confirmation attendue a été refusée.")).await;
            crate::notify::settle(app, &[thread], true).await;
            live.send("run", json!({ "status": "cancelled" }));
        }
        Ok(_) => {}
        Err(e) => tracing::warn!(%thread, "closing gates: {e:#}"),
    }
    live.running.store(false, Ordering::SeqCst);
}

/// Every SWEEP seconds: the members gone from the team lose their
/// invitations (and what follows, `cut`), at once rather than at the next
/// hourly purge.
pub fn spawn(app: Arc<App>) {
    tokio::spawn(async move {
        let mut t = tokio::time::interval(std::time::Duration::from_secs(SWEEP));
        loop {
            t.tick().await;
            let logins: Vec<String> = app.members.get().iter().map(|m| m.login.clone()).collect();
            match app.db.forget_departed_shares(&logins).await {
                Ok(gone) => {
                    for (thread, login) in gone {
                        tracing::info!(%thread, login, "not a member any more: share taken back");
                        let owner: Option<String> = sqlx::query_scalar("select owner from wgd_agent.threads where id = $1").bind(thread).fetch_optional(app.db.pool()).await.ok().flatten();
                        cut(&app, thread, &login, owner.as_deref().unwrap_or(""), true).await;
                    }
                }
                Err(e) => tracing::warn!("departed members' shares: {e:#}"),
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::shareable;

    #[test]
    fn what_is_shared_on_its_own() {
        // A conversation and a task's run (scheduled, background); never a
        // sub-agent: it is read with the thread that started it.
        for k in ["chat", "scheduled", "background"] {
            assert!(shareable(k), "{k}");
        }
        assert!(!shareable("sub"));
    }
}
