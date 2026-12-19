//! Business events (docs/BACKLOG.md 04): a scheduled task with `event:`
//! in its header is watched by wgd-agent itself, without the model (no
//! credit, nothing guessed). One event so far, `facture-echue`: a validated
//! Dolibarr invoice past its due date with an amount left to pay gets a
//! draft of its first reminder in the task's mailbox, and the task's owner
//! (the person in charge) is told. Nothing is ever sent.
//!
//! ```text
//! ---
//! schedule: 0 8 * * 1-5
//! owner: ana
//! event: facture-echue
//! mailbox: compta            (an id of mail_accounts, the owner's to use)
//! subject: Rappel : facture {facture}   (optional)
//! ---
//! Bonjour {client}, … la facture {facture} du … échue le {echeance} :
//! il reste {reste} à régler. …
//! ```
//!
//! A pass, as its owner (their bearer: never more than they could do by
//! hand): mcp-compta's `compta_overdue_invoices` (paid, cancelled and
//! draft invoices are never in it), then per invoice not yet in the
//! ledger (wgd_agent.reminders, one row per (invoice, reminder): seen many
//! times, one draft): a recipient (the customer's email in Dolibarr, else
//! told, not guessed, and tried again at the next pass), the row claimed,
//! the invoice read again (paid or cancelled meanwhile: no draft, the row
//! `settled`), mcp-mail's `mail_draft`, the row `drafted`. A draft refused
//! (the server said no) frees the row for the next pass; one whose result
//! is unknown (cut, timed out) stays `uncertain`, told, never retried
//! blindly. No mailbox, a mailbox the owner cannot use, accounting or mail
//! out of reach: the pass stops, `failed`, saying why. A pass that found
//! nothing new ends quietly (no notification). Each draft is in the
//! journal of sensitive actions (journal.rs): « Brouillon de relance »,
//! asked by the task's owner, the invoice as its reference.
//!
//! The drafts' text is the task's body, filled in (`fill`): {client},
//! {facture}, {montant}, {reste}, {echeance}, {jours}. A template, not the
//! model: the amounts and dates are copied exactly, a pass costs nothing,
//! and the person in charge reads the draft before sending it anyway.

use crate::App;
use crate::run::Live;
use crate::schedule::Def;
use crate::tasks::Outcome;
use oi_kit_provider_types::conversation::message::Message;
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::Row;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

/// The events a task may watch.
pub const EVENTS: &[&str] = &["facture-echue"];
/// The MVP's only reminder: the first.
const REMINDER: i32 = 1;
pub(crate) const DEFAULT_SUBJECT: &str = "Rappel : facture {facture} échue le {echeance}";

// ------------------------------------------------------------ MCP client

/// A tool call that did not give an answer.
#[derive(Debug, PartialEq)]
pub enum CallError {
    /// Nothing done: refused, unreachable before the call, an error the
    /// tool itself gave.
    Refused(String),
    /// Cut while the call was on its way: it may have happened.
    Unsure(String),
}

impl CallError {
    pub(crate) fn text(&self) -> &str {
        match self {
            CallError::Refused(t) | CallError::Unsure(t) => t,
        }
    }
}

/// One server of the stack (AGENT_TOOLS), as one member: streamable HTTP,
/// a session for the pass.
pub(crate) struct Mcp {
    http: reqwest::Client,
    url: String,
    headers: Vec<(String, String)>,
    session: Option<String>,
    next: u64,
}

impl Mcp {
    pub(crate) async fn connect(app: &App, owner: &str, server: &str) -> Result<Mcp, String> {
        let s = app.tools.get().servers.iter().find(|s| s.name == server).cloned().ok_or_else(|| format!("le module {server} n'est pas branché pour l'équipe"))?;
        let bearer = app.members.get().iter().find(|m| m.login == owner).map(|m| m.bearer.clone()).filter(|b| !b.is_empty()).ok_or_else(|| format!("{owner} n'a pas accès aux outils de l'équipe"))?;
        let mut headers: Vec<(String, String)> = s.headers.into_iter().collect();
        headers.push(("Authorization".into(), format!("Bearer {bearer}")));
        let http = reqwest::Client::builder().timeout(Duration::from_secs(s.timeout.unwrap_or(120).min(300))).build().map_err(|e| e.to_string())?;
        let mut m = Mcp { http, url: s.url, headers, session: None, next: 1 };
        m.rpc("initialize", json!({ "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "wgd-agent", "version": env!("CARGO_PKG_VERSION") } }))
            .await
            .map_err(|e| format!("{server} : {}", e.text()))?;
        m.notify("notifications/initialized").await;
        Ok(m)
    }

    fn post(&self, body: &Value) -> reqwest::RequestBuilder {
        let mut r = self.http.post(&self.url).header("Accept", "application/json, text/event-stream").header("MCP-Protocol-Version", "2025-06-18").json(body);
        for (k, v) in &self.headers {
            r = r.header(k, v);
        }
        if let Some(s) = &self.session {
            r = r.header("Mcp-Session-Id", s);
        }
        r
    }

    async fn notify(&self, method: &str) {
        let _ = self.post(&json!({ "jsonrpc": "2.0", "method": method })).send().await;
    }

    async fn rpc(&mut self, method: &str, params: Value) -> Result<Value, CallError> {
        let id = self.next;
        self.next += 1;
        let r = self.post(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })).send().await.map_err(|e| {
            // Not connected: nothing reached the server.
            if e.is_connect() { CallError::Refused(format!("injoignable ({})", e.without_url())) } else { CallError::Unsure(format!("coupé ({})", e.without_url())) }
        })?;
        if !r.status().is_success() {
            return Err(CallError::Refused(format!("HTTP {}", r.status().as_u16())));
        }
        if self.session.is_none() {
            self.session = r.headers().get("mcp-session-id").and_then(|v| v.to_str().ok()).map(str::to_string);
        }
        let sse = r.headers().get("content-type").and_then(|v| v.to_str().ok()).is_some_and(|c| c.contains("event-stream"));
        let text = r.text().await.map_err(|e| CallError::Unsure(format!("réponse coupée ({})", e.without_url())))?;
        let msg = answer(&text, sse, id).ok_or_else(|| CallError::Unsure("réponse illisible".into()))?;
        if let Some(e) = msg.get("error") {
            return Err(CallError::Refused(e.get("message").and_then(Value::as_str).unwrap_or("erreur").to_string()));
        }
        Ok(msg.get("result").cloned().unwrap_or(Value::Null))
    }

    /// A tool's text; its own error (isError) is Refused.
    pub(crate) async fn call(&mut self, tool: &str, args: Value) -> Result<String, CallError> {
        let r = self.rpc("tools/call", json!({ "name": tool, "arguments": args })).await?;
        let text = r.get("content").and_then(Value::as_array).map(|c| c.iter().filter_map(|b| b.get("text").and_then(Value::as_str)).collect::<Vec<_>>().join("\n")).unwrap_or_default();
        if r.get("isError").and_then(Value::as_bool).unwrap_or(false) {
            return Err(CallError::Refused(text));
        }
        Ok(text)
    }

    pub(crate) async fn close(self) {
        if let Some(s) = &self.session {
            let mut r = self.http.delete(&self.url).header("Mcp-Session-Id", s);
            for (k, v) in &self.headers {
                r = r.header(k, v);
            }
            let _ = r.send().await;
        }
    }
}

/// The JSON-RPC answer with this id: a JSON body, or among an event
/// stream's `data:` lines.
pub fn answer(text: &str, sse: bool, id: u64) -> Option<Value> {
    if !sse {
        return serde_json::from_str(text).ok();
    }
    text.lines()
        .filter_map(|l| l.strip_prefix("data:"))
        .filter_map(|d| serde_json::from_str::<Value>(d.trim()).ok())
        .find(|m| m.get("id").and_then(Value::as_u64) == Some(id))
}

// ------------------------------------------------------------- the event

/// An overdue invoice, as compta_overdue_invoices gives it.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Invoice {
    pub id: i64,
    #[serde(rename = "ref")]
    pub reference: String,
    #[serde(default)]
    pub customer: String,
    #[serde(default)]
    pub email: String,
    pub due: String,
    #[serde(default)]
    pub days_late: i64,
    #[serde(default)]
    pub total_ttc: String,
    #[serde(default)]
    pub remaining: String,
}

#[derive(Deserialize)]
struct Overdue {
    invoices: Vec<Invoice>,
}

pub fn overdue(text: &str) -> Result<Vec<Invoice>, String> {
    serde_json::from_str::<Overdue>(text).map(|o| o.invoices).map_err(|e| format!("réponse inattendue de la comptabilité ({e})"))
}

/// An address to write to, as plain as it comes: one `@`, a dot after it,
/// no spaces, no list.
pub fn address(email: &str) -> Option<&str> {
    let e = email.trim();
    let (user, host) = e.split_once('@')?;
    let ok = !user.is_empty() && host.contains('.') && !host.starts_with('.') && !host.ends_with('.') && !host.contains('@') && !e.contains([' ', ',', ';', '<', '>']);
    ok.then_some(e)
}

/// YYYY-MM-DD -> DD.MM.YYYY.
pub(crate) fn date_ch(d: &str) -> String {
    let p: Vec<&str> = d.split('-').collect();
    match p[..] {
        [y, m, dd] => format!("{dd}.{m}.{y}"),
        _ => d.to_string(),
    }
}

/// The template with the invoice's fields: {client}, {facture}, {montant}
/// (total TTC), {reste}, {echeance} (DD.MM.YYYY), {jours} (days late).
pub fn fill(template: &str, i: &Invoice) -> String {
    template
        .replace("{client}", &i.customer)
        .replace("{facture}", &i.reference)
        .replace("{montant}", &i.total_ttc)
        .replace("{reste}", &i.remaining)
        .replace("{echeance}", &date_ch(&i.due))
        .replace("{jours}", &i.days_late.to_string())
}

/// What a pass does with an invoice it found.
#[derive(Debug, PartialEq)]
pub enum Plan {
    /// Already in the ledger for this reminder: nothing.
    Known,
    /// No address to write to: told, tried again next time.
    NoRecipient,
    Draft,
}

pub fn plan(i: &Invoice, known: &[i64]) -> Plan {
    if known.contains(&i.id) {
        Plan::Known
    } else if address(&i.email).is_none() {
        Plan::NoRecipient
    } else {
        Plan::Draft
    }
}

/// mail_draft's own errors that do not say nothing happened (mcp-mail's
/// 60 s bound, its worker lost): the draft may exist.
pub fn draft_unsure(e: &CallError) -> bool {
    match e {
        CallError::Unsure(_) => true,
        CallError::Refused(t) => t.contains("did not answer within") || t.starts_with("internal error"),
    }
}

/// The ids among `mail_accounts`' lines ("id: address (…)").
pub fn mailboxes(text: &str) -> Vec<String> {
    text.lines().filter_map(|l| l.split_once(": ").map(|(id, _)| id.trim().to_string())).filter(|id| !id.is_empty() && !id.contains(' ')).collect()
}

/// What a pass came to.
#[derive(Debug, Default)]
pub struct Report {
    /// Stopped before any invoice: why.
    pub blocked: Option<String>,
    pub drafted: Vec<String>,
    pub settled: Vec<String>,
    pub no_recipient: Vec<String>,
    pub failed: Vec<String>,
    pub unsure: Vec<String>,
    pub known: usize,
    pub mailbox: String,
}

impl Report {
    /// Nothing for the person in charge.
    pub fn quiet(&self) -> bool {
        self.blocked.is_none() && self.drafted.is_empty() && self.no_recipient.is_empty() && self.failed.is_empty() && self.unsure.is_empty()
    }

    pub fn summary(&self) -> String {
        if let Some(b) = &self.blocked {
            return format!("Bloquée : {b}");
        }
        let mut parts = Vec::new();
        match self.drafted.len() {
            0 => {}
            1 => parts.push(format!("1 brouillon de relance dans {} ({})", self.mailbox, self.drafted[0])),
            n => parts.push(format!("{n} brouillons de relance dans {} ({})", self.mailbox, self.drafted.join(", "))),
        }
        if !self.no_recipient.is_empty() {
            parts.push(format!("sans adresse du client : {}", self.no_recipient.join(", ")));
        }
        if !self.unsure.is_empty() {
            parts.push(format!("à vérifier dans les brouillons : {}", self.unsure.join(", ")));
        }
        if !self.failed.is_empty() {
            parts.push(format!("pas préparé : {}", self.failed.join(", ")));
        }
        if !self.settled.is_empty() {
            parts.push(format!("réglé entre-temps : {}", self.settled.join(", ")));
        }
        if parts.is_empty() {
            return "Aucune nouvelle facture échue à relancer.".into();
        }
        let mut s = parts.join(" ; ");
        if let Some(c) = s.get(..1) {
            s = c.to_uppercase() + &s[1..];
        }
        s + "."
    }

    /// The message left in the task's thread.
    pub fn text(&self) -> String {
        if let Some(b) = &self.blocked {
            return format!("**Relance bloquée** : {b}\n\nAucun brouillon n'a été préparé. Rien n'est envoyé.");
        }
        let mut out = String::new();
        let list = |title: &str, items: &[String]| if items.is_empty() { String::new() } else { format!("**{title}**\n{}\n\n", items.iter().map(|i| format!("- {i}")).collect::<Vec<_>>().join("\n")) };
        out += &list(&format!("Brouillons préparés dans {} (non envoyés : relisez-les et envoyez-les depuis votre messagerie)", self.mailbox), &self.drafted);
        out += &list("Pas d'adresse e-mail pour le client dans Dolibarr (rien n'est deviné : complétez la fiche, la prochaine vérification préparera le brouillon)", &self.no_recipient);
        out += &list("Résultat incertain : vérifiez le dossier Brouillons (ces factures ne seront pas reprises seules)", &self.unsure);
        out += &list("Pas préparé (sera retenté à la prochaine vérification)", &self.failed);
        out += &list("Réglé ou annulé avant la préparation : pas de brouillon", &self.settled);
        if out.is_empty() {
            out = "Aucune nouvelle facture échue à relancer.\n\n".into();
        }
        if self.known > 0 {
            out += &format!("{} facture(s) échue(s) déjà relancée(s) une première fois : rien de plus.", self.known);
        }
        out.trim_end().to_string()
    }
}

fn line(i: &Invoice) -> String {
    format!("{} · {} · reste {} · échue le {}", i.reference, if i.customer.is_empty() { "client ?" } else { &i.customer }, i.remaining, date_ch(&i.due))
}

/// One pass of the task `d` (its thread: `thread`).
async fn pass(app: &App, d: &Def, thread: Uuid, cancel: &CancellationToken) -> Report {
    let mut r = Report::default();
    let Some(mailbox) = d.mailbox.clone() else {
        r.blocked = Some(format!("aucune boîte n'est configurée. Ajoutez `mailbox: <boîte>` à l'en-tête de {} (les boîtes : celles que l'assistant liste avec mail_accounts).", d.path));
        return r;
    };
    r.mailbox = mailbox.clone();
    let mut mail = match Mcp::connect(app, &d.owner, "mail").await {
        Ok(m) => m,
        Err(e) => {
            r.blocked = Some(format!("la messagerie ne répond pas ({e})."));
            return r;
        }
    };
    match mail.call("mail_accounts", json!({})).await {
        Ok(t) if mailboxes(&t).contains(&mailbox) => {}
        Ok(_) => {
            r.blocked = Some(format!("la boîte « {mailbox} » n'existe pas ou {} ne peut pas l'utiliser. Corrigez `mailbox:` dans {}.", d.owner, d.path));
            mail.close().await;
            return r;
        }
        Err(e) => {
            r.blocked = Some(format!("la messagerie ne répond pas ({}).", e.text()));
            mail.close().await;
            return r;
        }
    }
    let mut compta = match Mcp::connect(app, &d.owner, "compta").await {
        Ok(m) => m,
        Err(e) => {
            r.blocked = Some(format!("la comptabilité ne répond pas ({e})."));
            mail.close().await;
            return r;
        }
    };
    let found = match compta.call("compta_overdue_invoices", json!({})).await.map_err(|e| e.text().to_string()).and_then(|t| overdue(&t)) {
        Ok(f) => f,
        Err(e) => {
            r.blocked = Some(format!("la comptabilité ne répond pas ({e})."));
            mail.close().await;
            compta.close().await;
            return r;
        }
    };
    let ids: Vec<i64> = found.iter().map(|i| i.id).collect();
    let known: Vec<i64> = match sqlx::query_scalar("select invoice_id from wgd_agent.reminders where reminder = $1 and invoice_id = any($2)").bind(REMINDER).bind(&ids).fetch_all(app.db.pool()).await {
        Ok(k) => k,
        Err(e) => {
            tracing::error!("reminders: {e:#}");
            r.blocked = Some("erreur interne (base de données).".into());
            mail.close().await;
            compta.close().await;
            return r;
        }
    };
    let subject = d.subject.clone().unwrap_or_else(|| DEFAULT_SUBJECT.into());
    for i in found {
        if cancel.is_cancelled() {
            break;
        }
        match plan(&i, &known) {
            Plan::Known => {
                r.known += 1;
                continue;
            }
            Plan::NoRecipient => {
                r.no_recipient.push(line(&i));
                continue;
            }
            Plan::Draft => {}
        }
        if let Err(e) = prepare(app, d, thread, &mailbox, &subject, &i, &mut compta, &mut mail, &mut r).await {
            tracing::error!(invoice = i.id, "reminder: {e:#}");
            r.failed.push(format!("{} (erreur interne)", line(&i)));
        }
    }
    mail.close().await;
    compta.close().await;
    r
}

/// One invoice: claimed, read again, drafted (or not), its row says so.
#[allow(clippy::too_many_arguments)]
async fn prepare(app: &App, d: &Def, thread: Uuid, mailbox: &str, subject: &str, i: &Invoice, compta: &mut Mcp, mail: &mut Mcp, r: &mut Report) -> anyhow::Result<()> {
    let db = app.db.pool();
    let to = address(&i.email).unwrap_or_default().to_string();
    let claimed = sqlx::query(
        "insert into wgd_agent.reminders (invoice_id, reminder, invoice_ref, status, task, thread_id, mailbox, recipient) values ($1, $2, $3, 'preparing', $4, $5, $6, $7) on conflict do nothing",
    )
    .bind(i.id)
    .bind(REMINDER)
    .bind(&i.reference)
    .bind(d.key())
    .bind(thread)
    .bind(mailbox)
    .bind(&to)
    .execute(db)
    .await?
    .rows_affected();
    if claimed == 0 {
        r.known += 1;
        return Ok(());
    }
    let set = |status: &'static str, detail: Option<String>| async move {
        sqlx::query("update wgd_agent.reminders set status = $3, detail = $4, updated_at = now() where invoice_id = $1 and reminder = $2").bind(i.id).bind(REMINDER).bind(status).bind(detail).execute(db).await
    };
    let free = || async move { sqlx::query("delete from wgd_agent.reminders where invoice_id = $1 and reminder = $2 and status = 'preparing'").bind(i.id).bind(REMINDER).execute(db).await };
    // Read again just before: paid or cancelled since the list, no draft.
    let now = match compta.call("compta_overdue_invoices", json!({ "id": i.id })).await.map_err(|e| e.text().to_string()).and_then(|t| overdue(&t)) {
        Ok(v) => v.into_iter().find(|x| x.id == i.id),
        Err(e) => {
            free().await?;
            r.failed.push(format!("{} (comptabilité : {e})", line(i)));
            return Ok(());
        }
    };
    let Some(now) = now else {
        set("settled", None).await?;
        r.settled.push(line(i));
        return Ok(());
    };
    // The customer's figures as they are now (a part paid meanwhile).
    let now = Invoice { email: i.email.clone(), ..now };
    let args = json!({ "account": mailbox, "to": [to], "subject": fill(subject, &now), "body": fill(&d.body, &now) });
    // In the journal of sensitive actions (journal.rs): asked by the task's
    // owner, running until the mail server answers (a restart: unknown).
    let call = format!("relance:{}:{REMINDER}", i.id);
    let entry = crate::journal::entry("mail_draft", args.as_object()).map(|e| crate::journal::Entry { action: "Brouillon de relance".into(), reference: Some(format!("facture {}", now.reference)), ..e });
    if let Some(e) = &entry {
        crate::journal::start(app, thread, &call, &d.owner, e).await;
    }
    let result = mail.call("mail_draft", args).await;
    if entry.is_some() {
        let (state, detail) = journaled(&result);
        crate::journal::end(app, thread, &call, state, &format!("{detail} · relance automatique, tâche « {} »", d.title)).await;
    }
    match result {
        Ok(_) => {
            set("drafted", None).await?;
            r.drafted.push(line(&now));
        }
        Err(e) if draft_unsure(&e) => {
            set("uncertain", Some(e.text().chars().take(300).collect())).await?;
            r.unsure.push(line(&now));
        }
        Err(e) => {
            free().await?;
            r.failed.push(format!("{} (messagerie : {})", line(&now), e.text().chars().take(200).collect::<String>()));
        }
    }
    Ok(())
}

/// A draft's call as the journal reads it: saved, refused, or maybe saved
/// (draft_unsure: never told as done, nor as not done).
pub fn journaled(result: &Result<String, CallError>) -> (&'static str, String) {
    match result {
        Ok(t) => crate::journal::outcome("mail_draft", Ok((false, t))),
        Err(e) if draft_unsure(e) => crate::journal::outcome("mail_draft", Err((-32603, e.text()))),
        Err(e) => crate::journal::outcome("mail_draft", Ok((true, e.text()))),
    }
}

/// A pass of `d` in its thread (schedule.rs started it): a run row like
/// any task's, the report as the thread's answer, its owner told unless
/// there was nothing.
pub async fn run(app: Arc<App>, thread: Uuid, d: Def, live: Arc<Live>, cancel: CancellationToken, trigger: &'static str) {
    let task = match crate::tasks::begin(&app, thread, &d.owner, trigger, &live, &cancel).await {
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
    let report = pass(&app, &d, thread, &cancel).await;
    let m = Message::assistant().with_text(report.text()).with_generated_id_if_missing();
    match app.db.add_messages(thread, std::slice::from_ref(&m)).await {
        Ok(()) => {
            if let Some(v) = crate::view::message(&m) {
                live.send("message", v);
            }
        }
        Err(e) => tracing::warn!(%thread, "report: {e:#}"),
    }
    let summary = report.summary();
    let outcome = match (&report.blocked, cancel.is_cancelled()) {
        (_, true) => Outcome { status: "cancelled", summary: Some(summary), ..Default::default() },
        (Some(_), _) => Outcome { status: "failed", reason: Some(summary.clone()), error: Some(summary.clone()), summary: Some(summary), ..Default::default() },
        (None, _) => Outcome { status: "done", summary: Some(summary), quiet: report.quiet(), ..Default::default() },
    };
    tracing::info!(%thread, task = d.key(), status = outcome.status, drafted = report.drafted.len(), "event pass");
    {
        // Messages written meanwhile: kept in the thread (as a run does).
        let mut q = live.steer.lock().await;
        let left: Vec<Message> = q.drain(..).map(Message::with_steer).collect();
        if !left.is_empty() {
            match app.db.add_messages(thread, &left).await {
                Ok(()) => left.iter().filter_map(crate::view::message).for_each(|v| live.send("message", v)),
                Err(e) => tracing::warn!(%thread, "queued messages: {e:#}"),
            }
        }
        task.finish(outcome.clone()).await;
        live.running.store(false, Ordering::SeqCst);
    }
    live.send("run", match outcome.status {
        "failed" => json!({ "status": "failed", "error": outcome.error, "reason": outcome.reason }),
        s => json!({ "status": s }),
    });
}

/// At start, a thread a restart cut (tasks.rs): an event's pass? Its rows
/// still being prepared become `uncertain` (the draft may exist).
pub async fn on_restart(app: &App, thread: Uuid) -> anyhow::Result<bool> {
    let row = sqlx::query("select event from wgd_agent.threads where id = $1").bind(thread).fetch_optional(app.db.pool()).await?;
    if !row.is_some_and(|r| r.get::<Option<String>, _>("event").is_some()) {
        return Ok(false);
    }
    sqlx::query("update wgd_agent.reminders set status = 'uncertain', detail = 'coupé par un redémarrage', updated_at = now() where thread_id = $1 and status = 'preparing'").bind(thread).execute(app.db.pool()).await?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inv(id: i64, email: &str) -> Invoice {
        Invoice { id, reference: format!("FA2612-{id:04}"), customer: "Boulangerie Dupont".into(), email: email.into(), due: "2026-11-30".into(), days_late: 12, total_ttc: "1200.00".into(), remaining: "700.00".into() }
    }

    #[test]
    fn reads_the_overdue_list() {
        let t = r#"{"today":"2026-12-12","invoices":[{"id":7,"ref":"FA2612-0007","customer_id":"3","customer":"Dupont","email":"a@b.ch","due":"2026-11-30","days_late":12,"total_ttc":"1200.00","remaining":"700.00"}]}"#;
        let v = overdue(t).unwrap();
        assert_eq!(v.len(), 1);
        assert_eq!((v[0].id, v[0].reference.as_str(), v[0].remaining.as_str()), (7, "FA2612-0007", "700.00"));
        assert!(overdue("no invoices found").is_err(), "a text answer is not guessed at");
        assert!(overdue(r#"{"today":"x","invoices":[]}"#).unwrap().is_empty());
    }

    #[test]
    fn one_draft_per_invoice_and_reminder() {
        assert_eq!(plan(&inv(7, "compta@dupont.ch"), &[]), Plan::Draft);
        assert_eq!(plan(&inv(7, "compta@dupont.ch"), &[3, 7]), Plan::Known, "seen again: nothing more");
        assert_eq!(plan(&inv(8, ""), &[]), Plan::NoRecipient, "no address: told, not guessed");
        assert_eq!(plan(&inv(8, "dupont"), &[]), Plan::NoRecipient);
        assert_eq!(plan(&inv(8, "a@b.ch, c@d.ch"), &[]), Plan::NoRecipient, "a list is not one recipient");
        assert_eq!(plan(&inv(8, "a@b.ch"), &[8]), Plan::Known, "known first: no second draft even if the address changed");
    }

    #[test]
    fn addresses() {
        assert_eq!(address(" compta@dupont.ch "), Some("compta@dupont.ch"));
        for bad in ["", "dupont", "@dupont.ch", "a@dupont", "a@.ch", "a@b.ch.", "a b@c.ch", "<a@b.ch>", "a@b@c.ch"] {
            assert_eq!(address(bad), None, "{bad}");
        }
    }

    #[test]
    fn template() {
        let i = inv(7, "a@b.ch");
        assert_eq!(fill("Bonjour {client}, la facture {facture} ({montant}) échue le {echeance} ({jours} jours) : reste {reste}. {autre}", &i), "Bonjour Boulangerie Dupont, la facture FA2612-0007 (1200.00) échue le 30.11.2026 (12 jours) : reste 700.00. {autre}");
        assert_eq!(fill(DEFAULT_SUBJECT, &i), "Rappel : facture FA2612-0007 échue le 30.11.2026");
    }

    #[test]
    fn unsure_drafts_are_not_retried() {
        assert!(draft_unsure(&CallError::Unsure("coupé".into())));
        assert!(draft_unsure(&CallError::Refused("the mail server did not answer within 60 s".into())));
        assert!(draft_unsure(&CallError::Refused("internal error: panicked".into())));
        assert!(!draft_unsure(&CallError::Refused("no mailbox \"x\" for ana".into())));
    }

    #[test]
    fn drafts_in_the_journal() {
        let (s, d) = journaled(&Ok("Draft saved in compta / Drafts (not sent):\n\nFrom: c@a.ch\nTo: x@y.ch\n\nBonjour CORPS".into()));
        assert_eq!((s, d.as_str()), ("executed", "Draft saved in compta / Drafts (not sent):"), "the first line only, never the preview");
        assert_eq!(journaled(&Err(CallError::Refused("the mail server did not answer within 60 s".into()))).0, "unknown");
        assert_eq!(journaled(&Err(CallError::Unsure("coupé".into()))).0, "unknown");
        assert_eq!(journaled(&Err(CallError::Refused("no mailbox \"x\" for ana".into()))).0, "failed");
    }

    #[test]
    fn answers_json_or_event_stream() {
        assert_eq!(answer(r#"{"jsonrpc":"2.0","id":2,"result":{}}"#, false, 2).unwrap()["id"], 2);
        let sse = "event: message\ndata: {\"jsonrpc\":\"2.0\",\"method\":\"notifications/progress\"}\n\nid: 1\ndata: {\"jsonrpc\":\"2.0\",\"id\":3,\"result\":{\"content\":[]}}\n\n";
        assert!(answer(sse, true, 3).unwrap().get("result").is_some());
        assert!(answer(sse, true, 4).is_none());
    }

    #[test]
    fn mailbox_ids() {
        let t = "compta: compta@atelier.ch (shared by the team; read, drafts, send)\nana: ana@atelier.ch (personal; read and drafts only)";
        assert_eq!(mailboxes(t), vec!["compta", "ana"]);
        assert!(mailboxes("no mailbox is connected for you (the wagudesk operator adds them)").is_empty());
    }

    #[test]
    fn reports() {
        let quiet = Report { known: 2, mailbox: "compta".into(), ..Default::default() };
        assert!(quiet.quiet(), "nothing new: no notification");
        assert_eq!(quiet.summary(), "Aucune nouvelle facture échue à relancer.");
        let r = Report { drafted: vec!["FA-1".into()], no_recipient: vec!["FA-2".into()], mailbox: "compta".into(), ..Default::default() };
        assert!(!r.quiet());
        assert_eq!(r.summary(), "1 brouillon de relance dans compta (FA-1) ; sans adresse du client : FA-2.");
        let b = Report { blocked: Some("aucune boîte".into()), ..Default::default() };
        assert!(!b.quiet());
        assert!(b.text().contains("Rien n'est envoyé"));
    }

    #[test]
    fn task_header() {
        let def = |t: &str| crate::schedule::parse("tasks/relances.md", t, None);
        let d = def("---\nschedule: 0 8 * * 1-5\nowner: ana\nevent: facture-echue\nmailbox: compta\nsubject: Rappel {facture}\n---\nBonjour {client},\n").unwrap();
        assert_eq!((d.event.as_deref(), d.mailbox.as_deref(), d.subject.as_deref()), (Some("facture-echue"), Some("compta"), Some("Rappel {facture}")));
        let d = def("---\nschedule: 0 8 * * *\nowner: ana\nevent: facture-echue\n---\nBonjour\n").unwrap();
        assert_eq!(d.mailbox, None, "no mailbox: accepted, the pass says it is blocked");
        assert!(def("---\nschedule: 0 8 * * *\nowner: ana\nevent: nouveau-mail\n---\nx\n").unwrap_err().contains("not an event"));
        assert!(def("---\nschedule: 0 8 * * *\nowner: ana\nmailbox: compta\n---\nx\n").unwrap_err().contains("go with an event"));
    }
}
