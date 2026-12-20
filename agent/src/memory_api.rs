//! The page « Mémoire » (docs/MEMORY.md §7, lot 4): /api/v1/memory, behind
//! the gateway like the rest (api.rs `who`). Same rules as the tools, with
//! the same functions (memory.rs): a member reads and undoes her own
//! memory (`me`: always the caller's, never a login from the request),
//! everyone reads the team's (`team`: assistant/ and skills/ only), an
//! admin undoes it and accepts or rejects the members' proposals. No
//! editor for files (M11): changing them goes through the assistant, the
//! code workspace or GitHub; a memory in cards has the cards' editor (M12,
//! docs/MEMORY.md §12.6, lot 5).
//!
//! GET  /api/v1/memory/{scope}/files          -> {scope, commit, files:[{path, size}], can_undo, settings?}
//! GET  /api/v1/memory/{scope}/file?path=[&rev=] -> {path, commit, content}
//!      (rev: a commit of its history instead of main, a card's old version)
//! GET  /api/v1/memory/{scope}/log[?path=&n=] -> {entries:[{commit, short, date, author, subject, thread, other_thread, task, reverts, undone}]}
//! POST /api/v1/memory/{scope}/revert {commit} -> {commit, reverted, files}
//! GET  /api/v1/memory/{scope}/cards          -> {scope, commit, in_cards, cards:[{id, path, kind, title, tags, pin, body?, source, thread, other_thread, created, updated, broken?}], more, legacy}
//!      (only with AGENT_MEMORY_CARDS, else 404: docs/MEMORY.md §12; and
//!      migration: {commit, date, auto, undone} | null, the latest one;
//!      budget: {used, max, legacy, titles} | null, the prompt's gauge, lot 4)
//! POST /api/v1/memory/{scope}/cards/{id}/restore {commit, expect?} -> {status: saved|proposed|unchanged, message, id}
//!      (« Revenir à cette version », §12.4, lot 4: the card's text at that
//!      commit as a new commit; a member on the team: a card's proposal)
//! POST /api/v1/memory/{scope}/cards {kind, title, body, tags?, pin?} -> {status: saved|proposed, message, id}
//! POST /api/v1/memory/{scope}/cards/{id} {expect, title?, kind?, tags?, pin?, body?} -> {status: saved|proposed|unchanged, message, id}
//! POST /api/v1/memory/{scope}/cards/{id}/delete {expect} -> {status, message, id}
//!      (the cards' editor, lot 5: on main for one's own memory and an
//!      admin, a card's proposal for a member on the team; a skill or a
//!      task: its body only; expect: the commit the page read it at, 409)
//! POST /api/v1/memory/{scope}/migrate {dry_run, expect} -> preview {commit, cards, removed, kept, blocked}
//!      or {commit, cards, message} (one commit `Wagu-Migration: 1`; the
//!      team's by an admin, 409 while a `wagu/memoire-<login>` proposal
//!      touches its context.md or notes; §12.5, lot 3)
//! POST /api/v1/memory/{scope}/migrate/undo {} -> {how: revert|rewrite, commit, message}
//!      (« Revenir aux fichiers »; a member's own memory then holds
//!      `.fiches-annule`: not migrated again by itself)
//! POST /api/v1/memory/{scope}/import {dry_run: true, files:[{path, text?, size?, skip?}]}
//!      -> {commit, format, label, items:[{n, from, kind, title, body, name, description, dropped, tags, status: new|same|conflict, selected, existing}], refused:[{path, reason}], ignored:[{path, reason}]}
//!      {dry_run: false, expect, format, items:[{kind, title, body, name?, description?, tags?, replace?}]} -> {commit, added, replaced, message}
//!      (import from another assistant, docs/BACKLOG.md 16, memory/import.rs:
//!      one's own memory, the team's by an admin; one commit `Wagu-Import`)
//! GET  /api/v1/memory/proposals              -> {proposals:[{login, branch, card, head, mine, files, log, diff}], can_decide}
//!      (card: the card's id for a card's proposal `wagu/fiche-<login>/<id>`, else null;
//!      a card's proposal also has change, same, conflict, main, before,
//!      after, base: the card on main, at the head, where it left main, lot 5)
//! POST /api/v1/memory/proposals/{login}/{accept|reject} {expect} -> {ok, message}
//! POST /api/v1/memory/proposals/{login}/cards/{id}/{accept|reject|replace} {expect, main?} -> {ok, message}
//!      (a card's proposal, docs/MEMORY.md §12.4: merged at the head shown,
//!      or its branch deleted; an id may be `skill/<name>` or `tache/<name>`;
//!      accept refuses a conflict (409): replace writes the proposal's card
//!      on main, `main` being the commit the page showed main at)
//!      (expect: the head shown; 409 when the proposal changed since)
//!
//! The POSTs take a JSON body (application/json): a form from another
//! site cannot send one through the gateway's cookie.

use crate::memory::cards::{PageCardReq, PageWrite};
use crate::memory::import::ImportReq;
use crate::memory::{Memory, PageError, Scope, Trace};
use crate::{App, Member};
use axum::{
    Json, Router,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;

type St = State<Arc<App>>;

/// An import's request: the export's text (import::TEXT_MAX) in JSON.
const IMPORT_BODY_MAX: usize = 2 * crate::memory::import::TEXT_MAX;

pub fn router(app: Arc<App>) -> Router {
    Router::new()
        .route("/api/v1/memory/proposals", get(proposals))
        .route("/api/v1/memory/proposals/{login}/{action}", post(decide))
        .route("/api/v1/memory/proposals/{login}/cards/{*rest}", post(decide_card))
        .route("/api/v1/memory/{scope}/files", get(files))
        .route("/api/v1/memory/{scope}/file", get(file))
        .route("/api/v1/memory/{scope}/log", get(log))
        .route("/api/v1/memory/{scope}/revert", post(revert))
        .route("/api/v1/memory/{scope}/cards", get(cards).post(card_create))
        .route("/api/v1/memory/{scope}/cards/{*rest}", post(card_action))
        .route("/api/v1/memory/{scope}/migrate", post(migrate))
        .route("/api/v1/memory/{scope}/migrate/undo", post(unmigrate))
        .route("/api/v1/memory/{scope}/import", post(import).layer(axum::extract::DefaultBodyLimit::max(IMPORT_BODY_MAX)))
        .with_state(app)
}

fn err(code: StatusCode, msg: &str) -> Response {
    (code, Json(json!({ "error": msg }))).into_response()
}

fn page(e: PageError) -> Response {
    err(e.0, &e.1)
}

fn is_admin(m: &Member) -> bool {
    m.role == "admin" || m.role == "owner"
}

/// The member, the memory and the scope; or the answer to give.
fn open(app: &App, h: &HeaderMap, scope: Option<&str>) -> Result<(Member, Arc<Memory>, Scope), Response> {
    let m = crate::api::who(app, h)?;
    let mem = app.memory.clone().ok_or_else(|| err(StatusCode::CONFLICT, "la mémoire n'est pas joignable"))?;
    let scope = match scope {
        Some(s) => Scope::parse(s).ok_or_else(|| err(StatusCode::NOT_FOUND, "mémoire inconnue (me ou team)"))?,
        None => Scope::Me,
    };
    Ok((m, mem, scope))
}

macro_rules! open {
    ($app:expr, $h:expr, $scope:expr) => {
        match open(&$app, &$h, $scope) {
            Ok(x) => x,
            Err(r) => return r,
        }
    };
}

async fn files(State(app): St, Path(scope): Path<String>, h: HeaderMap) -> Response {
    let (m, mem, scope) = open!(app, h, Some(&scope));
    let (commit, list) = match mem.page_files(scope, &m).await {
        Ok(x) => x,
        Err(e) => return page(e),
    };
    let mut out = json!({
        "scope": if scope == Scope::Me { "me" } else { "team" },
        "commit": commit,
        "files": list.into_iter().map(|(path, size)| json!({ "path": path, "size": size })).collect::<Vec<_>>(),
        "can_undo": scope == Scope::Me || is_admin(&m),
    });
    if scope == Scope::Team {
        out["settings"] = mem.settings().await;
    }
    Json(out).into_response()
}

#[derive(Deserialize)]
struct PathQ {
    #[serde(default)]
    path: Option<String>,
    #[serde(default)]
    n: Option<u32>,
    #[serde(default)]
    rev: Option<String>,
}

async fn file(State(app): St, Path(scope): Path<String>, h: HeaderMap, Query(q): Query<PathQ>) -> Response {
    let (m, mem, scope) = open!(app, h, Some(&scope));
    let path = q.path.unwrap_or_default();
    match mem.page_file(scope, &m, &path, q.rev.as_deref()).await {
        Ok((content, commit)) => Json(json!({ "path": path.trim(), "commit": commit, "content": content })).into_response(),
        Err(e) => page(e),
    }
}

async fn log(State(app): St, Path(scope): Path<String>, h: HeaderMap, Query(q): Query<PathQ>) -> Response {
    let (m, mem, scope) = open!(app, h, Some(&scope));
    let entries = match mem.history(scope, &m, q.path.as_deref(), q.n.unwrap_or(30)).await {
        Ok(x) => x,
        Err(e) => return page(e),
    };
    // A conversation is linked for its owner only (the team's history
    // names members' threads: the others see that there was one).
    let ids: Vec<uuid::Uuid> = entries.iter().filter_map(|e| e.thread).collect();
    let owned = match app.db.owned_threads(&m.login, &ids).await {
        Ok(o) => o,
        Err(e) => {
            tracing::error!("memory log: {e:#}");
            Default::default()
        }
    };
    let entries: Vec<Value> = entries
        .into_iter()
        .map(|e| {
            let mine = e.thread.is_some_and(|t| owned.contains(&t));
            let other = e.thread.is_some() && !mine;
            let mut v = serde_json::to_value(&e).unwrap_or_default();
            if other {
                v["thread"] = Value::Null;
            }
            v["other_thread"] = json!(other);
            v
        })
        .collect();
    Json(json!({ "entries": entries })).into_response()
}

#[derive(Deserialize)]
struct RevertReq {
    commit: String,
}

async fn revert(State(app): St, Path(scope): Path<String>, h: HeaderMap, Json(req): Json<RevertReq>) -> Response {
    let (m, mem, scope) = open!(app, h, Some(&scope));
    match mem.undo(scope, &m, &req.commit).await {
        Ok((new, full, files)) => {
            tracing::info!(login = m.login, scope = ?scope, commit = full, "memory change undone");
            Json(json!({ "commit": new, "reverted": full, "files": files })).into_response()
        }
        Err(e) => page(e),
    }
}

async fn proposals(State(app): St, h: HeaderMap) -> Response {
    let (m, mem, _) = open!(app, h, None);
    let admin = is_admin(&m);
    // An admin sees them all; a member, her own (read only).
    let list = match mem.proposals(&m, admin).await {
        Ok(l) => l,
        Err(e) => {
            tracing::warn!("memory proposals: {e}");
            return err(StatusCode::BAD_GATEWAY, "la mémoire ne répond pas (mcp-git) : réessayez dans un instant");
        }
    };
    let mut out = Vec::new();
    for p in list {
        let diff = mem.proposal_diff(&p.head).await;
        out.push(json!({
            "login": p.login,
            "branch": p.branch,
            "card": p.card,
            "head": p.head,
            "mine": p.login == m.login,
            "files": p.changes.iter().map(|(s, path)| json!({ "status": s, "path": path })).collect::<Vec<_>>(),
            "log": p.log.iter().map(|l| json!({ "commit": l.get("commit"), "date": l.get("date"), "author": l.get("author"), "subject": l.get("subject") })).collect::<Vec<_>>(),
            "diff": diff,
        }));
        // A card's (lot 5): before / after field by field, and a conflict.
        if let Some(id) = &p.card {
            match mem.card_proposal_view(id, &p.head).await {
                Ok(Value::Object(v)) => {
                    if let Some(Value::Object(o)) = out.last_mut() {
                        o.extend(v);
                    }
                }
                Ok(_) => {}
                Err(e) => tracing::warn!(card = id, "memory card proposal: {e}"),
            }
        }
    }
    Json(json!({ "proposals": out, "can_decide": admin })).into_response()
}

async fn decide(State(app): St, Path((login, action)): Path<(String, String)>, h: HeaderMap, Json(body): Json<Value>) -> Response {
    decide_on(app, h, login, None, action, body).await
}

/// A card's proposal (`wagu/fiche-<login>/<id>`): `rest` is `<id>/<action>`
/// (an id may hold a `/`: `skill/devis`).
async fn decide_card(State(app): St, Path((login, rest)): Path<(String, String)>, h: HeaderMap, Json(body): Json<Value>) -> Response {
    let Some((id, action)) = rest.rsplit_once('/') else { return err(StatusCode::NOT_FOUND, "accept, reject ou replace") };
    decide_on(app, h, login, Some(id.to_string()), action.to_string(), body).await
}

async fn decide_on(app: Arc<App>, h: HeaderMap, login: String, card: Option<String>, action: String, body: Value) -> Response {
    let (m, mem, _) = open!(app, h, None);
    if action != "accept" && action != "reject" && !(action == "replace" && card.is_some()) {
        return err(StatusCode::NOT_FOUND, "accept ou reject");
    }
    // What memory.rs decides on: the member's batch, or one card's branch.
    let (what, whose) = match &card {
        Some(id) => (format!("{}{login}/{id}", crate::memory::cards::PROPOSAL), format!("Fiche « {id} » proposée par {login}")),
        None => (login.clone(), format!("Proposition de {login}")),
    };
    if !is_admin(&m) {
        return err(StatusCode::FORBIDDEN, "réservé aux admins de l'équipe");
    }
    // The head the page showed: the decision is about what the admin saw.
    let Some(expect) = body.get("expect").and_then(Value::as_str) else {
        return err(StatusCode::BAD_REQUEST, "expect : la version montrée de la proposition");
    };
    let r = match (action.as_str(), &card) {
        // « Remplacer par la proposition » (a conflict, §12.4).
        ("replace", Some(id)) => mem.replace_card(&m, &login, id, expect, body.get("main").and_then(Value::as_str)).await,
        // A card's: refused on a conflict (main changed the card since the
        // branch left: the page shows the three, « Remplacer » or
        // « Refuser »); one main has already is closed.
        ("accept", Some(id)) => match mem.card_proposal_view(id, expect).await {
            Ok(v) if v["conflict"] == true => {
                return err(StatusCode::CONFLICT, "la fiche a changé dans la mémoire de l'équipe depuis cette proposition : « Remplacer par la proposition » ou « Refuser »");
            }
            Ok(v) if v["same"] == true => mem.reject(&m, &what, expect).await.map(|_| "same".to_string()),
            _ => mem.accept(&m, &what, expect, &Trace::default()).await,
        },
        ("accept", None) => mem.accept(&m, &what, expect, &Trace::default()).await,
        _ => mem.reject(&m, &what, expect).await,
    };
    match r {
        Ok(r) => {
            tracing::info!(login = m.login, proposal = what, action, "memory proposal decided");
            let message = if r == "same" {
                format!("{whose} : déjà dans la mémoire de l'équipe, la proposition est close.")
            } else if action == "replace" {
                if r.contains("stay proposed") {
                    format!("{whose} : la fiche de l'équipe est remplacée par la proposition telle que montrée. Elle a reçu d'autres changements depuis : ils restent proposés.")
                } else {
                    format!("{whose} : la fiche de l'équipe est remplacée par la proposition.")
                }
            } else if action == "reject" {
                format!("{whose} refusée.")
            } else if r.contains("stay proposed") {
                format!("{whose} acceptée telle que montrée : elle est dans la mémoire de l'équipe. Elle a reçu d'autres changements depuis : ils restent proposés.")
            } else {
                format!("{whose} acceptée : elle est dans la mémoire de l'équipe.")
            };
            Json(json!({ "ok": true, "message": message })).into_response()
        }
        Err(e) if e.starts_with("not a proposal") || e.starts_with("no card") => err(StatusCode::BAD_REQUEST, "proposition inconnue"),
        Err(e) if e.starts_with("main changed") => err(StatusCode::CONFLICT, "la fiche a changé dans la mémoire de l'équipe depuis : rechargez pour voir la nouvelle version"),
        Err(e) if e.starts_with("changed:") => err(StatusCode::CONFLICT, "la proposition a changé depuis : rechargez pour voir la nouvelle version"),
        Err(e) if e.starts_with("no proposal") => err(StatusCode::NOT_FOUND, "proposition inconnue (déjà tranchée ?)"),
        Err(e) => {
            tracing::warn!(proposal = what, "memory proposal: {e}");
            err(StatusCode::CONFLICT, "la mémoire de l'équipe n'a pas pu changer (elle a peut-être bougé entre-temps) : rechargez et réessayez")
        }
    }
}

/// GET /api/v1/memory/{scope}/cards (docs/MEMORY.md §12, lot 1; read
/// only): the memory as cards, when the team has AGENT_MEMORY_CARDS (404
/// otherwise). `cards`: the cards' folder (a broken one with `broken`),
/// then the skills and the scheduled tasks; `in_cards`: its folder holds
/// a card; `legacy`: what is left of the files (context.md, notes/). A
/// card's conversation is linked for its owner only, like the log.
async fn cards(State(app): St, Path(scope): Path<String>, h: HeaderMap) -> Response {
    let (m, mem, scope) = open!(app, h, Some(&scope));
    if !crate::memory::cards::enabled() {
        return err(StatusCode::NOT_FOUND, "la mémoire en fiches n'est pas activée pour cette équipe");
    }
    let crate::memory::cards::PageCards { commit, in_cards, cards: list, legacy, more, budget } = match mem.page_cards(scope, &m).await {
        Ok(x) => x,
        Err(e) => return page(e),
    };
    let thread = |c: &crate::memory::cards::Card| c.thread.as_deref().and_then(|t| uuid::Uuid::parse_str(t).ok());
    let ids: Vec<uuid::Uuid> = list.iter().filter_map(thread).collect();
    let owned = match app.db.owned_threads(&m.login, &ids).await {
        Ok(o) => o,
        Err(e) => {
            tracing::error!("memory cards: {e:#}");
            Default::default()
        }
    };
    let cards: Vec<Value> = list
        .iter()
        .map(|c| {
            let other = c.thread.is_some() && !thread(c).is_some_and(|t| owned.contains(&t));
            let mut v = serde_json::to_value(c).unwrap_or_default();
            if other {
                v["thread"] = Value::Null;
            }
            v["other_thread"] = json!(other);
            v
        })
        .collect();
    // The latest migration (lot 3): the page's notice and « Annuler ».
    let migration = match mem.last_migration(scope, &m).await {
        Ok(l) => json!(l),
        Err(e) => return page(e),
    };
    Json(json!({
        "scope": if scope == Scope::Me { "me" } else { "team" },
        "commit": Some(commit).filter(|c| !c.is_empty()),
        "in_cards": in_cards,
        "cards": cards,
        "more": more,
        "legacy": legacy,
        "migration": migration,
        "budget": budget,
    }))
    .into_response()
}

#[derive(Deserialize)]
struct RestoreReq {
    commit: String,
    #[serde(default)]
    expect: Option<String>,
}

/// POST /api/v1/memory/{scope}/cards (lot 5): a new card from the page.
async fn card_create(State(app): St, Path(scope): Path<String>, h: HeaderMap, Json(body): Json<Value>) -> Response {
    let (m, mem, scope) = open!(app, h, Some(&scope));
    if !crate::memory::cards::enabled() {
        return err(StatusCode::NOT_FOUND, "la mémoire en fiches n'est pas activée pour cette équipe");
    }
    let Ok(req) = serde_json::from_value::<PageCardReq>(body) else { return err(StatusCode::BAD_REQUEST, "kind, title, body, tags (une liste), pin (oui ou non)") };
    match mem.page_card(scope, &m, &app.members.get(), PageWrite::Add, req).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => page(e),
    }
}

/// POST /api/v1/memory/{scope}/cards/{id}[/restore|/delete]: `rest` is
/// `<id>` (a change, lot 5) or `<id>/<action>` (an id may hold a `/`:
/// `skill/devis`): « Revenir à cette version » (lot 4), a deletion (lot 5).
async fn card_action(State(app): St, Path((scope, rest)): Path<(String, String)>, h: HeaderMap, Json(body): Json<Value>) -> Response {
    let (m, mem, scope) = open!(app, h, Some(&scope));
    if !crate::memory::cards::enabled() {
        return err(StatusCode::NOT_FOUND, "la mémoire en fiches n'est pas activée pour cette équipe");
    }
    let (id, action) = match rest.rsplit_once('/') {
        Some((id, a @ ("restore" | "delete"))) => (id, a),
        _ => (rest.as_str(), "edit"),
    };
    if action == "restore" {
        let Ok(req) = serde_json::from_value::<RestoreReq>(body) else { return err(StatusCode::BAD_REQUEST, "commit : la version à remettre") };
        return match mem.page_restore(scope, &m, id, &req.commit, req.expect.as_deref()).await {
            Ok(v) => Json(v).into_response(),
            Err(e) => page(e),
        };
    }
    let Ok(req) = serde_json::from_value::<PageCardReq>(body) else { return err(StatusCode::BAD_REQUEST, "expect, title, kind, body, tags (une liste), pin (oui ou non)") };
    let what = if action == "delete" { PageWrite::Delete(id) } else { PageWrite::Edit(id) };
    match mem.page_card(scope, &m, &app.members.get(), what, req).await {
        Ok(v) => {
            // A task deleted: its shares go now, not at the scheduler's next look (#44).
            if let Some(n) = id.strip_prefix("tache/").filter(|_| action == "delete") {
                let login = (scope == Scope::Me).then_some(m.login.as_str());
                crate::schedule::forget_task_shares_now(&app, login, &format!("tasks/{}.md", n.trim_end_matches(".md"))).await;
            }
            Json(v).into_response()
        }
        Err(e) => page(e),
    }
}

#[derive(Deserialize)]
struct MigrateReq {
    #[serde(default)]
    dry_run: bool,
    #[serde(default)]
    expect: Option<String>,
}

/// POST /api/v1/memory/{scope}/migrate (docs/MEMORY.md §12.5, lot 3): the
/// preview (`dry_run`), or the one commit `Wagu-Migration: 1` on main as
/// the preview showed it (`expect`). With AGENT_MEMORY_CARDS only.
async fn migrate(State(app): St, Path(scope): Path<String>, h: HeaderMap, Json(req): Json<MigrateReq>) -> Response {
    let (m, mem, scope) = open!(app, h, Some(&scope));
    if !crate::memory::cards::enabled() {
        return err(StatusCode::NOT_FOUND, "la mémoire en fiches n'est pas activée pour cette équipe");
    }
    match mem.page_migrate(scope, &m, req.dry_run, req.expect.as_deref()).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => page(e),
    }
}

/// POST /api/v1/memory/{scope}/migrate/undo: « Revenir aux fichiers » (and
/// the notice's « Annuler » for a member's own memory).
async fn unmigrate(State(app): St, Path(scope): Path<String>, h: HeaderMap, Json(_): Json<Value>) -> Response {
    let (m, mem, scope) = open!(app, h, Some(&scope));
    if !crate::memory::cards::enabled() {
        return err(StatusCode::NOT_FOUND, "la mémoire en fiches n'est pas activée pour cette équipe");
    }
    match mem.page_unmigrate(scope, &m).await {
        Ok(v) => {
            tracing::info!(login = m.login, scope = ?scope, "memory back to files");
            Json(v).into_response()
        }
        Err(e) => page(e),
    }
}

/// POST /api/v1/memory/{scope}/import (docs/BACKLOG.md 16): the preview of
/// another assistant's export (`dry_run`, the files the page read: nothing
/// written), or the cards picked, one commit `Wagu-Import` on main as the
/// preview read it (`expect`). One's own memory, the team's by an admin; a
/// memory in cards (AGENT_MEMORY_CARDS).
async fn import(State(app): St, Path(scope): Path<String>, h: HeaderMap, Json(body): Json<Value>) -> Response {
    let (m, mem, scope) = open!(app, h, Some(&scope));
    if !crate::memory::cards::enabled() {
        return err(StatusCode::NOT_FOUND, "la mémoire en fiches n'est pas activée pour cette équipe");
    }
    let Ok(req) = serde_json::from_value::<ImportReq>(body) else { return err(StatusCode::BAD_REQUEST, "dry_run, files [{path, text?, size?, skip?}] ; ou expect, format, items [{kind, title, body, name?, description?, tags?, replace?}]") };
    match mem.page_import(scope, &m, req).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => page(e),
    }
}
