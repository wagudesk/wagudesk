//! One run of a thread: an oi-kit state machine (inference, then tools
//! from lot 2) over the thread's saved conversation. Chunks stream to the
//! thread's listeners as they come (`delta`); finished messages are saved
//! and sent whole (`message`); `run` says when it starts and ends.
//!
//! "Envoyer maintenant": a message sent while the run goes is queued
//! (`Live::steer`) and oi-kit's SteerOperation puts it in the conversation
//! at the next step boundary (after a tool result, or after an answer that
//! would end the run): nothing in flight is cut, no tool call is left
//! without its result. One sent too late for the last step starts another
//! round of the same run (open gates closed first, as when writing).

use crate::App;
use anyhow::{Result, bail};
use async_trait::async_trait;
use oi_kit_agent::{
    events::AgentEvent,
    inference::{InferenceEffect, InferenceRequestPreparer, InferenceRunner, PreparedInferenceRequest},
    machine::{EffectHandler, MachineSession, SessionLoader, StateMachine, Step},
    operation::{Emitter, InferenceInput, MachineEffect},
    max_turns::MaxTurnsOperation,
    mcp::ExtensionOperation,
    steer::{SteerOperation, SteerQueue},
    tool_approval::ToolApprovalOperation,
    unhandled_tool_calls::UnhandledToolCallsOperation,
};
use oi_kit_provider_types::conversation::{Conversation, message::Message, token_usage::ProviderUsage};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::broadcast;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

/// What a thread's listeners receive: (SSE event name, data).
pub type Event = (&'static str, Value);

/// A thread's live state: its listeners, the message being written, the run.
pub struct Live {
    pub tx: broadcast::Sender<Event>,
    pub partial: Mutex<Conversation>,
    pub cancel: Mutex<CancellationToken>,
    pub running: AtomicBool,
    /// Messages sent while the run goes, for its next step. Its lock also
    /// guards `running` against a message arriving as the run ends.
    pub steer: SteerQueue,
    /// Whose run it is (docs/BACKLOG.md 09): the member whose rights it
    /// has, the only one who may add to it or stop it besides the owner.
    /// None: not said yet (the thread's owner).
    pub actor: Mutex<Option<String>>,
}

impl Live {
    pub fn new() -> Self {
        Self { tx: broadcast::channel(1024).0, partial: Mutex::new(Conversation::empty()), cancel: Mutex::new(CancellationToken::new()), running: AtomicBool::new(false), steer: Default::default(), actor: Mutex::new(None) }
    }

    /// Claims the thread for a run of `login`'s (None: one is running).
    pub fn start_as(&self, login: &str) -> Option<CancellationToken> {
        let c = self.start()?;
        *self.actor.lock().unwrap() = Some(login.to_string());
        Some(c)
    }

    /// Whose run is going (or went last).
    pub fn actor(&self) -> Option<String> {
        self.actor.lock().unwrap().clone()
    }

    pub fn send(&self, name: &'static str, data: Value) {
        let _ = self.tx.send((name, data));
    }

    /// The message being written, as the API shows it.
    pub fn partial(&self) -> Option<Value> {
        self.partial.lock().unwrap().messages().last().and_then(crate::view::message)
    }

    /// Claims the thread for a new run (false: one is running).
    pub fn start(&self) -> Option<CancellationToken> {
        if self.running.swap(true, Ordering::SeqCst) {
            return None;
        }
        let c = CancellationToken::new();
        *self.cancel.lock().unwrap() = c.clone();
        *self.actor.lock().unwrap() = None;
        Some(c)
    }

    /// The messages waiting for the next step, as the API shows them.
    pub fn queued(&self) -> Vec<Value> {
        let Ok(q) = self.steer.try_lock() else { return vec![] };
        q.iter()
            .filter_map(crate::view::message)
            .map(|mut v| {
                v["queued"] = json!(true);
                v
            })
            .collect()
    }
}

#[derive(Clone)]
pub struct Session {
    id: String,
    /// The member running it (their tools, their bearer).
    pub owner: String,
    /// What its tools may be (a sub-agent's are fewer: subtasks.rs).
    pub scope: crate::tools::Scope,
    conversation: Conversation,
}

impl MachineSession for Session {
    fn id(&self) -> &str {
        &self.id
    }
    fn conversation(&self) -> Option<&Conversation> {
        Some(&self.conversation)
    }
}

pub enum Effect {
    Message(Message),
    Usage(ProviderUsage),
}
impl From<Message> for Effect {
    fn from(m: Message) -> Self {
        Self::Message(m)
    }
}
impl InferenceEffect for Effect {
    fn record_usage(usage: ProviderUsage) -> Self {
        Self::Usage(usage)
    }
}
impl MachineEffect for Effect {
    fn ensure_message_ids(&mut self) {
        if let Self::Message(m) = self {
            *m = m.clone().with_generated_id_if_missing();
        }
    }
}

/// The thread's runtime for oi-kit: loads the saved conversation, saves
/// the effects (chunks merged into whole messages first).
struct Runtime {
    app: Arc<App>,
    thread: Uuid,
    owner: String,
    live: Arc<Live>,
    /// Its row and step (tasks.rs).
    task: Arc<crate::tasks::Run>,
}

#[async_trait]
impl SessionLoader<Session> for Runtime {
    async fn load(&self, id: &str) -> Result<Session> {
        if id != self.thread.to_string() {
            bail!("unknown session {id}");
        }
        let scope = crate::subtasks::scope(&self.app, self.thread).await?;
        Ok(Session { id: id.to_string(), owner: self.owner.clone(), scope, conversation: self.app.db.conversation(self.thread).await? })
    }
}

#[async_trait]
impl EffectHandler<Session, Effect> for Runtime {
    async fn apply_effects(&self, _: &Session, effects: &mut [Effect], _: &Emitter) -> Result<()> {
        let mut merged = Conversation::empty();
        for e in effects.iter() {
            match e {
                Effect::Message(m) => merged.push(m.clone()),
                Effect::Usage(u) => {
                    if let Err(e) = self.app.db.add_usage(self.thread, &self.owner, u).await {
                        tracing::warn!(thread = %self.thread, "usage: {e:#}");
                    }
                    self.task.on_usage(u).await;
                }
            }
        }
        let messages = merged.messages();
        // Whose they are: the member the run is for (a shared thread's
        // participant, docs/BACKLOG.md 09), her messages sent meanwhile too.
        self.app.db.add_messages_by(self.thread, messages, Some(&self.owner)).await?;
        *self.live.partial.lock().unwrap() = Conversation::empty();
        self.task.on_messages(messages).await;
        for m in messages {
            if let Some(mut v) = crate::view::message(m) {
                v["author"] = json!(self.owner);
                self.live.send("message", v);
            }
        }
        Ok(())
    }
}

/// The persona with the memory in it (memory.rs: the team's, the member's,
/// the skills), then what the operations add (tools' instructions…).
struct Prompt(Arc<App>);

#[async_trait]
impl InferenceRequestPreparer<Session> for Prompt {
    async fn prepare(&self, session: &Session, _: &Conversation, input: InferenceInput) -> Result<PreparedInferenceRequest> {
        let persona = self.0.persona.get();
        let template = if persona.trim().is_empty() { "Tu es {{NOM}}, l'assistant de l'équipe. Réponds en français, simplement.\n\n{{MEMOIRE}}".to_string() } else { persona.to_string() };
        let member = self.0.members.get().iter().find(|m| m.login == session.owner).cloned();
        let base = match (&self.0.memory, member) {
            (Some(mem), Some(m)) => mem.render(&template, &self.0.name, &m).await,
            _ => crate::memory::render_plain(&template, &self.0.name),
        };
        Ok(PreparedInferenceRequest {
            system_prompt: std::iter::once(base).chain(input.prompt_parts.into_iter().map(|(_, t)| t)).collect::<Vec<_>>().join("\n\n"),
            tools: input.tools,
            additional_messages: vec![],
        })
    }
}

/// A note in the thread the user sees, not the model (saved, then sent).
async fn notice(app: &App, thread: Uuid, owner: &str, live: &Live, text: String) {
    let m = Message::assistant().with_text(text).user_only().with_generated_id_if_missing();
    if let Err(e) = app.db.add_messages_by(thread, std::slice::from_ref(&m), Some(owner)).await {
        tracing::warn!(%thread, "note: {e:#}");
        return;
    }
    if let Some(mut v) = crate::view::message(&m) {
        v["author"] = json!(owner);
        live.send("message", v);
    }
}

/// The run's model (its thread's choice, else the team's) and its
/// provider: the team's, with the team's fallback when there is one
/// (models.rs, docs/BACKLOG.md 14).
fn model_of(app: &Arc<App>, thread: Uuid, owner: &str, live: &Arc<Live>, task: &crate::tasks::Run) -> (Arc<dyn oi_kit_provider_types::base::Provider>, oi_kit_provider_types::model::ModelConfig) {
    let models = crate::models::get();
    let (inner, config, primary) = match task.model.as_deref().and_then(|n| models.find(n)) {
        Some(c) => (provider_of(app, c), c.config(), format!("Le modèle {}", c.label())),
        None => (app.provider.clone(), app.model.clone(), "Le modèle de l'équipe".to_string()),
    };
    let Some(fallback) = models.fallback().cloned() else { return (inner, config) };
    let fallback_provider = Some(provider_of(app, &fallback));
    let (app2, owner, live) = (app.clone(), owner.to_string(), live.clone());
    let say: crate::models::Notice = Arc::new(move |text| {
        let (app, owner, live) = (app2.clone(), owner.clone(), live.clone());
        Box::pin(async move { notice(&app, thread, &owner, &live, text).await })
    });
    (Arc::new(crate::models::Routed { inner, primary, fallback: Some(fallback), fallback_provider, notice: say }), config)
}

/// A choice's provider: the team's own one it names (providers.rs), else
/// the team's endpoint (the chat's).
fn provider_of(app: &Arc<App>, c: &crate::models::Choice) -> Arc<dyn oi_kit_provider_types::base::Provider> {
    match (c.provider.as_deref(), crate::providers::team()) {
        (Some(p), Some(t)) => t.client(p, &c.model).unwrap_or_else(|e| {
            tracing::error!(provider = p, "{e:#} (the team's chat provider instead)");
            app.provider.clone()
        }),
        _ => app.provider.clone(),
    }
}

/// `max_turns`: model turns in a row without the user (tool rounds), the
/// task's (tasks.rs). `provider`, `model`: the run's (model_of).
fn machine(app: &Arc<App>, steer: SteerQueue, cancel: CancellationToken, max_turns: u32, provider: Arc<dyn oi_kit_provider_types::base::Provider>, model: oi_kit_provider_types::model::ModelConfig) -> StateMachine<'static, Session, Effect> {
    StateMachine::new(
        vec![
            // The gate first (it holds back the calls waiting for a yes), then
            // the MCP calls; the provider's turn last.
            Step::Operation(Arc::new(ToolApprovalOperation::new(Arc::new(crate::tools::Gate(app.clone()))).with_declined_message("L'utilisateur a refusé cette action."))),
            Step::Operation(Arc::new(ExtensionOperation::new(Arc::new(crate::tools::Source(app.clone()))))),
            Step::Operation(Arc::new(UnhandledToolCallsOperation::new())),
            Step::Operation(Arc::new(MaxTurnsOperation::new(max_turns))),
            // What the user sent meanwhile, just before the model's next turn.
            Step::Operation(Arc::new(SteerOperation::new(steer))),
            Step::Inference(Arc::new(InferenceRunner::<Session, Effect>::new(provider, model).with_request_preparer(Arc::new(Prompt(app.clone()))))),
        ],
        cancel,
    )
}

/// Runs the thread until the assistant is done (spawned; the thread was
/// claimed with `Live::start`).
pub async fn run(app: Arc<App>, thread: Uuid, owner: String, live: Arc<Live>, cancel: CancellationToken) {
    run_task(app, thread, owner, live, cancel, "user").await
}

/// `run`, saying what started it (user: a message or a gate's answer;
/// resume: after a restart, tasks.rs). The run has its row in
/// wgd_agent.runs and may wait for its place first (`queued`). Messages
/// sent meanwhile ("envoyer maintenant") join at the next step; one sent
/// as the last step ended gives another round of the same run (one row).
pub async fn run_task(app: Arc<App>, thread: Uuid, owner: String, live: Arc<Live>, cancel: CancellationToken, trigger: &'static str) {
    *live.actor.lock().unwrap() = Some(owner.clone());
    let task = match crate::tasks::begin(&app, thread, &owner, trigger, &live, &cancel).await {
        Ok(Some(t)) => Arc::new(t),
        Ok(None) => {
            live.running.store(false, Ordering::SeqCst);
            live.send("run", json!({ "status": "cancelled" }));
            return;
        }
        Err(e) => {
            tracing::error!(%thread, "run row: {e:#}");
            live.running.store(false, Ordering::SeqCst);
            live.send("run", json!({ "status": "failed", "error": "erreur interne" }));
            return;
        }
    };
    live.send("run", json!({ "status": "running" }));
    // A model the team's list no longer has: the team's answers, said so.
    if let Some(n) = task.model.as_deref().filter(|n| crate::models::get().find(n).is_none()) {
        notice(&app, thread, &owner, &live, format!("Le modèle « {n} » n'est plus parmi ceux de l'équipe : c'est le modèle de l'équipe qui répond.")).await;
    }
    use crate::tasks::Outcome;
    let outcome = loop {
        let outcome = round(&app, thread, &owner, &live, &cancel, &task).await;
        let mut q = live.steer.lock().await;
        if q.is_empty() || cancel.is_cancelled() || outcome.status == "failed" {
            // Stopped with messages still queued: kept in the thread, unanswered.
            let left: Vec<Message> = q.drain(..).map(Message::with_steer).collect();
            if !left.is_empty() {
                match app.db.add_messages_by(thread, &left, Some(&owner)).await {
                    Ok(()) => left.iter().filter_map(crate::view::message).for_each(|mut v| {
                        v["author"] = json!(owner);
                        live.send("message", v)
                    }),
                    Err(e) => tracing::warn!(%thread, "queued messages: {e:#}"),
                }
            }
            // The row closed before the thread is free (the queue's lock:
            // a message now starts a new run, with its own row).
            task.finish(outcome.clone()).await;
            live.running.store(false, Ordering::SeqCst);
            break outcome;
        }
        drop(q);
        // Sent as the last step ended: another round. Writing instead of
        // answering a gate refuses its calls, as for a new message.
        if outcome.status == "waiting" {
            match crate::api::close_gates(&app, thread, &owner, None).await {
                Ok(ids) => ids.into_iter().for_each(|id| live.send("gate", json!({ "id": id, "answer": "deny" }))),
                Err(e) => {
                    tracing::error!(%thread, "closing gates: {e:#}");
                    let o = Outcome { status: "failed", reason: Some("erreur interne".into()), error: Some("erreur interne".into()), ..Default::default() };
                    let _q = live.steer.lock().await;
                    task.finish(o.clone()).await;
                    live.running.store(false, Ordering::SeqCst);
                    break o;
                }
            }
        }
    };
    let end = match outcome.status {
        "failed" => json!({ "status": "failed", "error": outcome.error, "reason": outcome.reason }),
        "waiting" => json!({ "status": "waiting", "gates": outcome.gates }),
        s => json!({ "status": s }),
    };
    tracing::info!(%thread, status = outcome.status, reason = ?outcome.reason, "run ended");
    live.send("run", end);
    // Stopped by the member: its sub-agents too (subtasks.rs).
    if outcome.status == "cancelled" {
        crate::subtasks::cancel_children(&app, thread).await;
    }
    // A sub-agent that ended after its parent: the parent goes on.
    tokio::spawn(crate::subtasks::on_end(app.clone(), thread, outcome.status));
}

/// Spawns `run_task`. A plain function: subtasks::on_end, which a run
/// spawns as it ends, starts runs through it (an async fn there would make
/// a cycle of future types).
pub fn spawn_run(app: Arc<App>, thread: Uuid, owner: String, live: Arc<Live>, cancel: CancellationToken, trigger: &'static str) {
    tokio::spawn(run_task(app, thread, owner, live, cancel, trigger));
}

/// One pass of the machine, to its end (done, waiting, failed, cancelled).
async fn round(app: &Arc<App>, thread: Uuid, owner: &str, live: &Arc<Live>, cancel: &CancellationToken, task: &Arc<crate::tasks::Run>) -> crate::tasks::Outcome {
    use crate::tasks::Outcome;
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let emitter = Emitter::new(tx, cancel.clone());
    let fwd_live = live.clone();
    let forward = tokio::spawn(async move {
        while let Some(ev) = rx.recv().await {
            if let AgentEvent::Message(m) = ev {
                // The user's queued messages: sent whole once saved.
                if m.metadata.steer {
                    continue;
                }
                let parts = crate::view::parts(&m);
                let id = m.id.clone();
                fwd_live.partial.lock().unwrap().push(m);
                if !parts.is_empty() {
                    fwd_live.send("delta", json!({ "message_id": id, "parts": parts }));
                }
            }
        }
    });
    let rt = Runtime { app: app.clone(), thread, owner: owner.to_string(), live: live.clone(), task: task.clone() };
    let (provider, model) = model_of(app, thread, owner, live, task);
    let result = machine(app, live.steer.clone(), cancel.clone(), task.max_turns, provider, model).run(&rt, &thread.to_string(), &emitter).await;
    drop(emitter);
    let _ = forward.await;
    *live.partial.lock().unwrap() = Conversation::empty();
    match result {
        _ if cancel.is_cancelled() => Outcome { status: "cancelled", ..Default::default() },
        // Failed (with why), held back by the gate (the run goes on with
        // the answer), or done.
        Ok(s) => crate::tasks::outcome(&s.conversation),
        Err(e) => {
            tracing::error!(%thread, "run: {e:#}");
            Outcome { status: "failed", reason: Some("erreur interne".into()), error: Some("erreur interne".into()), ..Default::default() }
        }
    }
}
