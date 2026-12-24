//! The HTTP API (docs/PROJECT.md §4, Agent container). Every /api/v1 route needs the gateway:
//! X-Wgd-Gateway-Key (the stack's secret) and X-Wgd-User (a member's login).

use crate::{App, Member, run};
use axum::{
    Json, Router,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::{
        IntoResponse, Response,
        sse::{Event, KeepAlive, Sse},
    },
    routing::{get, post, put},
};
use futures::StreamExt;
use tokio_stream::wrappers::BroadcastStream;
use oi_kit_provider_types::conversation::message::Message;
use serde::Deserialize;
use serde_json::{Value, json};
use std::convert::Infallible;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;
use uuid::Uuid;

type St = State<Arc<App>>;

/// A message with its images (base64).
const BODY_MAX: usize = 32 << 20;
const IMAGES_MAX: usize = 4;
const IMAGE_MAX: usize = 5 << 20;
const IMAGE_TYPES: &[&str] = &["image/png", "image/jpeg", "image/webp", "image/gif"];

pub fn router(app: Arc<App>) -> Router {
    let ui = app.ui_dir.clone();
    let r = Router::new()
        .route("/health", get(|| async { "ok" }))
        .route("/api/v1/me", get(me))
        .route("/api/v1/threads", get(threads))
        .route("/api/v1/threads/{id}", put(create).get(thread).delete(delete))
        .route("/api/v1/threads/{id}/messages", post(send))
        .route("/api/v1/threads/{id}/cancel", post(cancel))
        .route("/api/v1/threads/{id}/events", get(events))
        .route("/api/v1/threads/{id}/gates/{call}", post(gate))
        .route("/api/v1/threads/{id}/messages/{mid}/images/{n}", get(image))
        .route("/api/v1/permissions", get(permissions).put(set_permissions))
        .layer(axum::extract::DefaultBodyLimit::max(BODY_MAX))
        .with_state(app.clone())
        .merge(crate::builtin::router(app.clone()))
        .merge(crate::files::router(app.clone()))
        .merge(crate::vm::router(app.clone()))
        .merge(crate::memory::router(app.clone()))
        .merge(crate::memory_api::router(app.clone()))
        .merge(crate::schedule::router(app.clone()))
        .merge(crate::notify::router(app.clone()))
        .merge(crate::push::router(app.clone()))
        .merge(crate::suggest::router(app.clone()))
        .merge(crate::search::router(app.clone()))
        .merge(crate::share::router(app.clone()))
        .merge(crate::journal::router(app.clone()))
        .merge(crate::connectors::router(app.clone()))
        .merge(crate::github::router(app.clone()))
        .merge(crate::release_tool::router(app.clone()))
        .merge(crate::merge::router(app.clone()))
        .merge(crate::browser::router(app.clone()))
        .merge(crate::procedure::router(app.clone()))
        .merge(crate::skill_catalog::router(app.clone()))
        .merge(crate::telegram::router(app.clone()))
        .merge(crate::voice::router(app.clone()))
        .merge(crate::mqtt::router(app.clone()))
        .merge(crate::trajectory::router(app.clone()))
        .merge(crate::tokens::router(app.clone()))
        .merge(crate::tasks::router(app.clone()));
    let r = match ui {
        Some(dir) => r.fallback_service(static_files(dir)),
        None => r,
    };
    // Personal API tokens (tokens.rs): a token's request becomes its member's, within its scope.
    let r = r.layer(axum::middleware::from_fn_with_state(app, crate::tokens::guard));
    // axum's shape rejections (400, 413, 415, 422) as {"error": "<French>"} (api_errors.rs).
    let r = r.layer(axum::middleware::from_fn(crate::api_errors::layer));
    // No other page may frame the chat (clickjacking: the gates' buttons;
    // the page's CSP is a <meta>, where frame-ancestors does nothing). On
    // every answer unless a route set its own: the workspace's frames
    // (vm/mod.rs) are framed by the chat itself ('self', SAMEORIGIN).
    use axum::http::{HeaderName, HeaderValue, header};
    use tower_http::set_header::SetResponseHeaderLayer;
    let unless_set = |name: HeaderName, value: &'static str| SetResponseHeaderLayer::if_not_present(name, HeaderValue::from_static(value));
    r.layer(unless_set(header::CONTENT_SECURITY_POLICY, "frame-ancestors 'none'"))
        .layer(unless_set(header::X_FRAME_OPTIONS, "DENY"))
        .layer(unless_set(header::X_CONTENT_TYPE_OPTIONS, "nosniff"))
}

/// The chat page (ui/build): its files, index.html for any other path (a
/// single-page app). Hashed assets (_app/immutable) cached for good, the
/// rest revalidated. The gateway signs people in before any of it.
fn static_files(dir: std::path::PathBuf) -> Router {
    use axum::http::{HeaderValue, header};
    use tower_http::{services::{ServeDir, ServeFile}, set_header::SetResponseHeaderLayer};
    let index = ServeFile::new(dir.join("index.html"));
    let immutable = Router::new()
        .nest_service("/_app/immutable", ServeDir::new(dir.join("_app/immutable")))
        .layer(SetResponseHeaderLayer::overriding(header::CACHE_CONTROL, HeaderValue::from_static("public, max-age=31536000, immutable")));
    // Shared from a phone (Web Share Target, docs/BACKLOG.md 21): the
    // page's service worker keeps it in the browser. Here only when it did
    // not run: nothing is read or kept, the page says to share again.
    let shared = axum::routing::post(|| async { (StatusCode::SEE_OTHER, [(header::LOCATION, "./?partage=erreur")]) })
        .fallback_service(index.clone());
    let rest = Router::new()
        .route("/partage", shared)
        .fallback_service(ServeDir::new(&dir).fallback(index))
        .layer(SetResponseHeaderLayer::overriding(header::CACHE_CONTROL, HeaderValue::from_static("no-cache")));
    // Cross-origin isolated: the code workspace (mcp-vm's frame) gets
    // shared memory for its CPUs. The page loads only same-origin resources.
    immutable
        .merge(rest)
        .layer(SetResponseHeaderLayer::overriding(header::HeaderName::from_static("cross-origin-opener-policy"), HeaderValue::from_static("same-origin")))
        .layer(SetResponseHeaderLayer::overriding(header::HeaderName::from_static("cross-origin-embedder-policy"), HeaderValue::from_static("require-corp")))
}

fn err(code: StatusCode, msg: &str) -> Response {
    (code, Json(json!({ "error": msg }))).into_response()
}

pub(crate) fn internal(e: anyhow::Error) -> Response {
    tracing::error!("{e:#}");
    err(StatusCode::INTERNAL_SERVER_ERROR, "erreur interne")
}

/// The request carries the stack's gateway key.
pub(crate) fn from_gateway(app: &App, h: &HeaderMap) -> bool {
    let key = h.get("x-wgd-gateway-key").and_then(|v| v.to_str().ok()).unwrap_or("");
    let want = app.gateway_key.as_bytes();
    key.len() == want.len() && key.bytes().zip(want.iter()).fold(0u8, |a, (x, y)| a | (x ^ y)) == 0
}

/// The member speaking, as the gateway says (or a personal token: tokens.rs).
pub(crate) fn who(app: &App, h: &HeaderMap) -> Result<Member, Response> {
    if !from_gateway(app, h) {
        tracing::warn!("request without the gateway's key");
        return Err(err(StatusCode::UNAUTHORIZED, "passerelle requise"));
    }
    let login = h.get("x-wgd-user").and_then(|v| v.to_str().ok()).unwrap_or("");
    match app.members.get().iter().find(|m| m.login == login && !login.is_empty()) {
        Some(m) => Ok(m.clone()),
        None => {
            tracing::warn!(login, "not a member");
            Err(err(StatusCode::FORBIDDEN, "pas membre de l'équipe"))
        }
    }
}

macro_rules! member {
    ($app:expr, $h:expr) => {
        match who(&$app, &$h) {
            Ok(m) => m,
            Err(r) => return r,
        }
    };
}

fn uuid(s: &str) -> Result<Uuid, Response> {
    Uuid::parse_str(s).map_err(|_| err(StatusCode::BAD_REQUEST, "identifiant : un UUID"))
}

async fn me(State(app): St, h: HeaderMap) -> Response {
    let m = member!(app, h);
    // Improvement notes: where to publish them (none: copy only).
    let issues_repo = app.tools.get().issues_repo.clone().filter(|r| valid_repo(r));
    // Links to wgd-auth's pages: the team page for its admins (and the
    // superadmins), the superadmin page for them (wgd-auth checks again).
    let sup = app.superadmins.iter().any(|e| e.eq_ignore_ascii_case(&m.email));
    let on = !app.auth_url.is_empty() && !app.team.is_empty();
    let team_url = (on && (m.role == "admin" || sup)).then(|| format!("{}/team/{}", app.auth_url, app.team));
    let admin_url = (on && sup).then(|| format!("{}/admin?team={}", app.auth_url, app.team));
    Json(json!({ "team_url": team_url, "admin_url": admin_url,  "login": m.login, "name": m.name, "email": m.email, "role": m.role, "assistant": app.name, "team": app.team, "images": app.model.supports_vision == Some(true) || (app.attach_dir.is_some() && crate::providers::team().is_none_or(|t| t.images())), "develop": crate::merge::develop(), "files": app.attach_dir.is_some(), "file_max": crate::files::FILE_MAX, "code": app.vm.is_some(), "server_vm": app.vm.as_ref().is_some_and(|v| v.server_on()), "server_chat": app.vm.as_ref().is_some_and(|v| v.server_chat()), "memory": app.memory.is_some(), "github": crate::github::active(&app).is_some(), "browser": app.browser.is_some(), "skills": app.memory.as_ref().and(crate::skill_catalog::mode().name()), "voice": crate::voice::on(), "issues_repo": issues_repo, "api_tokens": crate::tokens::enabled(), "trajectories": crate::trajectory::on(&app), "telegram": app.telegram.is_some(),
        // Where the messages go (the model's host), for everyone (BACKLOG 22).
        // The team's own providers: the chat's provider, kind and model (providers.rs).
        "llm": crate::providers::team().map_or_else(|| json!({ "host": app.llm_host, "own": app.llm_own }), |t| t.me()) })).into_response()
}

/// "owner/repo" as GitHub names them.
fn valid_repo(r: &str) -> bool {
    let ok = |s: &str| !s.is_empty() && s.len() <= 100 && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)) && s != "." && s != "..";
    r.split_once('/').is_some_and(|(o, n)| ok(o) && ok(n))
}

pub(crate) fn is_admin(m: &Member) -> bool {
    m.role == "admin" || m.role == "owner"
}

/// The confirmation rules (tools.rs): those in force and where they come
/// from, the fixed ones, the operator's (back to the defaults), the
/// member's tools (to add a rule), whether this member may change them.
async fn permissions(State(app): St, h: HeaderMap) -> Response {
    let m = member!(app, h);
    if let Some(mem) = &app.memory {
        if let Err(e) = mem.refresh_team().await {
            tracing::warn!("permissions: team memory: {e}");
        }
    }
    let (rules, from) = crate::tools::rules(&app);
    let tools: Vec<Value> = match crate::tools::Source(app.clone()).set(&m.login) {
        Ok(set) => {
            let lease = app.extensions.resolve(&set).await;
            let mut list: Vec<Value> = lease.tools().await.iter().map(|t| json!({ "name": t.name, "description": t.description.as_deref().unwrap_or("") })).collect();
            list.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
            list
        }
        Err(e) => {
            tracing::warn!("permissions: tools: {e:#}");
            vec![]
        }
    };
    Json(json!({
        "rules": rules,
        "from": from.as_str(),
        "always": crate::tools::ALWAYS_ASK,
        "defaults": crate::tools::base_rules(&app),
        "tools": tools,
        "editable": is_admin(&m) && app.memory.is_some(),
    }))
    .into_response()
}

#[derive(Deserialize)]
struct PermissionsReq {
    /// The team's rules (ALWAYS_ASK apart); null: back to the defaults.
    ask: Option<Vec<String>>,
}

/// An admin changes the team's rules: committed to the workspace
/// (assistant/permissions.toml, memory.rs), in force from the next call.
async fn set_permissions(State(app): St, h: HeaderMap, Json(req): Json<PermissionsReq>) -> Response {
    let m = member!(app, h);
    if !is_admin(&m) {
        return err(StatusCode::FORBIDDEN, "réservé aux admins de l'équipe");
    }
    let Some(mem) = &app.memory else { return err(StatusCode::CONFLICT, "la mémoire de l'équipe n'est pas joignable : rien n'est enregistré") };
    let ask = match req.ask {
        Some(list) => {
            if list.len() > 200 {
                return err(StatusCode::UNPROCESSABLE_ENTITY, "200 règles au plus");
            }
            if let Some(bad) = list.iter().find(|r| !crate::tools::valid_rule(r.trim())) {
                return err(StatusCode::UNPROCESSABLE_ENTITY, &format!("règle illisible : {bad}"));
            }
            let mut out: Vec<String> = Vec::new();
            for r in list.iter().map(|r| r.trim().to_string()) {
                if !crate::tools::ALWAYS_ASK.contains(&r.as_str()) && !out.contains(&r) {
                    out.push(r);
                }
            }
            Some(out)
        }
        None => None,
    };
    match mem.save_permissions(&m, ask).await {
        Ok(commit) => {
            tracing::info!(login = m.login, commit, "permissions changed");
            permissions(State(app.clone()), h).await
        }
        Err(e) => {
            tracing::warn!(login = m.login, "permissions: {e}");
            err(StatusCode::BAD_GATEWAY, &format!("non enregistré : {e}"))
        }
    }
}

/// My threads, then those shared with me (docs/BACKLOG.md 09: `shared_by`,
/// its owner, and `role`, read or write); mine that are shared say with
/// how many people (`shared`) and who follows them up.
async fn threads(State(app): St, h: HeaderMap) -> Response {
    let m = member!(app, h);
    let (ts, shared, mine) = match tokio::try_join!(app.db.threads(&m.login), app.db.shared_with(&m.login), app.db.my_shares(&m.login)) {
        Ok(x) => x,
        Err(e) => return internal(e),
    };
    let members = app.members.get();
    let name = |l: &str| members.iter().find(|x| x.login == l).map(|x| if x.name.is_empty() { x.login.clone() } else { x.name.clone() }).unwrap_or_else(|| l.to_string());
    let live = app.live.lock().unwrap();
    let running = |id: &Uuid| live.get(id).is_some_and(|l| l.running.load(Ordering::SeqCst));
    let mut list: Vec<Value> = ts
        .into_iter()
        .map(|t| {
            let (n, follow) = mine.get(&t.id).cloned().unwrap_or((0, None));
            json!({ "id": t.id, "title": t.title, "updated_at": t.updated_at, "running": running(&t.id), "status": t.status, "kind": t.kind, "parent": t.parent, "shared": n, "follow": follow })
        })
        .collect();
    list.extend(shared.into_iter().map(|a| {
        let t = a.thread;
        json!({ "id": t.id, "title": t.title, "updated_at": t.updated_at, "running": running(&t.id), "status": t.status, "kind": t.kind, "parent": t.parent,
                "shared_by": a.owner, "shared_by_name": name(&a.owner), "role": a.role.as_str(), "follow": a.follow })
    }));
    Json(json!({ "threads": list })).into_response()
}

async fn create(State(app): St, h: HeaderMap, Path(id): Path<String>) -> Response {
    let m = member!(app, h);
    let id = match uuid(&id) {
        Ok(i) => i,
        Err(r) => return r,
    };
    match app.db.create_thread(id, &m.login).await {
        Ok(Some(t)) => Json(json!({ "thread": t })).into_response(),
        Ok(None) => err(StatusCode::CONFLICT, "identifiant déjà pris"),
        Err(e) => internal(e),
    }
}

/// A thread as a member may open it.
pub(crate) struct Seen {
    pub thread: crate::store::Thread,
    pub owner: String,
    /// owner, write (shared to take part), read (shared to read), team (a
    /// team task's run an admin reads).
    pub role: &'static str,
    pub follow: Option<String>,
    /// How an invitee has it (store::Access::via: share, task, parent).
    pub via: Option<String>,
}

impl Seen {
    pub fn writes(&self) -> bool {
        matches!(self.role, "owner" | "write")
    }
}

/// The thread as `m` may read it: hers, shared with her (docs/BACKLOG.md
/// 09), or, for an admin, a team task's run as another member (read
/// only). None for anyone else, as for an unknown thread (404: its
/// existence is not told).
pub(crate) async fn readable(app: &App, m: &Member, id: Uuid) -> anyhow::Result<Option<Seen>> {
    if let Some(a) = app.db.access(id, &m.login).await? {
        return Ok(Some(Seen { thread: a.thread, owner: a.owner, role: a.role.as_str(), follow: a.follow, via: a.via }));
    }
    if is_admin(m) {
        if let Some((t, owner)) = app.db.team_task_thread(id).await? {
            return Ok(Some(Seen { thread: t, owner, role: "team", follow: None, via: None }));
        }
    }
    Ok(None)
}

/// The thread `m` may write in (hers, or shared to take part): 404 for
/// anyone who may not open it (an admin reading a team task's run too,
/// as before sharing), 403 for an invitee who may only read.
async fn writable(app: &App, m: &Member, id: Uuid) -> Result<Seen, Response> {
    match readable(app, m, id).await {
        Ok(Some(s)) if s.writes() => Ok(s),
        Ok(Some(s)) if s.role == "team" => Err(err(StatusCode::NOT_FOUND, "fil inconnu")),
        Ok(Some(_)) => Err(err(StatusCode::FORBIDDEN, "lecture seule : vous pouvez lire cette conversation, pas y écrire")),
        Ok(None) => Err(err(StatusCode::NOT_FOUND, "fil inconnu")),
        Err(e) => Err(internal(e)),
    }
}

/// A member's name as the page shows it.
pub(crate) fn name_of(app: &App, login: &str) -> String {
    app.members.get().iter().find(|x| x.login == login).map(|x| if x.name.is_empty() { x.login.clone() } else { x.name.clone() }).unwrap_or_else(|| login.to_string())
}

/// Whom the thread's open gates wait for: the member whose run asked
/// (the call runs with her rights), else its owner.
pub(crate) async fn gate_actor(app: &App, thread: Uuid, owner: &str) -> String {
    match app.db.last_actor(thread).await {
        Ok(Some(a)) => a,
        Ok(None) => owner.to_string(),
        Err(e) => {
            tracing::warn!(%thread, "gate's member: {e:#}");
            owner.to_string()
        }
    }
}

async fn thread(State(app): St, h: HeaderMap, Path(id): Path<String>) -> Response {
    let m = member!(app, h);
    let id = match uuid(&id) {
        Ok(i) => i,
        Err(r) => return r,
    };
    let seen = match readable(&app, &m, id).await {
        Ok(Some(t)) => t,
        Ok(None) => return err(StatusCode::NOT_FOUND, "fil inconnu"),
        Err(e) => return internal(e),
    };
    let t = seen.thread.clone();
    // Opened by its owner or an invitee: her notifications of it are read (notify.rs).
    if seen.role != "team" {
        crate::notify::read_thread(&app, &m.login, id).await;
    }
    let conv = match app.db.conversation(id).await {
        Ok(c) => c,
        Err(e) => return internal(e),
    };
    let live = app.live(id);
    // Who wrote each message (docs/BACKLOG.md 09).
    let authors = app.db.authors(id).await.unwrap_or_default();
    let mut messages = crate::view::messages(&conv);
    for v in messages.iter_mut() {
        if let Some(a) = v["id"].as_str().and_then(|i| authors.get(i)) {
            v["author"] = json!(a);
        }
    }
    let gates = crate::view::pending_gates(&conv);
    let gates_for = if gates.is_empty() { None } else { Some(gate_actor(&app, id, &seen.owner).await) };
    // Its sharing (docs/BACKLOG.md 09): who may open it, how; who follows it up; the names.
    let shares = if seen.role == "team" { vec![] } else { app.db.shares(id).await.unwrap_or_default() };
    let mut people: Vec<String> = vec![seen.owner.clone()];
    people.extend(shares.iter().map(|s| s.login.clone()));
    people.extend(authors.values().cloned());
    people.extend(gates_for.clone());
    people.sort();
    people.dedup();
    let names: serde_json::Map<String, Value> = people.iter().map(|l| (l.clone(), json!(name_of(&app, l)))).collect();
    let actor = if live.running.load(Ordering::SeqCst) { live.actor().or_else(|| Some(seen.owner.clone())) } else { None };
    // Where it comes from (the page's banner): a scheduled task's
    // definition and how it started, a sub-agent's parent conversation.
    let mut origin = json!(null);
    if t.kind == "scheduled" {
        if let Ok(Some(r)) = sqlx::query("select task, trigger from wgd_agent.schedule_runs where thread_id = $1").bind(id).fetch_optional(app.db.pool()).await {
            use sqlx::Row;
            let task: String = r.get("task");
            // `of`: another member's own task (its page opens when it is shared with me).
            let (scope, of, path) = crate::schedule::key_parts(&task).unwrap_or(("me", None, String::new()));
            let of = of.filter(|o| *o != m.login);
            origin = json!({ "scope": scope, "of": of, "path": path, "trigger": r.get::<String, _>("trigger") });
        }
    } else if let Some(p) = t.parent {
        let title: Option<String> = sqlx::query_scalar("select title from wgd_agent.threads where id = $1").bind(p).fetch_optional(app.db.pool()).await.ok().flatten().flatten();
        origin = json!({ "parent": p, "parent_title": title });
    }
    let other = (seen.role == "team").then(|| seen.owner.clone());
    Json(json!({
        "thread": t, "origin": origin, "readonly": !seen.writes(), "owner": other, "messages": messages, "gates": gates, "running": live.running.load(Ordering::SeqCst), "partial": live.partial(), "queued": live.queued(),
        "access": seen.role, "via": seen.via, "thread_owner": seen.owner, "follow": seen.follow, "shares": shares, "names": names, "gates_for": gates_for, "actor": actor,
    }))
    .into_response()
}

async fn delete(State(app): St, h: HeaderMap, Path(id): Path<String>) -> Response {
    let m = member!(app, h);
    let id = match uuid(&id) {
        Ok(i) => i,
        Err(r) => return r,
    };
    // Only its owner deletes it: an invitee is told no, anyone else that it does not exist.
    match readable(&app, &m, id).await {
        Ok(Some(s)) if s.role == "owner" => {}
        Ok(Some(s)) if s.role != "team" => return err(StatusCode::FORBIDDEN, "seule la personne qui a créé la conversation peut la supprimer"),
        Ok(_) => return err(StatusCode::NOT_FOUND, "fil inconnu"),
        Err(e) => return internal(e),
    }
    let live = app.live(id);
    live.cancel.lock().unwrap().cancel();
    match app.db.delete_thread(id, &m.login).await {
        Ok(true) => {
            crate::files::remove_thread(&app, &m.login, id).await;
            Json(json!({ "deleted": true })).into_response()
        }
        Ok(false) => err(StatusCode::NOT_FOUND, "fil inconnu"),
        Err(e) => internal(e),
    }
}

#[derive(Deserialize)]
struct Image {
    mime: String,
    /// Base64 (standard alphabet).
    data: String,
    /// The file's name on the user's device (none: pasted); shown in the
    /// thread's files when the image is kept for image_read.
    #[serde(default)]
    name: Option<String>,
}

#[derive(Deserialize)]
struct SendReq {
    id: String,
    #[serde(default)]
    text: String,
    #[serde(default)]
    images: Vec<Image>,
    /// Files uploaded to the thread first (files.rs).
    #[serde(default)]
    files: Vec<crate::files::FileRef>,
}

/// The images, checked (type, size, base64).
fn images(list: &[Image]) -> Result<(), Response> {
    use base64::Engine;
    if list.len() > IMAGES_MAX {
        return Err(err(StatusCode::UNPROCESSABLE_ENTITY, "4 images au plus par message"));
    }
    for i in list {
        if !IMAGE_TYPES.contains(&i.mime.as_str()) {
            return Err(err(StatusCode::UNPROCESSABLE_ENTITY, "image : png, jpeg, webp ou gif"));
        }
        match base64::engine::general_purpose::STANDARD.decode(i.data.as_bytes()) {
            Ok(b) if b.len() <= IMAGE_MAX => {}
            Ok(_) => return Err(err(StatusCode::UNPROCESSABLE_ENTITY, "image trop grande (5 Mo au plus)")),
            Err(_) => return Err(err(StatusCode::UNPROCESSABLE_ENTITY, "image : base64 illisible")),
        }
    }
    Ok(())
}

async fn send(State(app): St, h: HeaderMap, Path(id): Path<String>, Json(req): Json<SendReq>) -> Response {
    let m = member!(app, h);
    let (thread, client) = match (uuid(&id), uuid(&req.id)) {
        (Ok(t), Ok(c)) => (t, c),
        (Err(r), _) | (_, Err(r)) => return r,
    };
    let text = req.text.trim();
    if (text.is_empty() && req.images.is_empty() && req.files.is_empty()) || text.len() > 100_000 {
        return err(StatusCode::UNPROCESSABLE_ENTITY, "message vide ou trop long");
    }
    if let Err(r) = images(&req.images) {
        return r;
    }
    let seen = match writable(&app, &m, thread).await {
        Ok(s) => s,
        Err(r) => return r,
    };
    // A procedure's thread is not a conversation (procedure.rs): its steps,
    // its confirmation, its message edited on its card.
    if seen.thread.kind == crate::procedure::THREAD_KIND {
        return err(StatusCode::CONFLICT, "une procédure ne se poursuit pas par écrit : répondez à sa confirmation, ou modifiez son message");
    }
    // The same message again (a retry): nothing new.
    match app.db.has_client_message(thread, client).await {
        Ok(true) => return (StatusCode::OK, Json(json!({ "run": false, "duplicate": true }))).into_response(),
        Ok(false) => {}
        Err(e) => return internal(e),
    }
    let mut message = Message::user();
    if !text.is_empty() {
        message = message.with_text(text);
    }
    for i in &req.images {
        message = message.with_image(i.data.clone(), i.mime.clone());
    }
    // Only files: the model reads them in the note.
    if text.is_empty() && req.images.is_empty() {
        message = message.user_only();
    }
    // Notes only the model reads: where the images and files are.
    let mut notes = Vec::new();
    if !req.files.is_empty() {
        match crate::files::prepare(&app, &seen.owner, thread, &req.files).await {
            Ok((shown, note)) => {
                message.metadata.set_operation_note("wgd", "files", shown);
                notes.push(note);
            }
            Err((code, msg)) => return err(code, msg),
        }
    }
    // The images kept for image_read (below): their names for the thread's
    // files (files.rs `list`), not the ids they are saved under.
    if !req.images.is_empty() && app.model.supports_vision != Some(true) {
        let named: Vec<Value> = req.images.iter().enumerate().filter_map(|(n, i)| {
            let name: String = i.name.as_deref()?.rsplit(['/', '\\']).next()?.trim().chars().filter(|c| !c.is_control()).take(200).collect();
            (!name.is_empty()).then(|| json!({ "id": crate::files::image_id(client, n, &i.mime), "name": name }))
        }).collect();
        if !named.is_empty() {
            message.metadata.set_operation_note("wgd", "images", Value::Array(named));
        }
    }
    let message = message.with_id(client.to_string());
    // A model that does not see images reads them with mcp-site's image_read.
    if !req.images.is_empty() && app.model.supports_vision != Some(true) {
        match attach(&app, &seen.owner, thread, client, &req.images).await {
            Ok(note) => notes.push(note),
            Err(e) => tracing::warn!(thread = %thread, "images for image_read: {e:#}"),
        }
    }
    let live = app.live(thread);
    // A run going: "envoyer maintenant", the message waits for its next step.
    let queue = live.steer.lock().await;
    let cancel = if live.running.load(Ordering::SeqCst) {
        // Only into one's own run: it has its member's rights (docs/BACKLOG.md 09).
        let actor = live.actor().unwrap_or_else(|| seen.owner.clone());
        if actor != m.login {
            return err(StatusCode::CONFLICT, &format!("une réponse est en cours pour {} : attendez qu'elle finisse", name_of(&app, &actor)));
        }
        let mut queue = queue;
        if queue.iter().any(|q| q.id == message.id) {
            return (StatusCode::OK, Json(json!({ "run": false, "duplicate": true }))).into_response();
        }
        let shown = crate::view::message(&message).map(|mut v| {
            v["author"] = json!(m.login);
            v
        });
        queue.push_back(message);
        queue.extend(notes);
        drop(queue);
        if let Some(mut v) = shown {
            v["queued"] = json!(true);
            live.send("message", v);
        }
        tracing::info!(thread = %thread, login = m.login, "message for the next step");
        return (StatusCode::ACCEPTED, Json(json!({ "run": true, "queued": true }))).into_response();
    } else {
        // A confirmation waits for another participant: her action is
        // hers to refuse (its owner may still write, which refuses it).
        if seen.owner != m.login {
            if let Ok(conv) = app.db.conversation(thread).await {
                if !crate::view::pending_gates(&conv).is_empty() {
                    let actor = gate_actor(&app, thread, &seen.owner).await;
                    if actor != m.login {
                        return err(StatusCode::CONFLICT, &format!("une confirmation attend la réponse de {}", name_of(&app, &actor)));
                    }
                }
            }
        }
        let Some(c) = live.start_as(&m.login) else { return err(StatusCode::CONFLICT, "une réponse est en cours") };
        drop(queue);
        c
    };
    // Writing instead of answering a gate: its calls are refused.
    if let Err(e) = close_gates(&app, thread, &m.login, None).await {
        live.running.store(false, Ordering::SeqCst);
        return internal(e);
    }
    let title = if !text.is_empty() {
        text.to_string()
    } else if !req.images.is_empty() {
        "Image".into()
    } else {
        let f = &req.files[0];
        format!("Fichier : {}", if f.name.trim().is_empty() { crate::files::display_name(&f.id) } else { f.name.trim() })
    };
    match app.db.add_user_message(thread, client, &message, &title, Some(&m.login)).await {
        Ok(true) => {}
        Ok(false) => {
            live.running.store(false, Ordering::SeqCst);
            return (StatusCode::OK, Json(json!({ "run": false, "duplicate": true }))).into_response();
        }
        Err(e) => {
            live.running.store(false, Ordering::SeqCst);
            return internal(e);
        }
    }
    if let Some(mut v) = crate::view::message(&message) {
        v["author"] = json!(m.login);
        live.send("message", v);
    }
    if !notes.is_empty() {
        if let Err(e) = app.db.add_messages_by(thread, &notes, Some(&m.login)).await {
            live.running.store(false, Ordering::SeqCst);
            return internal(e);
        }
    }
    tracing::info!(thread = %thread, login = m.login, "run");
    tokio::spawn(run::run(app.clone(), thread, m.login, live, cancel));
    (StatusCode::ACCEPTED, Json(json!({ "run": true }))).into_response()
}

/// The images of a message, saved where mcp-site's image_read finds chat
/// attachments (AGENT_ATTACH_DIR, shared with it: users/<login>/
/// attachments/<thread>/…, the layout it knows, files.rs), and the note
/// only the model sees with their paths.
async fn attach(app: &App, login: &str, thread: Uuid, client: Uuid, list: &[Image]) -> anyhow::Result<Message> {
    use base64::Engine;
    let Some(dir) = crate::files::thread_dir(app, login, thread) else { anyhow::bail!("AGENT_ATTACH_DIR not set, or login unfit for a path") };
    tokio::fs::create_dir_all(&dir).await?;
    let mut paths = Vec::new();
    for (n, i) in list.iter().enumerate() {
        let name = crate::files::image_id(client, n, &i.mime);
        tokio::fs::write(dir.join(&name), base64::engine::general_purpose::STANDARD.decode(i.data.as_bytes())?).await?;
        paths.push(crate::files::model_path(thread, &name));
    }
    let note = format!(
        "[L'utilisateur a joint {} image(s) à ce message ; tu ne les vois pas directement. Pour savoir ce qu'elles montrent, appelle image_read avec path = {}.]",
        paths.len(),
        paths.join(", ")
    );
    Ok(Message::user().with_text(note).agent_only().with_generated_id_if_missing())
}

/// Refuses the calls of the gates still open: `by` wrote instead (or took
/// the access of the member they waited for back: `why`); their ids.
pub(crate) async fn close_gates(app: &App, thread: Uuid, by: &str, why: Option<&str>) -> anyhow::Result<Vec<String>> {
    use rmcp::model::{CallToolResult, ContentBlock};
    let conv = app.db.conversation(thread).await?;
    let open = crate::view::pending_gates(&conv);
    if open.is_empty() {
        return Ok(vec![]);
    }
    let mut m = Message::user();
    let mut ids = Vec::new();
    for g in &open {
        let id = g["id"].as_str().unwrap_or_default();
        m = m.with_tool_response(id, Ok(CallToolResult::error(vec![ContentBlock::text(why.unwrap_or("L'utilisateur n'a pas confirmé : il a écrit un nouveau message à la place."))])));
        ids.push(id.to_string());
    }
    app.db.add_messages(thread, &[m.with_generated_id_if_missing()]).await?;
    // The journal (journal.rs): asked by the member whose run it was,
    // refused by who wrote instead.
    let owner: Option<String> = sqlx::query_scalar("select owner from wgd_agent.threads where id = $1").bind(thread).fetch_optional(app.db.pool()).await?;
    if let Some(owner) = owner {
        let requester = gate_actor(app, thread, &owner).await;
        for g in &open {
            let why = Some(if why.is_some() { "Pas confirmée : l'accès à la conversation a été retiré." } else { "Pas confirmée : un nouveau message a été écrit à la place." });
            crate::journal::decide(app, thread, g["id"].as_str().unwrap_or_default(), g["name"].as_str().unwrap_or_default(), g["args"].as_object(), &requester, by, false, why).await;
        }
    }
    Ok(ids)
}

#[derive(Deserialize)]
struct GateReq {
    allow: bool,
}

/// The user's answer to a gate; the run goes on with it.
async fn gate(State(app): St, h: HeaderMap, Path((id, call)): Path<(String, String)>, Json(req): Json<GateReq>) -> Response {
    use oi_kit_agent::tool_approval::confirmation_response_message;
    use oi_kit_provider_types::permission::Permission;
    let m = member!(app, h);
    let thread = match uuid(&id) {
        Ok(t) => t,
        Err(r) => return r,
    };
    let seen = match writable(&app, &m, thread).await {
        Ok(s) => s,
        Err(r) => return r,
    };
    // A gate waits for the member whose run asked: the call runs with her
    // rights, so only she says yes (docs/BACKLOG.md 09), not even the owner.
    let actor = gate_actor(&app, thread, &seen.owner).await;
    if actor != m.login {
        return err(StatusCode::FORBIDDEN, &format!("cette confirmation attend la réponse de {}", name_of(&app, &actor)));
    }
    let live = app.live(thread);
    let Some(cancel) = live.start_as(&m.login) else { return err(StatusCode::CONFLICT, "une réponse est en cours") };
    let conv = match app.db.conversation(thread).await {
        Ok(c) => c,
        Err(e) => {
            live.running.store(false, Ordering::SeqCst);
            return internal(e);
        }
    };
    let Some(open) = crate::view::pending_gates(&conv).into_iter().find(|g| g["id"] == call.as_str()) else {
        live.running.store(false, Ordering::SeqCst);
        return err(StatusCode::NOT_FOUND, "aucune confirmation en attente pour cet appel");
    };
    let permission = if req.allow { Permission::AllowOnce } else { Permission::DenyOnce };
    if let Err(e) = app.db.add_messages(thread, &[confirmation_response_message(&call, permission)]).await {
        live.running.store(false, Ordering::SeqCst);
        return internal(e);
    }
    // The journal of sensitive actions (journal.rs): who answered, how.
    crate::journal::decide(&app, thread, &call, open["name"].as_str().unwrap_or_default(), open["args"].as_object(), &m.login, &m.login, req.allow, None).await;
    let answer = if req.allow { "allow" } else { "deny" };
    live.send("gate", json!({ "id": call, "answer": answer }));
    tracing::info!(thread = %thread, login = m.login, call, answer, "gate");
    // A procedure goes on with its own steps (procedure.rs), not the model.
    if seen.thread.kind == crate::procedure::THREAD_KIND {
        tokio::spawn(crate::procedure::drive(app.clone(), thread, live, cancel, "user"));
        return (StatusCode::ACCEPTED, Json(json!({ "run": true }))).into_response();
    }
    tokio::spawn(run::run(app.clone(), thread, m.login, live, cancel));
    (StatusCode::ACCEPTED, Json(json!({ "run": true }))).into_response()
}

/// An image of a message, by its rank among the message's images.
async fn image(State(app): St, h: HeaderMap, Path((id, mid, n)): Path<(String, String, usize)>) -> Response {
    use base64::Engine;
    use oi_kit_provider_types::conversation::message::MessageContentBlock;
    let m = member!(app, h);
    let thread = match uuid(&id) {
        Ok(t) => t,
        Err(r) => return r,
    };
    match readable(&app, &m, thread).await {
        Ok(Some(_)) => {}
        Ok(None) => return err(StatusCode::NOT_FOUND, "fil inconnu"),
        Err(e) => return internal(e),
    }
    let conv = match app.db.conversation(thread).await {
        Ok(c) => c,
        Err(e) => return internal(e),
    };
    let found = conv
        .messages()
        .iter()
        .filter(|msg| msg.id.as_deref() == Some(mid.as_str()) && msg.metadata.user_visible)
        .flat_map(|msg| msg.content.iter())
        .filter_map(|c| match c {
            MessageContentBlock::Image(i) => Some((i.mime_type.clone(), i.data.clone())),
            _ => None,
        })
        .nth(n);
    let Some((mime, data)) = found else { return err(StatusCode::NOT_FOUND, "image inconnue") };
    if !IMAGE_TYPES.contains(&mime.as_str()) {
        return err(StatusCode::NOT_FOUND, "image inconnue");
    }
    match base64::engine::general_purpose::STANDARD.decode(data.as_bytes()) {
        Ok(bytes) => (
            [
                (axum::http::header::CONTENT_TYPE, mime),
                (axum::http::header::CACHE_CONTROL, "private, max-age=86400".to_string()),
                (axum::http::header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_string()),
            ],
            bytes,
        )
            .into_response(),
        Err(_) => err(StatusCode::NOT_FOUND, "image illisible"),
    }
}

async fn cancel(State(app): St, h: HeaderMap, Path(id): Path<String>) -> Response {
    let m = member!(app, h);
    let id = match uuid(&id) {
        Ok(i) => i,
        Err(r) => return r,
    };
    let seen = match writable(&app, &m, id).await {
        Ok(s) => s,
        Err(r) => return r,
    };
    let live = app.live(id);
    // Its owner stops any run of it; a participant, her own.
    if seen.owner != m.login && live.actor().is_some_and(|a| a != m.login) {
        return err(StatusCode::FORBIDDEN, "seule la personne qui a lancé cette réponse peut l'arrêter");
    }
    let running = live.running.load(Ordering::SeqCst);
    live.cancel.lock().unwrap().cancel();
    Json(json!({ "cancelled": running })).into_response()
}

async fn events(State(app): St, h: HeaderMap, Path(id): Path<String>) -> Response {
    let m = member!(app, h);
    let id = match uuid(&id) {
        Ok(i) => i,
        Err(r) => return r,
    };
    match readable(&app, &m, id).await {
        Ok(Some(_)) => {}
        Ok(None) => return err(StatusCode::NOT_FOUND, "fil inconnu"),
        Err(e) => return internal(e),
    }
    let live = app.live(id);
    let rx = live.tx.subscribe();
    let me = m.login.clone();
    let first: Vec<run::Event> = if live.running.load(Ordering::SeqCst) {
        let mut v = vec![("run", json!({ "status": "running" }))];
        if let Some(p) = live.partial() {
            v.push(("partial", p));
        }
        v
    } else {
        vec![]
    };
    // Her access taken back (share.rs): the stream ends there.
    let live_events = BroadcastStream::new(rx)
        .filter_map(|r| async move {
            match r {
                Ok(ev) => Some(ev),
                Err(e) => {
                    tracing::warn!("listener: {e}");
                    None
                }
            }
        })
        .take_while(move |(name, data): &run::Event| futures::future::ready(!(*name == "revoked" && data["login"] == me.as_str())))
        .filter(|(name, _): &run::Event| futures::future::ready(*name != "revoked"));
    let stream = futures::stream::iter(first)
        .chain(live_events)
        .map(|(name, data): run::Event| Ok::<_, Infallible>(Event::default().event(name).data(data.to_string())));
    Sse::new(stream).keep_alive(KeepAlive::new().interval(Duration::from_secs(15)).event(Event::default().event("ping").data("{}"))).into_response()
}
