//! Procedures in several steps, with a pause and a resume (docs/BACKLOG.md
//! 06). One fixed procedure so far, `relance-facture`: check an overdue
//! invoice in accounting, prepare the reminder mail, ask the person for the
//! authorization to send exactly that message, send it, record the result.
//!
//! Made of what exists, not beside it:
//! - its own thread (kind `procedure`), each pass of it a run like any
//!   task's (tasks.rs: wgd_agent.runs, « Activité », notifications); the
//!   model never runs in it (no credit): wgd-agent does each step itself,
//!   as the task's owner (her bearer for mcp-compta and mcp-mail: never
//!   more than she could do by hand);
//! - the authorization is a gate like the model's (the call
//!   `mail__mail_send` with its exact arguments and a confirmation asked
//!   for it, saved in the thread): the page shows it as any confirmation,
//!   `POST /api/v1/threads/{t}/gates/{call}` answers it (api.rs `gate`
//!   resumes the procedure instead of the model), the journal of sensitive
//!   actions records who asked, who said yes or no, what happened
//!   (journal.rs);
//! - its state in wgd_agent.procedures (one row per thread): the step, the
//!   status, the invoice as read, the message to send and its digest, the
//!   open confirmation, each step's history. A restart loses nothing: a
//!   procedure waiting for its yes still waits (the gate is in the thread),
//!   one cut before sending starts again from the check (nothing went
//!   out), one cut while sending is `uncertain` (never sent again).
//!
//! The confirmation holds for one content: the digest of the message
//! (mailbox, recipient, subject, text) and of the invoice's figures it was
//! made from, plus mcp-mail's own code for the message (its two-call
//! send). The message changed (the person edits it: `POST
//! /api/v1/procedures/{t}/message`), or the invoice did between the
//! authorization and the send (read again just before): the old
//! confirmation is closed, worth nothing, and a new one is asked. Paid or
//! cancelled meanwhile: stopped, nothing sent. A refusal stops the
//! procedure, nothing sent. A send whose result is unknown (cut, timed out,
//! an answer not understood) is `uncertain`: said, never retried.
//!
//! On for a team with customer.toml [modules] procedures (wgd-cp writes
//! `"procedures": true` in AGENT_TOOLS, tools.json), with the mail and
//! accounting modules; off, the tool `procedure_start` is not listed and
//! refuses.

use crate::App;
use crate::dunning::{CallError, Invoice, Mcp};
use crate::run::Live;
use crate::tasks::Outcome;
use axum::{
    Json, Router,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use oi_kit_provider_types::conversation::message::Message;
use rmcp::model::{CallToolRequestParams, CallToolResult, ContentBlock};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sqlx::Row;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

/// The threads' kind.
pub const THREAD_KIND: &str = "procedure";
/// The only procedure of the MVP.
pub const KIND: &str = "relance-facture";
/// The built-in tool that starts one (builtin.rs).
pub const TOOL: &str = "procedure_start";
/// The call the confirmation is for (the gate shows it as « Envoi d'un mail »).
const SEND: &str = "mail__mail_send";

pub const SCHEMA: &str = r#"
-- Procedures in several steps (procedure.rs, docs/BACKLOG.md 06): one row
-- per procedure thread. status: running, waiting (for its yes), sending,
-- sent, refused, stopped, failed, uncertain (sent or not: never retried).
create table if not exists wgd_agent.procedures (
  thread_id uuid primary key references wgd_agent.threads(id) on delete cascade,
  owner text not null,
  kind text not null,
  status text not null,
  step text not null,
  input jsonb not null,
  invoice jsonb,
  content jsonb,
  digest text,
  code text,
  gate text,
  steps jsonb not null default '[]'::jsonb,
  detail text,
  created_at timestamptz not null default now(),
  updated_at timestamptz not null default now()
);
create index if not exists procedures_owner on wgd_agent.procedures (owner, updated_at desc);
"#;

/// The steps, in order: (id, as the page says it).
pub const STEPS: &[(&str, &str)] = &[
    ("verifier", "Vérifier la facture"),
    ("preparer", "Préparer le mail"),
    ("autoriser", "Autorisation d'envoi"),
    ("envoyer", "Envoyer"),
    ("consigner", "Consigner le résultat"),
];

const DEFAULT_BODY: &str = "Bonjour,\n\nSauf erreur de notre part, la facture {facture} d'un montant de {montant}, échue le {echeance}, présente encore un solde de {reste}.\n\nNous vous remercions de bien vouloir procéder à son règlement. Si le paiement a été effectué entre-temps, merci de ne pas tenir compte de ce message.\n\nMeilleures salutations";
const SUBJECT_MAX: usize = 200;
const BODY_MAX: usize = 10_000;

/// Whether the team has procedures: the setting, and the two modules.
pub fn enabled(app: &App) -> bool {
    let t = app.tools.get();
    t.procedures && ["mail", "compta"].iter().all(|n| t.servers.iter().any(|s| s.name == *n))
}

/// What the procedure was started with (the templates: the person's
/// edit replaces them, without placeholders then).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Input {
    pub invoice: i64,
    pub mailbox: String,
    pub subject: String,
    pub body: String,
}

/// The message that will go out, exactly.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Content {
    pub account: String,
    pub to: Vec<String>,
    pub subject: String,
    pub body: String,
}

impl Content {
    fn from_args(a: &Map<String, Value>) -> Option<Content> {
        let s = |k: &str| a.get(k).and_then(Value::as_str).map(str::to_string);
        let to = a.get("to")?.as_array()?.iter().map(|v| v.as_str().map(str::to_string)).collect::<Option<Vec<_>>>()?;
        Some(Content { account: s("account")?, to, subject: s("subject")?, body: s("body")? })
    }

    /// mail_send's arguments: the preview (no code) or the confirming call.
    fn args(&self, code: Option<&str>) -> Map<String, Value> {
        let mut m = Map::new();
        m.insert("account".into(), json!(self.account));
        m.insert("to".into(), json!(self.to));
        m.insert("subject".into(), json!(self.subject));
        m.insert("body".into(), json!(self.body));
        if let Some(c) = code {
            m.insert("code".into(), json!(c));
            m.insert("confirmed".into(), json!(true));
        }
        m
    }
}

/// The invoice's figures a message is made from (not its days late: they
/// change every day, and only a template that says them changes with them).
fn facts(i: &Invoice) -> Value {
    json!({ "id": i.id, "ref": i.reference, "customer": i.customer, "email": i.email.trim(), "due": i.due, "total": i.total_ttc, "remaining": i.remaining })
}

/// What a confirmation is worth for: the message and the figures, hashed.
pub fn digest(c: &Content, i: &Invoice) -> String {
    let doc = json!({ "content": c, "invoice": facts(i) });
    let d = ring::digest::digest(&ring::digest::SHA256, doc.to_string().as_bytes());
    d.as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

/// The message from the templates and the invoice.
pub fn compose(input: &Input, i: &Invoice) -> Content {
    let to = crate::dunning::address(&i.email).unwrap_or_default().to_string();
    Content { account: input.mailbox.clone(), to: vec![to], subject: crate::dunning::fill(&input.subject, i), body: crate::dunning::fill(&input.body, i) }
}

/// mcp-mail's code in its preview (`code: "k"`).
pub fn code_of(text: &str) -> Option<String> {
    let rest = &text[text.find("code: \"")? + 7..];
    let code = &rest[..rest.find('"')?];
    (!code.is_empty() && code.len() <= 64 && code.chars().all(|c| c.is_ascii_alphanumeric())).then(|| code.to_string())
}

/// How a send ended.
#[derive(Debug, PartialEq)]
pub enum Sent {
    Yes(String),
    /// Nothing went out (the server said so).
    No(String),
    /// Maybe: never retried.
    Unsure(String),
}

pub fn sent(r: &Result<String, CallError>) -> Sent {
    let first = |t: &str| t.lines().find(|l| !l.trim().is_empty()).unwrap_or("").chars().take(200).collect::<String>();
    match r {
        Ok(t) if t.trim_start().starts_with("Sent from ") => Sent::Yes(first(t)),
        Ok(t) if t.trim_start().starts_with("Not sent") => Sent::No(first(t)),
        Ok(t) => Sent::Unsure(format!("réponse non reconnue : {}", first(t))),
        Err(e) if crate::dunning::draft_unsure(e) => Sent::Unsure(first(e.text())),
        Err(e) => Sent::No(first(e.text())),
    }
}

// ----------------------------------------------------------------- state

#[derive(Clone, Debug)]
struct Proc {
    thread: Uuid,
    owner: String,
    status: String,
    step: String,
    input: Input,
    invoice: Option<Invoice>,
    content: Option<Content>,
    digest: Option<String>,
    code: Option<String>,
    gate: Option<String>,
}

async fn load(app: &App, thread: Uuid) -> anyhow::Result<Option<Proc>> {
    let Some(r) = sqlx::query("select owner, status, step, input, invoice, content, digest, code, gate from wgd_agent.procedures where thread_id = $1").bind(thread).fetch_optional(app.db.pool()).await? else {
        return Ok(None);
    };
    let input: Value = r.get("input");
    let invoice: Option<Value> = r.get("invoice");
    let content: Option<Value> = r.get("content");
    Ok(Some(Proc {
        thread,
        owner: r.get("owner"),
        status: r.get("status"),
        step: r.get("step"),
        input: serde_json::from_value(input)?,
        invoice: invoice.map(serde_json::from_value).transpose()?,
        content: content.map(serde_json::from_value).transpose()?,
        digest: r.get("digest"),
        code: r.get("code"),
        gate: r.get("gate"),
    }))
}

async fn save(app: &App, p: &Proc, detail: Option<&str>) -> anyhow::Result<()> {
    sqlx::query("update wgd_agent.procedures set status = $2, step = $3, input = $4, invoice = $5, content = $6, digest = $7, code = $8, gate = $9, detail = $10, updated_at = now() where thread_id = $1")
        .bind(p.thread)
        .bind(&p.status)
        .bind(&p.step)
        .bind(serde_json::to_value(&p.input)?)
        .bind(p.invoice.as_ref().map(|i| json!({ "id": i.id, "ref": i.reference, "customer": i.customer, "email": i.email, "due": i.due, "days_late": i.days_late, "total_ttc": i.total_ttc, "remaining": i.remaining })))
        .bind(p.content.as_ref().map(serde_json::to_value).transpose()?)
        .bind(&p.digest)
        .bind(&p.code)
        .bind(&p.gate)
        .bind(detail)
        .execute(app.db.pool())
        .await?;
    Ok(())
}

/// One line of a step's history.
async fn mark(app: &App, thread: Uuid, step: &str, state: &str, detail: Option<&str>) {
    let line = json!([{ "step": step, "state": state, "detail": detail, "at": chrono::Utc::now() }]);
    if let Err(e) = sqlx::query("update wgd_agent.procedures set steps = steps || $2::jsonb where thread_id = $1").bind(thread).bind(line).execute(app.db.pool()).await {
        tracing::warn!(%thread, "procedure step: {e:#}");
    }
}

/// A message of the procedure's in its thread, sent to who watches it.
async fn put_messages(app: &App, live: &Live, thread: Uuid, messages: Vec<Message>) -> anyhow::Result<()> {
    let messages: Vec<Message> = messages.into_iter().map(Message::with_generated_id_if_missing).collect();
    app.db.add_messages(thread, &messages).await?;
    for m in &messages {
        if let Some(v) = crate::view::message(m) {
            live.send("message", v);
        }
    }
    Ok(())
}

async fn say(app: &App, live: &Live, thread: Uuid, text: &str) -> anyhow::Result<()> {
    put_messages(app, live, thread, vec![Message::assistant().with_text(text)]).await
}

/// The answer to the confirmation's call (what its card shows).
fn answer(call: &str, ok: bool, text: &str) -> Message {
    let r = if ok { CallToolResult::success(vec![ContentBlock::text(text)]) } else { CallToolResult::error(vec![ContentBlock::text(text)]) };
    Message::user().with_tool_response(call, Ok(r))
}

fn line(i: &Invoice) -> String {
    format!("{} · {} · reste {} · échue le {}", i.reference, if i.customer.is_empty() { "client ?" } else { &i.customer }, i.remaining, crate::dunning::date_ch(&i.due))
}

// ------------------------------------------------------------------ start

/// The invoice the tool names: its Dolibarr id, or its reference among the
/// overdue ones.
async fn invoice_id(app: &App, owner: &str, invoice: &str) -> Result<i64, String> {
    let invoice = invoice.trim();
    if let Ok(id) = invoice.parse::<i64>() {
        return Ok(id);
    }
    let mut compta = Mcp::connect(app, owner, "compta").await?;
    let list = compta.call("compta_overdue_invoices", json!({})).await.map_err(|e| format!("accounting: {}", e.text())).and_then(|t| crate::dunning::overdue(&t));
    compta.close().await;
    list?.into_iter().find(|i| i.reference.eq_ignore_ascii_case(invoice)).map(|i| i.id).ok_or_else(|| format!("no overdue invoice {invoice:?} with an amount left to pay (paid, cancelled, not due yet, or unknown): nothing to remind"))
}

/// Starts a procedure for `owner`: its thread, its row, its first pass.
pub async fn start(app: &Arc<App>, owner: &str, invoice: &str, mailbox: &str, subject: Option<String>, body: Option<String>) -> Result<Uuid, String> {
    if !enabled(app) {
        return Err("procedures are not on for this team (an operator turns them on, with the mail and accounting modules)".into());
    }
    let mailbox = mailbox.trim();
    if mailbox.is_empty() || mailbox.len() > 100 || mailbox.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("mailbox: the id of one of mail_accounts".into());
    }
    let subject = subject.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).unwrap_or_else(|| crate::dunning::DEFAULT_SUBJECT.into());
    let body = body.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).unwrap_or_else(|| DEFAULT_BODY.into());
    if subject.chars().count() > SUBJECT_MAX || body.chars().count() > BODY_MAX {
        return Err(format!("too long: a subject of {SUBJECT_MAX} characters at most, a text of {BODY_MAX}"));
    }
    let id = invoice_id(app, owner, invoice).await?;
    let input = Input { invoice: id, mailbox: mailbox.to_string(), subject, body };
    let thread = Uuid::new_v4();
    let title = format!("Relance de la facture {}", if invoice.trim().parse::<i64>().is_ok() { format!("#{id}") } else { invoice.trim().to_string() });
    let db = app.db.pool();
    let mut tx = db.begin().await.map_err(|e| e.to_string())?;
    sqlx::query("insert into wgd_agent.threads (id, owner, title, kind) values ($1, $2, $3, $4)").bind(thread).bind(owner).bind(&title).bind(THREAD_KIND).execute(&mut *tx).await.map_err(|e| e.to_string())?;
    sqlx::query("insert into wgd_agent.procedures (thread_id, owner, kind, status, step, input) values ($1, $2, $3, 'running', 'verifier', $4)")
        .bind(thread)
        .bind(owner)
        .bind(KIND)
        .bind(serde_json::to_value(&input).map_err(|e| e.to_string())?)
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;
    tx.commit().await.map_err(|e| e.to_string())?;
    // Its opening (the page shows it as where the thread comes from).
    let opening = Message::user().with_text(format!("Procédure « Relance d'une facture » : facture {}, envoi depuis la boîte {mailbox} après votre accord.", if invoice.trim().parse::<i64>().is_ok() { format!("#{id}") } else { invoice.trim().to_string() })).with_id(Uuid::new_v4().to_string());
    let client = Uuid::parse_str(opening.id.as_deref().unwrap_or_default()).unwrap_or_else(|_| Uuid::new_v4());
    app.db.add_user_message(thread, client, &opening, &title, Some(owner)).await.map_err(|e| e.to_string())?;
    let live = app.live(thread);
    if let Some(cancel) = live.start_as(owner) {
        tokio::spawn(drive(app.clone(), thread, live, cancel, "user"));
    }
    tracing::info!(owner, %thread, invoice = id, mailbox, "procedure started");
    Ok(thread)
}

// ------------------------------------------------------------------- run

/// A pass of the procedure in its thread (claimed with `Live::start`):
/// a run row like any task's, the steps until it waits or ends.
pub async fn drive(app: Arc<App>, thread: Uuid, live: Arc<Live>, cancel: CancellationToken, trigger: &'static str) {
    let owner = match load(&app, thread).await {
        Ok(Some(p)) => p.owner,
        other => {
            if let Err(e) = other {
                tracing::error!(%thread, "procedure: {e:#}");
            }
            live.running.store(false, Ordering::SeqCst);
            return;
        }
    };
    *live.actor.lock().unwrap() = Some(owner.clone());
    let task = match crate::tasks::begin(&app, thread, &owner, trigger, &live, &cancel).await {
        Ok(Some(t)) => t,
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
    let outcome = match advance(&app, &live, thread, &cancel).await {
        Ok(o) => o,
        Err(e) => {
            tracing::error!(%thread, "procedure: {e:#}");
            Outcome { status: "failed", reason: Some("erreur interne".into()), error: Some("erreur interne".into()), ..Default::default() }
        }
    };
    tracing::info!(%thread, status = outcome.status, reason = ?outcome.reason, "procedure pass");
    {
        let _q = live.steer.lock().await;
        task.finish(outcome.clone()).await;
        live.running.store(false, Ordering::SeqCst);
    }
    live.send("run", match outcome.status {
        "failed" => json!({ "status": "failed", "error": outcome.error, "reason": outcome.reason }),
        "waiting" => json!({ "status": "waiting", "gates": outcome.gates }),
        s => json!({ "status": s }),
    });
}

fn ended(status: &'static str, summary: String) -> Outcome {
    match status {
        "failed" => Outcome { status, reason: Some(summary.clone()), error: Some(summary.clone()), summary: Some(summary), ..Default::default() },
        _ => Outcome { status, summary: Some(summary), ..Default::default() },
    }
}

/// The procedure stops before sending: said, its row ends there.
async fn stop(app: &App, live: &Live, p: &mut Proc, step: &str, status: &str, state: &str, text: &str, summary: String) -> anyhow::Result<Outcome> {
    p.status = status.into();
    p.step = step.into();
    save(app, p, Some(&summary)).await?;
    mark(app, p.thread, step, state, Some(&summary)).await;
    say(app, live, p.thread, text).await?;
    Ok(ended(if status == "failed" { "failed" } else { "done" }, summary))
}

/// What the check came to.
enum Check {
    Due(Invoice),
    /// Paid or cancelled (or not due any more): nothing to send.
    Settled,
    NoRecipient(Invoice),
    Blocked(String),
}

async fn check(app: &App, p: &Proc) -> Check {
    let mut compta = match Mcp::connect(app, &p.owner, "compta").await {
        Ok(m) => m,
        Err(e) => return Check::Blocked(format!("la comptabilité ne répond pas ({e})")),
    };
    let r = compta.call("compta_overdue_invoices", json!({ "id": p.input.invoice })).await.map_err(|e| e.text().to_string()).and_then(|t| crate::dunning::overdue(&t));
    compta.close().await;
    match r {
        Err(e) => Check::Blocked(format!("la comptabilité ne répond pas ({e})")),
        Ok(v) => match v.into_iter().find(|i| i.id == p.input.invoice) {
            None => Check::Settled,
            Some(i) if crate::dunning::address(&i.email).is_none() => Check::NoRecipient(i),
            Some(i) => Check::Due(i),
        },
    }
}

/// Steps 1 to 3: check, prepare, ask. `why`: said with the new
/// confirmation (the old one is worth nothing any more).
async fn prepare_and_ask(app: &App, live: &Live, p: &mut Proc, cancel: &CancellationToken, why: Option<String>) -> anyhow::Result<Outcome> {
    p.status = "running".into();
    p.step = "verifier".into();
    save(app, p, None).await?;
    let i = match check(app, p).await {
        Check::Due(i) => i,
        Check::Settled => {
            let s = format!("La facture #{} n'est plus échue avec un reste à payer (réglée, annulée ou inconnue) : rien à envoyer.", p.input.invoice);
            return stop(app, live, p, "verifier", "stopped", "stopped", &format!("**1. Facture vérifiée** : {s} La procédure s'arrête."), s).await;
        }
        Check::NoRecipient(i) => {
            let s = format!("Pas d'adresse e-mail pour le client de {} dans Dolibarr : rien n'est deviné, rien n'est envoyé.", i.reference);
            p.invoice = Some(i);
            return stop(app, live, p, "verifier", "failed", "failed", &format!("**1. Vérification** : {s} Complétez la fiche du client, puis relancez la procédure."), s).await;
        }
        Check::Blocked(b) => {
            let s = format!("Bloquée : {b}. Rien n'est envoyé.");
            return stop(app, live, p, "verifier", "failed", "failed", &format!("**1. Vérification impossible** : {b}. Rien n'est envoyé."), s).await;
        }
    };
    mark(app, p.thread, "verifier", "done", Some(&line(&i))).await;
    say(app, live, p.thread, &format!("**1. Facture vérifiée** : {}.", line(&i))).await?;
    if cancel.is_cancelled() {
        return stop(app, live, p, "verifier", "stopped", "stopped", "Procédure arrêtée : rien n'est envoyé.", "Arrêtée : rien n'a été envoyé.".into()).await.map(|o| Outcome { status: "cancelled", ..o });
    }
    // 2. The message, then mcp-mail's preview of it: its code (nothing sent).
    p.step = "preparer".into();
    p.invoice = Some(i.clone());
    save(app, p, None).await?;
    let content = compose(&p.input, &i);
    let mut mail = match Mcp::connect(app, &p.owner, "mail").await {
        Ok(m) => m,
        Err(e) => {
            let s = format!("Bloquée : la messagerie ne répond pas ({e}). Rien n'est envoyé.");
            return stop(app, live, p, "preparer", "failed", "failed", &format!("**2. Préparation impossible** : la messagerie ne répond pas ({e}). Rien n'est envoyé."), s).await;
        }
    };
    let preview = mail.call("mail_send", Value::Object(content.args(None))).await;
    mail.close().await;
    let code = match preview.as_ref().map(|t| code_of(t)) {
        Ok(Some(c)) => c,
        Ok(None) => {
            let s = "Bloquée : la messagerie n'a pas préparé le message (réponse inattendue). Rien n'est envoyé.".to_string();
            return stop(app, live, p, "preparer", "failed", "failed", "**2. Préparation impossible** : la messagerie n'a pas préparé le message (réponse inattendue). Rien n'est envoyé.", s).await;
        }
        Err(e) => {
            let t: String = e.text().chars().take(200).collect();
            let s = format!("Bloquée : la messagerie refuse le message ({t}). Rien n'est envoyé.");
            return stop(app, live, p, "preparer", "failed", "failed", &format!("**2. Préparation impossible** : la messagerie refuse le message ({t}). Rien n'est envoyé."), s).await;
        }
    };
    mark(app, p.thread, "preparer", "done", Some(&format!("depuis {} pour {}", content.account, content.to.join(", ")))).await;
    say(app, live, p.thread, &format!("**2. Mail préparé** dans la boîte {} pour {} (rien n'est envoyé).", content.account, content.to.join(", "))).await?;
    // 3. The confirmation, for exactly this message.
    let gate = format!("envoi-{}", Uuid::new_v4().simple());
    let args = content.args(Some(&code));
    p.digest = Some(digest(&content, &i));
    p.content = Some(content);
    p.code = Some(code);
    p.gate = Some(gate.clone());
    p.step = "autoriser".into();
    p.status = "waiting".into();
    save(app, p, None).await?;
    mark(app, p.thread, "autoriser", "waiting", why.as_deref()).await;
    let mut intro = String::from("**3. Autorisation d'envoi** : relisez le mail ci-dessous. Il ne part qu'avec votre accord, tel quel ; s'il change, l'accord ne vaut plus et il faudra autoriser à nouveau.");
    if let Some(w) = &why {
        intro = format!("{w}\n\n{intro}");
    }
    let request = Message::assistant().with_text(intro).with_tool_request(&gate, Ok(CallToolRequestParams::new(SEND.to_string()).with_arguments(args.clone())));
    let ask = Message::assistant().with_action_required(gate.clone(), SEND.to_string(), args, Some("La procédure demande votre accord pour envoyer ce mail, tel quel.".into())).user_only();
    put_messages(app, live, p.thread, vec![request, ask]).await?;
    let conv = app.db.conversation(p.thread).await?;
    Ok(Outcome { status: "waiting", gates: crate::view::pending_gates(&conv), summary: Some("Attend ta confirmation.".into()), ..Default::default() })
}

/// The pass: from the start, or with the confirmation's answer.
async fn advance(app: &App, live: &Live, thread: Uuid, cancel: &CancellationToken) -> anyhow::Result<Outcome> {
    let Some(mut p) = load(app, thread).await? else { anyhow::bail!("no procedure") };
    match p.status.as_str() {
        "running" => prepare_and_ask(app, live, &mut p, cancel, None).await,
        "waiting" => answered(app, live, &mut p, cancel).await,
        // Over already: nothing more.
        "sent" | "refused" | "stopped" => Ok(ended("done", "Procédure terminée.".into())),
        _ => Ok(ended("failed", "Procédure terminée sans envoi certain.".into())),
    }
}

/// Steps 3 to 5, once the person answered.
async fn answered(app: &App, live: &Live, p: &mut Proc, cancel: &CancellationToken) -> anyhow::Result<Outcome> {
    let conv = app.db.conversation(p.thread).await?;
    let Some(gate) = p.gate.clone() else { return prepare_and_ask(app, live, p, cancel, None).await };
    let pending = crate::view::pending_gates(&conv);
    let Some(answer_is) = crate::view::answers(&conv).get(&gate).copied() else {
        // Not answered yet: it still waits.
        return Ok(Outcome { status: "waiting", gates: pending, summary: Some("Attend ta confirmation.".into()), ..Default::default() });
    };
    if answer_is != "allow" {
        put_messages(app, live, p.thread, vec![answer(&gate, false, "Envoi refusé : rien n'a été envoyé.")]).await?;
        let s = "Envoi refusé : la procédure s'arrête, rien n'a été envoyé.".to_string();
        let mut o = stop(app, live, p, "autoriser", "refused", "refused", "**Envoi refusé** : la procédure s'arrête, rien n'a été envoyé.", s).await?;
        o.quiet = true;
        return Ok(o);
    }
    // The yes is for what the card showed: that message, from those figures.
    let shown = conv.messages().iter().flat_map(crate::view::parts).find(|x| x["type"] == "gate" && x["id"] == gate.as_str()).and_then(|x| x["args"].as_object().cloned());
    let shown_content = shown.as_ref().and_then(Content::from_args);
    let shown_code = shown.as_ref().and_then(|a| a.get("code")).and_then(Value::as_str).map(str::to_string);
    let (Some(i0), Some(c0)) = (p.invoice.clone(), shown_content) else { anyhow::bail!("procedure {}: no invoice or message", p.thread) };
    if p.digest.as_deref() != Some(digest(&c0, &i0).as_str()) || p.code != shown_code {
        let why = "Le message n'est plus celui que vous avez autorisé : rien n'a été envoyé, cet accord ne vaut plus.";
        put_messages(app, live, p.thread, vec![answer(&gate, false, why)]).await?;
        crate::journal::end(app, p.thread, &gate, "failed", "Pas envoyé : le message avait changé depuis l'accord.").await;
        mark(app, p.thread, "envoyer", "stale", Some(why)).await;
        return prepare_and_ask(app, live, p, cancel, Some(format!("*{why}*"))).await;
    }
    // Read again just before sending: paid meanwhile, or other figures.
    p.step = "envoyer".into();
    let i = match check(app, p).await {
        Check::Due(i) => i,
        Check::Settled => {
            put_messages(app, live, p.thread, vec![answer(&gate, false, "Pas envoyé : la facture a été réglée ou annulée entre-temps.")]).await?;
            crate::journal::end(app, p.thread, &gate, "failed", "Pas envoyé : la facture a été réglée ou annulée entre-temps.").await;
            let s = format!("Facture {} réglée ou annulée entre-temps : rien n'a été envoyé.", i0.reference);
            return stop(app, live, p, "envoyer", "stopped", "stopped", &format!("**4. Pas d'envoi** : {s}"), s).await;
        }
        Check::NoRecipient(_) | Check::Blocked(_) => {
            // Not sure of what it would send now: asked again later, never guessed.
            put_messages(app, live, p.thread, vec![answer(&gate, false, "Pas envoyé : la facture n'a pas pu être relue juste avant l'envoi.")]).await?;
            crate::journal::end(app, p.thread, &gate, "failed", "Pas envoyé : la facture n'a pas pu être relue juste avant l'envoi.").await;
            let s = "Pas envoyé : la facture n'a pas pu être relue juste avant l'envoi (comptabilité injoignable ou fiche du client changée). Relancez la procédure.".to_string();
            return stop(app, live, p, "envoyer", "failed", "failed", &format!("**4. Pas d'envoi** : {}", s.trim_start_matches("Pas envoyé : ")), s).await;
        }
    };
    if facts(&i) != facts(&i0) {
        let why = format!(
            "*La facture a changé depuis votre accord (reste {} → {}, échéance {}) : le message est refait et l'ancien accord ne vaut plus. Rien n'a été envoyé.*",
            i0.remaining,
            i.remaining,
            crate::dunning::date_ch(&i.due)
        );
        put_messages(app, live, p.thread, vec![answer(&gate, false, "Pas envoyé : la facture a changé depuis l'accord, une nouvelle confirmation est demandée.")]).await?;
        crate::journal::end(app, p.thread, &gate, "failed", "Pas envoyé : la facture a changé depuis l'accord.").await;
        mark(app, p.thread, "envoyer", "stale", Some("la facture a changé depuis l'accord")).await;
        return prepare_and_ask(app, live, p, cancel, Some(why)).await;
    }
    // 4. The send: `sending` saved first (a restart now: uncertain, never sent again).
    p.status = "sending".into();
    save(app, p, None).await?;
    mark(app, p.thread, "envoyer", "running", None).await;
    let args = c0.args(p.code.as_deref());
    let entry = crate::journal::entry(SEND, Some(&args));
    if let Some(e) = &entry {
        crate::journal::start(app, p.thread, &gate, &p.owner, e).await;
    }
    let result = match Mcp::connect(app, &p.owner, "mail").await {
        Ok(mut mail) => {
            let r = mail.call("mail_send", Value::Object(args)).await;
            mail.close().await;
            r
        }
        // Not connected: nothing reached the server.
        Err(e) => Err(CallError::Refused(e)),
    };
    let outcome = sent(&result);
    let tail = format!(" · procédure de relance, facture {}", i0.reference);
    let (journal_state, journal_detail) = match &outcome {
        Sent::Yes(t) => ("executed", t.clone()),
        Sent::No(t) => ("failed", format!("Rien n'a été envoyé : {t}")),
        Sent::Unsure(t) => ("unknown", format!("Résultat incertain ({t}) : le mail a pu partir ou non. Vérifiez avant de le refaire.")),
    };
    if entry.is_some() {
        crate::journal::end(app, p.thread, &gate, journal_state, &format!("{journal_detail}{tail}")).await;
    }
    // 5. Recorded: the row, the step, the thread.
    let to = c0.to.join(", ");
    let (status, card, text, summary, end) = match &outcome {
        Sent::Yes(t) => ("sent", answer(&gate, true, t), format!("**4. Envoyé** à {to} depuis {}.\n\n**5. Consigné** dans le journal des actions sensibles.", c0.account), format!("Relance de {} envoyée à {to}.", i0.reference), "done"),
        Sent::No(t) => ("failed", answer(&gate, false, &format!("Pas envoyé : {t}")), format!("**4. Pas envoyé** : la messagerie a refusé ({t}). Rien n'est parti.\n\n**5. Consigné** dans le journal des actions sensibles."), format!("Pas envoyé : {t}"), "failed"),
        Sent::Unsure(t) => (
            "uncertain",
            answer(&gate, false, &format!("Résultat inconnu : {t}")),
            format!("**4. Résultat incertain** ({t}) : le mail a pu partir ou non. Vérifiez le dossier « Envoyés » de {} avant toute nouvelle relance : la procédure ne réessaie pas.\n\n**5. Consigné** dans le journal des actions sensibles (résultat inconnu).", c0.account),
            format!("Résultat incertain pour la relance de {} : vérifiez les envoyés, rien n'est retenté.", i0.reference),
            "failed",
        ),
    };
    p.status = status.into();
    p.step = "consigner".into();
    save(app, p, Some(&summary)).await?;
    mark(app, p.thread, "envoyer", if status == "sent" { "done" } else if status == "uncertain" { "uncertain" } else { "failed" }, Some(&summary)).await;
    mark(app, p.thread, "consigner", "done", Some(journal_state)).await;
    put_messages(app, live, p.thread, vec![card]).await?;
    say(app, live, p.thread, &text).await?;
    Ok(ended(end, summary))
}

/// At start, a procedure's thread a restart cut (tasks.rs): never resumed
/// by the model. Cut while sending: uncertain (said, never sent again);
/// before: it starts again from the check (nothing went out); waiting:
/// it still waits, or goes on with the answer given.
pub async fn on_restart(app: &Arc<App>, thread: Uuid) -> anyhow::Result<bool> {
    let Some(mut p) = load(app, thread).await? else { return Ok(false) };
    tracing::info!(%thread, status = p.status, "procedure cut by a restart");
    match p.status.as_str() {
        "sending" => {
            let account = p.content.as_ref().map(|c| c.account.clone()).unwrap_or_default();
            let reference = p.invoice.as_ref().map(|i| i.reference.clone()).unwrap_or_default();
            let summary = format!("Résultat incertain pour la relance de {reference} (coupée par un redémarrage) : vérifiez les envoyés, rien n'est retenté.");
            p.status = "uncertain".into();
            p.step = "consigner".into();
            save(app, &p, Some(&summary)).await?;
            mark(app, thread, "envoyer", "uncertain", Some("coupé par un redémarrage pendant l'envoi")).await;
            mark(app, thread, "consigner", "done", Some("unknown")).await;
            let mut add = Vec::new();
            if let Some(g) = &p.gate {
                add.push(answer(g, false, "Résultat inconnu : le serveur a redémarré pendant l'envoi.").with_generated_id_if_missing());
            }
            add.push(Message::assistant().with_text(format!("**4. Résultat incertain** : le serveur a redémarré pendant l'envoi, le mail a pu partir ou non. Vérifiez le dossier « Envoyés » de {account} avant toute nouvelle relance : la procédure ne réessaie pas.\n\n**5. Consigné** dans le journal des actions sensibles (résultat inconnu).")).with_generated_id_if_missing());
            app.db.add_messages(thread, &add).await?;
            crate::tasks::set_thread(app, thread, "failed", Some(&summary)).await;
        }
        "running" => {
            mark(app, thread, &p.step, "interrupted", Some("coupé par un redémarrage avant l'envoi : reprise depuis la vérification")).await;
            let live = app.live(thread);
            if let Some(cancel) = live.start_as(&p.owner) {
                tokio::spawn(drive(app.clone(), thread, live, cancel, "resume"));
            }
        }
        "waiting" => {
            let conv = app.db.conversation(thread).await?;
            let answered = p.gate.as_ref().is_some_and(|g| crate::view::answers(&conv).contains_key(g));
            if answered {
                let live = app.live(thread);
                if let Some(cancel) = live.start_as(&p.owner) {
                    tokio::spawn(drive(app.clone(), thread, live, cancel, "resume"));
                }
            } else {
                crate::tasks::set_thread(app, thread, "waiting", Some("Attend ta confirmation.")).await;
            }
        }
        _ => {}
    }
    Ok(true)
}

// ------------------------------------------------------------------- API

pub fn router(app: Arc<App>) -> Router {
    Router::new().route("/api/v1/procedures/{id}", get(show)).route("/api/v1/procedures/{id}/message", post(edit)).with_state(app)
}

type St = State<Arc<App>>;

fn err(code: StatusCode, msg: &str) -> Response {
    (code, Json(json!({ "error": msg }))).into_response()
}

/// The steps as the page shows them: each one's last state.
pub fn steps_view(history: &[Value]) -> Vec<Value> {
    STEPS
        .iter()
        .map(|(id, label)| {
            let last = history.iter().rev().find(|h| h["step"] == *id);
            json!({ "id": id, "label": label, "state": last.map(|h| h["state"].clone()).unwrap_or(json!("todo")), "detail": last.map(|h| h["detail"].clone()).unwrap_or(Value::Null), "at": last.map(|h| h["at"].clone()).unwrap_or(Value::Null) })
        })
        .collect()
}

/// A procedure for whoever may open its thread.
async fn show(State(app): St, h: HeaderMap, Path(id): Path<String>) -> Response {
    let m = match crate::api::who(&app, &h) {
        Ok(m) => m,
        Err(r) => return r,
    };
    let Ok(thread) = Uuid::parse_str(&id) else { return err(StatusCode::BAD_REQUEST, "identifiant : un UUID") };
    match crate::api::readable(&app, &m, thread).await {
        Ok(Some(_)) => {}
        Ok(None) => return err(StatusCode::NOT_FOUND, "procédure inconnue"),
        Err(e) => return crate::api::internal(e),
    }
    let r = match sqlx::query("select owner, kind, status, step, content, invoice, steps, detail, created_at, updated_at from wgd_agent.procedures where thread_id = $1").bind(thread).fetch_optional(app.db.pool()).await {
        Ok(Some(r)) => r,
        Ok(None) => return err(StatusCode::NOT_FOUND, "procédure inconnue"),
        Err(e) => return crate::api::internal(e.into()),
    };
    let steps: Value = r.get("steps");
    let owner: String = r.get("owner");
    let status: String = r.get("status");
    let running = app.live(thread).running.load(Ordering::SeqCst);
    Json(json!({
        "thread": thread, "owner": owner, "kind": r.get::<String, _>("kind"), "status": status, "step": r.get::<String, _>("step"),
        "steps": steps_view(steps.as_array().map(Vec::as_slice).unwrap_or(&[])), "content": r.get::<Option<Value>, _>("content"),
        "invoice": r.get::<Option<Value>, _>("invoice"), "detail": r.get::<Option<String>, _>("detail"),
        "created_at": r.get::<chrono::DateTime<chrono::Utc>, _>("created_at"), "updated_at": r.get::<chrono::DateTime<chrono::Utc>, _>("updated_at"),
        "editable": status == "waiting" && owner == m.login && !running,
    }))
    .into_response()
}

#[derive(Deserialize)]
struct EditReq {
    subject: String,
    body: String,
}

/// The person changes the message while it waits for her yes: the open
/// confirmation is closed (worth nothing), the message prepared again
/// from her text, a new confirmation asked.
async fn edit(State(app): St, h: HeaderMap, Path(id): Path<String>, Json(req): Json<EditReq>) -> Response {
    let m = match crate::api::who(&app, &h) {
        Ok(m) => m,
        Err(r) => return r,
    };
    let Ok(thread) = Uuid::parse_str(&id) else { return err(StatusCode::BAD_REQUEST, "identifiant : un UUID") };
    match crate::api::readable(&app, &m, thread).await {
        Ok(Some(_)) => {}
        Ok(None) => return err(StatusCode::NOT_FOUND, "procédure inconnue"),
        Err(e) => return crate::api::internal(e),
    }
    let (subject, body) = (req.subject.trim().to_string(), req.body.trim().to_string());
    if subject.is_empty() || body.is_empty() || subject.chars().count() > SUBJECT_MAX || body.chars().count() > BODY_MAX {
        return err(StatusCode::UNPROCESSABLE_ENTITY, &format!("objet et texte : les deux, {SUBJECT_MAX} et {BODY_MAX} caractères au plus"));
    }
    let mut p = match load(&app, thread).await {
        Ok(Some(p)) => p,
        Ok(None) => return err(StatusCode::NOT_FOUND, "procédure inconnue"),
        Err(e) => return crate::api::internal(e),
    };
    // It runs as its owner: only she changes what will be sent in her name.
    if p.owner != m.login {
        return err(StatusCode::FORBIDDEN, &format!("seule {} peut modifier ce message", crate::api::name_of(&app, &p.owner)));
    }
    let live = app.live(thread);
    let Some(cancel) = live.start_as(&m.login) else { return err(StatusCode::CONFLICT, "la procédure avance : attendez qu'elle s'arrête") };
    let open = match app.db.conversation(thread).await {
        Ok(c) => p.gate.as_ref().is_some_and(|g| crate::view::pending_gates(&c).iter().any(|x| x["id"] == g.as_str())),
        Err(e) => {
            live.running.store(false, Ordering::SeqCst);
            return crate::api::internal(e);
        }
    };
    if p.status != "waiting" || !open {
        live.running.store(false, Ordering::SeqCst);
        return err(StatusCode::CONFLICT, "le message ne se modifie que tant qu'il attend votre accord");
    }
    // The old confirmation: closed, refused in the journal.
    let gate = p.gate.clone().unwrap_or_default();
    let why = "Message modifié avant l'envoi : cette confirmation ne vaut plus.";
    if let Err(e) = put_messages(&app, &live, thread, vec![answer(&gate, false, why)]).await {
        live.running.store(false, Ordering::SeqCst);
        return crate::api::internal(e);
    }
    live.send("gate", json!({ "id": gate, "answer": "deny" }));
    if let Some(c) = &p.content {
        crate::journal::decide(&app, thread, &gate, SEND, Some(&c.args(p.code.as_deref())), &p.owner, &m.login, false, Some(why)).await;
    }
    mark(&app, thread, "autoriser", "stale", Some("message modifié")).await;
    // Her text, as written (no placeholders: filled in, it stays as is).
    p.input.subject = subject;
    p.input.body = body;
    p.status = "running".into();
    p.step = "preparer".into();
    p.gate = None;
    if let Err(e) = save(&app, &p, None).await {
        live.running.store(false, Ordering::SeqCst);
        return crate::api::internal(e);
    }
    tracing::info!(%thread, login = m.login, "procedure message edited");
    tokio::spawn(drive(app.clone(), thread, live, cancel, "user"));
    (StatusCode::ACCEPTED, Json(json!({ "run": true }))).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inv(remaining: &str) -> Invoice {
        Invoice { id: 7, reference: "FA2612-0007".into(), customer: "Boulangerie Dupont".into(), email: "compta@dupont.ch".into(), due: "2026-11-30".into(), days_late: 12, total_ttc: "1200.00".into(), remaining: remaining.into() }
    }

    fn input() -> Input {
        Input { invoice: 7, mailbox: "compta".into(), subject: crate::dunning::DEFAULT_SUBJECT.into(), body: DEFAULT_BODY.into() }
    }

    #[test]
    fn the_message_is_filled_in() {
        let c = compose(&input(), &inv("700.00"));
        assert_eq!((c.account.as_str(), c.to.clone()), ("compta", vec!["compta@dupont.ch".to_string()]));
        assert_eq!(c.subject, "Rappel : facture FA2612-0007 échue le 30.11.2026");
        assert!(c.body.contains("un solde de 700.00") && c.body.contains("montant de 1200.00") && !c.body.contains('{'));
    }

    #[test]
    fn a_confirmation_holds_for_one_content() {
        let i = inv("700.00");
        let c = compose(&input(), &i);
        let d = digest(&c, &i);
        assert_eq!(d, digest(&c.clone(), &i.clone()), "the same message: the same digest");
        let mut edited = c.clone();
        edited.body.push('.');
        assert_ne!(d, digest(&edited, &i), "the text changed: worth nothing");
        let mut other = c.clone();
        other.to = vec!["autre@dupont.ch".into()];
        assert_ne!(d, digest(&other, &i), "another recipient");
        assert_ne!(d, digest(&c, &inv("400.00")), "the figures changed, even with the same text");
        let later = Invoice { days_late: 13, ..i.clone() };
        assert_eq!(d, digest(&c, &later), "a day later: the same (days late are not in it)");
        // The gate's arguments read back as the message.
        let args = c.args(Some("k1"));
        assert_eq!(Content::from_args(&args), Some(c.clone()));
        assert_eq!((args["code"].as_str(), args["confirmed"].as_bool()), (Some("k1"), Some(true)));
        assert!(c.args(None).get("code").is_none());
    }

    #[test]
    fn the_gate_is_the_journaled_send() {
        let c = compose(&input(), &inv("700.00"));
        let args = c.args(Some("k1"));
        assert!(crate::tools::DEFAULT_ASK.iter().any(|r| crate::tools::asks(r, SEND, Some(&args))), "the confirming call is one the gate asks for");
        let e = crate::journal::entry(SEND, Some(&args)).expect("journaled");
        assert_eq!(e.action, "Envoi d'un mail");
        assert!(crate::journal::entry(SEND, Some(&c.args(None))).is_none(), "the preview (no code) sends nothing: not journaled");
    }

    #[test]
    fn codes_from_the_preview() {
        let t = "Not sent yet. Show the user this message exactly:\n\nFrom: a@b.ch\n\nBonjour\nThen call mail_send again with the same fields, code: \"3fa9c01b\" and confirmed: true (the chat asks…)";
        assert_eq!(code_of(t).as_deref(), Some("3fa9c01b"));
        assert_eq!(code_of("Sent from a@b.ch to c@d.ch."), None);
        assert_eq!(code_of("code: \"a b\""), None);
    }

    #[test]
    fn sends_are_sure_or_said_uncertain() {
        assert_eq!(sent(&Ok("Sent from compta@a.ch to x@y.ch.\nA copy is in Sent.".into())), Sent::Yes("Sent from compta@a.ch to x@y.ch.".into()));
        assert!(matches!(sent(&Ok("Not sent: the message differs from the one the code was given for.".into())), Sent::No(_)));
        assert!(matches!(sent(&Err(CallError::Refused("compta may not send to x@y.ch".into()))), Sent::No(_)));
        assert!(matches!(sent(&Err(CallError::Unsure("coupé".into()))), Sent::Unsure(_)), "cut on its way: maybe sent");
        assert!(matches!(sent(&Err(CallError::Refused("the mail server did not answer within 60 s".into()))), Sent::Unsure(_)));
        assert!(matches!(sent(&Ok("Message queued.".into())), Sent::Unsure(_)), "an answer not understood: never told as sent nor as not sent");
    }

    #[test]
    fn steps_shown() {
        let h = vec![json!({"step": "verifier", "state": "done"}), json!({"step": "autoriser", "state": "waiting"}), json!({"step": "autoriser", "state": "stale"}), json!({"step": "autoriser", "state": "waiting"})];
        let v = steps_view(&h);
        assert_eq!(v.len(), 5);
        assert_eq!(v.iter().map(|s| s["state"].as_str().unwrap()).collect::<Vec<_>>(), ["done", "todo", "waiting", "todo", "todo"]);
    }
}
