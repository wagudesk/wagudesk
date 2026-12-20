//! The users' workspace tabs: one WebSocket per open chat page (a user may
//! have several tabs), and the calls in flight on them.
//!
//! Which tab gets a call: the one whose machine runs (ready or booting),
//! else the one used last (focused, or connected). A tab that said it
//! answers pings (`hello`) is pinged first: if it does not answer within
//! `PING` (a background tab the browser put to sleep), the next one is
//! tried, and the model is told at once when none can answer. During a
//! call it is pinged every `WATCH`, beside the wait for the answer (a
//! ping never holds it back): `MISSES` missed pings in a row end the call.
//!
//! Protocol (JSON text frames):
//!   server -> tab  {"id": n, "op": "exec", "args": {...}} | {"ping": n}
//!   tab -> server  {"id": n, "ok": true, "result": ...} | {"id": n, "ok": false, "error": "..."} | {"pong": n}
//!   tab -> server  {"event": "state", "state": "booting|ready|error|off", "text": "..."}
//!   tab -> server  {"event": "hello", "ping": true} | {"event": "active"} (focused)

use axum::extract::ws::{Message, WebSocket};
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::cmp::Reverse;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};

pub const NO_TAB: &str = "The user's code workspace is not connected: they must have the assistant's page (the chat) open in a browser that supports it (recent Chrome, Edge, Firefox or Safari). Ask them to open or reload the chat page, then try again.";
pub const ASLEEP_MACHINE: &str = "The user's workspace machine runs in a tab of their chat page that does not answer now (a background tab the browser put to sleep?): nothing was done. Ask the user to bring that tab to the front (or to close it, which stops that machine), then try again. Do not retry in a loop.";
pub const ASLEEP: &str = "The user's chat page is open but does not answer now (a background tab the browser put to sleep?): nothing was done. Ask the user to bring the chat page to the front, then try again. Do not retry in a loop.";
pub const STALLED: &str = "The workspace tab stopped answering during the call (put to sleep by the browser, or closed): no result. Ask the user to bring the tab with the machine to the front, then check with vm_status (and vm_job for background work) before trying again.";

/// How long a tab has to answer a ping.
const PING: Duration = Duration::from_secs(3);
/// How often a tab is pinged during a call.
const WATCH: Duration = Duration::from_secs(5);
/// Missed pings in a row before a call is given up (STALLED).
const MISSES: u32 = 3;

type Reply = Result<Value, String>;
type Pending = Arc<Mutex<HashMap<u64, oneshot::Sender<Reply>>>>;
/// The runner's: an error as it sent it (`Runner::call_raw`).
type RunnerPending = Arc<Mutex<HashMap<u64, oneshot::Sender<Result<Value, Value>>>>>;

#[derive(Clone)]
struct Tab {
    id: u64,
    tx: mpsc::UnboundedSender<Message>,
    pending: Pending,
    /// Last state the tab reported (its VM), with its text.
    state: Arc<Mutex<(String, String)>>,
    /// When it was last focused or connected (the hub's counter: later is higher).
    active: Arc<AtomicU64>,
    /// It answers pings (pages from 2026-12-20 on; older ones never said so).
    pings: Arc<AtomicBool>,
}

impl Tab {
    /// Its machine runs (or is booting).
    fn holds(&self) -> bool {
        matches!(self.state.lock().unwrap().0.as_str(), "ready" | "booting")
    }

    /// It answers a ping within PING (a tab that does not ping: still connected).
    async fn alive(&self, next: &AtomicU64) -> bool {
        if self.tx.is_closed() {
            return false;
        }
        if !self.pings.load(Ordering::Relaxed) {
            return true;
        }
        let id = next.fetch_add(1, Ordering::Relaxed);
        let (otx, orx) = oneshot::channel();
        self.pending.lock().unwrap().insert(id, otx);
        let sent = self.tx.send(Message::Text(json!({ "ping": id }).to_string().into())).is_ok();
        let ok = sent && matches!(tokio::time::timeout(PING, orx).await, Ok(Ok(_)));
        self.pending.lock().unwrap().remove(&id);
        ok
    }
}

#[derive(Default)]
pub struct Hub {
    tabs: Mutex<HashMap<String, Vec<Tab>>>,
    next: AtomicU64,
}

impl Hub {
    /// The user's tabs in the order they get a call: those whose machine
    /// runs first, then the one used last.
    fn ordered(&self, login: &str) -> Vec<Tab> {
        let mut v = self.tabs.lock().unwrap().get(login).cloned().unwrap_or_default();
        v.sort_by_key(|t| (Reverse(t.holds()), Reverse(t.active.load(Ordering::Relaxed))));
        v
    }

    /// The tab for a call: the first in order that answers. With a machine
    /// running somewhere, only the tabs that hold one (never a hidden new
    /// machine in another tab).
    async fn pick(&self, login: &str) -> Result<Tab, String> {
        let tabs = self.ordered(login);
        if tabs.is_empty() {
            return Err(NO_TAB.into());
        }
        let holders = tabs.iter().filter(|t| t.holds()).count();
        let tried: Vec<Tab> = tabs.into_iter().take(if holders > 0 { holders } else { usize::MAX }).collect();
        let alive = futures_util::future::join_all(tried.iter().map(|t| t.alive(&self.next))).await;
        match tried.into_iter().zip(alive).find(|(_, a)| *a) {
            Some((t, _)) => Ok(t),
            None => Err(if holders > 0 { ASLEEP_MACHINE } else { ASLEEP }.into()),
        }
    }

    /// Send one operation to the user's tab and wait for its answer.
    pub async fn call(&self, login: &str, op: &str, args: Value, timeout: Duration) -> Reply {
        let tab = self.pick(login).await?;
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (otx, mut orx) = oneshot::channel();
        tab.pending.lock().unwrap().insert(id, otx);
        let msg = json!({ "id": id, "op": op, "args": args }).to_string();
        if tab.tx.send(Message::Text(msg.into())).is_err() {
            tab.pending.lock().unwrap().remove(&id);
            return Err(NO_TAB.into());
        }
        let deadline = tokio::time::sleep(timeout);
        tokio::pin!(deadline);
        // The pings, beside the wait: an answer arriving during a ping is
        // taken at once.
        let watcher = async {
            let mut watch = tokio::time::interval_at(tokio::time::Instant::now() + WATCH, WATCH);
            let mut missed = 0;
            while missed < MISSES {
                watch.tick().await;
                missed = if tab.alive(&self.next).await { 0 } else { missed + 1 };
            }
        };
        tokio::pin!(watcher);
        tokio::select! {
            r = &mut orx => match r {
                Ok(reply) => reply,
                Err(_) => Err("The workspace tab was closed or reloaded during the call: the VM is gone (nothing is kept). Call vm_use again once the chat page is open.".into()),
            },
            _ = &mut deadline => {
                tab.pending.lock().unwrap().remove(&id);
                Err(format!("No answer from the workspace within {} s.", timeout.as_secs()))
            }
            _ = &mut watcher => {
                tab.pending.lock().unwrap().remove(&id);
                Err(STALLED.into())
            }
        }
    }

    /// Whether the user has a tab: the state of the machine the next call
    /// would use (without pinging), and how many tabs are open.
    pub fn status(&self, login: &str) -> Option<(String, String, usize)> {
        let tabs = self.ordered(login);
        let (s, t) = tabs.first()?.state.lock().unwrap().clone();
        Some((s, t, tabs.len()))
    }

    /// Serve one tab until it goes away.
    pub async fn serve(self: Arc<Self>, login: String, socket: WebSocket) {
        let (mut sink, mut stream) = socket.split();
        let (tx, mut rx) = mpsc::unbounded_channel::<Message>();
        let tab_id = self.next.fetch_add(1, Ordering::Relaxed);
        let pending: Pending = Arc::default();
        let state = Arc::new(Mutex::new(("off".to_string(), String::new())));
        let active = Arc::new(AtomicU64::new(self.next.fetch_add(1, Ordering::Relaxed)));
        let pings = Arc::new(AtomicBool::new(false));
        self.tabs.lock().unwrap().entry(login.clone()).or_default().push(Tab {
            id: tab_id,
            tx: tx.clone(),
            pending: pending.clone(),
            state: state.clone(),
            active: active.clone(),
            pings: pings.clone(),
        });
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
            if v["event"] == "hello" {
                pings.store(v["ping"] == true, Ordering::Relaxed);
                continue;
            }
            if v["event"] == "active" {
                active.store(self.next.fetch_add(1, Ordering::Relaxed), Ordering::Relaxed);
                continue;
            }
            if let Some(id) = v["pong"].as_u64() {
                if let Some(waiter) = pending.lock().unwrap().remove(&id) {
                    let _ = waiter.send(Ok(Value::Null));
                }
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
        {
            let mut tabs = self.tabs.lock().unwrap();
            if let Some(v) = tabs.get_mut(&login) {
                v.retain(|t| t.id != tab_id);
                if v.is_empty() {
                    tabs.remove(&login);
                }
            }
        }
        // The calls still waiting on it get an error (a call holds a copy of the tab).
        pending.lock().unwrap().clear();
        tracing::info!(login, tab_id, "workspace tab gone");
    }
}

pub const NO_RUNNER: &str = "This call uses the server machine, and it is not available (the team has no vm-runner, module `runner`, or it is restarting): the code workspace cannot be used here now. In a task nobody watches, do it without the workspace, or say what needs it. In a conversation, the user can switch it back to their browser's machine (the Terminal drawer's selector).";

/// The server's machines (vm-runner, docs/BACKGROUND.md §6): one WebSocket
/// for the stack, its calls multiplexed by login. The same frames as a
/// tab's, with `login` in each.
#[derive(Default)]
pub struct Runner {
    conn: Mutex<Option<(u64, mpsc::UnboundedSender<Message>, RunnerPending)>>,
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
        self.call_raw(login, op, args, timeout).await.map_err(|e| e["error"].as_str().unwrap_or("the server machine reported an error").to_string())
    }

    /// The same, its error as the runner sent it: {error, code?, text?}
    /// (code "full": all its machines are taken, `text` for the page, in French).
    pub async fn call_raw(&self, login: &str, op: &str, args: Value, timeout: Duration) -> Result<Value, Value> {
        let err = |s: String| json!({ "error": s });
        let (tx, pending) = {
            let c = self.conn.lock().unwrap();
            let (_, tx, p) = c.as_ref().ok_or_else(|| err(NO_RUNNER.into()))?;
            (tx.clone(), p.clone())
        };
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (otx, orx) = oneshot::channel();
        pending.lock().unwrap().insert(id, otx);
        let msg = json!({ "id": id, "login": login, "op": op, "args": args }).to_string();
        if tx.send(Message::Text(msg.into())).is_err() {
            pending.lock().unwrap().remove(&id);
            return Err(err(NO_RUNNER.into()));
        }
        match tokio::time::timeout(timeout, orx).await {
            Ok(Ok(reply)) => reply,
            Ok(Err(_)) => Err(err("The server machine's runner went away during the call (restarted?): try again.".into())),
            Err(_) => {
                pending.lock().unwrap().remove(&id);
                Err(err(format!("No answer from the server machine within {} s.", timeout.as_secs())))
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
        let pending: RunnerPending = Arc::default();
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
                let reply = if v["ok"] == true { Ok(v["result"].clone()) } else { Err(v) };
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

#[cfg(test)]
mod tests {
    use super::*;

    /// A tab that pongs only the first `pongs` pings and answers the call
    /// `after` its first ping during the call (none: never).
    fn fake(hub: &Hub, pongs: usize, after: Option<Duration>) {
        let (tx, mut rx) = mpsc::unbounded_channel::<Message>();
        let pending: Pending = Arc::default();
        let tab = Tab { id: 1, tx, pending: pending.clone(), state: Arc::new(Mutex::new(("ready".into(), String::new()))), active: Arc::default(), pings: Arc::new(AtomicBool::new(true)) };
        hub.tabs.lock().unwrap().insert("ana".into(), vec![tab]);
        tokio::spawn(async move {
            let (mut seen, mut call) = (0, None);
            while let Some(Message::Text(t)) = rx.recv().await {
                let v: Value = serde_json::from_str(&t).unwrap();
                if let Some(id) = v["id"].as_u64() {
                    call = Some(id);
                } else if let Some(p) = v["ping"].as_u64() {
                    seen += 1;
                    if seen <= pongs {
                        if let Some(w) = pending.lock().unwrap().remove(&p) {
                            let _ = w.send(Ok(Value::Null));
                        }
                    } else if let (Some(id), Some(after)) = (call, after) {
                        let pending = pending.clone();
                        tokio::spawn(async move {
                            tokio::time::sleep(after).await;
                            if let Some(w) = pending.lock().unwrap().remove(&id) {
                                let _ = w.send(Ok(json!("done")));
                            }
                        });
                    }
                }
            }
        });
    }

    #[tokio::test(start_paused = true)]
    async fn an_answer_during_a_ping_is_not_held_back() {
        let hub = Hub::default();
        // The pick's ping answered; the answer comes 1 s into the first unanswered watch ping.
        fake(&hub, 1, Some(Duration::from_secs(1)));
        let t = tokio::time::Instant::now();
        assert_eq!(hub.call("ana", "exec", json!({}), Duration::from_secs(60)).await, Ok(json!("done")));
        assert!(t.elapsed() < WATCH + PING, "{:?}", t.elapsed());
    }

    #[tokio::test(start_paused = true)]
    async fn stalled_after_missed_pings_in_a_row() {
        let hub = Hub::default();
        fake(&hub, 1, None);
        let t = tokio::time::Instant::now();
        assert_eq!(hub.call("ana", "exec", json!({}), Duration::from_secs(600)).await, Err(STALLED.to_string()));
        assert!(t.elapsed() >= WATCH * MISSES, "{:?}", t.elapsed());
    }
}
