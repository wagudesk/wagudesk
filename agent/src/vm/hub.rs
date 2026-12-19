//! The users' workspace tabs: one WebSocket per user (the latest tab wins),
//! and the calls in flight on it.
//!
//! Protocol (JSON text frames):
//!   server -> tab  {"id": n, "op": "exec", "args": {...}}
//!   tab -> server  {"id": n, "ok": true, "result": ...} | {"id": n, "ok": false, "error": "..."}
//!   tab -> server  {"event": "state", "state": "booting|ready|error|off", "text": "..."}

use axum::extract::ws::{Message, WebSocket};
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};

pub const NO_TAB: &str = "The user's code workspace is not connected: they must have the assistant's page (the chat) open in a browser that supports it (recent Chrome, Edge, Firefox or Safari). Ask them to open or reload the chat page, then try again.";

type Reply = Result<Value, String>;
type Pending = Arc<Mutex<HashMap<u64, oneshot::Sender<Reply>>>>;

struct Tab {
    id: u64,
    tx: mpsc::UnboundedSender<Message>,
    pending: Pending,
    /// Last state the tab reported (its VM), with its text.
    state: Arc<Mutex<(String, String)>>,
}

#[derive(Default)]
pub struct Hub {
    tabs: Mutex<HashMap<String, Tab>>,
    next: AtomicU64,
}

impl Hub {
    /// Send one operation to the user's tab and wait for its answer.
    pub async fn call(&self, login: &str, op: &str, args: Value, timeout: Duration) -> Reply {
        let (tx, pending) = {
            let tabs = self.tabs.lock().unwrap();
            let tab = tabs.get(login).ok_or_else(|| NO_TAB.to_string())?;
            (tab.tx.clone(), tab.pending.clone())
        };
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (otx, orx) = oneshot::channel();
        pending.lock().unwrap().insert(id, otx);
        let msg = json!({ "id": id, "op": op, "args": args }).to_string();
        if tx.send(Message::Text(msg.into())).is_err() {
            pending.lock().unwrap().remove(&id);
            return Err(NO_TAB.into());
        }
        match tokio::time::timeout(timeout, orx).await {
            Ok(Ok(reply)) => reply,
            Ok(Err(_)) => Err("The workspace tab was closed or reloaded during the call: the VM is gone (nothing is kept). Call vm_use again once the chat page is open.".into()),
            Err(_) => {
                pending.lock().unwrap().remove(&id);
                Err(format!("No answer from the workspace within {} s.", timeout.as_secs()))
            }
        }
    }

    /// Whether the user has a tab, and its VM's last reported state.
    pub fn status(&self, login: &str) -> Option<(String, String)> {
        self.tabs.lock().unwrap().get(login).map(|t| t.state.lock().unwrap().clone())
    }

    /// Serve one tab until it goes away.
    pub async fn serve(self: Arc<Self>, login: String, socket: WebSocket) {
        let (mut sink, mut stream) = socket.split();
        let (tx, mut rx) = mpsc::unbounded_channel::<Message>();
        let tab_id = self.next.fetch_add(1, Ordering::Relaxed);
        let pending: Pending = Arc::default();
        let state = Arc::new(Mutex::new(("off".to_string(), String::new())));
        let old = self.tabs.lock().unwrap().insert(
            login.clone(),
            Tab { id: tab_id, tx: tx.clone(), pending: pending.clone(), state: state.clone() },
        );
        if let Some(old) = old {
            // The latest tab wins: the old one is told to stop serving.
            let _ = old.tx.send(Message::Text(json!({ "event": "replaced" }).to_string().into()));
            let _ = old.tx.send(Message::Close(None));
        }
        tracing::info!(login, tab_id, "workspace tab connected");
        let writer = tokio::spawn(async move {
            while let Some(m) = rx.recv().await {
                let close = matches!(m, Message::Close(_));
                if sink.send(m).await.is_err() || close {
                    break;
                }
            }
        });
        let keepalive = {
            let tx = tx.clone();
            tokio::spawn(async move {
                loop {
                    tokio::time::sleep(Duration::from_secs(25)).await;
                    if tx.send(Message::Ping(Vec::new().into())).is_err() {
                        break;
                    }
                }
            })
        };
        while let Some(Ok(msg)) = stream.next().await {
            let text = match msg {
                Message::Text(t) => t,
                Message::Close(_) => break,
                _ => continue,
            };
            let Ok(v) = serde_json::from_str::<Value>(&text) else { continue };
            if v["event"] == "state" {
                *state.lock().unwrap() = (
                    v["state"].as_str().unwrap_or("").to_string(),
                    v["text"].as_str().unwrap_or("").to_string(),
                );
                continue;
            }
            let Some(id) = v["id"].as_u64() else { continue };
            if let Some(waiter) = pending.lock().unwrap().remove(&id) {
                let reply = if v["ok"] == true {
                    Ok(v["result"].clone())
                } else {
                    Err(v["error"].as_str().unwrap_or("the workspace reported an error").to_string())
                };
                let _ = waiter.send(reply);
            }
        }
        keepalive.abort();
        writer.abort();
        let mut tabs = self.tabs.lock().unwrap();
        if tabs.get(&login).map(|t| t.id) == Some(tab_id) {
            tabs.remove(&login);
        }
        tracing::info!(login, tab_id, "workspace tab gone");
        // `pending` dropped here: the calls still waiting get an error.
    }
}

pub const NO_RUNNER: &str = "This call uses the server machine, and it is not available (the team has no vm-runner, module `runner`, or it is restarting): the code workspace cannot be used here now. In a task nobody watches, do it without the workspace, or say what needs it. In a conversation, the user can switch it back to their browser's machine (the Terminal drawer's selector).";

/// The server's machines (vm-runner, docs/BACKGROUND.md §6): one WebSocket
/// for the stack, its calls multiplexed by login. The same frames as a
/// tab's, with `login` in each.
#[derive(Default)]
pub struct Runner {
    conn: Mutex<Option<(u64, mpsc::UnboundedSender<Message>, Pending)>>,
    /// Per login: the last state its machine reported.
    states: Mutex<HashMap<String, (String, String)>>,
    next: AtomicU64,
    /// Per login: the pages showing its console.
    consoles: Consoles,
    /// Where the `job` events go (jobs.rs), once someone listens.
    jobs: Mutex<Option<mpsc::UnboundedSender<Value>>>,
}

impl Runner {
    pub fn connected(&self) -> bool {
        self.conn.lock().unwrap().is_some()
    }

    /// The runner's `job` events (a background command ended or was lost),
    /// from now on (jobs.rs listens).
    pub fn job_events(&self) -> mpsc::UnboundedReceiver<Value> {
        let (tx, rx) = mpsc::unbounded_channel();
        *self.jobs.lock().unwrap() = Some(tx);
        rx
    }

    /// One operation on `login`'s server machine (booted by the runner if need be).
    pub async fn call(&self, login: &str, op: &str, args: Value, timeout: Duration) -> Reply {
        let (tx, pending) = {
            let c = self.conn.lock().unwrap();
            let (_, tx, p) = c.as_ref().ok_or_else(|| NO_RUNNER.to_string())?;
            (tx.clone(), p.clone())
        };
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (otx, orx) = oneshot::channel();
        pending.lock().unwrap().insert(id, otx);
        let msg = json!({ "id": id, "login": login, "op": op, "args": args }).to_string();
        if tx.send(Message::Text(msg.into())).is_err() {
            pending.lock().unwrap().remove(&id);
            return Err(NO_RUNNER.into());
        }
        match tokio::time::timeout(timeout, orx).await {
            Ok(Ok(reply)) => reply,
            Ok(Err(_)) => Err("The server machine's runner went away during the call (restarted?): try again.".into()),
            Err(_) => {
                pending.lock().unwrap().remove(&id);
                Err(format!("No answer from the server machine within {} s.", timeout.as_secs()))
            }
        }
    }

    /// The last state of `login`'s server machine (None: never started since the runner connected).
    pub fn status(&self, login: &str) -> Option<(String, String)> {
        self.states.lock().unwrap().get(login).cloned()
    }

    /// Serve the runner until it goes away (a new connection replaces the old).
    pub async fn serve(self: Arc<Self>, socket: WebSocket) {
        let (mut sink, mut stream) = socket.split();
        let (tx, mut rx) = mpsc::unbounded_channel::<Message>();
        let conn_id = self.next.fetch_add(1, Ordering::Relaxed);
        let pending: Pending = Arc::default();
        if let Some((_, old, _)) = self.conn.lock().unwrap().replace((conn_id, tx.clone(), pending.clone())) {
            let _ = old.send(Message::Close(None));
        }
        self.states.lock().unwrap().clear();
        tracing::info!(conn_id, "vm-runner connected");
        let writer = tokio::spawn(async move {
            while let Some(m) = rx.recv().await {
                let close = matches!(m, Message::Close(_));
                if sink.send(m).await.is_err() || close {
                    break;
                }
            }
        });
        let keepalive = {
            let tx = tx.clone();
            tokio::spawn(async move {
                loop {
                    tokio::time::sleep(Duration::from_secs(25)).await;
                    if tx.send(Message::Ping(Vec::new().into())).is_err() {
                        break;
                    }
                }
            })
        };
        while let Some(Ok(msg)) = stream.next().await {
            let text = match msg {
                Message::Text(t) => t,
                Message::Close(_) => break,
                _ => continue,
            };
            let Ok(v) = serde_json::from_str::<Value>(&text) else { continue };
            if v["event"] == "state" {
                if let Some(login) = v["login"].as_str() {
                    let s = (v["state"].as_str().unwrap_or("").to_string(), v["text"].as_str().unwrap_or("").to_string());
                    self.states.lock().unwrap().insert(login.to_string(), s);
                    self.to_consoles(login, &v);
                }
                continue;
            }
            if v["event"] == "job" {
                if let Some(tx) = self.jobs.lock().unwrap().as_ref() {
                    let _ = tx.send(v);
                }
                continue;
            }
            if v["event"] == "pty_out" || v["event"] == "pty_end" {
                if let Some(login) = v["login"].as_str() {
                    self.to_consoles(login, &v);
                }
                continue;
            }
            let Some(id) = v["id"].as_u64() else { continue };
            if let Some(waiter) = pending.lock().unwrap().remove(&id) {
                let reply = if v["ok"] == true { Ok(v["result"].clone()) } else { Err(v["error"].as_str().unwrap_or("the server machine reported an error").to_string()) };
                let _ = waiter.send(reply);
            }
        }
        keepalive.abort();
        writer.abort();
        let mut c = self.conn.lock().unwrap();
        if c.as_ref().map(|(i, _, _)| *i) == Some(conn_id) {
            *c = None;
            drop(c);
            // Its shells are gone with it: the pages are told.
            let gone = json!({ "event": "pty_end", "text": "la machine serveur a redémarré" }).to_string();
            for subs in self.consoles.lock().unwrap().values() {
                for (_, tx) in subs {
                    let _ = tx.send(Message::Text(gone.clone().into()));
                }
            }
        }
        tracing::info!(conn_id, "vm-runner gone");
    }
}

/// The pages showing a member's server console (docs/BACKGROUND.md §6b).
type Consoles = Mutex<HashMap<String, Vec<(u64, mpsc::UnboundedSender<Message>)>>>;

impl Runner {
    /// One frame to the runner (a console event); false without one.
    fn send(&self, v: Value) -> bool {
        let c = self.conn.lock().unwrap();
        c.as_ref().is_some_and(|(_, tx, _)| tx.send(Message::Text(v.to_string().into())).is_ok())
    }

    /// A runner event for `login`'s console pages (pty_out, pty_end, state).
    fn to_consoles(&self, login: &str, v: &Value) {
        let mut v = v.clone();
        if let Some(o) = v.as_object_mut() {
            o.remove("login");
        }
        let text = v.to_string();
        let mut c = self.consoles.lock().unwrap();
        if let Some(subs) = c.get_mut(login) {
            subs.retain(|(_, tx)| tx.send(Message::Text(text.clone().into())).is_ok());
        }
    }

    /// Serve one page's console of `login`'s server machine until it goes:
    /// its keys and size to the runner, the screen back.
    /// Page -> agent: {"t": "in", "data": base64} | {"t": "resize", "cols", "rows"}.
    /// Agent -> page: the runner's events, without `login`.
    pub async fn console(self: Arc<Self>, login: String, socket: WebSocket, cols: u16, rows: u16) {
        let (mut sink, mut stream) = socket.split();
        let (tx, mut rx) = mpsc::unbounded_channel::<Message>();
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        self.consoles.lock().unwrap().entry(login.clone()).or_default().push((id, tx.clone()));
        if let Some((state, text)) = self.status(&login) {
            let _ = tx.send(Message::Text(json!({ "event": "state", "state": state, "text": text }).to_string().into()));
        }
        if !self.send(json!({ "event": "pty_open", "login": login, "cols": cols, "rows": rows })) {
            let _ = tx.send(Message::Text(json!({ "event": "pty_end", "text": "la machine serveur n'est pas joignable (vm-runner absent ou en redémarrage)" }).to_string().into()));
        }
        tracing::info!(login, id, "server console opened");
        let writer = tokio::spawn(async move {
            while let Some(m) = rx.recv().await {
                let close = matches!(m, Message::Close(_));
                if sink.send(m).await.is_err() || close {
                    break;
                }
            }
        });
        let keepalive = {
            let tx = tx.clone();
            tokio::spawn(async move {
                loop {
                    tokio::time::sleep(Duration::from_secs(25)).await;
                    if tx.send(Message::Ping(Vec::new().into())).is_err() {
                        break;
                    }
                }
            })
        };
        while let Some(Ok(msg)) = stream.next().await {
            let text = match msg {
                Message::Text(t) => t,
                Message::Close(_) => break,
                _ => continue,
            };
            let Ok(v) = serde_json::from_str::<Value>(&text) else { continue };
            match v["t"].as_str() {
                Some("in") => {
                    let data = v["data"].as_str().unwrap_or("");
                    if !data.is_empty() && data.len() <= 64 * 1024 {
                        self.send(json!({ "event": "pty_in", "login": login, "data": data }));
                    }
                }
                Some("resize") => {
                    let n = |k: &str, lo: u64, hi: u64| v[k].as_u64().unwrap_or(lo).clamp(lo, hi);
                    self.send(json!({ "event": "pty_resize", "login": login, "cols": n("cols", 20, 500), "rows": n("rows", 5, 200) }));
                }
                Some("open") => {
                    // Again, after the shell ended (Entrée in the page).
                    let n = |k: &str, lo: u64, hi: u64| v[k].as_u64().unwrap_or(lo).clamp(lo, hi);
                    if !self.send(json!({ "event": "pty_open", "login": login, "cols": n("cols", 20, 500), "rows": n("rows", 5, 200) })) {
                        let _ = tx.send(Message::Text(json!({ "event": "pty_end", "text": "la machine serveur n'est pas joignable" }).to_string().into()));
                    }
                }
                _ => {}
            }
        }
        keepalive.abort();
        writer.abort();
        let mut c = self.consoles.lock().unwrap();
        if let Some(subs) = c.get_mut(&login) {
            subs.retain(|(i, _)| *i != id);
            if subs.is_empty() {
                c.remove(&login);
            }
        }
        tracing::info!(login, id, "server console closed");
    }
}
