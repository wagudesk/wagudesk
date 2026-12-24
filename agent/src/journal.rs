//! The journal of sensitive actions (docs/BACKLOG.md 10): one place that
//! answers « who asked, who approved, what happened? » for the site's
//! publications, mail sends, DNS changes, accounting writes, the personal
//! API tokens made and revoked (tokens.rs, kind `api`), and the
//! team's model and credit and the web requests that are not plain reads,
//! and the pull requests opened on GitHub (github.rs, docs/BACKLOG.md 13)
//! and merged (merge.rs, « Merge d'une pull request »).
//!
//! What is journaled (`entry`): a call matching one of the default rules of
//! the gate (tools::DEFAULT_ASK, the confirming call of the two-call tools),
//! a web request other than GET or a pull request opened (`github_pr_open`,
//! « Ouverture d'une pull request »), whatever the team's rules say: a team
//! that stops asking for a tool still has its calls journaled, « sans
//! confirmation ». The memory's changes are not: they have their own
//! history (the page « Mémoire »). A mail draft (`mail_draft`) is
//! journaled too, « Brouillon de mail »: nothing is sent and nothing asks,
//! « exécuté » once saved; the reminders' drafts (dunning.rs, without the
//! model) as « Brouillon de relance », asked by the task's owner.
//! An export of conversations as trajectories (trajectory.rs,
//! docs/BACKLOG.md 24): « Export de trajectoires », one entry per
//! conversation, asked and approved by who exported (her consent).
//!
//! Hooked where every call passes, not per tool:
//! - the gate's answer (api.rs `gate`, `close_gates`): « refusé », or
//!   approved (who, when) and waiting to run;
//! - the call itself (tools.rs `Source::decorate`): running, then
//!   « exécuté », « échoué » or « résultat inconnu » (`outcome`);
//! - the run's end (tasks.rs `Run::finish`) and a restart (`recover`): a
//!   call still running, or approved and never run, is « résultat inconnu »,
//!   never a success. A later run of that call writes over it.
//!
//! Kept: the date, the requester (the member whose run it was: the
//! thread's owner, or a participant of a shared thread, docs/BACKLOG.md 09),
//! the approver (who answered the gate), the action, its target and the
//! object's reference, from a short list of each tool's arguments (never a
//! mail's body, a code, a payload), and the first line of the result. Any
//! of them that looks like a secret (wgd_secrets) is masked. Kept
//! JOURNAL_DAYS (365), with the thread deleted or the member gone.
//!
//! Who reads it (GET /api/v1/journal, and as a file GET
//! /api/v1/journal.csv): an admin, the whole team's; a member, the actions
//! that concern her (SEES): asked for or approved by her, done in her own
//! threads, in a thread shared with her (while it is), or by a team task
//! she is in charge of now. The conversation is linked for who may open
//! it (its owner, its invitees while shared).

use crate::tools::{DEFAULT_ASK, asks};
use crate::{App, Member};
use axum::{
    Json, Router,
    extract::{Query, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::get,
};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use sqlx::Row;
use sqlx::postgres::PgRow;
use std::sync::Arc;
use uuid::Uuid;

pub const SCHEMA: &str = r#"
create table if not exists wgd_agent.journal (
  id uuid primary key,
  thread_id uuid not null,
  call_id text not null,
  kind text not null,
  tool text not null,
  action text not null,
  target text,
  reference text,
  requester text not null,
  origin text not null default 'chat',
  approver text,
  asked boolean not null default false,
  state text not null,
  detail text,
  created_at timestamptz not null default now(),
  decided_at timestamptz,
  started_at timestamptz,
  ended_at timestamptz,
  unique (thread_id, call_id)
);
create index if not exists journal_at on wgd_agent.journal (created_at desc);
create index if not exists journal_people on wgd_agent.journal (requester, approver);
create index if not exists journal_open on wgd_agent.journal (thread_id) where state in ('approved', 'running');
"#;

/// The web requests that may change something (the gate always asks them).
const WEB_RULE: &str = "http_fetch+method!=GET";
const JOURNAL_DAYS: i32 = 365;
const LIST_MAX: i64 = 100;
const TEXT_MAX: usize = 300;

/// The states. `approved` and `running` are « en cours »; the four others
/// are where an entry ends.
pub const STATES: &[&str] = &["approved", "running", "refused", "executed", "failed", "unknown"];
pub const KINDS: &[&str] = &["site", "mail", "dns", "compta", "llm", "web", "github", "api", "export"];

/// A journaled call, as it will be read.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub kind: &'static str,
    /// The tool's own name (no server prefix).
    pub tool: String,
    pub action: String,
    pub target: String,
    pub reference: Option<String>,
}

fn short(name: &str) -> &str {
    name.split_once("__").map_or(name, |(_, t)| t)
}

/// A string argument, trimmed (numbers as written).
fn arg(a: Option<&Map<String, Value>>, k: &str) -> Option<String> {
    let v = a?.get(k)?;
    let s = match v {
        Value::String(s) => s.trim().to_string(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        _ => return None,
    };
    (!s.is_empty()).then_some(s)
}

fn list(a: Option<&Map<String, Value>>, k: &str) -> Vec<String> {
    a.and_then(|m| m.get(k)).and_then(Value::as_array).map(|v| v.iter().filter_map(Value::as_str).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()).unwrap_or_default()
}

/// At most `n` characters, on one line.
fn cut(s: &str, n: usize) -> String {
    let one: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.chars().count() <= n {
        return one;
    }
    format!("{}…", one.chars().take(n.saturating_sub(1)).collect::<String>())
}

/// What looks like a secret is not kept.
pub fn masked(s: &str) -> String {
    match wgd_secrets::secret(s) {
        Some(what) => format!("[masqué : {}]", match what {
            "an IBAN" => "un IBAN",
            "a private key (PEM)" => "une clé privée",
            "a password (key = value)" => "un mot de passe",
            _ => "une clé ou un jeton",
        }),
        None => s.to_string(),
    }
}

/// A web address as kept: its host only (a path or query may carry a token).
fn host(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let auth = rest.split(['/', '?', '#']).next().unwrap_or("");
    auth.rsplit_once('@').map_or(auth, |(_, h)| h).to_string()
}

/// The sum of a document's lines (qty × unit price), without VAT.
fn lines_total(a: Option<&Map<String, Value>>) -> Option<(usize, f64)> {
    let lines = a?.get("lines")?.as_array()?;
    let total = lines.iter().map(|l| l.get("qty").and_then(Value::as_f64).unwrap_or(0.0) * l.get("unit_price").and_then(Value::as_f64).unwrap_or(0.0)).sum();
    Some((lines.len(), total))
}

/// Whether this call is journaled, and how it reads.
pub fn entry(name: &str, args: Option<&Map<String, Value>>) -> Option<Entry> {
    let tool = short(name).to_string();
    // A mail draft: nothing is sent and nothing asks, but it lands in a
    // mailbox, maybe one the team shares (journaled since 2026-12-12).
    if !["mail_draft", "github_pr_open", "github_pr_merge", "wagudesk_release"].contains(&tool.as_str()) && !DEFAULT_ASK.iter().chain([&WEB_RULE]).any(|r| asks(r, name, args)) {
        return None;
    }
    let a = args;
    let s = |k: &str| arg(a, k);
    let or = |k: &str, d: &str| arg(a, k).unwrap_or_else(|| d.to_string());
    let zone = s("zone").map(|z| format!(" ({z})")).unwrap_or_default();
    let (kind, action, target, reference): (&'static str, &str, String, Option<String>) = match tool.as_str() {
        "proposal_publish" => ("site", "Publication du site", format!("proposition {}", or("proposal", "?")), s("proposal")),
        "mail_send" | "mail_draft" => {
            let mut to = list(a, "to");
            let cc = list(a, "cc");
            if to.is_empty() && s("reply_to_uid").is_some() {
                to.push("l'expéditeur du message".into());
            }
            let mut t = format!("à {}", if to.is_empty() { "?".into() } else { to.join(", ") });
            if !cc.is_empty() {
                t.push_str(&format!(" (cc {})", cc.join(", ")));
            }
            if let Some(subj) = s("subject") {
                t.push_str(&format!(" · objet « {} »", cut(&subj, 80)));
            }
            let draft = tool == "mail_draft";
            if let Some(acc) = s("account") {
                t.push_str(&format!(" · {} {acc}", if draft { "dans" } else { "depuis" }));
            }
            let what = if draft { "Brouillon de mail" } else { "Envoi d'un mail" };
            ("mail", what, t, s("reply_to_uid").map(|u| format!("réponse au message {u}")))
        }
        "dns_add" => ("dns", "Ajout d'un enregistrement DNS", format!("{} {} → {}{zone}", or("type", "?").to_uppercase(), or("name", "?"), or("target", "?")), s("zone")),
        "dns_update" => {
            let mut t = format!("enregistrement #{}{zone}", or("id", "?"));
            if let Some(v) = s("target") {
                t.push_str(&format!(" → {v}"));
            }
            if let Some(v) = s("ttl") {
                t.push_str(&format!(", TTL {v}"));
            }
            ("dns", "Modification d'un enregistrement DNS", t, s("id").map(|i| format!("#{i}")))
        }
        "dns_delete" => ("dns", "Suppression d'un enregistrement DNS", format!("enregistrement #{}{zone}", or("id", "?")), s("id").map(|i| format!("#{i}"))),
        "compta_create_thirdparty" => ("compta", "Création d'un client", or("name", "?"), None),
        "compta_create_proposal" | "compta_create_invoice" => {
            let mut t = format!("client #{}", or("thirdparty_id", "?"));
            if let Some((n, total)) = lines_total(a).filter(|(n, _)| *n > 0) {
                t.push_str(&format!(", {n} ligne{}, {total:.2} HT", if n > 1 { "s" } else { "" }));
            }
            if let Some(p) = s("from_proposal_id") {
                t.push_str(&format!(", depuis le devis #{p}"));
            }
            let what = if tool == "compta_create_proposal" { "Création d'un devis" } else { "Création d'une facture" };
            ("compta", what, t, s("thirdparty_id").map(|i| format!("client #{i}")))
        }
        "compta_validate_proposal" => ("compta", "Validation d'un devis", format!("devis #{}", or("id", "?")), s("id").map(|i| format!("devis #{i}"))),
        "compta_close_proposal" => {
            let signed = a.and_then(|m| m.get("signed")).and_then(Value::as_bool).unwrap_or(false);
            ("compta", "Clôture d'un devis", format!("devis #{}, {}", or("id", "?"), if signed { "signé" } else { "refusé" }), s("id").map(|i| format!("devis #{i}")))
        }
        "compta_validate_invoice" => ("compta", "Validation d'une facture", format!("facture #{}", or("id", "?")), s("id").map(|i| format!("facture #{i}"))),
        "compta_add_payment" => {
            let mut t = format!("facture #{}", or("invoice_id", "?"));
            match s("amount") {
                Some(x) => t.push_str(&format!(", {x}")),
                None => t.push_str(", le solde"),
            }
            if let Some(d) = s("date") {
                t.push_str(&format!(", le {d}"));
            }
            ("compta", "Paiement enregistré", t, s("invoice_id").map(|i| format!("facture #{i}")))
        }
        "llm_use_model" => ("llm", "Changement de modèle", or("model", "?"), None),
        "llm_add_credit" => {
            let t = match (s("pack"), s("usd")) {
                (Some(p), _) => format!("pack {p}"),
                (None, Some(u)) => format!("{u} USD"),
                _ => "?".into(),
            };
            ("llm", "Achat de crédit", t, None)
        }
        "http_fetch" => ("web", "Requête web", format!("{} {}", or("method", "GET").to_uppercase(), host(&or("url", "?"))), None),
        "github_pr_open" => {
            let mut t = format!("dépôt {}, branche {}", or("repo", "?"), or("branch", "?"));
            if let Some(title) = s("title") {
                t.push_str(&format!(" · « {} »", cut(&title, 80)));
            }
            ("github", "Ouverture d'une pull request", t, s("branch"))
        }
        // wagudesk itself (release_tool.rs): the commit put in production.
        "wagudesk_release" => {
            let c = or("commit", "?");
            ("github", "Mise en production", format!("wagudesk, commit {}", c.chars().take(7).collect::<String>()), s("commit"))
        }
        "github_pr_merge" => {
            let sha: String = or("sha", "?").chars().take(12).collect();
            ("github", "Merge d'une pull request", format!("dépôt {}, pull request #{} · commit {sha}", or("repo", "?"), or("number", "?")), s("number").map(|n| format!("#{n}")))
        }
        _ => ("autre", "Action", String::new(), None),
    };
    let action = if kind == "autre" { tool.clone() } else { action.to_string() };
    Some(Entry { kind, tool, action, target: masked(&cut(&target, TEXT_MAX)), reference: reference.map(|r| masked(&cut(&r, 120))) })
}

/// How a tool says it did it (the start of its answer). The two-call tools
/// answer a confirming call whose code no longer matches with the change
/// to show again: nothing was done, whatever the gate said.
fn success_prefixes(tool: &str) -> Option<&'static [&'static str]> {
    Some(match tool {
        "proposal_publish" => &["published "],
        "mail_send" => &["Sent from "],
        "mail_draft" => &["Draft saved in "],
        "dns_add" => &["Added:"],
        "dns_update" => &["Changed:"],
        "dns_delete" => &["Deleted:"],
        "compta_create_thirdparty" => &["created:"],
        "compta_create_proposal" => &["draft quote created"],
        "compta_create_invoice" => &["draft invoice created"],
        "compta_validate_proposal" | "compta_validate_invoice" => &["validated:"],
        "compta_close_proposal" => &["closed:"],
        "compta_add_payment" => &["payment recorded:"],
        "llm_use_model" | "llm_add_credit" => &["Done:", "Payment page"],
        // Opened now, or the one already open (said in the first line).
        "github_pr_open" => &["Pull request #"],
        // The workflow started (its run follows on the card).
        "wagudesk_release" => &["Release started:"],
        "github_pr_merge" => &["Merged pull request #"],
        // Any answer: the request was made (its HTTP status is in it).
        "http_fetch" => return None,
        _ => &[],
    })
}

/// The answers that say nothing was done.
const NOT_DONE: &[&str] = &["Not sent", "Nothing to change", "Already in use", "not done"];

/// How a call ended: (state, detail). `result`: the call's answer, Ok(is
/// error, its text), or Err(MCP error code, message) when there is none
/// (a timeout, the connection lost: maybe done, maybe not).
pub fn outcome(tool: &str, result: Result<(bool, &str), (i32, &str)>) -> (&'static str, String) {
    // An answer's first line; a success's first two (a header, then what was
    // made: « draft invoice created: » / « #77 … »). Never more: what follows
    // may quote a mail's body (a stale code's answer shows the message again).
    let lines = |t: &str, n: usize| masked(&cut(&t.lines().filter(|l| !l.trim().is_empty()).take(n).collect::<Vec<_>>().join(" — "), 200));
    let first = |t: &str| lines(t, 1);
    match result {
        // Refused by the MCP layer before the tool ran: not done.
        Err((code, m)) if code == -32601 || code == -32602 => ("failed", format!("Refusé par le serveur : {}", first(m))),
        Err((_, m)) => ("unknown", format!("Pas de réponse du serveur ({}) : l'action a pu être faite ou non. Vérifiez avant de la refaire.", first(m))),
        Ok((true, t)) => ("failed", format!("Erreur : {}", first(t))),
        Ok((false, t)) => {
            let text = t.trim_start();
            match success_prefixes(tool) {
                // A web answer: its first line only (the page's text follows).
                None => ("executed", first(text)),
                // A draft's second line is already the message (its preview).
                Some(p) if p.iter().any(|p| text.starts_with(p)) => ("executed", lines(text, if tool == "mail_draft" { 1 } else { 2 })),
                Some(_) if NOT_DONE.iter().any(|n| text.starts_with(n)) || text.contains("confirmed: true") => ("failed", format!("Rien n'a été fait : {}", first(text))),
                Some(_) => ("unknown", format!("Réponse non reconnue : {}", first(text))),
            }
        }
    }
}

/// Insert or update the entry of (thread, call): its details on insert,
/// and what `set` says either way.
pub(crate) async fn upsert(app: &App, thread: Uuid, call: &str, requester: &str, e: &Entry, state: &str, approver: Option<&str>, asked: bool, detail: Option<&str>, started: bool) -> anyhow::Result<()> {
    sqlx::query(
        "insert into wgd_agent.journal (id, thread_id, call_id, kind, tool, action, target, reference, requester, origin, approver, asked, state, detail, decided_at, started_at)
         select $1, $2, $3, $4, $5, $6, $7, $8, $9, coalesce(t.kind, 'chat'), $10, $11, $12, $13,
                case when $11 then now() end, case when $14 then now() end
         from (select 1) one left join wgd_agent.threads t on t.id = $2
         on conflict (thread_id, call_id) do update set
           state = excluded.state,
           approver = coalesce(excluded.approver, wgd_agent.journal.approver),
           asked = wgd_agent.journal.asked or excluded.asked,
           detail = excluded.detail,
           decided_at = coalesce(excluded.decided_at, wgd_agent.journal.decided_at),
           started_at = coalesce(excluded.started_at, wgd_agent.journal.started_at),
           ended_at = null",
    )
    .bind(Uuid::new_v4())
    .bind(thread)
    .bind(call)
    .bind(e.kind)
    .bind(&e.tool)
    .bind(&e.action)
    .bind(&e.target)
    .bind(&e.reference)
    .bind(requester)
    .bind(approver)
    .bind(asked)
    .bind(state)
    .bind(detail)
    .bind(started)
    .execute(app.db.pool())
    .await?;
    Ok(())
}

/// The gate's answer to a call (`args`: the call's, as the gate showed
/// it), asked by `requester` (whose run it is): refused, or approved by
/// `who` and waiting to run. `why`: a refusal that was not a click (the
/// member wrote instead, her access was taken back).
#[allow(clippy::too_many_arguments)]
pub async fn decide(app: &App, thread: Uuid, call: &str, name: &str, args: Option<&Map<String, Value>>, requester: &str, who: &str, allow: bool, why: Option<&str>) {
    let Some(e) = entry(name, args) else { return };
    let (state, detail) = if allow { ("approved", None) } else { ("refused", why) };
    if let Err(err) = upsert(app, thread, call, requester, &e, state, Some(who), true, detail, false).await {
        tracing::warn!(%thread, call, "journal: {err:#}");
    }
}

/// An action outside any conversation (tokens.rs: a personal API token
/// made or revoked, origin `page`): done at once, no thread. `approver`:
/// who did it (None: wagudesk itself, e.g. for a member gone).
#[allow(clippy::too_many_arguments)]
pub async fn note(app: &App, kind: &str, tool: &str, action: &str, target: &str, reference: &str, requester: &str, approver: Option<&str>, detail: Option<&str>) {
    let r = sqlx::query(
        "insert into wgd_agent.journal (id, thread_id, call_id, kind, tool, action, target, reference, requester, origin, approver, asked, state, detail, decided_at, started_at, ended_at)
         values ($1, $2, $3, $4, $5, $6, $7, $8, $9, 'page', $10, false, 'executed', $11, now(), now(), now())",
    )
    .bind(Uuid::new_v4())
    .bind(Uuid::nil())
    .bind(format!("{tool}:{}", Uuid::new_v4()))
    .bind(kind)
    .bind(tool)
    .bind(action)
    .bind(masked(&cut(target, TEXT_MAX)))
    .bind(masked(&cut(reference, 120)))
    .bind(requester)
    .bind(approver)
    .bind(detail)
    .execute(app.db.pool())
    .await;
    if let Err(err) = r {
        tracing::warn!(tool, requester, "journal: {err:#}");
    }
}

/// The call starts (tools.rs, once the gate let it through).
pub async fn start(app: &App, thread: Uuid, call: &str, owner: &str, e: &Entry) {
    if let Err(err) = upsert(app, thread, call, owner, e, "running", None, false, None, true).await {
        tracing::warn!(%thread, call, "journal: {err:#}");
    }
}

/// An action the person did herself in the page, after its confirmation
/// there (browser.rs: a form she sends): asked for and approved by her.
pub async fn approve(app: &App, thread: Uuid, call: &str, who: &str) {
    let r = sqlx::query("update wgd_agent.journal set approver = $3, asked = true, decided_at = now() where thread_id = $1 and call_id = $2")
        .bind(thread)
        .bind(call)
        .bind(who)
        .execute(app.db.pool())
        .await;
    if let Err(err) = r {
        tracing::warn!(%thread, call, "journal: {err:#}");
    }
}

/// The call ended: how (`outcome`).
pub async fn end(app: &App, thread: Uuid, call: &str, state: &str, detail: &str) {
    let r = sqlx::query("update wgd_agent.journal set state = $3, detail = $4, ended_at = now() where thread_id = $1 and call_id = $2")
        .bind(thread)
        .bind(call)
        .bind(state)
        .bind(detail)
        .execute(app.db.pool())
        .await;
    if let Err(err) = r {
        tracing::warn!(%thread, call, "journal: {err:#}");
    }
}

const CUT: &str = "L'exécution a été interrompue avant sa réponse : l'action a pu être faite ou non. Vérifiez avant de la refaire.";
const NEVER_RAN: &str = "Approuvée, mais la tâche s'est arrêtée avant de la lancer.";
const RESTART: &str = "Le serveur a redémarré pendant l'action : elle a pu être faite ou non. Vérifiez avant de la refaire.";

/// A call dropped before its answer (stopped, the run cut): unknown.
pub fn dropped(app: Arc<App>, thread: Uuid, call: String) {
    if let Ok(h) = tokio::runtime::Handle::try_current() {
        h.spawn(async move { settle_call(&app, thread, &call).await });
    }
}

async fn settle_call(app: &App, thread: Uuid, call: &str) {
    let r = sqlx::query("update wgd_agent.journal set state = 'unknown', detail = $3, ended_at = now() where thread_id = $1 and call_id = $2 and state = 'running'")
        .bind(thread)
        .bind(call)
        .bind(CUT)
        .execute(app.db.pool())
        .await;
    if let Err(err) = r {
        tracing::warn!(%thread, call, "journal: {err:#}");
    }
}

/// A run of `thread` ended: a call still running has no known result;
/// one approved and never run either, unless the run waits for another
/// answer (`waiting`: it runs with the others once they are given).
pub async fn settle(app: &App, thread: Uuid, waiting: bool) {
    let r = sqlx::query(
        "update wgd_agent.journal set state = 'unknown', ended_at = now(),
           detail = case when state = 'running' then $2 else $3 end
         where thread_id = $1 and (state = 'running' or (state = 'approved' and not $4))",
    )
    .bind(thread)
    .bind(CUT)
    .bind(NEVER_RAN)
    .bind(waiting)
    .execute(app.db.pool())
    .await;
    if let Err(err) = r {
        tracing::warn!(%thread, "journal: {err:#}");
    }
}

/// At start: what a restart cut (nothing runs yet).
pub async fn recover(app: &App) -> anyhow::Result<()> {
    let r = sqlx::query("update wgd_agent.journal set state = 'unknown', detail = $1, ended_at = now() where state = 'running'").bind(RESTART).execute(app.db.pool()).await?;
    if r.rows_affected() > 0 {
        tracing::warn!(calls = r.rows_affected(), "journal: sensitive actions cut by the restart, result unknown");
    }
    Ok(())
}

/// Older than JOURNAL_DAYS: gone.
pub async fn purge(app: &App) -> anyhow::Result<()> {
    sqlx::query("delete from wgd_agent.journal where created_at < now() - make_interval(days => $1)").bind(JOURNAL_DAYS).execute(app.db.pool()).await?;
    Ok(())
}

pub fn router(app: Arc<App>) -> Router {
    Router::new().route("/api/v1/journal", get(list_route)).route("/api/v1/journal.csv", get(csv_route)).with_state(app)
}

#[derive(Deserialize, Default)]
pub struct Filter {
    kind: Option<String>,
    /// One of STATES, or "pending" (approved or running).
    state: Option<String>,
    /// A login: as requester or approver.
    person: Option<String>,
    from: Option<DateTime<Utc>>,
    to: Option<DateTime<Utc>>,
    /// The older ones (the last entry's date, to read on).
    before: Option<DateTime<Utc>>,
    limit: Option<i64>,
}

/// The filters, checked (blank ones dropped).
struct Checked {
    kind: Option<String>,
    state: Option<String>,
    person: Option<String>,
    from: Option<DateTime<Utc>>,
    to: Option<DateTime<Utc>>,
    before: Option<DateTime<Utc>>,
}

fn bad(msg: &str) -> Response {
    (StatusCode::BAD_REQUEST, Json(json!({ "error": msg }))).into_response()
}

fn internal(e: sqlx::Error) -> Response {
    tracing::error!("journal: {e:#}");
    (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": "erreur interne" }))).into_response()
}

fn checked(q: Result<Query<Filter>, axum::extract::rejection::QueryRejection>) -> Result<(Checked, Option<i64>), Response> {
    let Ok(Query(f)) = q else { return Err(bad("filtres illisibles (dates : RFC 3339)")) };
    let blank = |o: &Option<String>| o.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
    let (kind, state, person) = (blank(&f.kind), blank(&f.state), blank(&f.person));
    if kind.as_deref().is_some_and(|k| !KINDS.contains(&k)) {
        return Err(bad("type inconnu"));
    }
    if state.as_deref().is_some_and(|s| s != "pending" && !STATES.contains(&s)) {
        return Err(bad("état inconnu"));
    }
    Ok((Checked { kind, state, person, from: f.from, to: f.to, before: f.before }, f.limit))
}

/// What a reader may read of the journal. An admin: the whole team's. A
/// member: the actions that concern her (docs/PROJECT.md):
/// - those she asked for (requester) or answered the gate of (approver);
/// - those done in her own threads (her conversations, her tasks' runs,
///   their sub-agents), whoever asked (a participant, in a thread she shared);
/// - those done in a thread shared with her (shared_access: a share, a
///   shared scheduled task, a shared parent), while it is (docs/BACKLOG.md
///   09: the invitation taken back, or her leaving the team, ends it);
/// - those done by a team scheduled task she is in charge of now (its
///   `owner:`), in any of its runs, also those that ran as its former owner.
///
/// Never what another member did in her own conversations or her own
/// tasks (`me:`). $1: admin, $2: login, $3: the keys of the team tasks she
/// is in charge of (schedule.rs `team_tasks_of`). `j`: the journal, `t`
/// its thread (left join: a thread deleted leaves the first rule only).
const SEES: &str = "($1 or j.requester = $2 or j.approver = $2 or t.owner = $2
    or exists (select 1 from wgd_agent.shared_access s where s.login = $2 and s.thread_id in (j.thread_id, t.parent))
    or exists (select 1 from wgd_agent.schedule_runs r where r.task = any($3) and r.thread_id in (j.thread_id, t.parent)))";

/// Who reads: the member, whether admin, the team tasks she is in charge of.
async fn reader(app: &App, h: &HeaderMap) -> Result<(Member, bool, Vec<String>), Response> {
    let m = crate::api::who(app, h)?;
    let admin = crate::api::is_admin(&m);
    let keys = if admin { vec![] } else { crate::schedule::team_tasks_of(app, &m.login).await };
    Ok((m, admin, keys))
}

/// The entries `login` may read with the filters, newest first.
async fn select(app: &App, admin: bool, login: &str, keys: &[String], c: &Checked, limit: i64) -> Result<Vec<PgRow>, sqlx::Error> {
    sqlx::query(&format!(
        "select j.*, t.title as thread_title, t.owner as thread_owner,
                exists (select 1 from wgd_agent.shared_access s where s.thread_id = j.thread_id and s.login = $2) as shared_with_me
         from wgd_agent.journal j left join wgd_agent.threads t on t.id = j.thread_id
         where {SEES}
           and ($4::text is null or j.kind = $4)
           and ($5::text is null or j.state = $5 or ($5 = 'pending' and j.state in ('approved', 'running')))
           and ($6::text is null or j.requester = $6 or j.approver = $6)
           and ($7::timestamptz is null or j.created_at >= $7)
           and ($8::timestamptz is null or j.created_at < $8)
           and ($9::timestamptz is null or j.created_at < $9)
         order by j.created_at desc limit $10"
    ))
    .bind(admin)
    .bind(login)
    .bind(keys)
    .bind(&c.kind)
    .bind(&c.state)
    .bind(&c.person)
    .bind(c.from)
    .bind(c.to)
    .bind(c.before)
    .bind(limit)
    .fetch_all(app.db.pool())
    .await
}

/// The conversation is linked for who may open it (its owner, its
/// invitees while shared); the others may not.
fn opens(r: &PgRow, login: &str) -> bool {
    r.get::<Option<String>, _>("thread_owner").as_deref() == Some(login) || r.get::<bool, _>("shared_with_me")
}

fn name_of(members: &[Member], login: &str) -> Option<String> {
    members.iter().find(|x| x.login == login).map(|x| x.name.clone()).filter(|n| !n.is_empty())
}

/// GET /api/v1/journal: newest first, with the filters; what the reader
/// may read (SEES).
async fn list_route(State(app): State<Arc<App>>, h: HeaderMap, q: Result<Query<Filter>, axum::extract::rejection::QueryRejection>) -> Response {
    let (m, admin, keys) = match reader(&app, &h).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let (c, limit) = match checked(q) {
        Ok(x) => x,
        Err(r) => return r,
    };
    let limit = limit.unwrap_or(LIST_MAX).clamp(1, LIST_MAX);
    let rows = match select(&app, admin, &m.login, &keys, &c, limit + 1).await {
        Ok(r) => r,
        Err(e) => return internal(e),
    };
    let more = rows.len() as i64 > limit;
    let entries: Vec<Value> = rows
        .iter()
        .take(limit as usize)
        .map(|r| {
            let mine = opens(r, &m.login);
            json!({
                "id": r.get::<Uuid, _>("id"),
                "at": r.get::<DateTime<Utc>, _>("created_at"),
                "kind": r.get::<String, _>("kind"),
                "tool": r.get::<String, _>("tool"),
                "action": r.get::<String, _>("action"),
                "target": r.get::<Option<String>, _>("target"),
                "reference": r.get::<Option<String>, _>("reference"),
                "requester": r.get::<String, _>("requester"),
                "approver": r.get::<Option<String>, _>("approver"),
                "asked": r.get::<bool, _>("asked"),
                "origin": r.get::<String, _>("origin"),
                "state": r.get::<String, _>("state"),
                "detail": r.get::<Option<String>, _>("detail"),
                "decided_at": r.get::<Option<DateTime<Utc>>, _>("decided_at"),
                "ended_at": r.get::<Option<DateTime<Utc>>, _>("ended_at"),
                "thread": mine.then(|| r.get::<Uuid, _>("thread_id")),
                "thread_title": if mine { r.get::<Option<String>, _>("thread_title") } else { None },
            })
        })
        .collect();
    // Who appears in what this member may read (the person filter), with their names.
    let people: Vec<String> = match sqlx::query_scalar(&format!(
        "select distinct p from (
           select j.requester as p from wgd_agent.journal j left join wgd_agent.threads t on t.id = j.thread_id where {SEES}
           union select j.approver from wgd_agent.journal j left join wgd_agent.threads t on t.id = j.thread_id where j.approver is not null and {SEES}) x order by p"
    ))
    .bind(admin)
    .bind(&m.login)
    .bind(&keys)
    .fetch_all(app.db.pool())
    .await
    {
        Ok(p) => p,
        Err(e) => {
            tracing::error!("journal: {e:#}");
            vec![]
        }
    };
    let members = app.members.get();
    let names: Map<String, Value> = people.iter().map(|p| (p.clone(), json!(name_of(&members, p)))).collect();
    Json(json!({ "entries": entries, "more": more, "admin": admin, "people": people, "names": names })).into_response()
}

/// At most this many lines in an export (the newest).
const CSV_MAX: i64 = 10_000;

pub const CSV_HEADERS: &[&str] = &[
    "Date",
    "Action",
    "Type",
    "Cible",
    "Référence",
    "Demandé par",
    "Origine",
    "Approuvé ou refusé par",
    "Confirmation demandée",
    "État",
    "Détail",
    "Décidé le",
    "Terminé le",
    "Conversation",
];

fn kind_fr(k: &str) -> &str {
    match k {
        "site" => "Site",
        "mail" => "Mail",
        "dns" => "DNS",
        "compta" => "Comptabilité",
        "llm" => "Modèle et crédit",
        "web" => "Requête web",
        "api" => "Accès API",
        "export" => "Export de conversations",
        o => o,
    }
}

fn state_fr(s: &str) -> &str {
    match s {
        "executed" => "Exécuté",
        "failed" => "Échoué",
        "unknown" => "Résultat inconnu",
        "refused" => "Refusé",
        "approved" => "Approuvé, pas encore lancé",
        "running" => "En cours",
        o => o,
    }
}

fn origin_fr(o: &str) -> &str {
    match o {
        "chat" => "conversation",
        "background" => "tâche de fond",
        "scheduled" => "tâche planifiée",
        "sub" => "sous-agent",
        "page" => "depuis la page",
        o => o,
    }
}

/// One CSV cell: always quoted (a `"` doubled), and a cell a spreadsheet
/// would read as a formula (= + - @, a tab or a carriage return first)
/// starts with a quote, read as text.
pub fn cell(s: &str) -> String {
    let s = if s.starts_with(['=', '+', '-', '@', '\t', '\r']) { format!("'{s}") } else { s.to_string() };
    format!("\"{}\"", s.replace('"', "\"\""))
}

/// One line: `;` between cells (what a French spreadsheet expects), CRLF.
pub fn csv_line<S: AsRef<str>>(cells: &[S]) -> String {
    let mut l = cells.iter().map(|c| cell(c.as_ref())).collect::<Vec<_>>().join(";");
    l.push_str("\r\n");
    l
}

/// GET /api/v1/journal.csv: the same filters and the same reader's rules
/// as the list (`before` too, `limit` ignored), the CSV_MAX newest, as a
/// file: UTF-8 with a BOM, `;`, French headers, dates in the team's zone.
async fn csv_route(State(app): State<Arc<App>>, h: HeaderMap, q: Result<Query<Filter>, axum::extract::rejection::QueryRejection>) -> Response {
    let (m, admin, keys) = match reader(&app, &h).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let (c, _) = match checked(q) {
        Ok(x) => x,
        Err(r) => return r,
    };
    let rows = match select(&app, admin, &m.login, &keys, &c, CSV_MAX).await {
        Ok(r) => r,
        Err(e) => return internal(e),
    };
    let tz = crate::schedule::tz();
    let members = app.members.get();
    let who = |l: Option<String>| match l {
        Some(l) => match name_of(&members, &l) {
            Some(n) => format!("{n} ({l})"),
            None => l,
        },
        None => String::new(),
    };
    let date = |d: Option<DateTime<Utc>>| d.map(|d| d.with_timezone(&tz).format("%Y-%m-%d %H:%M:%S").to_string()).unwrap_or_default();
    let mut out = String::from("\u{feff}");
    out.push_str(&csv_line(CSV_HEADERS));
    for r in &rows {
        let state: String = r.get("state");
        let approver: Option<String> = r.get("approver");
        let approver = match approver {
            Some(_) => who(approver),
            None if state == "refused" => String::new(),
            None if r.get::<String, _>("tool") == "mail_draft" => "aucune confirmation (brouillon, rien n'est envoyé)".into(),
            None if r.get::<String, _>("kind") == "api" => "automatique".into(),
            None => "sans confirmation (règles de l'équipe)".into(),
        };
        let thread = if opens(r, &m.login) { r.get::<Option<String>, _>("thread_title").unwrap_or_default() } else { String::new() };
        out.push_str(&csv_line(&[
            date(Some(r.get("created_at"))),
            r.get("action"),
            kind_fr(&r.get::<String, _>("kind")).to_string(),
            r.get::<Option<String>, _>("target").unwrap_or_default(),
            r.get::<Option<String>, _>("reference").unwrap_or_default(),
            who(Some(r.get("requester"))),
            origin_fr(&r.get::<String, _>("origin")).to_string(),
            approver,
            if r.get::<bool, _>("asked") { "oui" } else { "non" }.to_string(),
            state_fr(&state).to_string(),
            r.get::<Option<String>, _>("detail").unwrap_or_default(),
            date(r.get("decided_at")),
            date(r.get("ended_at")),
            thread,
        ]));
    }
    let file = format!("journal-{}.csv", Utc::now().with_timezone(&tz).format("%Y-%m-%d"));
    (
        [
            (header::CONTENT_TYPE, "text/csv; charset=utf-8".to_string()),
            (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{file}\"")),
            (header::CACHE_CONTROL, "no-store".to_string()),
        ],
        out,
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::{CSV_HEADERS, cell, csv_line, entry, host, masked, outcome};
    use serde_json::{Map, Value, json};

    fn a(v: Value) -> Map<String, Value> {
        v.as_object().unwrap().clone()
    }

    #[test]
    fn drafts_are_journaled() {
        // Not asked, no code: journaled all the same, never its body.
        let d = entry("mail__mail_draft", Some(&a(json!({"account": "compta", "to": ["jean@client.example"], "cc": ["b@c.example"], "subject": "Relance", "body": "CORPS-SECRET"})))).unwrap();
        assert_eq!((d.kind, d.tool.as_str(), d.action.as_str()), ("mail", "mail_draft", "Brouillon de mail"));
        assert_eq!(d.target, "à jean@client.example (cc b@c.example) · objet « Relance » · dans compta");
        assert!(!format!("{d:?}").contains("CORPS"));
        let (s, detail) = outcome("mail_draft", Ok((false, "Draft saved in compta / Drafts (not sent):\n\nFrom: c@a.example\nTo: j@c.example\n\nCORPS")));
        assert_eq!((s, detail.as_str()), ("executed", "Draft saved in compta / Drafts (not sent):"));
        assert_eq!(outcome("mail_draft", Ok((true, "no mailbox \"x\" for ana"))).0, "failed");
        assert_eq!(outcome("mail_draft", Ok((false, "?"))).0, "unknown");
        // A send still says « depuis ».
        assert!(entry("mail_send", Some(&a(json!({"account": "compta", "to": ["x@y"], "code": "k"})))).unwrap().target.ends_with("· depuis compta"));
    }

    #[test]
    fn pull_requests_are_journaled() {
        // Backlog 13: always, whatever the team's rules; the body is not kept.
        let p = entry("agent__github_pr_open", Some(&a(json!({"repo": "outils", "branch": "wagu/x", "title": "Nouvelle page", "body": "CORPS-PR"})))).unwrap();
        assert_eq!((p.kind, p.tool.as_str(), p.action.as_str()), ("github", "github_pr_open", "Ouverture d'une pull request"));
        assert_eq!(p.target, "dépôt outils, branche wagu/x · « Nouvelle page »");
        assert!(!format!("{p:?}").contains("CORPS"));
        assert!(entry("agent__github_pr_status", Some(&a(json!({"repo": "outils"})))).is_none());
        let (s, d) = outcome("github_pr_open", Ok((false, "Pull request #7 (draft, opened now): https://github.com/o/r/pull/7\nRepository outils (o/r): wagu/x → main\nChecks: no test reported")));
        assert_eq!((s, d.as_str()), ("executed", "Pull request #7 (draft, opened now): https://github.com/o/r/pull/7 — Repository outils (o/r): wagu/x → main"));
        assert_eq!(outcome("github_pr_open", Ok((true, "`main` is the base branch of `outils`"))).0, "failed");
        assert!(super::KINDS.contains(&"github"));
        let r = entry("agent__wagudesk_release", Some(&a(json!({"commit": "0123456789abcdef0123456789abcdef01234567"})))).unwrap();
        assert_eq!((r.kind, r.action.as_str(), r.target.as_str()), ("github", "Mise en production", "wagudesk, commit 0123456"));
        assert!(entry("agent__wagudesk_release_status", None).is_none());
        assert_eq!(outcome("wagudesk_release", Ok((false, "Release started: commit 0123456 (« x », A) on main\nRelease of 0123456"))).0, "executed");
        assert_eq!(outcome("wagudesk_release", Ok((true, "not released: this commit is not on `main`"))).0, "failed");
        // Lot 3 of self-development: a merge, always journaled.
        let m = entry("agent__github_pr_merge", Some(&a(json!({"repo": "outils", "number": 4, "sha": "0123456789abcdef0123456789abcdef01234567"})))).unwrap();
        assert_eq!((m.kind, m.action.as_str(), m.target.as_str(), m.reference.as_deref()), ("github", "Merge d'une pull request", "dépôt outils, pull request #4 · commit 0123456789ab", Some("#4")));
        assert_eq!(outcome("github_pr_merge", Ok((false, "Merged pull request #4 (squash): https://github.com/o/r/pull/4\nRepository outils (o/r): wagu/x → main, commit abc on main\nBranch `wagu/x` deleted on GitHub."))).0, "executed");
        assert_eq!(outcome("github_pr_merge", Ok((true, "un test a échoué\ndetail"))).0, "failed");
    }

    #[test]
    fn csv_cells() {
        assert_eq!(cell("simple"), "\"simple\"");
        assert_eq!(cell("objet « \"Devis\" »; ok\nligne"), "\"objet « \"\"Devis\"\" »; ok\nligne\"");
        // What a spreadsheet would run as a formula is read as text.
        for f in ["=1+1", "+41 79", "-2", "@SUM(A1)", "\tx", "\rx"] {
            assert!(cell(f).starts_with("\"'"), "{f}");
        }
        assert_eq!(cell("=HYPERLINK(\"http://x\")"), "\"'=HYPERLINK(\"\"http://x\"\")\"");
        assert_eq!(cell("à =1"), "\"à =1\"");
        assert_eq!(csv_line(&["a", "b"]), "\"a\";\"b\"\r\n");
        assert_eq!(CSV_HEADERS[0], "Date");
        assert!(CSV_HEADERS.contains(&"Demandé par") && CSV_HEADERS.contains(&"État"));
    }

    #[test]
    fn what_is_journaled() {
        // The confirming calls of the sensitive tools, whatever the server's name.
        let send = a(json!({"to": ["jean@client.example"], "subject": "Devis", "body": "Bonjour Jean, CORPS-SECRET", "code": "k1", "confirmed": true}));
        let e = entry("mail__mail_send", Some(&send)).unwrap();
        assert_eq!((e.kind, e.tool.as_str(), e.action.as_str()), ("mail", "mail_send", "Envoi d'un mail"));
        assert_eq!(e.target, "à jean@client.example · objet « Devis »");
        assert!(!format!("{e:?}").contains("CORPS-SECRET") && !format!("{e:?}").contains("k1"), "no body, no code");
        // The first call (no code): nothing done yet, not journaled.
        assert!(entry("mail_send", Some(&a(json!({"to": ["x@y"], "body": "b"})))).is_none());
        assert!(entry("site__proposal_publish", Some(&a(json!({"proposal": "p-12"})))).is_some_and(|e| e.kind == "site" && e.reference.as_deref() == Some("p-12")));
        assert!(entry("compta_create_invoice", Some(&a(json!({"thirdparty_id": 4, "confirmed": false})))).is_none());
        let inv = entry("compta__compta_create_invoice", Some(&a(json!({"thirdparty_id": 4, "confirmed": true, "lines": [{"description": "Bague", "qty": 2, "unit_price": 50.5, "vat_rate": 8.1}]})))).unwrap();
        assert_eq!(inv.target, "client #4, 1 ligne, 101.00 HT");
        let dns = entry("dns_add", Some(&a(json!({"zone": "atelier.ch", "name": "www", "type": "cname", "target": "x.example.", "code": "c", "confirmed": true})))).unwrap();
        assert_eq!((dns.kind, dns.target.as_str()), ("dns", "CNAME www → x.example. (atelier.ch)"));
        assert!(entry("dns_records", Some(&a(json!({"code": "c"})))).is_none());
        // A web request: its host only; GET is not journaled.
        let post = entry("agent__http_fetch", Some(&a(json!({"method": "post", "url": "https://user:pw@api.example/v1/x?token=abc", "body": "{}"})))).unwrap();
        assert_eq!((post.kind, post.target.as_str()), ("web", "POST api.example"));
        assert!(entry("http_fetch", Some(&a(json!({"url": "https://x"})))).is_none());
        // The memory has its own history; other tools are not journaled.
        assert!(entry("memory__memory_write", Some(&a(json!({"scope": "team"})))).is_none());
        assert!(entry("site__echo", None).is_none());
        // Every default rule of the gate is journaled.
        for r in crate::tools::DEFAULT_ASK {
            let (t, c) = r.split_once('+').map_or((*r, None), |(t, c)| (t, Some(c)));
            let mut args = Map::new();
            match c.map(|c| c.split_once('=').map_or((c, None), |(k, v)| (k, Some(v)))) {
                Some((k, Some("true"))) => args.insert(k.into(), json!(true)),
                Some((k, Some(v))) => args.insert(k.into(), json!(v)),
                Some((k, None)) => args.insert(k.into(), json!("v")),
                None => None,
            };
            let e = entry(t, Some(&args)).unwrap_or_else(|| panic!("{r}"));
            assert_ne!(e.kind, "autre", "{r}");
        }
    }

    #[test]
    fn secrets_masked() {
        let send = a(json!({"to": ["a@b.example"], "subject": "Clé sk-abcdefghijklmnopqrstuvwxyz", "body": "x", "code": "k"}));
        let e = entry("mail_send", Some(&send)).unwrap();
        assert!(e.target.contains("[masqué : une clé ou un jeton]") && !e.target.contains("sk-abc"), "{}", e.target);
        assert_eq!(masked("CH93 0076 2011 6238 5295 7"), "[masqué : un IBAN]");
        assert_eq!(host("https://a:b@h.example:8443/p?q"), "h.example:8443");
        assert_eq!(host("h.example/x"), "h.example");
    }

    #[test]
    fn outcomes() {
        assert_eq!(outcome("mail_send", Ok((false, "Sent from c@a.example to j@c.example.\nA copy is in Sent."))).0, "executed");
        // The code no longer matched: the tool answers with the change to show again.
        let (s, d) = outcome("mail_send", Ok((false, "Not sent: the message differs from the one the code was given for. Show…")));
        assert!(s == "failed" && d.starts_with("Rien n'a été fait"), "{d}");
        let (s, _) = outcome("dns_add", Ok((false, "Add to x: www A 1.2.3.4\nThen call again with code: \"k\" and confirmed: true")));
        assert_eq!(s, "failed");
        assert_eq!(outcome("dns_delete", Ok((false, "Deleted: www A 1.2.3.4"))).0, "executed");
        assert_eq!(outcome("compta_create_invoice", Ok((false, "draft invoice created:\n#77 (draft)\nline 3"))).1, "draft invoice created: — #77 (draft)");
        assert!(!outcome("mail_send", Ok((false, "Not sent yet. Show the user:\n\nBody: CORPS"))).1.contains("CORPS"), "a refusal: its first line only");
        assert_eq!(outcome("compta_create_invoice", Ok((true, "create an invoice: only an admin…"))).0, "failed");
        // No answer (timeout, connection lost): never a success.
        let (s, d) = outcome("proposal_publish", Err((-32603, "request timed out after 300s")));
        assert!(s == "unknown" && d.contains("a pu être faite ou non"), "{d}");
        assert_eq!(outcome("proposal_publish", Err((-32602, "missing field proposal"))).0, "failed");
        // An answer the journal does not know: unknown, not executed.
        assert_eq!(outcome("proposal_publish", Ok((false, "ok?"))).0, "unknown");
        assert_eq!(outcome("http_fetch", Ok((false, "HTTP 201 Created"))).0, "executed");
        assert!(!outcome("mail_send", Ok((true, "auth failed: password = hunter2hunter2"))).1.contains("hunter2"));
    }
}
