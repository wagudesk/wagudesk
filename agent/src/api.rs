//! The HTTP API (docs/AGENT.md §4). Every /api/v1 route needs the gateway:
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

pub fn router(app: Arc<App>) -> Router {
    Router::new()
        .route("/health", get(|| async { "ok" }))
        .route("/api/v1/me", get(me))
        .route("/api/v1/threads", get(threads))
        .route("/api/v1/threads/{id}", put(create).get(thread).delete(delete))
        .route("/api/v1/threads/{id}/messages", post(send))
        .route("/api/v1/threads/{id}/cancel", post(cancel))
        .route("/api/v1/threads/{id}/events", get(events))
        .with_state(app)
}

fn err(code: StatusCode, msg: &str) -> Response {
    (code, Json(json!({ "error": msg }))).into_response()
}

fn internal(e: anyhow::Error) -> Response {
    tracing::error!("{e:#}");
    err(StatusCode::INTERNAL_SERVER_ERROR, "erreur interne")
}

/// The member speaking, as the gateway says.
fn who(app: &App, h: &HeaderMap) -> Result<Member, Response> {
    let key = h.get("x-wgd-gateway-key").and_then(|v| v.to_str().ok()).unwrap_or("");
    let want = app.gateway_key.as_bytes();
    let same = key.len() == want.len() && key.bytes().zip(want.iter()).fold(0u8, |a, (x, y)| a | (x ^ y)) == 0;
    if !same {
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
    Json(json!({ "login": m.login, "name": m.name, "email": m.email, "role": m.role, "assistant": app.name })).into_response()
}

async fn threads(State(app): St, h: HeaderMap) -> Response {
    let m = member!(app, h);
    match app.db.threads(&m.login).await {
        Ok(ts) => {
            let live = app.live.lock().unwrap();
            let list: Vec<Value> = ts
                .into_iter()
                .map(|t| {
                    let running = live.get(&t.id).is_some_and(|l| l.running.load(Ordering::SeqCst));
                    json!({ "id": t.id, "title": t.title, "updated_at": t.updated_at, "running": running })
                })
                .collect();
            Json(json!({ "threads": list })).into_response()
        }
        Err(e) => internal(e),
    }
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

async fn thread(State(app): St, h: HeaderMap, Path(id): Path<String>) -> Response {
    let m = member!(app, h);
    let id = match uuid(&id) {
        Ok(i) => i,
        Err(r) => return r,
    };
    let t = match app.db.thread(id, &m.login).await {
        Ok(Some(t)) => t,
        Ok(None) => return err(StatusCode::NOT_FOUND, "fil inconnu"),
        Err(e) => return internal(e),
    };
    let conv = match app.db.conversation(id).await {
        Ok(c) => c,
        Err(e) => return internal(e),
    };
    let live = app.live(id);
    let messages: Vec<Value> = conv.messages().iter().filter_map(crate::view::message).collect();
    Json(json!({ "thread": t, "messages": messages, "running": live.running.load(Ordering::SeqCst), "partial": live.partial() })).into_response()
}

async fn delete(State(app): St, h: HeaderMap, Path(id): Path<String>) -> Response {
    let m = member!(app, h);
    let id = match uuid(&id) {
        Ok(i) => i,
        Err(r) => return r,
    };
    let live = app.live(id);
    live.cancel.lock().unwrap().cancel();
    match app.db.delete_thread(id, &m.login).await {
        Ok(true) => Json(json!({ "deleted": true })).into_response(),
        Ok(false) => err(StatusCode::NOT_FOUND, "fil inconnu"),
        Err(e) => internal(e),
    }
}

#[derive(Deserialize)]
struct SendReq {
    id: String,
    text: String,
}

async fn send(State(app): St, h: HeaderMap, Path(id): Path<String>, Json(req): Json<SendReq>) -> Response {
    let m = member!(app, h);
    let (thread, client) = match (uuid(&id), uuid(&req.id)) {
        (Ok(t), Ok(c)) => (t, c),
        (Err(r), _) | (_, Err(r)) => return r,
    };
    let text = req.text.trim();
    if text.is_empty() || text.len() > 100_000 {
        return err(StatusCode::UNPROCESSABLE_ENTITY, "message vide ou trop long");
    }
    match app.db.thread(thread, &m.login).await {
        Ok(Some(_)) => {}
        Ok(None) => return err(StatusCode::NOT_FOUND, "fil inconnu"),
        Err(e) => return internal(e),
    }
    // The same message again (a retry): nothing new.
    match app.db.has_client_message(thread, client).await {
        Ok(true) => return (StatusCode::OK, Json(json!({ "run": false, "duplicate": true }))).into_response(),
        Ok(false) => {}
        Err(e) => return internal(e),
    }
    let live = app.live(thread);
    let Some(cancel) = live.start() else { return err(StatusCode::CONFLICT, "une réponse est en cours") };
    let message = Message::user().with_text(text).with_id(client.to_string());
    match app.db.add_user_message(thread, client, &message, text).await {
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
    if let Some(v) = crate::view::message(&message) {
        live.send("message", v);
    }
    tracing::info!(thread = %thread, login = m.login, "run");
    tokio::spawn(run::run(app.clone(), thread, m.login, live, cancel));
    (StatusCode::ACCEPTED, Json(json!({ "run": true }))).into_response()
}

async fn cancel(State(app): St, h: HeaderMap, Path(id): Path<String>) -> Response {
    let m = member!(app, h);
    let id = match uuid(&id) {
        Ok(i) => i,
        Err(r) => return r,
    };
    match app.db.thread(id, &m.login).await {
        Ok(Some(_)) => {}
        Ok(None) => return err(StatusCode::NOT_FOUND, "fil inconnu"),
        Err(e) => return internal(e),
    }
    let live = app.live(id);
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
    match app.db.thread(id, &m.login).await {
        Ok(Some(_)) => {}
        Ok(None) => return err(StatusCode::NOT_FOUND, "fil inconnu"),
        Err(e) => return internal(e),
    }
    let live = app.live(id);
    let rx = live.tx.subscribe();
    let first: Vec<run::Event> = if live.running.load(Ordering::SeqCst) {
        let mut v = vec![("run", json!({ "status": "running" }))];
        if let Some(p) = live.partial() {
            v.push(("partial", p));
        }
        v
    } else {
        vec![]
    };
    let live_events = BroadcastStream::new(rx).filter_map(|r| async move {
        match r {
            Ok(ev) => Some(ev),
            Err(e) => {
                tracing::warn!("listener: {e}");
                None
            }
        }
    });
    let stream = futures::stream::iter(first)
        .chain(live_events)
        .map(|(name, data): run::Event| Ok::<_, Infallible>(Event::default().event(name).data(data.to_string())));
    Sse::new(stream).keep_alive(KeepAlive::new().interval(Duration::from_secs(15)).event(Event::default().event("ping").data("{}"))).into_response()
}
