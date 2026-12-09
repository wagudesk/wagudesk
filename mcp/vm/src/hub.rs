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
