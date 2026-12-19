//! Tasks (docs/BACKGROUND.md §2-3): a thread with a kind and a status;
//! each run of it is a row in wgd_agent.runs (start, end, status, reason,
//! calls, usage). The run machine (run.rs) reports here; this module keeps
//! the rows, the limits (runs at once per kind, turns per task), the
//! member's event stream (/api/v1/events: `tasks`, `task`, `gate`) and the
//! recovery at start (runs cut by a restart: `interrupted`, resumed once).
//!
//! env: AGENT_MAX_TURNS (model turns in a row without the user, per task
//! unless the thread says; default 40), AGENT_MAX_RUNS_BACKGROUND (runs at
//! once for the tasks not attached to a chat, default 2; the others wait
//! `queued`), AGENT_MAX_RUNS_CHAT (default 0: no limit), AGENT_MAX_RUNS_SUB (sub-agents at once, default 5: subtasks.rs). No price cap (D4):
//! the team's credit running out ends a run (`failed`, « crédit épuisé »).

use crate::App;
use crate::run::Live;
use anyhow::Result;
use chrono::{DateTime, Utc};
use oi_kit_provider_types::conversation::{
    Conversation,
    message::{Message, MessageContentBlock, MessageErrorKind},
    token_usage::ProviderUsage,
};
use serde_json::{Value, json};
use sqlx::Row;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, broadcast};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

/// What the model reads for a call cut by a restart (not replayed: it
/// may have run, or half).
pub const INTERRUPTED_CALL: &str = "Appel interrompu par un redémarrage du serveur : il a pu aboutir en partie, ou pas du tout. Vérifie avant de le relancer.";
pub const RESUMED: &str = "*Le serveur a redémarré pendant que je travaillais : je reprends là où j'en étais.*";
pub const NOT_RESUMED: &str = "*Le serveur a redémarré pendant que je travaillais, déjà repris une fois : je m'arrête là. Écris-moi pour continuer.*";
pub const CREDIT_OUT: &str = "crédit épuisé";
pub const TURNS_OUT: &str = "nombre de tours max atteint";

/// Statuses a run (and its thread) can be in.
pub const ACTIVE: &[&str] = &["queued", "running", "waiting"];

/// A member's event: (owner, SSE name, data).
pub type Event = (String, &'static str, Value);

/// A run in progress, as the task list shows it.
#[derive(Clone, Debug, Default)]
pub struct Step {
    pub run: Uuid,
    pub title: Option<String>,
    pub kind: String,
    pub status: &'static str,
    pub trigger: String,
    pub started_at: Option<DateTime<Utc>>,
    /// The tool being called now (its request saved, no response yet).
    pub tool: Option<String>,
    pub calls: i32,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cost: f64,
    /// The models its answers came from (ids, comma-separated: models.rs).
    pub model: Option<String>,
}

/// The models a run used, as people read them (their labels).
pub fn model_labels(ids: Option<&str>) -> Value {
    match ids.filter(|s| !s.is_empty()) {
        Some(s) => json!(s.split(", ").map(|id| crate::models::get().label_of(id)).collect::<Vec<_>>().join(", ")),
        None => Value::Null,
    }
}

/// A model id added to a run's list (once).
fn add_model(list: &mut Option<String>, id: &str) {
    match list {
        _ if id.is_empty() => {}
        Some(l) if l.split(", ").any(|m| m == id) => {}
        Some(l) => *l = format!("{l}, {id}"),
        None => *list = Some(id.to_string()),
    }
}

impl Step {
    fn run_json(&self) -> Value {
        json!({
            "id": self.run, "trigger": self.trigger, "started_at": self.started_at, "tool": self.tool, "calls": self.calls,
            "usage": { "input_tokens": self.input_tokens, "output_tokens": self.output_tokens, "cost": self.cost },
            "model": model_labels(self.model.as_deref()),
        })
    }
}

pub struct Tasks {
    tx: broadcast::Sender<Event>,
    /// By thread: the run going on (queued or running).
    active: Mutex<HashMap<Uuid, Step>>,
    /// By pool ("chat", "background"): how many runs at once (absent: no limit).
    limits: HashMap<&'static str, Arc<Semaphore>>,
    pub max_turns: u32,
}

/// The pool a kind of task runs in: chat on its own, sub-agents on their
/// own (their parent may hold a place in "background" while it waits for
/// them: sharing it could block both), the rest together.
pub fn pool(kind: &str) -> &'static str {
    match kind {
        "chat" => "chat",
        "sub" => "sub",
        _ => "background",
    }
}

fn env_num(k: &str, default: u32) -> u32 {
    match std::env::var(k).ok().filter(|s| !s.trim().is_empty()) {
        Some(s) => s.trim().parse().unwrap_or_else(|_| {
            tracing::warn!("{k}: not a number, {default}");
            default
        }),
        None => default,
    }
}

impl Tasks {
    pub fn from_env() -> Self {
        let mut limits = HashMap::new();
        for (pool, var, default) in [("chat", "AGENT_MAX_RUNS_CHAT", 0), ("background", "AGENT_MAX_RUNS_BACKGROUND", 2), ("sub", "AGENT_MAX_RUNS_SUB", 5)] {
            let n = env_num(var, default);
            if n > 0 {
                limits.insert(pool, Arc::new(Semaphore::new(n as usize)));
            }
        }
        Self { tx: broadcast::channel(1024).0, active: Mutex::new(HashMap::new()), limits, max_turns: env_num("AGENT_MAX_TURNS", 40).max(1) }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.tx.subscribe()
    }

    fn send(&self, owner: &str, name: &'static str, data: Value) {
        let _ = self.tx.send((owner.to_string(), name, data));
    }

    /// An event for the member (notify.rs).
    pub fn send_to(&self, owner: &str, name: &'static str, data: Value) {
        self.send(owner, name, data);
    }

    /// A thread's status changed outside a run (a waiting sub-agent
    /// stopped by its parent: subtasks.rs).
    pub fn changed(&self, owner: &str, thread: Uuid, title: &str, kind: &str, status: &str, summary: Option<&str>) {
        self.send(owner, "task", json!({ "id": thread, "title": title, "kind": kind, "status": status, "summary": summary }));
    }

    /// The step of the run going on in `thread`, if any.
    pub fn step(&self, thread: Uuid) -> Option<Step> {
        self.active.lock().unwrap().get(&thread).cloned()
    }

    fn update(&self, thread: Uuid, f: impl FnOnce(&mut Step)) -> Option<Step> {
        let mut a = self.active.lock().unwrap();
        let s = a.get_mut(&thread)?;
        f(s);
        Some(s.clone())
    }

    fn event(&self, owner: &str, thread: Uuid, s: &Step) {
        self.send(owner, "task", json!({ "id": thread, "title": s.title, "kind": s.kind, "status": s.status, "run": s.run_json() }));
    }
}

/// A run of a thread, from `begin` to `finish`: its row, its place in the
/// pool (released when dropped).
pub struct Run {
    pub id: Uuid,
    pub thread: Uuid,
    pub owner: String,
    pub max_turns: u32,
    /// The model the thread asked for (a task's or a sub-agent's short
    /// name, models.rs); None: the team's.
    pub model: Option<String>,
    app: Arc<App>,
    _permit: Option<OwnedSemaphorePermit>,
}

/// Starts a run of `thread` (trigger: user, resume): its row, then its
/// place in the pool (`queued` until there is one). None: cancelled while
/// queued (the run is over, `cancelled`).
pub async fn begin(app: &Arc<App>, thread: Uuid, owner: &str, trigger: &str, live: &Live, cancel: &CancellationToken) -> Result<Option<Run>> {
    let t = &app.tasks;
    let row = sqlx::query("select title, kind, max_turns, model from wgd_agent.threads where id = $1").bind(thread).fetch_optional(app.db.pool()).await?;
    let (title, kind, max_turns, model): (Option<String>, String, Option<i32>, Option<String>) = match &row {
        Some(r) => (r.get("title"), r.get("kind"), r.get("max_turns"), r.get("model")),
        None => (None, "chat".into(), None, None),
    };
    let id = Uuid::new_v4();
    let sem = t.limits.get(pool(&kind)).cloned();
    let mut permit = sem.as_ref().and_then(|s| s.clone().try_acquire_owned().ok());
    let queued = sem.is_some() && permit.is_none();
    let status = if queued { "queued" } else { "running" };
    let now = Utc::now();
    sqlx::query("insert into wgd_agent.runs (id, thread_id, owner, trigger, status, started_at) values ($1, $2, $3, $4, $5, $6)")
        .bind(id)
        .bind(thread)
        .bind(owner)
        .bind(trigger)
        .bind(status)
        .bind(now)
        .execute(app.db.pool())
        .await?;
    set_thread(app, thread, status, None).await;
    // It goes on (a confirmation answered, a message): « waits for you » is settled.
    crate::notify::settle(app, &[thread], true).await;
    let step = Step { run: id, title, kind: kind.clone(), status, trigger: trigger.into(), started_at: Some(now), ..Default::default() };
    t.active.lock().unwrap().insert(thread, step.clone());
    t.event(owner, thread, &step);
    let run = |permit| Run { id, thread, owner: owner.to_string(), max_turns: max_turns.map(|n| n.max(1) as u32).unwrap_or(t.max_turns), model: model.clone(), app: app.clone(), _permit: permit };
    if queued {
        // The thread's listeners see a run (it will start by itself).
        live.send("run", json!({ "status": "running", "queued": true }));
        tracing::info!(%thread, kind, "queued");
        tokio::select! {
            p = sem.unwrap().acquire_owned() => permit = p.ok(),
            _ = cancel.cancelled() => {
                run(None).finish(Outcome { status: "cancelled", ..Default::default() }).await;
                return Ok(None);
            }
        }
        if let Err(e) = sqlx::query("update wgd_agent.runs set status = 'running', started_at = now() where id = $1").bind(id).execute(app.db.pool()).await {
            tracing::warn!(%thread, "run row: {e:#}");
        }
        set_thread(app, thread, "running", None).await;
        if let Some(s) = t.update(thread, |s| {
            s.status = "running";
            s.started_at = Some(Utc::now());
        }) {
            t.event(owner, thread, &s);
        }
    }
    Ok(Some(run(permit)))
}

pub(crate) async fn set_thread(app: &App, thread: Uuid, status: &str, summary: Option<&str>) {
    let r = match summary {
        Some(s) => sqlx::query("update wgd_agent.threads set status = $2, summary = $3 where id = $1").bind(thread).bind(status).bind(s).execute(app.db.pool()).await,
        None => sqlx::query("update wgd_agent.threads set status = $2 where id = $1").bind(thread).bind(status).execute(app.db.pool()).await,
    };
    if let Err(e) = r {
        tracing::warn!(%thread, "thread status: {e:#}");
    }
}

impl Run {
    /// Messages just saved: tool calls counted, the current tool.
    pub async fn on_messages(&self, messages: &[Message]) {
        let (mut calls, mut tool, mut answered) = (0, None, false);
        for m in messages {
            for c in &m.content {
                match c {
                    MessageContentBlock::ToolRequest(r) => {
                        calls += 1;
                        tool = Some(r.tool_call.as_ref().map(|c| c.name.to_string()).unwrap_or_else(|_| "?".into()));
                    }
                    MessageContentBlock::ToolResponse(_) => answered = true,
                    _ => {}
                }
            }
        }
        if calls == 0 && !answered {
            return;
        }
        let t = &self.app.tasks;
        if let Some(s) = t.update(self.thread, |s| {
            s.calls += calls;
            if tool.is_some() {
                s.tool = tool;
            } else if answered {
                s.tool = None;
            }
        }) {
            t.event(&self.owner, self.thread, &s);
        }
        if calls > 0 {
            if let Err(e) = sqlx::query("update wgd_agent.runs set calls = calls + $2 where id = $1").bind(self.id).bind(calls).execute(self.app.db.pool()).await {
                tracing::warn!(run = %self.id, "calls: {e:#}");
            }
        }
    }

    pub async fn on_usage(&self, u: &ProviderUsage) {
        // The team's own endpoint: whatever it reports is not wagudesk's
        // cost (its bill, its currency, or a local model): tokens only.
        let cost = if self.app.llm_own { 0.0 } else { u.cost.unwrap_or(0.0) };
        let (i, o, c) = (u.usage.input_tokens.unwrap_or(0), u.usage.output_tokens.unwrap_or(0), cost);
        let t = &self.app.tasks;
        if let Some(s) = t.update(self.thread, |s| {
            s.input_tokens += i;
            s.output_tokens += o;
            s.cost += c;
            add_model(&mut s.model, &u.model);
        }) {
            t.event(&self.owner, self.thread, &s);
        }
        if let Err(e) = sqlx::query("update wgd_agent.runs set input_tokens = input_tokens + $2, output_tokens = output_tokens + $3, cost = cost + $4,
             model = case when $5 = '' or $5 = any(string_to_array(coalesce(model, ''), ', ')) then model when model is null then $5 else model || ', ' || $5 end
             where id = $1")
            .bind(self.id)
            .bind(i)
            .bind(o)
            .bind(c)
            .bind(&u.model)
            .execute(self.app.db.pool())
            .await
        {
            tracing::warn!(run = %self.id, "usage: {e:#}");
        }
    }

    /// The run is over: its row, the thread's status and summary, the
    /// member told (`task`, and `gate` when it waits for them).
    pub async fn finish(&self, o: Outcome) {
        let app = &self.app;
        // Its sensitive actions without an answer: result unknown (journal.rs).
        crate::journal::settle(app, self.thread, o.status == "waiting").await;
        if let Err(e) = sqlx::query("update wgd_agent.runs set status = $2, reason = $3, ended_at = now() where id = $1")
            .bind(self.id)
            .bind(o.status)
            .bind(&o.reason)
            .execute(app.db.pool())
            .await
        {
            tracing::warn!(run = %self.id, "run row: {e:#}");
        }
        let summary = o.summary.clone().or_else(|| o.reason.clone());
        // Its owner told (notify.rs) before anyone can see it ended: a parent
        // reading a sub-agent's answer then settles a notification that exists.
        let (title, kind) = app.tasks.active.lock().unwrap().get(&self.thread).map(|s| (s.title.clone(), s.kind.clone())).unwrap_or_default();
        let told = if o.status == "failed" { o.reason.as_deref().or(summary.as_deref()) } else { summary.as_deref() };
        if !o.quiet {
            crate::notify::on_finish(app, &self.owner, self.thread, self.id, o.status, title.as_deref(), &kind, told).await;
        }
        set_thread(app, self.thread, o.status, summary.as_deref()).await;
        let step = app.tasks.active.lock().unwrap().remove(&self.thread).unwrap_or_default();
        let mut s = step;
        s.status = o.status;
        s.tool = None;
        app.tasks.send(&self.owner, "task", json!({ "id": self.thread, "title": s.title, "kind": s.kind, "status": o.status, "summary": summary, "reason": o.reason, "run": s.run_json() }));
        if o.status == "waiting" {
            app.tasks.send(&self.owner, "gate", json!({ "thread": self.thread, "title": s.title, "gates": o.gates }));
        }
    }
}

/// How a run ended.
#[derive(Default, Debug, Clone)]
pub struct Outcome {
    pub status: &'static str,
    pub reason: Option<String>,
    /// The error shown in the thread (failed).
    pub error: Option<String>,
    pub summary: Option<String>,
    pub gates: Vec<Value>,
    /// Nothing worth a notification (a business event's pass that found
    /// nothing: dunning.rs).
    pub quiet: bool,
}

/// What the assistant last said, in a few lines.
/// Markdown as plain text for a one-line summary: code blocks and table
/// rules dropped, emphasis, headings, list and quote marks, table pipes
/// gone, links as their text.
fn plain(md: &str) -> String {
    let mut out = Vec::new();
    let mut fence = false;
    for line in md.lines() {
        let t = line.trim();
        if t.starts_with("```") || t.starts_with("~~~") {
            fence = !fence;
            continue;
        }
        if fence || (t.starts_with('|') && t.chars().all(|c| "|-: ".contains(c))) {
            continue;
        }
        let t = t.trim_start_matches(['#', '>']).trim_start();
        let t = t.strip_prefix("- ").or_else(|| t.strip_prefix("* ")).unwrap_or(t);
        let t = t.trim_matches('|').replace(" | ", " · ");
        out.push(t);
    }
    let s = out.join(" ").replace(['*', '`'], "").replace("__", "");
    // [text](address) -> text
    let mut r = String::with_capacity(s.len());
    let mut rest = s.as_str();
    while let Some(i) = rest.find("](") {
        let Some(open) = rest[..i].rfind('[') else { break };
        let Some(close) = rest[i + 2..].find(')') else { break };
        r.push_str(&rest[..open]);
        r.push_str(&rest[open + 1..i]);
        rest = &rest[i + 2 + close + 1..];
    }
    r.push_str(rest);
    r
}

pub fn summary(c: &Conversation) -> Option<String> {
    let m = c.messages().iter().rev().find(|m| m.metadata.user_visible && m.role == rmcp::model::Role::Assistant && m.error_kind().is_none() && m.content.iter().any(|b| matches!(b, MessageContentBlock::Text(t) if !t.text.trim().is_empty())))?;
    let text: Vec<&str> = m.content.iter().filter_map(|b| if let MessageContentBlock::Text(t) = b { Some(t.text.as_str()) } else { None }).collect();
    let one: String = plain(&text.join("\n")).split_whitespace().collect::<Vec<_>>().join(" ");
    let mut s: String = one.chars().take(280).collect();
    if one.chars().count() > 280 {
        s.push('…');
    }
    Some(s)
}

/// The assistant's last answer in full (markdown as written), cut at `max`
/// characters: what a sub-agent gives back to its parent.
pub fn last_answer(c: &Conversation, max: usize) -> Option<String> {
    let m = c.messages().iter().rev().find(|m| m.metadata.user_visible && m.role == rmcp::model::Role::Assistant && m.error_kind().is_none() && m.content.iter().any(|b| matches!(b, MessageContentBlock::Text(t) if !t.text.trim().is_empty())))?;
    let text: Vec<&str> = m.content.iter().filter_map(|b| if let MessageContentBlock::Text(t) = b { Some(t.text.as_str()) } else { None }).collect();
    let text = text.join("\n");
    let text = text.trim();
    Some(if text.chars().count() > max { format!("{}… (coupé)", text.chars().take(max).collect::<String>()) } else { text.to_string() })
}

/// The outcome of a machine run that went to its end (not cancelled, no
/// internal error): failed (with why), waiting (gates), or done.
pub fn outcome(c: &Conversation) -> Outcome {
    let gates = crate::view::pending_gates(c);
    if let Some(last) = c.messages().last() {
        if let Some(kind) = last.error_kind() {
            let text = crate::view::parts(last).iter().filter_map(|p| p.get("text").and_then(Value::as_str)).collect::<Vec<_>>().join(" ");
            let reason = match kind {
                MessageErrorKind::CreditsExhausted => CREDIT_OUT.to_string(),
                MessageErrorKind::ResourceExhausted => TURNS_OUT.to_string(),
                MessageErrorKind::ContextLengthExceeded => "conversation trop longue pour le modèle".into(),
                MessageErrorKind::Authentication => "clé du modèle refusée".into(),
                MessageErrorKind::Other => "le modèle a échoué".into(),
            };
            let error = if text.trim().is_empty() || kind == MessageErrorKind::CreditsExhausted { format!("Arrêt : {reason}.") } else { text };
            return Outcome { status: "failed", reason: Some(reason), error: Some(error), ..Default::default() };
        }
    }
    if !gates.is_empty() {
        return Outcome { status: "waiting", reason: None, gates, summary: Some("Attend ta confirmation.".into()), ..Default::default() };
    }
    Outcome { status: "done", summary: summary(c), ..Default::default() }
}

/// Answers for the calls cut in flight (asked, no response, not waiting
/// for a gate): an error the model reads, not a replay.
pub fn cut_calls(c: &Conversation) -> Option<Message> {
    use oi_kit_agent::{operation::messages_since_kickoff, tool_call_state::pending_tool_requests};
    use rmcp::model::{CallToolResult, ContentBlock};
    let turn = messages_since_kickoff(c).ok()?;
    let gates: Vec<String> = crate::view::pending_gates(c).iter().filter_map(|g| g["id"].as_str().map(String::from)).collect();
    let mut m = Message::user();
    for r in pending_tool_requests(turn).filter(|r| !gates.contains(&r.id)) {
        m.add_tool_response_with_metadata(r.id.clone(), Ok(CallToolResult::error(vec![ContentBlock::text(INTERRUPTED_CALL)])), r.metadata.as_ref());
    }
    (!m.content.is_empty()).then(|| m.with_generated_id_if_missing())
}

/// A note the user sees in the thread (not the model).
fn note(text: &str) -> Message {
    Message::assistant().with_text(text).user_only().with_generated_id_if_missing()
}

/// What to do with a thread whose run a restart cut.
#[derive(Debug, PartialEq)]
pub enum Recovery {
    /// Run again from the saved conversation.
    Resume,
    /// Already resumed once and cut again: stop there.
    GiveUp,
    /// A gate waits for the member: nothing runs until they answer.
    Waiting,
    /// The answer was complete: nothing to do.
    Done,
}

/// `trigger`: the cut run's (a resume cut again is not resumed again).
pub fn recovery(c: &Conversation, trigger: &str) -> Recovery {
    use oi_kit_agent::operation::{ends_turn, messages_since_kickoff};
    if !crate::view::pending_gates(c).is_empty() {
        return Recovery::Waiting;
    }
    match messages_since_kickoff(c) {
        Ok(turn) if ends_turn(turn) => Recovery::Done,
        Err(_) => Recovery::Done,
        _ if trigger == "resume" => Recovery::GiveUp,
        _ => Recovery::Resume,
    }
}

/// At start: the runs a restart cut (queued or running) become
/// `interrupted`; their threads go on once from what was saved.
pub async fn recover(app: &Arc<App>) -> Result<()> {
    let rows = sqlx::query("update wgd_agent.runs set status = 'interrupted', reason = 'redémarrage du serveur', ended_at = now() where status in ('queued', 'running') returning thread_id, owner, trigger, started_at")
        .fetch_all(app.db.pool())
        .await?;
    // The latest cut run per thread.
    let mut cut: HashMap<Uuid, (String, String, DateTime<Utc>)> = HashMap::new();
    for r in rows {
        let (thread, owner, trigger, at): (Uuid, String, String, DateTime<Utc>) = (r.get("thread_id"), r.get("owner"), r.get("trigger"), r.get("started_at"));
        if cut.get(&thread).is_none_or(|x| x.2 < at) {
            cut.insert(thread, (owner, trigger, at));
        }
    }
    for (thread, (owner, trigger, _)) in cut {
        if let Err(e) = recover_thread(app, thread, &owner, &trigger).await {
            tracing::error!(%thread, "recovery: {e:#}");
            set_thread(app, thread, "interrupted", Some("interrompu par un redémarrage")).await;
        }
    }
    Ok(())
}

async fn recover_thread(app: &Arc<App>, thread: Uuid, owner: &str, trigger: &str) -> Result<()> {
    // A procedure (procedure.rs) goes on by its own steps, never by the model.
    if crate::procedure::on_restart(app, thread).await? {
        return Ok(());
    }
    let conv = app.db.conversation(thread).await?;
    // Resumed as the member it ran for: still one, and still allowed to
    // write in it (a shared thread's participant, docs/BACKLOG.md 09).
    let member = app.members.get().iter().any(|m| m.login == owner)
        && app.db.access(thread, owner).await?.is_some_and(|a| a.role != crate::store::Role::Read);
    // A business event's pass (dunning.rs) is never resumed by the model:
    // its drafts half made are told, the next pass starts afresh.
    let event = crate::dunning::on_restart(app, thread).await?;
    let what = match recovery(&conv, trigger) {
        Recovery::Resume if !member || event => Recovery::GiveUp,
        r => r,
    };
    tracing::info!(%thread, owner, ?what, "run cut by a restart");
    let mut add = Vec::new();
    match what {
        Recovery::Resume => add.push(note(RESUMED)),
        Recovery::GiveUp => add.push(note(NOT_RESUMED)),
        _ => {}
    }
    add.extend(cut_calls(&conv));
    if !add.is_empty() {
        app.db.add_messages(thread, &add).await?;
    }
    match what {
        Recovery::Resume => {
            let live = app.live(thread);
            if let Some(cancel) = live.start() {
                tokio::spawn(crate::run::run_task(app.clone(), thread, owner.to_string(), live, cancel, "resume"));
            }
        }
        Recovery::GiveUp => set_thread(app, thread, "interrupted", Some("interrompu par un redémarrage")).await,
        Recovery::Waiting => set_thread(app, thread, "waiting", Some("Attend ta confirmation.")).await,
        Recovery::Done => {
            let s = summary(&conv);
            set_thread(app, thread, "done", s.as_deref()).await;
        }
    }
    Ok(())
}

/// The member's tasks: those going on or waiting first, then the recent
/// ones; each with its last run (and its current step when it runs).
pub async fn list(app: &App, owner: &str) -> Result<Vec<Value>> {
    let rows = sqlx::query(
        "select t.id, t.title, t.kind, t.status, t.summary, t.updated_at, r.id as run_id, r.trigger, r.status as run_status, r.reason, r.started_at, r.ended_at, r.calls, r.input_tokens, r.output_tokens, r.cost, r.model
         from wgd_agent.threads t
         left join lateral (select * from wgd_agent.runs where thread_id = t.id order by started_at desc limit 1) r on true
         where t.status is not null
           -- Hers: those whose last run was hers (its gates wait for her),
           -- in her threads or one shared with her (docs/BACKLOG.md 09).
           and coalesce(r.owner, t.owner) = $1
           and (t.owner = $1 or exists (select 1 from wgd_agent.shared_access s where s.thread_id = t.id and s.login = $1))
         order by (t.status = any($2)) desc, t.updated_at desc limit 60",
    )
    .bind(owner)
    .bind(ACTIVE)
    .fetch_all(app.db.pool())
    .await?;
    let mut out = Vec::new();
    for r in rows {
        let id: Uuid = r.get("id");
        let status: String = r.get("status");
        let run_id: Option<Uuid> = r.get("run_id");
        let mut run = run_id.map(|rid| {
            json!({
                "id": rid, "trigger": r.get::<String, _>("trigger"), "status": r.get::<String, _>("run_status"), "reason": r.get::<Option<String>, _>("reason"),
                "started_at": r.get::<DateTime<Utc>, _>("started_at"), "ended_at": r.get::<Option<DateTime<Utc>>, _>("ended_at"), "calls": r.get::<i32, _>("calls"), "tool": Value::Null,
                "usage": { "input_tokens": r.get::<i64, _>("input_tokens"), "output_tokens": r.get::<i64, _>("output_tokens"), "cost": r.get::<f64, _>("cost") },
                "model": model_labels(r.get::<Option<String>, _>("model").as_deref()),
            })
        });
        // Going on: the live step (current tool, counts so far).
        let mut status_now = status.clone();
        if let Some(s) = app.tasks.step(id) {
            status_now = s.status.to_string();
            run = Some(s.run_json());
        }
        let gates = if status_now == "waiting" { crate::view::pending_gates(&app.db.conversation(id).await?) } else { vec![] };
        out.push(json!({
            "id": id, "title": r.get::<Option<String>, _>("title"), "kind": r.get::<String, _>("kind"), "status": status_now,
            "summary": r.get::<Option<String>, _>("summary"), "updated_at": r.get::<DateTime<Utc>, _>("updated_at"), "run": run, "gates": gates,
        }));
    }
    Ok(out)
}

/// GET /api/v1/tasks (the list) and /api/v1/events (the member's events:
/// `tasks` first, the list as it is, then `task` and `gate` as they come,
/// across all their threads). Merged into api.rs's router.
pub fn router(app: Arc<App>) -> axum::Router {
    use axum::routing::get;
    axum::Router::new().route("/api/v1/tasks", get(tasks_list)).route("/api/v1/events", get(events)).with_state(app)
}

async fn tasks_list(axum::extract::State(app): axum::extract::State<Arc<App>>, h: axum::http::HeaderMap) -> axum::response::Response {
    use axum::response::IntoResponse;
    let m = match crate::api::who(&app, &h) {
        Ok(m) => m,
        Err(r) => return r,
    };
    match list(&app, &m.login).await {
        Ok(l) => axum::Json(json!({ "tasks": l })).into_response(),
        Err(e) => {
            tracing::error!("tasks: {e:#}");
            (axum::http::StatusCode::INTERNAL_SERVER_ERROR, axum::Json(json!({ "error": "erreur interne" }))).into_response()
        }
    }
}

async fn events(axum::extract::State(app): axum::extract::State<Arc<App>>, h: axum::http::HeaderMap) -> axum::response::Response {
    use axum::response::{IntoResponse, sse::{Event as Sse, KeepAlive}};
    use futures::StreamExt;
    let m = match crate::api::who(&app, &h) {
        Ok(m) => m,
        Err(r) => return r,
    };
    // Subscribed before the list is read: nothing falls in between.
    let rx = app.tasks.subscribe();
    let first = match list(&app, &m.login).await {
        Ok(l) => json!({ "tasks": l }),
        Err(e) => {
            tracing::error!("tasks: {e:#}");
            json!({ "tasks": [] })
        }
    };
    let login = m.login.clone();
    let live = tokio_stream::wrappers::BroadcastStream::new(rx).filter_map(move |r| {
        let login = login.clone();
        async move {
            match r {
                Ok((owner, name, data)) if owner == login => Some((name, data)),
                Ok(_) => None,
                Err(e) => {
                    // Too slow: some events lost; a fresh list says where things are.
                    tracing::warn!("member listener: {e}");
                    Some(("resync", json!({})))
                }
            }
        }
    });
    let stream = futures::stream::iter([("tasks", first)])
        .chain(live)
        .map(|(name, data): (&'static str, Value)| Ok::<_, std::convert::Infallible>(Sse::default().event(name).data(data.to_string())));
    axum::response::sse::Sse::new(stream).keep_alive(KeepAlive::new().interval(std::time::Duration::from_secs(15)).event(Sse::default().event("ping").data("{}"))).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summary_is_plain_text() {
        let md = "Voilà :\n\n1. J'ai **relu** la page.\n\n```bash\nhugo\n```\n\n| Page | État |\n|---|---|\n| Accueil | à jour |\n\nVoir [la doc](https://x.ch).";
        assert_eq!(plain(md).split_whitespace().collect::<Vec<_>>().join(" "), "Voilà : 1. J'ai relu la page. Page · État Accueil · à jour Voir la doc.");
    }
    use rmcp::model::{CallToolRequestParams, CallToolResult, ContentBlock};

    fn conv(ms: Vec<Message>) -> Conversation {
        let mut c = Conversation::empty();
        for m in ms {
            c.push(m.with_generated_id_if_missing());
        }
        c
    }

    fn call(id: &str, name: &str) -> Message {
        let p = CallToolRequestParams::new(name.to_string());
        Message::assistant().with_tool_request(id, Ok(p))
    }

    fn answer(id: &str) -> Message {
        Message::user().with_tool_response(id, Ok(CallToolResult::success(vec![ContentBlock::text("ok")])))
    }

    #[test]
    fn cut_call_gets_an_error_not_a_replay() {
        let c = conv(vec![Message::user().with_text("fais"), call("a", "site__echo"), answer("a"), call("b", "site__publish")]);
        let m = cut_calls(&c).expect("one cut call");
        let parts = crate::view::parts(&m);
        assert_eq!(parts.len(), 1);
        assert_eq!(parts[0]["id"], "b");
        assert_eq!(parts[0]["ok"], false);
        assert!(parts[0]["text"].as_str().unwrap().contains("interrompu"));
        assert_eq!(recovery(&c, "user"), Recovery::Resume);
        assert_eq!(recovery(&c, "resume"), Recovery::GiveUp, "a resume cut again is not resumed again");
    }

    #[test]
    fn nothing_cut_after_a_full_answer() {
        let c = conv(vec![Message::user().with_text("salut"), Message::assistant().with_text("Bonjour.")]);
        assert!(cut_calls(&c).is_none());
        assert_eq!(recovery(&c, "user"), Recovery::Done);
        assert_eq!(summary(&c).as_deref(), Some("Bonjour."));
        // Cut before the model answered: resumed.
        let c = conv(vec![Message::user().with_text("salut")]);
        assert_eq!(recovery(&c, "user"), Recovery::Resume);
    }

    #[test]
    fn outcomes() {
        let c = conv(vec![Message::user().with_text("salut"), Message::assistant().with_text("  Une   réponse\nsur deux lignes. ")]);
        let o = outcome(&c);
        assert_eq!((o.status, o.summary.as_deref()), ("done", Some("Une réponse sur deux lignes.")));
        let c = conv(vec![Message::user().with_text("salut"), Message::assistant().with_error(MessageErrorKind::CreditsExhausted, "no credits")]);
        let o = outcome(&c);
        assert_eq!((o.status, o.reason.as_deref()), ("failed", Some(CREDIT_OUT)));
        let c = conv(vec![Message::user().with_text("x"), Message::assistant().with_error(MessageErrorKind::ResourceExhausted, "max")]);
        assert_eq!(outcome(&c).reason.as_deref(), Some(TURNS_OUT));
        let long = "mot ".repeat(200);
        let c = conv(vec![Message::user().with_text("x"), Message::assistant().with_text(&long)]);
        assert!(summary(&c).unwrap().chars().count() <= 281);
    }

    #[test]
    fn pools() {
        assert_eq!(pool("chat"), "chat");
        assert_eq!(pool("background"), "background");
        assert_eq!(pool("scheduled"), "background");
        assert_eq!(pool("sub"), "sub");
    }

    #[tokio::test]
    async fn background_limit_queues() {
        let t = Tasks { tx: broadcast::channel(4).0, active: Mutex::new(HashMap::new()), limits: [("background", Arc::new(Semaphore::new(2)))].into_iter().collect(), max_turns: 40 };
        assert!(t.limits.get(pool("chat")).is_none(), "chat: no limit");
        let s = t.limits.get(pool("background")).unwrap().clone();
        let a = s.clone().try_acquire_owned().unwrap();
        let _b = s.clone().try_acquire_owned().unwrap();
        assert!(s.clone().try_acquire_owned().is_err(), "a third waits");
        drop(a);
        assert!(s.try_acquire_owned().is_ok(), "then runs");
    }
}
