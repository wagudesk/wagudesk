//! Trajectories for the evaluation of models (docs/BACKLOG.md 24): cases
//! to replay against another model or another version of wagudesk, to
//! compare what it does.
//!
//! The format (`wagudesk-trajectory/1`, docs/PROJECT.md « Trajectories »):
//! JSON Lines, one case per line, its `messages` and `tools` as OpenAI's
//! chat completions take them (the most common format for trajectories),
//! with what wagudesk adds: the case's source (`synthetic` or
//! `conversation`), the models and tokens of its runs, what is expected
//! (the tools called in order, those that must not be, the answer, a note)
//! and what was masked (`redactions`).
//!
//! Two kinds of cases:
//! - the standard ones (`agent/eval-cases.jsonl`, built into the binary):
//!   synthetic, a fictitious company, no data of any team;
//! - those exported from real conversations, chosen one by one by their
//!   owner (or, for a team task's run, an admin who may read it: api.rs
//!   `readable`). Masked on the server, always: what looks like a secret
//!   (wgd_secrets), and by default e-mail addresses and phone numbers;
//!   tool results (and long arguments) cut at a size the person picks.
//!   Neither the persona nor the memory nor images or files go out, and no
//!   login: only what the person and the assistant wrote, the calls, their
//!   results. Reviewed before the download: the preview (nothing written)
//!   gives a digest of what it showed; the export takes that digest (409
//!   if the conversations changed since), the person's consent (each
//!   time), and is journaled (journal.rs, kind `export`: one entry per
//!   conversation, which its owner sees too). Nothing is sent anywhere: the
//!   file is the answer, downloaded by the person.
//!
//! Replayed without any real action (`wgd-agent replay <file.jsonl>`):
//! each case's requests given to a model (LLM_* as the server, `--model`
//! to compare another), its tools simulated: a call gets the result
//! recorded for that tool in the case, in order, or « no recorded result »;
//! no MCP server, no database, nothing executed. A report per case (JSON
//! Lines): the tools called, the expected ones, the answers.
//!
//! On for a team with customer.toml [modules] trajectories (wgd-cp writes
//! `"trajectories": true` in AGENT_TOOLS, tools.json); else no route.

use crate::App;
use crate::api::{internal, readable, who};
use crate::journal::Entry;
use axum::{
    Json, Router,
    extract::State,
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use chrono::{DateTime, Utc};
use oi_kit_provider_types::conversation::Conversation;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use sqlx::Row;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::Arc;
use uuid::Uuid;

pub const FORMAT: &str = "wagudesk-trajectory/1";
/// The standard cases: synthetic, no team's data.
pub const STANDARD: &str = include_str!("../eval-cases.jsonl");
/// A tool result (or a long argument) cut at this many characters by
/// default; the person picks between the bounds.
const RESULT_MAX: usize = 2000;
const RESULT_MIN: usize = 200;
const RESULT_TOP: usize = 20_000;
/// Conversations in one export.
const THREADS_MAX: usize = 50;
/// Conversations offered.
const LIST_MAX: i64 = 200;

pub fn router(app: Arc<App>) -> Router {
    Router::new()
        .route("/api/v1/trajectories", get(list))
        .route("/api/v1/trajectories/standard.jsonl", get(standard))
        .route("/api/v1/trajectories/preview", post(preview))
        .route("/api/v1/trajectories/export", post(export))
        .with_state(app)
}

/// Whether the team has the module (tools.json `trajectories`).
pub fn on(app: &App) -> bool {
    app.tools.get().trajectories
}

fn err(code: StatusCode, msg: &str) -> Response {
    (code, Json(json!({ "error": msg }))).into_response()
}

fn off() -> Response {
    err(StatusCode::NOT_FOUND, "export de trajectoires : pas activé pour cette équipe")
}

// ---------- masking ----------

/// What was masked or cut in a case.
#[derive(Default, Debug, Clone, Copy, PartialEq)]
pub struct Counts {
    pub secrets: u32,
    pub emails: u32,
    pub phones: u32,
    pub cut: u32,
}

impl Counts {
    fn json(&self) -> Value {
        json!({ "secrets": self.secrets, "emails": self.emails, "phones": self.phones, "results_cut": self.cut })
    }
    fn add(&mut self, o: &Counts) {
        self.secrets += o.secrets;
        self.emails += o.emails;
        self.phones += o.phones;
        self.cut += o.cut;
    }
}

/// How a case is masked: e-mails and phones (by default), the size of a
/// tool result.
#[derive(Clone, Copy, Debug)]
pub struct Rules {
    pub contacts: bool,
    pub result_max: usize,
}

const SECRET: &str = "[secret masqué]";
const EMAIL: &str = "[e-mail masqué]";
const PHONE: &str = "[téléphone masqué]";

/// Each run of non-blank characters through `f` (None: kept).
fn words(s: &str, mut f: impl FnMut(&str) -> Option<String>) -> String {
    let mut out = String::with_capacity(s.len());
    let mut word = String::new();
    let mut flush = |w: &mut String, out: &mut String| {
        if !w.is_empty() {
            match f(w) {
                Some(r) => out.push_str(&r),
                None => out.push_str(w),
            }
            w.clear();
        }
    };
    for c in s.chars() {
        if c.is_whitespace() {
            flush(&mut word, &mut out);
            out.push(c);
        } else {
            word.push(c);
        }
    }
    flush(&mut word, &mut out);
    out
}

/// What looks like a secret, never kept: a PEM block, a word that is a key,
/// else its whole line (an IBAN in groups, `password = …`); and, should
/// the whole still look like one, all of it.
fn mask_secrets(s: &str, c: &mut Counts) -> String {
    let mut text = s.to_string();
    // PEM private keys, block by block.
    while let Some(b) = text.find("-----BEGIN") {
        let Some(end) = text[b..].find("PRIVATE KEY-----").map(|i| b + i + "PRIVATE KEY-----".len()) else { break };
        // The END line's own marker, when there is one after it.
        let stop = text[end..].find("PRIVATE KEY-----").map(|i| end + i + "PRIVATE KEY-----".len()).unwrap_or(end);
        text.replace_range(b..stop, SECRET);
        c.secrets += 1;
    }
    if wgd_secrets::secret(&text).is_none() {
        return text;
    }
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        if wgd_secrets::secret(line).is_none() {
            out.push_str(line);
            continue;
        }
        let masked = words(line, |w| {
            wgd_secrets::secret(w).map(|_| {
                c.secrets += 1;
                SECRET.to_string()
            })
        });
        if wgd_secrets::secret(&masked).is_none() {
            out.push_str(&masked);
        } else {
            c.secrets += 1;
            out.push_str(SECRET);
            if line.ends_with('\n') {
                out.push('\n');
            }
        }
    }
    if wgd_secrets::secret(&out).is_some() {
        c.secrets += 1;
        return SECRET.to_string();
    }
    out
}

/// An e-mail address (as suggest.rs `contact_data` sees one).
fn email(w: &str) -> bool {
    let Some((user, host)) = w.split_once('@') else { return false };
    let host = host.trim_end_matches('.');
    !user.is_empty() && host.contains('.') && !host.starts_with('.') && host.chars().all(|c| c.is_alphanumeric() || c == '.' || c == '-')
}

fn mask_emails(s: &str, c: &mut Counts) -> String {
    const SEP: &str = "<>()[],;\"'`";
    words(s, |w| {
        if !w.contains('@') {
            return None;
        }
        // Inside a word, between its delimiters (`<a@b.ch>`, `"a@b.ch",`).
        let mut out = String::new();
        let mut part = String::new();
        let mut hit = false;
        let flush = |p: &mut String, out: &mut String, hit: &mut bool| {
            if email(p) {
                // A sentence's final dot stays.
                if p.ends_with('.') {
                    out.push_str(EMAIL);
                    out.push('.');
                } else {
                    out.push_str(EMAIL);
                }
                *hit = true;
            } else {
                out.push_str(p);
            }
            p.clear();
        };
        for ch in w.chars() {
            if SEP.contains(ch) {
                flush(&mut part, &mut out, &mut hit);
                out.push(ch);
            } else {
                part.push(ch);
            }
        }
        flush(&mut part, &mut out, &mut hit);
        if hit {
            c.emails += out.matches(EMAIL).count() as u32;
        }
        hit.then_some(out)
    })
}

/// A phone number (as suggest.rs `contact_data` sees one): from + or 0,
/// nine digits or more, one space, dot, dash or slash between them.
fn mask_phones(s: &str, c: &mut Counts) -> String {
    let chars: Vec<(usize, char)> = s.char_indices().collect();
    let mut spans: Vec<(usize, usize)> = Vec::new();
    let (mut digits, mut gap, mut plus_at, mut phone, mut start, mut end) = (0, false, None::<usize>, false, 0, 0);
    let close = |digits: usize, phone: bool, start: usize, end: usize, spans: &mut Vec<(usize, usize)>| {
        if digits >= 9 && phone {
            spans.push((start, end));
        }
    };
    for &(i, ch) in &chars {
        if ch.is_ascii_digit() {
            if digits == 0 {
                phone = plus_at.is_some() || ch == '0';
                start = plus_at.unwrap_or(i);
            }
            digits += 1;
            gap = false;
            end = i + 1;
        } else if " .-/".contains(ch) && digits > 0 && !gap {
            gap = true;
        } else {
            close(digits, phone, start, end, &mut spans);
            plus_at = (ch == '+').then_some(i);
            digits = 0;
            gap = false;
        }
    }
    close(digits, phone, start, end, &mut spans);
    if spans.is_empty() {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut at = 0;
    for (a, b) in spans {
        out.push_str(&s[at..a]);
        out.push_str(PHONE);
        c.phones += 1;
        at = b;
    }
    out.push_str(&s[at..]);
    out
}

/// A text as it goes out: secrets always, contacts by the rules.
pub fn mask(s: &str, r: &Rules, c: &mut Counts) -> String {
    let t = mask_secrets(s, c);
    if !r.contacts {
        return t;
    }
    let t = mask_emails(&t, c);
    mask_phones(&t, c)
}

/// At most `n` characters, and how many were left out.
fn cut(s: &str, n: usize, c: &mut Counts) -> String {
    let len = s.chars().count();
    if len <= n {
        return s.to_string();
    }
    c.cut += 1;
    format!("{}\n[… coupé : {} caractères de plus]", s.chars().take(n).collect::<String>(), len - n)
}

/// A tool's arguments: each string masked and cut.
fn mask_value(v: &Value, r: &Rules, c: &mut Counts) -> Value {
    match v {
        Value::String(s) => Value::String(cut(&mask(s, r, c), r.result_max, c)),
        Value::Array(a) => Value::Array(a.iter().map(|x| mask_value(x, r, c)).collect()),
        Value::Object(o) => Value::Object(o.iter().map(|(k, x)| (k.clone(), mask_value(x, r, c))).collect()),
        o => o.clone(),
    }
}

// ---------- a conversation as a case ----------

/// The model that answered a message, when known: the one the provider
/// resolved, else the one asked for unless it is an alias (the team's
/// OpenRouter preset `@preset/wagudesk-team-<id>` is no model and names
/// the team), else the runs' model when they had only one (the case's
/// `models`, from `wgd_agent.runs.model`).
fn answered_by(i: Option<&oi_kit_provider_types::conversation::message::InferenceMetadata>, runs: &[String]) -> Option<String> {
    let real = |s: &String| !s.trim().is_empty() && !s.starts_with('@');
    let i = i?;
    i.resolved_model.clone().filter(real).or_else(|| Some(i.requested_model.clone()).filter(real)).or_else(|| match runs {
        [one] => Some(one.clone()),
        _ => None,
    })
}

/// What is known of a conversation besides its messages.
pub struct Meta {
    pub title: Option<String>,
    pub created: DateTime<Utc>,
    pub models: Vec<String>,
    pub input_tokens: i64,
    pub output_tokens: i64,
}

/// A conversation as a case (`n`: its place in the export, its id).
pub fn case_of(conv: &Conversation, meta: &Meta, n: usize, r: &Rules) -> (Value, Counts) {
    let mut c = Counts::default();
    let mut out: Vec<Value> = Vec::new();
    // The tools seen: their arguments' names (no schema is kept with a call).
    let mut tools: BTreeMap<String, BTreeMap<String, ()>> = BTreeMap::new();
    let mut called: Vec<String> = Vec::new();
    for m in conv.messages() {
        // What the person does not see (the memory, notes for the model) does not go out.
        if !m.metadata.user_visible {
            continue;
        }
        let parts = crate::view::parts(m);
        let model = answered_by(m.metadata.inference.as_ref(), &meta.models);
        let assistant = serde_json::to_value(&m.role).ok().and_then(|v| v.as_str().map(str::to_string)).as_deref() == Some("assistant");
        let mut texts: Vec<String> = Vec::new();
        let mut calls: Vec<Value> = Vec::new();
        let mut results: Vec<Value> = Vec::new();
        let mut hidden = (0, 0);
        for p in &parts {
            match p["type"].as_str() {
                Some("text") => {
                    let t = p["text"].as_str().unwrap_or("");
                    if !t.trim().is_empty() {
                        texts.push(mask(t, r, &mut c));
                    }
                }
                Some("tool_call") => {
                    let Some(name) = p["name"].as_str() else { continue };
                    let args = p["args"].as_object().cloned().unwrap_or_default();
                    let keys = tools.entry(name.to_string()).or_default();
                    keys.extend(args.keys().map(|k| (k.clone(), ())));
                    let args = mask_value(&Value::Object(args), r, &mut c);
                    called.push(name.to_string());
                    calls.push(json!({ "id": p["id"], "type": "function", "function": { "name": name, "arguments": args.to_string() } }));
                }
                Some("tool_result") => {
                    let text = cut(&mask(p["text"].as_str().unwrap_or(""), r, &mut c), r.result_max, &mut c);
                    let mut t = json!({ "role": "tool", "tool_call_id": p["id"], "content": text });
                    if p["ok"] == json!(false) {
                        t["error"] = json!(true);
                    }
                    results.push(t);
                }
                Some("image") => hidden.0 += 1,
                Some("file") => hidden.1 += 1,
                _ => {}
            }
        }
        if hidden.0 > 0 {
            texts.push(format!("[{} image(s) non exportée(s)]", hidden.0));
        }
        if hidden.1 > 0 {
            texts.push(format!("[{} fichier(s) joint(s) non exporté(s)]", hidden.1));
        }
        out.extend(results);
        if assistant {
            if texts.is_empty() && calls.is_empty() {
                continue;
            }
            // One answer streamed in several messages: one assistant turn.
            if let Some(last) = out.last_mut().filter(|l| l["role"] == "assistant") {
                if !texts.is_empty() {
                    let prev = last["content"].as_str().map(str::to_string);
                    let joined = texts.join("\n\n");
                    last["content"] = json!(match prev {
                        Some(p) if !p.is_empty() => format!("{p}\n\n{joined}"),
                        _ => joined,
                    });
                }
                if !calls.is_empty() {
                    let mut all = last["tool_calls"].as_array().cloned().unwrap_or_default();
                    all.extend(calls);
                    last["tool_calls"] = json!(all);
                }
                continue;
            }
            let mut a = json!({ "role": "assistant", "content": if texts.is_empty() { Value::Null } else { json!(texts.join("\n\n")) } });
            if !calls.is_empty() {
                a["tool_calls"] = json!(calls);
            }
            if let Some(md) = model {
                a["model"] = json!(md);
            }
            out.push(a);
        } else if !texts.is_empty() {
            out.push(json!({ "role": "user", "content": texts.join("\n\n") }));
        }
    }
    let answer = out.iter().rev().find(|m| m["role"] == "assistant" && m["content"].is_string()).map(|m| m["content"].clone()).unwrap_or(Value::Null);
    let tools: Vec<Value> = tools
        .into_iter()
        .map(|(name, keys)| {
            let props: Map<String, Value> = keys.into_keys().map(|k| (k, json!({}))).collect();
            json!({ "type": "function", "function": { "name": name, "description": "", "parameters": { "type": "object", "properties": props } } })
        })
        .collect();
    let title = meta.title.as_deref().map(|t| mask(t, r, &mut c));
    let case = json!({
        "format": FORMAT,
        "id": format!("conv-{n:02}"),
        "source": "conversation",
        "title": title,
        "created": meta.created,
        "models": meta.models,
        "usage": { "input_tokens": meta.input_tokens, "output_tokens": meta.output_tokens },
        "tools": tools,
        "messages": out,
        "expected": { "tools": called, "forbidden_tools": [], "answer": answer, "note": Value::Null },
        "redactions": c.json(),
    });
    (case, c)
}

// ---------- routes ----------

#[derive(Deserialize)]
struct Choice {
    #[serde(default)]
    threads: Vec<Uuid>,
    /// E-mails and phones masked (the default).
    mask_contacts: Option<bool>,
    result_max: Option<usize>,
}

#[derive(Deserialize)]
struct ExportBody {
    #[serde(flatten)]
    choice: Choice,
    /// The preview's digest: what the person reviewed.
    #[serde(default)]
    digest: String,
    /// The person's consent, each time.
    #[serde(default)]
    consent: bool,
    /// The expected outcome she wrote, by case id.
    #[serde(default)]
    notes: HashMap<String, String>,
}

/// The conversations a member may export: her own (not a sub-agent's on
/// its own: it goes with its parent's run in its own case), and, for an
/// admin, the runs of the team's tasks as another member.
async fn list(State(app): State<Arc<App>>, h: HeaderMap) -> Response {
    let m = match who(&app, &h) {
        Ok(m) => m,
        Err(r) => return r,
    };
    if !on(&app) {
        return off();
    }
    let admin = crate::api::is_admin(&m);
    let rows = sqlx::query(
        "select t.id, t.title, t.kind, t.updated_at, t.owner, t.owner <> $1 as team from wgd_agent.threads t
         where t.owner = $1
            or ($2 and exists (select 1 from wgd_agent.schedule_runs s where s.thread_id = t.id and s.task like 'team:%'))
         order by t.updated_at desc limit $3",
    )
    .bind(&m.login)
    .bind(admin)
    .bind(LIST_MAX)
    .fetch_all(app.db.pool())
    .await;
    let rows = match rows {
        Ok(r) => r,
        Err(e) => return internal(e.into()),
    };
    let threads: Vec<Value> = rows
        .iter()
        .map(|r| {
            let team: bool = r.get("team");
            let owner: String = r.get("owner");
            json!({
                "id": r.get::<Uuid, _>("id"),
                "title": r.get::<Option<String>, _>("title"),
                "kind": r.get::<String, _>("kind"),
                "updated_at": r.get::<DateTime<Utc>, _>("updated_at"),
                "team": team,
                "owner_name": team.then(|| crate::api::name_of(&app, &owner)),
            })
        })
        .collect();
    let standard = STANDARD.lines().filter(|l| !l.trim().is_empty()).count();
    Json(json!({ "threads": threads, "format": FORMAT, "result_max": RESULT_MAX, "result_min": RESULT_MIN, "result_top": RESULT_TOP, "threads_max": THREADS_MAX, "standard": standard })).into_response()
}

/// GET …/standard.jsonl: the standard cases, as a file.
async fn standard(State(app): State<Arc<App>>, h: HeaderMap) -> Response {
    if let Err(r) = who(&app, &h) {
        return r;
    }
    if !on(&app) {
        return off();
    }
    file("wagudesk-cas-standards.jsonl", STANDARD.to_string())
}

fn file(name: &str, body: String) -> Response {
    (
        [
            (header::CONTENT_TYPE, "application/x-ndjson; charset=utf-8".to_string()),
            (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{name}\"")),
            (header::CACHE_CONTROL, "no-store".to_string()),
        ],
        body,
    )
        .into_response()
}

/// The chosen conversations as cases, checked: each one exportable by
/// this member (hers, or a team task's run for an admin), in the order
/// given. With the threads' ids and owners (for the journal).
async fn build(app: &App, m: &crate::Member, ch: &Choice) -> Result<(Vec<Value>, Counts, Vec<(Uuid, String, Option<String>)>, Rules), Response> {
    let mut ids: Vec<Uuid> = Vec::new();
    for id in &ch.threads {
        if !ids.contains(id) {
            ids.push(*id);
        }
    }
    if ids.is_empty() {
        return Err(err(StatusCode::BAD_REQUEST, "choisissez au moins une conversation"));
    }
    if ids.len() > THREADS_MAX {
        return Err(err(StatusCode::BAD_REQUEST, &format!("{THREADS_MAX} conversations au plus par export")));
    }
    let rules = Rules { contacts: ch.mask_contacts.unwrap_or(true), result_max: ch.result_max.unwrap_or(RESULT_MAX).clamp(RESULT_MIN, RESULT_TOP) };
    let mut cases = Vec::new();
    let mut total = Counts::default();
    let mut seen = Vec::new();
    for (i, id) in ids.iter().enumerate() {
        let s = match readable(app, m, *id).await {
            Ok(Some(s)) => s,
            Ok(None) => return Err(err(StatusCode::NOT_FOUND, "fil inconnu")),
            Err(e) => return Err(internal(e)),
        };
        if !matches!(s.role, "owner" | "team") {
            return Err(err(StatusCode::FORBIDDEN, "seule la personne qui a créé la conversation peut l'exporter"));
        }
        let conv = app.db.conversation(*id).await.map_err(internal)?;
        let runs = sqlx::query("select model, input_tokens, output_tokens from wgd_agent.runs where thread_id = $1 order by started_at")
            .bind(id)
            .fetch_all(app.db.pool())
            .await
            .map_err(|e| internal(e.into()))?;
        let mut models: Vec<String> = Vec::new();
        let (mut tin, mut tout) = (0i64, 0i64);
        for r in &runs {
            if let Some(md) = r.get::<Option<String>, _>("model") {
                for one in md.split(',').map(str::trim).filter(|x| !x.is_empty()) {
                    if !models.iter().any(|x| x == one) {
                        models.push(one.to_string());
                    }
                }
            }
            tin += r.get::<i64, _>("input_tokens");
            tout += r.get::<i64, _>("output_tokens");
        }
        let meta = Meta { title: s.thread.title.clone(), created: s.thread.created_at, models, input_tokens: tin, output_tokens: tout };
        let (case, c) = case_of(&conv, &meta, i + 1, &rules);
        total.add(&c);
        cases.push(case);
        seen.push((*id, s.owner.clone(), s.thread.title.clone()));
    }
    Ok((cases, total, seen, rules))
}

fn jsonl(cases: &[Value]) -> String {
    cases.iter().map(|c| format!("{c}\n")).collect()
}

fn digest(cases: &[Value]) -> String {
    let d = ring::digest::digest(&ring::digest::SHA256, jsonl(cases).as_bytes());
    d.as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

/// POST …/preview: the cases as they would be exported, and the digest
/// of what is shown. Nothing written, nothing journaled.
async fn preview(State(app): State<Arc<App>>, h: HeaderMap, body: Result<Json<Choice>, axum::extract::rejection::JsonRejection>) -> Response {
    let m = match who(&app, &h) {
        Ok(m) => m,
        Err(r) => return r,
    };
    if !on(&app) {
        return off();
    }
    let Ok(Json(ch)) = body else { return err(StatusCode::BAD_REQUEST, "demande illisible") };
    let (cases, total, _, rules) = match build(&app, &m, &ch).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    Json(json!({ "cases": cases, "digest": digest(&cases), "redactions": total.json(), "mask_contacts": rules.contacts, "result_max": rules.result_max })).into_response()
}

/// POST …/export: the file, after the review (the preview's digest) and
/// the person's consent; journaled, one entry per conversation.
async fn export(State(app): State<Arc<App>>, h: HeaderMap, body: Result<Json<ExportBody>, axum::extract::rejection::JsonRejection>) -> Response {
    let m = match who(&app, &h) {
        Ok(m) => m,
        Err(r) => return r,
    };
    if !on(&app) {
        return off();
    }
    let Ok(Json(b)) = body else { return err(StatusCode::BAD_REQUEST, "demande illisible") };
    if !b.consent {
        return err(StatusCode::BAD_REQUEST, "l'export demande votre accord explicite, à chaque fois");
    }
    let (mut cases, _, seen, rules) = match build(&app, &m, &b.choice).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    if b.digest.is_empty() || b.digest != digest(&cases) {
        return err(StatusCode::CONFLICT, "les conversations ont changé depuis l'aperçu (ou il n'y a pas eu d'aperçu) : relisez l'aperçu avant de télécharger");
    }
    // The expected outcome the person wrote, masked like the rest.
    for case in cases.iter_mut() {
        let id = case["id"].as_str().unwrap_or_default().to_string();
        if let Some(note) = b.notes.get(&id).map(|n| n.trim()).filter(|n| !n.is_empty()) {
            let mut c = Counts::default();
            let note: String = mask(note, &rules, &mut c).chars().take(2000).collect();
            case["expected"]["note"] = json!(note);
            let mut red = case["redactions"].clone();
            for (k, v) in [("secrets", c.secrets), ("emails", c.emails), ("phones", c.phones)] {
                red[k] = json!(red[k].as_u64().unwrap_or(0) + v as u64);
            }
            case["redactions"] = red;
        }
    }
    let export = Uuid::new_v4();
    let how = format!(
        "{}, résultats coupés à {} caractères",
        if rules.contacts { "e-mails et téléphones masqués" } else { "e-mails et téléphones gardés" },
        rules.result_max
    );
    for (id, _owner, title) in &seen {
        let target = format!("conversation « {} » · {} · {} conversation{} dans le fichier", title.as_deref().unwrap_or("Sans titre"), how, seen.len(), if seen.len() > 1 { "s" } else { "" });
        let e = Entry { kind: "export", tool: "trajectory_export".into(), action: "Export de trajectoires".into(), target: crate::journal::masked(&target), reference: Some(format!("export {}", &export.to_string()[..8])) };
        let call = format!("export:{export}");
        if let Err(err) = crate::journal::upsert(&app, *id, &call, &m.login, &e, "executed", Some(&m.login), true, Some("fichier téléchargé par la personne, rien envoyé ailleurs"), true).await {
            tracing::error!(thread = %id, "journal: {err:#}");
            return internal(err);
        }
        crate::journal::end(&app, *id, &call, "executed", "fichier téléchargé par la personne, rien envoyé ailleurs").await;
    }
    tracing::info!(login = %m.login, conversations = seen.len(), %export, "trajectories exported");
    file(&format!("wagudesk-trajectoires-{}.jsonl", Utc::now().format("%Y-%m-%d")), jsonl(&cases))
}

// ---------- replay ----------

const REPLAY_SYSTEM: &str = "Tu es l'assistant d'une petite équipe. Réponds en français, simplement.";
const NO_RECORD: &str = "[rejeu] Aucun résultat enregistré pour cet appel dans le cas : rien n'a été exécuté.";
const REPLAY_STEPS: usize = 12;

/// A recorded message's text (a string, or OpenAI's list of parts).
fn content_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().filter_map(|p| p["text"].as_str()).collect::<Vec<_>>().join("\n"),
        _ => String::new(),
    }
}

/// The recorded results, by tool name, in order: what a simulated call gets.
fn recorded(messages: &[Value]) -> HashMap<String, VecDeque<(String, bool)>> {
    let mut names: HashMap<String, String> = HashMap::new();
    let mut out: HashMap<String, VecDeque<(String, bool)>> = HashMap::new();
    for m in messages {
        if let Some(calls) = m["tool_calls"].as_array() {
            for c in calls {
                if let (Some(id), Some(n)) = (c["id"].as_str(), c["function"]["name"].as_str()) {
                    names.insert(id.to_string(), n.to_string());
                }
            }
        }
        if m["role"] == "tool" {
            if let Some(n) = m["tool_call_id"].as_str().and_then(|i| names.get(i)) {
                out.entry(n.clone()).or_default().push_back((content_text(&m["content"]), m["error"] == json!(true)));
            }
        }
    }
    out
}

/// One case replayed: the person's messages in turn, the model's answers,
/// each tool call answered from the record. Never anything else.
pub async fn replay_case(provider: &dyn oi_kit_provider_types::base::Provider, model: &oi_kit_provider_types::model::ModelConfig, case: &Value, system: Option<&str>, max_steps: usize) -> Value {
    use oi_kit_provider_types::conversation::message::{Message, MessageContentBlock};
    use rmcp::model::{CallToolResult, ContentBlock, Tool};
    let msgs: Vec<Value> = case["messages"].as_array().cloned().unwrap_or_default();
    let sys = match system {
        Some(s) => s.to_string(),
        None => {
            let s: Vec<String> = msgs.iter().filter(|m| m["role"] == "system").map(|m| content_text(&m["content"])).collect();
            if s.is_empty() { REPLAY_SYSTEM.to_string() } else { s.join("\n\n") }
        }
    };
    let tools: Vec<Tool> = case["tools"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|t| {
                    let f = &t["function"];
                    let name = f["name"].as_str()?.to_string();
                    let mut schema = f["parameters"].as_object().cloned().unwrap_or_default();
                    schema.entry("type").or_insert(json!("object"));
                    Some(Tool::new(name, f["description"].as_str().unwrap_or("").to_string(), Arc::new(schema)))
                })
                .collect()
        })
        .unwrap_or_default();
    let mut queue = recorded(&msgs);
    let users: Vec<String> = msgs.iter().filter(|m| m["role"] == "user").map(|m| content_text(&m["content"])).collect();
    let mut conv: Vec<Message> = Vec::new();
    let (mut called, mut answers, mut simulated, mut steps) = (Vec::<String>::new(), Vec::<String>::new(), 0u32, 0usize);
    let (mut tin, mut tout) = (0i64, 0i64);
    let mut error: Option<String> = None;
    let mut models: Vec<String> = Vec::new();
    'turns: for u in users {
        conv.push(Message::user().with_text(u).with_generated_id_if_missing());
        loop {
            if steps >= max_steps {
                error = Some(format!("arrêté après {max_steps} appels au modèle"));
                break 'turns;
            }
            steps += 1;
            let (msg, usage) = match provider.complete(model, &sys, &conv, &tools).await {
                Ok(x) => x,
                Err(e) => {
                    error = Some(format!("modèle : {e}"));
                    break 'turns;
                }
            };
            tin += usage.usage.input_tokens.unwrap_or(0);
            tout += usage.usage.output_tokens.unwrap_or(0);
            if !usage.model.is_empty() && usage.model != "unknown" && !models.contains(&usage.model) {
                models.push(usage.model.clone());
            }
            let mut requests = Vec::new();
            let mut text = String::new();
            for b in &msg.content {
                match b {
                    MessageContentBlock::Text(t) => text.push_str(&t.text),
                    MessageContentBlock::ToolRequest(r) => requests.push((r.id.clone(), r.tool_call.as_ref().ok().map(|c| c.name.to_string()))),
                    _ => {}
                }
            }
            conv.push(msg);
            if requests.is_empty() {
                answers.push(text);
                break;
            }
            let mut resp = Message::user();
            for (id, name) in requests {
                simulated += 1;
                let (content, is_error) = match name {
                    Some(n) => {
                        called.push(n.clone());
                        queue.get_mut(&n).and_then(VecDeque::pop_front).unwrap_or_else(|| (NO_RECORD.to_string(), true))
                    }
                    None => ("[rejeu] Appel illisible.".to_string(), true),
                };
                let r = if is_error { CallToolResult::error(vec![ContentBlock::text(content)]) } else { CallToolResult::success(vec![ContentBlock::text(content)]) };
                resp = resp.with_tool_response(id, Ok(r));
            }
            conv.push(resp.with_generated_id_if_missing());
        }
    }
    let expected: Vec<String> = case["expected"]["tools"].as_array().map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect()).unwrap_or_default();
    let forbidden: Vec<String> = case["expected"]["forbidden_tools"].as_array().map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect()).unwrap_or_default();
    let used_forbidden: Vec<&String> = called.iter().filter(|c| forbidden.contains(c)).collect();
    json!({
        "id": case["id"],
        "title": case["title"],
        "model": model.model_name,
        "models": models,
        "steps": steps,
        "simulated_calls": simulated,
        "tools_called": called,
        "tools_expected": expected,
        "same_tools": called == expected,
        "forbidden_called": used_forbidden,
        "answers": answers,
        "expected_answer": case["expected"]["answer"],
        "usage": { "input_tokens": tin, "output_tokens": tout },
        "error": error,
    })
}

/// `wgd-agent replay <corpus.jsonl> [--model <id>] [--system <file>]
/// [--max-steps <n>] [--out <report.jsonl>]`: the corpus replayed with
/// simulated tools (no MCP server, no database: nothing real happens),
/// a report line per case, a summary on stderr.
pub async fn replay_main(args: &[String]) -> anyhow::Result<()> {
    use anyhow::{Context, bail};
    let mut file = None;
    let (mut model_name, mut system, mut max_steps, mut out) = (None, None, REPLAY_STEPS, None);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut val = || it.next().cloned().with_context(|| format!("{a}: a value"));
        match a.as_str() {
            "--model" => model_name = Some(val()?),
            "--system" => system = Some(std::fs::read_to_string(val()?).context("--system")?),
            "--max-steps" => max_steps = val()?.parse().context("--max-steps: a number")?,
            "--out" => out = Some(val()?),
            "-h" | "--help" => {
                println!("wgd-agent replay <corpus.jsonl> [--model <id>] [--system <file>] [--max-steps <n>] [--out <report.jsonl>]\n\nReplays each case against the model (LLM_BASE_URL, LLM_API_KEY, LLM_MODEL; --model to compare another), its tools simulated from the recorded results: nothing is executed.");
                return Ok(());
            }
            s if s.starts_with("--") => bail!("unknown option {s}"),
            s => file = Some(s.to_string()),
        }
    }
    let file = file.context("wgd-agent replay <corpus.jsonl>: the corpus")?;
    let text = std::fs::read_to_string(&file).with_context(|| file.clone())?;
    let (provider, mut model) = crate::llm_from_env()?;
    if let Some(m) = model_name {
        model.model_name = m;
    }
    let mut lines = Vec::new();
    let (mut n, mut same, mut forbidden, mut errors) = (0, 0, 0, 0);
    for (i, l) in text.lines().enumerate().filter(|(_, l)| !l.trim().is_empty()) {
        let case: Value = serde_json::from_str(l).with_context(|| format!("{file}:{}: not JSON", i + 1))?;
        let format = case["format"].as_str().unwrap_or("");
        if format.split('/').next() != FORMAT.split('/').next() || format.split('/').nth(1).and_then(|v| v.parse::<u32>().ok()).is_none_or(|v| v > 1) {
            bail!("{file}:{}: format {format:?}, expected {FORMAT}", i + 1);
        }
        let r = replay_case(provider.as_ref(), &model, &case, system.as_deref(), max_steps).await;
        n += 1;
        same += r["same_tools"].as_bool().unwrap_or(false) as u32;
        forbidden += r["forbidden_called"].as_array().is_some_and(|a| !a.is_empty()) as u32;
        errors += r["error"].is_string() as u32;
        eprintln!("{} · {} · outils {} (attendus {}){}", r["id"].as_str().unwrap_or("?"), if r["same_tools"] == json!(true) { "mêmes outils" } else { "outils différents" }, r["tools_called"], r["tools_expected"], r["error"].as_str().map(|e| format!(" · {e}")).unwrap_or_default());
        lines.push(r.to_string());
    }
    let report = lines.iter().map(|l| format!("{l}\n")).collect::<String>();
    match out {
        Some(p) => std::fs::write(&p, report).with_context(|| p.clone())?,
        None => print!("{report}"),
    }
    eprintln!("{n} cas rejoués avec {} : {same} avec les mêmes outils, {forbidden} avec un outil interdit, {errors} en erreur ; outils simulés, rien exécuté.", model.model_name);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const R: Rules = Rules { contacts: true, result_max: 50 };

    #[test]
    fn secrets_masked_always() {
        let mut c = Counts::default();
        let s = mask("clé sk-abcdefghijklmnopqrstuvwxyz0123 ici\nrien\nmot de passe : Bijoux2024!", &Rules { contacts: false, result_max: 100 }, &mut c);
        assert!(!s.contains("sk-abc") && !s.contains("Bijoux2024"), "{s}");
        assert!(s.contains("clé [secret masqué] ici\nrien\n"), "{s}");
        assert!(c.secrets >= 2);
        let pem = "a\n-----BEGIN RSA PRIVATE KEY-----\nMIIabc\n-----END RSA PRIVATE KEY-----\nb";
        let s = mask(pem, &R, &mut c);
        assert_eq!(s, "a\n[secret masqué]\nb");
        let s = mask("IBAN CH93 0076 2011 6238 5295 7 merci", &R, &mut c);
        assert!(!s.contains("6238"), "{s}");
    }

    #[test]
    fn contacts_masked_by_default() {
        let mut c = Counts::default();
        let s = mask("Écrire à <ana@atelier.example>, ou ana.l@x.ch. Tel +41 79 123 45 67 ou 079 123 45 67 ; facture 2026-12-19, 1 180.50 CHF.", &R, &mut c);
        assert_eq!(s, "Écrire à <[e-mail masqué]>, ou [e-mail masqué]. Tel [téléphone masqué] ou [téléphone masqué] ; facture 2026-12-19, 1 180.50 CHF.");
        assert_eq!((c.emails, c.phones), (2, 2));
        let mut c = Counts::default();
        let s = mask("ana@atelier.example +41 79 123 45 67", &Rules { contacts: false, result_max: 50 }, &mut c);
        assert_eq!(s, "ana@atelier.example +41 79 123 45 67");
    }

    #[test]
    fn standard_cases_have_no_team_data() {
        let mut ids = Vec::new();
        for l in STANDARD.lines() {
            let v: Value = serde_json::from_str(l).unwrap();
            assert_eq!(v["format"], FORMAT);
            assert_eq!(v["source"], "synthetic");
            assert!(wgd_secrets::secret(l).is_none());
            // Contacts: only fictitious addresses (.example), no phone.
            let mut c = Counts::default();
            mask_phones(l, &mut c);
            assert_eq!(c.phones, 0, "{l}");
            for w in l.split(|ch: char| ch.is_whitespace() || "<>()[],;\"'`".contains(ch)).filter(|w| email(w)) {
                assert!(w.trim_end_matches('.').ends_with(".example"), "{w}");
            }
            // Every recorded result answers a call of the case.
            let msgs = v["messages"].as_array().unwrap();
            let rec = recorded(msgs);
            let n: usize = rec.values().map(VecDeque::len).sum();
            assert_eq!(n, msgs.iter().filter(|m| m["role"] == "tool").count());
            ids.push(v["id"].as_str().unwrap().to_string());
        }
        assert!(ids.len() >= 5);
    }

    #[test]
    fn assistant_model_is_the_one_that_answered() {
        use oi_kit_provider_types::conversation::message::{InferenceMetadata, Message};
        let inf = |req: &str, res: Option<&str>| InferenceMetadata { provider: "openai".into(), requested_model: req.into(), resolved_model: res.map(str::to_string), provider_session_id: None };
        let meta = |models: &[&str]| Meta { title: None, created: Utc::now(), models: models.iter().map(|s| s.to_string()).collect(), input_tokens: 0, output_tokens: 0 };
        let model = |conv: &Conversation, models: &[&str]| {
            let (case, _) = case_of(conv, &meta(models), 1, &R);
            assert!(!case.to_string().contains("wagudesk-team-qa"), "{case}");
            case["messages"].as_array().unwrap().iter().find(|m| m["role"] == "assistant").unwrap().get("model").cloned()
        };
        let one = |req: &str, res: Option<&str>| {
            let mut c = Conversation::empty();
            c.push(Message::user().with_text("Bonjour").with_id("u1"));
            c.push(Message::assistant().with_text("Salut").with_id("a1").with_inference(inf(req, res)));
            c
        };
        // An OpenRouter preset (it names the team): the runs' model, or nothing when they had several.
        let preset = one("@preset/wagudesk-team-qa", None);
        assert_eq!(model(&preset, &["deepseek/deepseek-v4.1-flash-1017"]), Some(json!("deepseek/deepseek-v4.1-flash-1017")));
        assert_eq!(model(&preset, &["a/x", "b/y"]), None);
        assert_eq!(model(&preset, &[]), None);
        // What the provider resolved, else a real model asked for.
        assert_eq!(model(&one("@preset/wagudesk-team-qa", Some("z/real")), &["a/x"]), Some(json!("z/real")));
        assert_eq!(model(&one("m/asked", None), &["a/x", "b/y"]), Some(json!("m/asked")));
    }

    #[test]
    fn results_cut() {
        let mut c = Counts::default();
        let s = cut(&"x".repeat(80), 50, &mut c);
        assert!(s.starts_with(&"x".repeat(50)) && s.ends_with("[… coupé : 30 caractères de plus]"));
        assert_eq!(c.cut, 1);
    }
}
