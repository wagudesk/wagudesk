//! Routines (docs/BACKLOG.md 18): a sequence of tool calls written once,
//! run by wgd-agent itself, without the model between the steps. The
//! assistant starts one with `routine_run` (builtin.rs): one call instead
//! of a model turn per step, and a result computed here, not retold.
//!
//! Where they come from (`all`):
//! - wagudesk's catalogue, `agent/routines.toml`, built in and versioned
//!   (AGENT_ROUTINES=<file> replaces it: tests, a trial);
//! - the team's own, `assistant/routines.toml` in its workspace (memory.rs:
//!   written by an admin, or by the assistant after the person's yes like
//!   any change to the team's memory: tools.rs ALWAYS_ASK); same format;
//!   an id the catalogue already has is not taken.
//!
//! What a routine may do, checked when it is read (`validate`): only read
//! (each `call` is one of READS: lists and reads of the stack's servers),
//! at most MAX_STEPS steps; then deterministic steps on what the calls
//! gave: group and sum (`group_by`, amounts in cents), a CSV.
//!
//! How a run keeps the rules of a model's run (`run`):
//! - each call is made as the person who asked (her bearer, dunning.rs
//!   `Mcp`): the servers check her rights as for her own calls; a
//!   sub-agent's narrowed tools narrow its routines too;
//! - the gate: a step that the rules in force would ask for (the team's or
//!   the operator's, and ALWAYS_ASK) makes the routine_run call itself ask
//!   (tools.rs `Gate`), before anything runs; at run time a step that asks
//!   without that yes in the thread stops the routine (`unconfirmed`);
//! - the journal: each call goes through journal.rs `entry` as the model's
//!   would (a sensitive one is journaled as it starts and ends);
//! - limits: the whole run at most `max_seconds`, a step at most
//!   `max_rows` rows, a text answer at most TEXT_MAX, a CSV at most
//!   CSV_MAX; a list its tool says is incomplete (`complete`) stops it.
//!
//! A run stops at the first step that fails or goes past a limit: the
//! report says which step and why, and nothing is presented as a result
//! (no file; the tool answers with an error). Files are kept only once
//! every step is done.
//!
//! Fiche 06 (procedure.rs, branch feat/issue-8-procedures) is the other
//! side: a fixed business procedure that pauses for a person's decision
//! and resumes after a restart. A routine never waits: it runs at once,
//! reads only, and ends with a result or a stop.
//!
//! On for a team with customer.toml [modules] routines (wgd-cp writes
//! `"routines": true` in AGENT_TOOLS, tools.json); off, routine_list and
//! routine_run are not listed and refuse.

use crate::App;
use crate::dunning::{CallError, Mcp};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::{Duration, Instant};
use uuid::Uuid;

/// The built-in tools (builtin.rs).
pub const TOOLS: &[&str] = &["routine_list", "routine_run"];
const RUN: &str = "routine_run";
/// The team's routines, in its workspace.
pub const TEAM_FILE: &str = "assistant/routines.toml";
const BUILTIN: &str = include_str!("../routines.toml");

const MAX_STEPS: usize = 10;
const SECONDS_DEFAULT: u64 = 60;
const SECONDS_MAX: u64 = 300;
const ROWS_DEFAULT: usize = 1000;
const ROWS_MAX: usize = 5000;
/// A call's text answer kept for the report (more: the routine stops).
const TEXT_MAX: usize = 20_000;
const CSV_MAX: usize = 2 << 20;
/// Rows of the result shown in the report (all of them in the CSV).
const SHOWN_ROWS: usize = 50;

/// What a routine may call: the tools that only read, by server.
pub const READS: &[(&str, &[&str])] = &[
    ("compta", &["compta_thirdparties", "compta_thirdparty", "compta_products", "compta_proposals", "compta_proposal", "compta_invoices", "compta_invoice", "compta_overdue_invoices", "compta_payment_setup"]),
    ("mail", &["mail_accounts", "mail_folders", "mail_list"]),
    ("dns", &["dns_zones", "dns_records"]),
    ("site", &["site_overview", "site_read", "proposal_list", "site_history"]),
    ("llm", &["llm_usage", "llm_models"]),
    ("git", crate::tools::GIT_READS),
];

/// Whether the team has routines.
pub fn enabled(app: &App) -> bool {
    app.tools.get().routines
}

/// Whether a call is routine_run (with or without its server's prefix).
pub fn is_run(name: &str) -> bool {
    name == RUN || name == "agent__routine_run"
}

// ------------------------------------------------------------ the format

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct RawFile {
    #[serde(default)]
    routine: Vec<RawRoutine>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRoutine {
    id: String,
    version: Option<u32>,
    name: String,
    #[serde(default)]
    description: String,
    max_seconds: Option<u64>,
    max_rows: Option<usize>,
    #[serde(default)]
    step: Vec<RawStep>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawStep {
    id: String,
    title: String,
    call: Option<String>,
    args: Option<Value>,
    rows: Option<String>,
    complete: Option<String>,
    from: Option<String>,
    group_by: Option<String>,
    count: Option<String>,
    #[serde(default)]
    sum: Vec<String>,
    csv: Option<String>,
    #[serde(default)]
    columns: Vec<RawColumn>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawColumn {
    field: String,
    title: String,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Source {
    Wagudesk,
    Team,
}

#[derive(Clone, Debug)]
pub struct Routine {
    pub id: String,
    pub version: Option<u32>,
    pub name: String,
    pub description: String,
    pub source: Source,
    pub max_seconds: u64,
    pub max_rows: usize,
    pub steps: Vec<Step>,
}

#[derive(Clone, Debug)]
pub struct Step {
    pub id: String,
    pub title: String,
    pub kind: Kind,
}

#[derive(Clone, Debug)]
pub enum Kind {
    Call { server: String, tool: String, args: Map<String, Value>, rows: Option<String>, complete: Option<String> },
    /// `from`: the index of an earlier step that gives rows.
    Group { from: usize, by: String, count: String, sum: Vec<String> },
    Csv { from: usize, name: String, columns: Vec<(String, String)> },
}

impl Kind {
    fn gives_rows(&self) -> bool {
        match self {
            Kind::Call { rows, .. } => rows.is_some(),
            Kind::Group { .. } | Kind::Csv { .. } => true,
        }
    }
}

impl Routine {
    fn label(&self) -> String {
        match (self.source, self.version) {
            (Source::Wagudesk, Some(v)) => format!("fournie par wagudesk, version {v}"),
            (Source::Wagudesk, None) => "fournie par wagudesk".into(),
            (Source::Team, Some(v)) => format!("de l'équipe ({TEAM_FILE}), version {v}"),
            (Source::Team, None) => format!("de l'équipe ({TEAM_FILE})"),
        }
    }
}

fn plain_name(s: &str, extra: &str, max: usize) -> bool {
    !s.is_empty() && s.len() <= max && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || extra.contains(c))
}

fn one_line(s: &str, what: &str, max: usize) -> Result<String, String> {
    let s = s.trim();
    if s.is_empty() || s.chars().count() > max || s.chars().any(char::is_control) {
        return Err(format!("{what} : une ligne de 1 à {max} caractères"));
    }
    Ok(s.to_string())
}

/// A routine as written, checked: Err says what is wrong (French: shown
/// to the person and to the admins).
fn validate(r: RawRoutine, source: Source) -> Result<Routine, String> {
    if !plain_name(&r.id, "-", 60) || r.id.len() < 2 || !r.id.starts_with(|c: char| c.is_ascii_lowercase()) {
        return Err("id : de 2 à 60 caractères a-z, 0-9 et -, une lettre d'abord".into());
    }
    if source == Source::Wagudesk && r.version.is_none_or(|v| v == 0) {
        return Err("version : un nombre, 1 et plus".into());
    }
    let name = one_line(&r.name, "name", 100)?;
    let description = if r.description.trim().is_empty() { String::new() } else { one_line(&r.description, "description", 500)? };
    let max_seconds = r.max_seconds.unwrap_or(SECONDS_DEFAULT);
    if !(1..=SECONDS_MAX).contains(&max_seconds) {
        return Err(format!("max_seconds : de 1 à {SECONDS_MAX}"));
    }
    let max_rows = r.max_rows.unwrap_or(ROWS_DEFAULT);
    if !(1..=ROWS_MAX).contains(&max_rows) {
        return Err(format!("max_rows : de 1 à {ROWS_MAX}"));
    }
    if r.step.is_empty() || r.step.len() > MAX_STEPS {
        return Err(format!("de 1 à {MAX_STEPS} étapes ([[routine.step]])"));
    }
    let mut steps: Vec<Step> = Vec::new();
    for (n, s) in r.step.into_iter().enumerate() {
        let at = format!("étape {}", n + 1);
        if !plain_name(&s.id, "_-", 40) {
            return Err(format!("{at} : id de 1 à 40 caractères a-z, 0-9, _ et -"));
        }
        if steps.iter().any(|x| x.id == s.id) {
            return Err(format!("{at} : l'id « {} » est déjà pris", s.id));
        }
        let title = one_line(&s.title, &format!("{at} : title"), 120)?;
        let from = |f: &Option<String>| -> Result<usize, String> {
            let f = f.as_deref().ok_or_else(|| format!("{at} : from (l'étape dont elle prend les lignes) manque"))?;
            let i = steps.iter().position(|x| x.id == f).ok_or_else(|| format!("{at} : from = « {f} » n'est pas une étape d'avant"))?;
            if !steps[i].kind.gives_rows() {
                return Err(format!("{at} : l'étape « {f} » ne donne pas de lignes (un appel sans `rows`)"));
            }
            Ok(i)
        };
        let field = |f: &str, what: &str| -> Result<String, String> {
            let f = f.trim();
            if f.is_empty() || f.len() > 60 || f.chars().any(|c| c.is_control() || c.is_whitespace()) {
                return Err(format!("{at} : {what} : un nom de champ"));
            }
            Ok(f.to_string())
        };
        let kinds = [s.call.is_some(), s.group_by.is_some(), s.csv.is_some()].iter().filter(|x| **x).count();
        if kinds != 1 {
            return Err(format!("{at} : une seule de call, group_by ou csv"));
        }
        let kind = if let Some(call) = &s.call {
            if s.from.is_some() || !s.sum.is_empty() || s.count.is_some() || !s.columns.is_empty() {
                return Err(format!("{at} : un appel prend call, args, rows et complete seulement"));
            }
            let (server, tool) = call.split_once("__").ok_or_else(|| format!("{at} : call = \"<serveur>__<outil>\", par exemple \"compta__compta_invoices\""))?;
            if !READS.iter().any(|(srv, tools)| *srv == server && tools.contains(&tool)) {
                return Err(format!("{at} : {call} n'est pas permis : une routine ne fait que lire, avec les outils de lecture de compta, mail, dns, site, llm et git"));
            }
            let args = match s.args {
                None => Map::new(),
                Some(Value::Object(m)) => m,
                Some(_) => return Err(format!("{at} : args est une table ({{ clé = valeur }})")),
            };
            let rows = s.rows.as_deref().map(|r| field(r, "rows")).transpose()?;
            let complete = s.complete.as_deref().map(|c| field(c, "complete")).transpose()?;
            if complete.is_some() && rows.is_none() {
                return Err(format!("{at} : complete va avec rows"));
            }
            Kind::Call { server: server.to_string(), tool: tool.to_string(), args, rows, complete }
        } else if let Some(by) = &s.group_by {
            if s.args.is_some() || s.rows.is_some() || s.complete.is_some() || !s.columns.is_empty() {
                return Err(format!("{at} : un regroupement prend from, group_by, count et sum seulement"));
            }
            let from = from(&s.from)?;
            let by = field(by, "group_by")?;
            let count = field(s.count.as_deref().unwrap_or("nombre"), "count")?;
            let sum = s.sum.iter().map(|f| field(f, "sum")).collect::<Result<Vec<_>, _>>()?;
            if sum.len() > 10 || sum.iter().any(|f| *f == by || *f == count) {
                return Err(format!("{at} : sum : au plus 10 champs, autres que group_by et count"));
            }
            Kind::Group { from, by, count, sum }
        } else {
            let name = s.csv.clone().unwrap_or_default();
            if s.args.is_some() || s.rows.is_some() || s.complete.is_some() || !s.sum.is_empty() || s.count.is_some() {
                return Err(format!("{at} : un CSV prend from, csv et columns seulement"));
            }
            let stem = name.strip_suffix(".csv").unwrap_or("");
            if stem.is_empty() || name.len() > 80 || !stem.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c)) {
                return Err(format!("{at} : csv = \"<nom>.csv\" (lettres, chiffres, . _ et -)"));
            }
            let from = from(&s.from)?;
            if s.columns.is_empty() || s.columns.len() > 30 {
                return Err(format!("{at} : columns : de 1 à 30 colonnes {{ field, title }}"));
            }
            let columns = s.columns.iter().map(|c| Ok((field(&c.field, "columns.field")?, one_line(&c.title, &format!("{at} : columns.title"), 60)?))).collect::<Result<Vec<_>, String>>()?;
            Kind::Csv { from, name, columns }
        };
        steps.push(Step { id: s.id, title, kind });
    }
    Ok(Routine { id: r.id, version: r.version, name, description, source, max_seconds, max_rows, steps })
}

/// Routines read, and (id, what is wrong) for those not valid.
type Parsed = (Vec<Routine>, Vec<(String, String)>);

/// A file's routines: the valid ones, and (id, what is wrong) for the
/// others. Err: the file itself is unreadable.
fn parse(text: &str, source: Source) -> Result<Parsed, String> {
    let f: RawFile = toml::from_str(text).map_err(|e| e.message().to_string())?;
    let (mut ok, mut bad) = (Vec::new(), Vec::new());
    for r in f.routine {
        let id = r.id.clone();
        match validate(r, source) {
            Ok(r) if ok.iter().any(|x: &Routine| x.id == r.id) => bad.push((id, "id déjà pris dans ce fichier".into())),
            Ok(r) => ok.push(r),
            Err(e) => bad.push((id, e)),
        }
    }
    Ok((ok, bad))
}

/// wagudesk's catalogue (AGENT_ROUTINES, else the built-in one).
fn catalogue() -> Parsed {
    let text = match std::env::var("AGENT_ROUTINES").ok().filter(|s| !s.trim().is_empty()) {
        Some(p) => match std::fs::read_to_string(&p) {
            Ok(t) => t,
            Err(e) => {
                tracing::error!("AGENT_ROUTINES {p}: {e}");
                return (vec![], vec![]);
            }
        },
        None => BUILTIN.to_string(),
    };
    parse(&text, Source::Wagudesk).unwrap_or_else(|e| {
        tracing::error!("routines catalogue: {e}");
        (vec![], vec![])
    })
}

/// Every routine the team has, and what is wrong with the others (id or
/// file, why).
pub struct Listing {
    pub routines: Vec<Routine>,
    pub problems: Vec<(String, String)>,
    pub team_file: bool,
}

pub async fn all(app: &App) -> Listing {
    let (mut routines, mut problems) = catalogue();
    let mut team_file = false;
    if let Some(m) = app.memory.as_ref() {
        match m.team_file(TEAM_FILE).await {
            Ok(None) => {}
            Ok(Some(t)) => {
                team_file = true;
                match parse(&t, Source::Team) {
                    Ok((ok, bad)) => {
                        problems.extend(bad);
                        for r in ok {
                            if routines.iter().any(|x| x.id == r.id) {
                                problems.push((r.id, "id déjà pris par une routine de wagudesk : celle de l'équipe est ignorée".into()));
                            } else {
                                routines.push(r);
                            }
                        }
                    }
                    Err(e) => problems.push((TEAM_FILE.into(), format!("illisible : {e}"))),
                }
            }
            Err(e) => problems.push((TEAM_FILE.into(), format!("pas lu : {e}"))),
        }
    }
    Listing { routines, problems, team_file }
}

/// The servers a routine calls that the team has not connected (tools.json
/// `servers`: its modules), in order, once each (GitHub #54: such a
/// routine is not offered, and not run).
fn unconnected(r: &Routine, connected: &[&str]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for s in &r.steps {
        if let Kind::Call { server, .. } = &s.kind {
            if !connected.contains(&server.as_str()) && !out.contains(server) {
                out.push(server.clone());
            }
        }
    }
    out
}

fn connected(app: &App) -> Vec<String> {
    app.tools.get().servers.iter().map(|s| s.name.clone()).collect()
}

/// The routine `id`, or why there is none to run.
async fn find(app: &App, id: &str) -> Result<Routine, String> {
    let l = all(app).await;
    if let Some(r) = l.routines.into_iter().find(|r| r.id == id) {
        return Ok(r);
    }
    match l.problems.into_iter().find(|(i, _)| i == id) {
        Some((_, why)) => Err(format!("La routine « {id} » n'est pas valable ({why}) : rien n'a été fait.")),
        None => Err(format!("no routine {id:?} (routine_list lists them): nothing was done")),
    }
}

// -------------------------------------------------------------- the gate

/// The rules the gate applies now (tools.rs `Gate`).
fn rules_now(app: &App) -> Vec<String> {
    let (mut r, _) = crate::tools::rules(app);
    r.extend(crate::tools::ALWAYS_ASK.iter().map(|s| s.to_string()));
    r
}

/// The steps the rules would ask for, had the model made the call: their
/// numbers (1 and up).
pub fn asking(r: &Routine, rules: &[String]) -> Vec<usize> {
    r.steps
        .iter()
        .enumerate()
        .filter(|(_, s)| match &s.kind {
            Kind::Call { server, tool, args, .. } => rules.iter().any(|rule| crate::tools::asks(rule, &format!("{server}__{tool}"), Some(args))),
            _ => false,
        })
        .map(|(i, _)| i + 1)
        .collect()
}

/// For the gate: whether this routine_run call asks (one of its steps
/// would). An unknown routine does not: the run refuses it anyway.
pub async fn gate_asks(app: &App, args: Option<&Map<String, Value>>, rules: &[&str]) -> bool {
    let Some(id) = args.and_then(|a| a.get("id")).and_then(Value::as_str) else { return false };
    let Ok(r) = find(app, id.trim()).await else { return false };
    let rules: Vec<String> = rules.iter().map(|s| s.to_string()).collect();
    !asking(&r, &rules).is_empty()
}

// --------------------------------------------------------------- the run

/// What a step gave.
enum Out {
    Rows(Vec<Map<String, Value>>),
    Text(String),
    /// A CSV to hand over (kept only once every step is done).
    File { name: String, bytes: Vec<u8>, rows: usize },
}

/// A value as a cell or a key.
fn text_of(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(v) => v.to_string(),
    }
}

/// An amount in cents: "1200.00", "-5.5", 80, "1 200,00"; more than two
/// decimals only if they are zeros (never rounded).
pub fn cents(v: Option<&Value>) -> Option<i128> {
    let s = match v {
        None | Some(Value::Null) => return Some(0),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::String(s)) => s.trim().replace([' ', '\u{a0}', '\''], "").replace(',', "."),
        _ => return None,
    };
    if s.is_empty() {
        return Some(0);
    }
    let (neg, s) = match s.strip_prefix('-') {
        Some(r) => (true, r.to_string()),
        None => (false, s),
    };
    let (int, frac) = s.split_once('.').unwrap_or((&s, ""));
    if int.is_empty() || !int.chars().all(|c| c.is_ascii_digit()) || !frac.chars().all(|c| c.is_ascii_digit()) || int.len() > 18 {
        return None;
    }
    let (keep, rest) = frac.split_at(frac.len().min(2));
    if rest.chars().any(|c| c != '0') {
        return None;
    }
    let c: i128 = int.parse::<i128>().ok()? * 100 + format!("{keep:0<2}").parse::<i128>().ok()?;
    Some(if neg { -c } else { c })
}

pub fn money(c: i128) -> String {
    format!("{}{}.{:02}", if c < 0 { "-" } else { "" }, c.abs() / 100, c.abs() % 100)
}

/// One row per value of `by` (sorted), with the count and the sums.
pub fn group(rows: &[Map<String, Value>], by: &str, count: &str, sum: &[String]) -> Result<Vec<Map<String, Value>>, String> {
    let mut groups: BTreeMap<String, (u64, Vec<i128>)> = BTreeMap::new();
    for (n, r) in rows.iter().enumerate() {
        let g = groups.entry(text_of(r.get(by))).or_insert_with(|| (0, vec![0; sum.len()]));
        g.0 += 1;
        for (i, f) in sum.iter().enumerate() {
            let c = cents(r.get(f)).ok_or_else(|| format!("montant illisible dans « {f} » à la ligne {} : {}", n + 1, text_of(r.get(f)).chars().take(40).collect::<String>()))?;
            g.1[i] = g.1[i].checked_add(c).ok_or("somme trop grande")?;
        }
    }
    Ok(groups
        .into_iter()
        .map(|(k, (n, sums))| {
            let mut m = Map::new();
            m.insert(by.to_string(), json!(k));
            m.insert(count.to_string(), json!(n));
            for (f, c) in sum.iter().zip(sums) {
                m.insert(f.clone(), json!(money(c)));
            }
            m
        })
        .collect())
}

/// The CSV of these rows (UTF-8 with BOM, `;`: journal.rs's cells, a
/// formula read as text).
pub fn csv(rows: &[Map<String, Value>], columns: &[(String, String)]) -> String {
    let mut out = String::from("\u{feff}");
    out += &crate::journal::csv_line(&columns.iter().map(|(_, t)| t.as_str()).collect::<Vec<_>>());
    for r in rows {
        out += &crate::journal::csv_line(&columns.iter().map(|(f, _)| text_of(r.get(f))).collect::<Vec<_>>());
    }
    out
}

/// The rows at `path` ("a.b") of a JSON answer.
fn rows_at(v: &Value, path: &str) -> Option<Vec<Map<String, Value>>> {
    let mut at = v;
    for k in path.split('.') {
        at = at.get(k)?;
    }
    at.as_array()?.iter().map(|x| x.as_object().cloned()).collect()
}

/// The field at `path` of a JSON answer.
fn field_at<'a>(v: &'a Value, path: &str) -> Option<&'a Value> {
    let mut at = v;
    for k in path.split('.') {
        at = at.get(k)?;
    }
    Some(at)
}

/// How each step went, for the report.
enum Done {
    Ok(String),
    Stopped(String),
    NotRun,
}

fn report_steps(r: &Routine, done: &[Done]) -> String {
    r.steps
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let call = match &s.kind {
                Kind::Call { server, tool, .. } => format!(" ({server}__{tool})"),
                _ => String::new(),
            };
            let what = match done.get(i) {
                Some(Done::Ok(t)) => t.clone(),
                Some(Done::Stopped(why)) => format!("arrêt : {why}"),
                Some(Done::NotRun) | None => "pas faite".into(),
            };
            format!("{}. {}{call} : {what}", i + 1, s.title)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The stop: which step, why, and that nothing is a result.
fn stopped(r: &Routine, done: &mut Vec<Done>, at: usize, why: String) -> String {
    done.truncate(at);
    done.push(Done::Stopped(why.clone()));
    while done.len() < r.steps.len() {
        done.push(Done::NotRun);
    }
    format!(
        "Routine « {} » ({}) arrêtée à l'étape {} ({}) : {why}\n\nAucun résultat n'est produit : ce qui a été lu avant l'arrêt n'est pas un résultat complet, aucun fichier n'a été créé.\n\n{}\n\n(For the assistant: the routine stopped; say so in one sentence with its reason, do not make up the result yourself.)",
        r.name,
        r.label(),
        at + 1,
        r.steps[at].title,
        report_steps(r, done)
    )
}

/// A table of rows as text, columns given (at most SHOWN_ROWS lines).
fn table(rows: &[Map<String, Value>], columns: &[(String, String)]) -> String {
    let mut out = vec![columns.iter().map(|(_, t)| t.as_str()).collect::<Vec<_>>().join(" | ")];
    for r in rows.iter().take(SHOWN_ROWS) {
        out.push(columns.iter().map(|(f, _)| text_of(r.get(f)).replace(['\n', '\r'], " ")).collect::<Vec<_>>().join(" | "));
    }
    if rows.len() > SHOWN_ROWS {
        out.push(format!("… et {} autres lignes (toutes dans le fichier)", rows.len() - SHOWN_ROWS));
    }
    out.join("\n")
}

/// The columns to show a step's rows with.
fn columns_of(r: &Routine, i: usize, rows: &[Map<String, Value>]) -> Vec<(String, String)> {
    match &r.steps[i].kind {
        Kind::Csv { columns, .. } => columns.clone(),
        Kind::Group { by, count, sum, .. } => [by.clone(), count.clone()].into_iter().chain(sum.iter().cloned()).map(|f| (f.clone(), f)).collect(),
        Kind::Call { .. } => rows.first().map(|m| m.keys().take(8).map(|k| (k.clone(), k.clone())).collect()).unwrap_or_default(),
    }
}

/// Runs the routine `id` for `login` in her conversation `thread`, as
/// the routine_run call `call` (its id: the gate's answer to it). Ok: the
/// report with the result; Err: why it did not run, or where it stopped.
pub async fn run(app: &Arc<App>, login: &str, thread: Uuid, call: Option<&str>, scope: &crate::tools::Scope, id: &str) -> Result<String, String> {
    if !enabled(app) {
        return Err("routines are not on for this team (an operator turns them on)".into());
    }
    let r = find(app, id.trim()).await?;
    let servers = connected(app);
    let off = unconnected(&r, &servers.iter().map(String::as_str).collect::<Vec<_>>());
    if !off.is_empty() {
        return Err(format!("Routine « {} » indisponible : le module {} n'est pas branché pour l'équipe. Rien n'a été fait.", r.name, off.join(", ")));
    }
    // A sub-agent's narrowed tools narrow its routines (tools.rs Scope).
    if *scope != crate::tools::Scope::default() {
        for (i, s) in r.steps.iter().enumerate() {
            if let Kind::Call { server, tool, .. } = &s.kind {
                let kept = scope.keep(server, vec![]).is_some_and(|k| k.is_empty() || k.iter().any(|t| t == tool));
                if !kept {
                    return Err(format!("Routine « {} » non autorisée ici : l'étape {} ({server}__{tool}) n'est pas dans les outils de ce sous-agent. Rien n'a été fait.", r.name, i + 1));
                }
            }
        }
    }
    // The gate: a step that asks needs this call's yes (tools.rs Gate asked it).
    let asks = asking(&r, &rules_now(app));
    if !asks.is_empty() {
        let yes = match call {
            Some(c) => app.db.conversation(thread).await.map(|conv| crate::view::answers(&conv).get(c).copied() == Some("allow")).unwrap_or(false),
            None => false,
        };
        if !yes {
            let list = asks.iter().map(|n| format!("{n} ({})", r.steps[n - 1].title)).collect::<Vec<_>>().join(", ");
            return Err(format!("Routine « {} » non autorisée : l'étape {list} demande une confirmation qui n'a pas été donnée. Rien n'a été fait.", r.name));
        }
    }
    tracing::info!(login, %thread, routine = r.id, "routine");
    let started = Instant::now();
    let deadline = started + Duration::from_secs(r.max_seconds);
    let run_id = Uuid::new_v4().simple().to_string();
    let mut outs: Vec<Out> = Vec::new();
    let mut done: Vec<Done> = Vec::new();
    let mut servers: HashMap<String, Mcp> = HashMap::new();
    let mut failure: Option<(usize, String)> = None;
    for (i, s) in r.steps.iter().enumerate() {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            failure = Some((i, format!("la routine dépasse sa durée maximale ({} s).", r.max_seconds)));
            break;
        }
        let out = match &s.kind {
            Kind::Call { server, tool, args, rows, complete } => step_call(app, login, thread, &run_id, s, &mut servers, server, tool, args, rows.as_deref(), complete.as_deref(), r.max_rows, left, r.max_seconds).await,
            Kind::Group { from, by, count, sum } => match &outs[*from] {
                Out::Rows(rows) => group(rows, by, count, sum).map(Out::Rows),
                _ => Err("étape source sans lignes.".into()),
            },
            Kind::Csv { from, name, columns } => match &outs[*from] {
                Out::Rows(rows) => {
                    let text = csv(rows, columns);
                    if text.len() > CSV_MAX {
                        Err(format!("le CSV dépasse sa taille maximale ({} Mo).", CSV_MAX >> 20))
                    } else {
                        Ok(Out::File { name: name.clone(), bytes: text.into_bytes(), rows: rows.len() })
                    }
                }
                _ => Err("étape source sans lignes.".into()),
            },
        };
        match out {
            Ok(o) => {
                done.push(Done::Ok(match &o {
                    Out::Rows(v) if matches!(s.kind, Kind::Group { .. }) => format!("{} groupe(s).", v.len()),
                    Out::Rows(v) => format!("{} ligne(s).", v.len()),
                    Out::Text(t) => format!("{} caractère(s) lus.", t.chars().count()),
                    Out::File { name, rows, .. } => format!("{name} ({rows} ligne(s))."),
                }));
                outs.push(o);
            }
            Err(why) => {
                failure = Some((i, why));
                break;
            }
        }
    }
    for (_, m) in servers.drain() {
        m.close().await;
    }
    if let Some((at, why)) = failure {
        tracing::info!(login, %thread, routine = r.id, step = at + 1, "routine stopped: {why}");
        return Err(stopped(&r, &mut done, at, why));
    }
    // Every step done: the files kept now, then the report.
    let mut links = Vec::new();
    for o in &outs {
        if let Out::File { name, bytes, .. } = o {
            let fid = Uuid::new_v4();
            if let Err(e) = app.db.add_file(fid, thread, login, name, bytes).await {
                tracing::error!("routine file: {e:#}");
                let at = r.steps.len() - 1;
                return Err(stopped(&r, &mut done, at, "le fichier n'a pas pu être gardé (erreur du serveur).".into()));
            }
            links.push(format!("[{name}](/api/v1/threads/{thread}/files/{fid})"));
        }
    }
    let mut out = format!(
        "Routine « {} » ({}) : terminée en {:.1} s, {} étape(s) sans le modèle entre elles.\n\n{}",
        r.name,
        r.label(),
        started.elapsed().as_secs_f32(),
        r.steps.len(),
        report_steps(&r, &done)
    );
    // The result: the last step's rows (as its CSV shows them), and the texts read.
    if let Some(i) = (0..outs.len()).rev().find(|i| matches!(outs[*i], Out::Rows(_) | Out::File { .. })) {
        let rows: &[Map<String, Value>] = match (&outs[i], &r.steps[i].kind) {
            (Out::File { .. }, Kind::Csv { from, .. }) => match &outs[*from] {
                Out::Rows(v) => v,
                _ => &[],
            },
            (Out::Rows(v), _) => v,
            _ => &[],
        };
        let cols = columns_of(&r, i, rows);
        out += &format!("\n\nRésultat ({} ligne(s)) :\n{}", rows.len(), if rows.is_empty() { "(aucune ligne)".into() } else { table(rows, &cols) });
    }
    for (o, s) in outs.iter().zip(&r.steps) {
        if let Out::Text(t) = o {
            out += &format!("\n\n{} :\n{}", s.title, t.trim());
        }
    }
    if !links.is_empty() {
        out += &format!("\n\nFichier pour vous : {}", links.join(", "));
    }
    out += "\n\n(For the assistant: this is the complete result, computed by wgd-agent without you; the user sees it in this card. Give the file link as is, and do not recompute or restate the figures.)";
    Ok(out)
}

/// A call step: as the person, journaled as the model's call would be.
#[allow(clippy::too_many_arguments)]
async fn step_call(
    app: &App,
    login: &str,
    thread: Uuid,
    run_id: &str,
    s: &Step,
    servers: &mut HashMap<String, Mcp>,
    server: &str,
    tool: &str,
    args: &Map<String, Value>,
    rows: Option<&str>,
    complete: Option<&str>,
    max_rows: usize,
    left: Duration,
    max_seconds: u64,
) -> Result<Out, String> {
    if !servers.contains_key(server) {
        let m = tokio::time::timeout(left, Mcp::connect(app, login, server))
            .await
            .map_err(|_| format!("la routine dépasse sa durée maximale ({max_seconds} s)."))?
            .map_err(|e| format!("le serveur « {server} » n'est pas joignable pour vous ({e})."))?;
        servers.insert(server.to_string(), m);
    }
    let Some(mcp) = servers.get_mut(server) else { unreachable!() };
    let name = format!("{server}__{tool}");
    let entry = crate::journal::entry(&name, Some(args));
    let call_id = format!("routine:{run_id}:{}", s.id);
    if let Some(e) = &entry {
        crate::journal::start(app, thread, &call_id, login, e).await;
    }
    let left = left.saturating_sub(Duration::from_millis(1));
    let result = match tokio::time::timeout(left, mcp.call(tool, Value::Object(args.clone()))).await {
        Ok(r) => r,
        Err(_) => Err(CallError::Unsure(format!("durée maximale de la routine dépassée ({max_seconds} s)"))),
    };
    if entry.is_some() {
        let (state, detail) = match &result {
            Ok(t) => crate::journal::outcome(tool, Ok((false, t))),
            Err(CallError::Refused(t)) => crate::journal::outcome(tool, Ok((true, t))),
            Err(CallError::Unsure(t)) => crate::journal::outcome(tool, Err((-32603, t))),
        };
        crate::journal::end(app, thread, &call_id, state, &detail).await;
    }
    let first = |t: &str| t.lines().find(|l| !l.trim().is_empty()).unwrap_or("").chars().take(200).collect::<String>();
    let text = match result {
        Ok(t) => t,
        Err(CallError::Refused(t)) => return Err(format!("{name} a répondu par une erreur : {}", first(&t))),
        Err(CallError::Unsure(t)) => return Err(format!("{name} n'a pas répondu ({}).", first(&t))),
    };
    let Some(path) = rows else {
        if text.chars().count() > TEXT_MAX {
            return Err(format!("la réponse de {name} dépasse sa taille maximale ({TEXT_MAX} caractères)."));
        }
        return Ok(Out::Text(text));
    };
    let v: Value = serde_json::from_str(&text).map_err(|_| format!("la réponse de {name} n'est pas du JSON : {}", first(&text)))?;
    if let Some(c) = complete {
        match field_at(&v, c) {
            Some(Value::Bool(true)) => {}
            Some(Value::Bool(false)) => return Err(format!("la liste de {name} est incomplète (« {c} » vaut false : il y en a plus que l'outil n'en donne en une fois).")),
            _ => return Err(format!("la réponse de {name} ne dit pas si la liste est complète (« {c} » manque).")),
        }
    }
    let list = rows_at(&v, path).ok_or_else(|| format!("la réponse de {name} n'a pas de liste « {path} »."))?;
    if list.len() > max_rows {
        return Err(format!("{name} donne {} lignes : la routine dépasse sa limite de {max_rows} lignes.", list.len()));
    }
    Ok(Out::Rows(list))
}

// ------------------------------------------------------------- the list

const FORMAT: &str = "How a routine is written (TOML; the team's in its memory, assistant/routines.toml, with memory_write scope team after the user's yes):\n\
[[routine]]: id (a-z, 0-9, -), name and description (French), optional version, max_seconds (default 60, at most 300), max_rows (default 1000, at most 5000).\n\
[[routine.step]] in order (at most 10), each with id and title (French) and one of:\n\
- call = \"<server>__<tool>\", args = { ... }: a read tool only (compta, mail, dns, site, llm, git lists and reads); rows = \"<field of its JSON answer>\" makes its answer rows for the next steps, complete = \"<field>\" must then be true; without rows its text goes in the report;\n\
- from = \"<step>\", group_by = \"<field>\", count = \"<name>\", sum = [\"<field>\", ...]: one row per value, sorted, with the count and the sums (amounts, exact to the cent);\n\
- from = \"<step>\", csv = \"<name>.csv\", columns = [{ field = \"...\", title = \"...\" }, ...]: a CSV for the user.\n\
Example (wagudesk's):\n";

/// routine_list: the routines, their steps, what asks; the format on demand.
pub async fn list(app: &App, format: bool) -> Result<String, String> {
    if !enabled(app) {
        return Err("routines are not on for this team (an operator turns them on)".into());
    }
    let l = all(app).await;
    let rules = rules_now(app);
    let servers = connected(app);
    let servers: Vec<&str> = servers.iter().map(String::as_str).collect();
    // Those whose server is not connected for the team are not offered (GitHub #54).
    let (usable, off): (Vec<&Routine>, Vec<&Routine>) = l.routines.iter().partition(|r| unconnected(r, &servers).is_empty());
    let mut out = vec!["Routines: run one with routine_run { id }; wgd-agent makes its steps itself, as the user (their rights), with the team's confirmations, and gives the result. Prefer it to making the same calls yourself.".to_string()];
    if usable.is_empty() {
        out.push("(none)".into());
    }
    for r in usable {
        let source = match r.source {
            Source::Wagudesk => format!("wagudesk, v{}", r.version.unwrap_or(1)),
            Source::Team => format!("team, {TEAM_FILE}"),
        };
        let asks = asking(r, &rules);
        let note = if asks.is_empty() { String::new() } else { format!(" [asks the user's confirmation: step {}]", asks.iter().map(|n| n.to_string()).collect::<Vec<_>>().join(", ")) };
        let steps = r
            .steps
            .iter()
            .enumerate()
            .map(|(i, s)| match &s.kind {
                Kind::Call { server, tool, .. } => format!("{}. {} ({server}__{tool})", i + 1, s.title),
                _ => format!("{}. {}", i + 1, s.title),
            })
            .collect::<Vec<_>>()
            .join("; ");
        out.push(format!("- {} ({source}): {} — {}{note}\n  steps: {steps}", r.id, r.name, r.description));
    }
    if !off.is_empty() {
        let ids = off.iter().map(|r| format!("{} (needs {})", r.id, unconnected(r, &servers).join(", "))).collect::<Vec<_>>().join("; ");
        out.push(format!("Not available to this team, a module they need is not connected (do not offer them): {ids}."));
    }
    if !l.team_file {
        out.push(format!("The team has no routines of its own ({TEAM_FILE})."));
    }
    if !l.problems.is_empty() {
        out.push("Not valid (not run):".into());
        out.extend(l.problems.iter().map(|(id, why)| format!("- {id}: {why}")));
    }
    if format {
        let example = BUILTIN.lines().skip_while(|l| !l.starts_with("[[routine]]")).collect::<Vec<_>>().join("\n");
        out.push(format!("{FORMAT}{example}"));
    }
    Ok(out.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(text: &str) -> Result<Routine, String> {
        let (ok, bad) = parse(text, Source::Team)?;
        match (ok.into_iter().next(), bad.into_iter().next()) {
            (Some(r), None) => Ok(r),
            (_, Some((_, e))) => Err(e),
            (None, None) => Err("none".into()),
        }
    }

    #[test]
    fn the_catalogue_is_valid_and_only_reads() {
        let (ok, bad) = parse(BUILTIN, Source::Wagudesk).unwrap();
        assert!(bad.is_empty(), "{bad:?}");
        assert!(ok.iter().any(|r| r.id == "factures-echues-par-echeance" && r.version == Some(1)));
        // Every read tool is a tool of its server that never asks by default nor always.
        for (srv, tools) in READS {
            for t in *tools {
                let name = format!("{srv}__{t}");
                assert!(!crate::tools::DEFAULT_ASK.iter().chain(crate::tools::ALWAYS_ASK).any(|r| crate::tools::names(r, &name)), "{name}");
                assert!(crate::journal::entry(&name, None).is_none(), "{name} is not journaled");
            }
        }
    }

    #[test]
    fn writes_are_refused() {
        let w = |call: &str| one(&format!("[[routine]]\nid = \"x1\"\nname = \"X\"\n[[routine.step]]\nid = \"a\"\ntitle = \"A\"\ncall = \"{call}\"\n"));
        assert!(w("compta__compta_invoices").is_ok());
        for bad in ["mail__mail_send", "mail__mail_draft", "compta__compta_add_payment", "site__proposal_publish", "agent__http_fetch", "memory__memory_write", "git__file_write", "compta_invoices", "dns__dns_delete"] {
            assert!(w(bad).unwrap_err().contains("n'est pas permis") || w(bad).unwrap_err().contains("call ="), "{bad}");
        }
        // A wagudesk routine needs its version; a team's does not.
        assert!(parse("[[routine]]\nid = \"x1\"\nname = \"X\"\n[[routine.step]]\nid = \"a\"\ntitle = \"A\"\ncall = \"compta__compta_invoices\"\n", Source::Wagudesk).unwrap().1[0].1.contains("version"));
    }

    #[test]
    fn unconnected_servers() {
        let r = one("[[routine]]\nid = \"x1\"\nname = \"X\"\n[[routine.step]]\nid = \"a\"\ntitle = \"A\"\ncall = \"compta__compta_invoices\"\n[[routine.step]]\nid = \"b\"\ntitle = \"B\"\ncall = \"dns__dns_zones\"\n[[routine.step]]\nid = \"c\"\ntitle = \"C\"\ncall = \"compta__compta_products\"\n").unwrap();
        assert_eq!(unconnected(&r, &["compta", "dns"]), Vec::<String>::new());
        assert_eq!(unconnected(&r, &["dns", "site"]), vec!["compta".to_string()]);
        assert_eq!(unconnected(&r, &[]), vec!["compta".to_string(), "dns".to_string()]);
    }

    #[test]
    fn steps_are_checked() {
        let base = "[[routine]]\nid = \"x1\"\nname = \"X\"\n[[routine.step]]\nid = \"a\"\ntitle = \"A\"\ncall = \"compta__compta_invoices\"\n";
        assert!(one(&format!("{base}[[routine.step]]\nid = \"b\"\ntitle = \"B\"\nfrom = \"a\"\ngroup_by = \"due\"\n")).unwrap_err().contains("ne donne pas de lignes"));
        let rows = base.replace("compta_invoices\"\n", "compta_invoices\"\nrows = \"invoices\"\n");
        let g = one(&format!("{rows}[[routine.step]]\nid = \"b\"\ntitle = \"B\"\nfrom = \"a\"\ngroup_by = \"due\"\nsum = [\"remaining\"]\n")).unwrap();
        assert!(matches!(&g.steps[1].kind, Kind::Group { from: 0, count, .. } if count == "nombre"));
        assert!(one(&format!("{rows}[[routine.step]]\nid = \"b\"\ntitle = \"B\"\nfrom = \"zz\"\ngroup_by = \"due\"\n")).unwrap_err().contains("pas une étape d'avant"));
        assert!(one(&format!("{rows}[[routine.step]]\nid = \"b\"\ntitle = \"B\"\nfrom = \"a\"\ncsv = \"../x.csv\"\ncolumns = [{{ field = \"a\", title = \"A\" }}]\n")).unwrap_err().contains("csv ="));
        assert!(one(&format!("{rows}[[routine.step]]\nid = \"a\"\ntitle = \"B\"\nfrom = \"a\"\ngroup_by = \"due\"\n")).unwrap_err().contains("déjà pris"));
        assert!(one(&format!("{rows}[[routine.step]]\nid = \"b\"\ntitle = \"B\"\nfrom = \"a\"\ngroup_by = \"due\"\ncall = \"compta__compta_invoices\"\n")).unwrap_err().contains("une seule"));
        assert!(one(&base.replace("name = \"X\"", "name = \"X\"\nmax_seconds = 9999")).unwrap_err().contains("max_seconds"));
        assert!(one(&base.replace("name = \"X\"", "name = \"X\"\nunknown = 1")).is_err(), "unknown keys refused");
        let many: String = (0..11).map(|i| format!("[[routine.step]]\nid = \"s{i}\"\ntitle = \"S\"\ncall = \"compta__compta_invoices\"\n")).collect();
        assert!(one(&format!("[[routine]]\nid = \"x1\"\nname = \"X\"\n{many}")).unwrap_err().contains("étapes"));
    }

    #[test]
    fn amounts_in_cents() {
        assert_eq!(cents(Some(&json!("1200.00"))), Some(120000));
        assert_eq!(cents(Some(&json!("-5.5"))), Some(-550));
        assert_eq!(cents(Some(&json!(80))), Some(8000));
        assert_eq!(cents(Some(&json!("1 200,50"))), Some(120050));
        assert_eq!(cents(Some(&json!("0.10000000"))), Some(10));
        assert_eq!(cents(Some(&json!(""))), Some(0));
        assert_eq!(cents(None), Some(0));
        for bad in ["0.105", "12a", "1.2.3", "--1", "abc"] {
            assert_eq!(cents(Some(&json!(bad))), None, "{bad}");
        }
        assert_eq!(money(-550), "-5.50");
        assert_eq!(money(5), "0.05");
        // No float drift: 0.10 + 0.20 is 0.30.
        let rows: Vec<Map<String, Value>> = [("a", "0.10"), ("a", "0.20"), ("b", "1.00")].iter().map(|(d, x)| json!({ "due": d, "remaining": x }).as_object().unwrap().clone()).collect();
        let g = group(&rows, "due", "n", &["remaining".into()]).unwrap();
        assert_eq!(Value::Array(g.into_iter().map(Value::Object).collect()), json!([{ "due": "a", "n": 2, "remaining": "0.30" }, { "due": "b", "n": 1, "remaining": "1.00" }]));
        let bad: Vec<Map<String, Value>> = vec![json!({ "due": "a", "remaining": "n/a" }).as_object().unwrap().clone()];
        assert!(group(&bad, "due", "n", &["remaining".into()]).unwrap_err().contains("ligne 1"));
    }

    #[test]
    fn csv_cells_and_rows() {
        let rows: Vec<Map<String, Value>> = vec![json!({ "due": "2026-11-20", "n": 2, "x": "=1+1" }).as_object().unwrap().clone()];
        let c = csv(&rows, &[("due".into(), "Échéance".into()), ("n".into(), "Nombre".into()), ("x".into(), "X".into())]);
        assert_eq!(c, "\u{feff}\"Échéance\";\"Nombre\";\"X\"\r\n\"2026-11-20\";\"2\";\"'=1+1\"\r\n");
        assert_eq!(rows_at(&json!({ "a": { "b": [{ "x": 1 }] } }), "a.b").unwrap().len(), 1);
        assert!(rows_at(&json!({ "a": [1, 2] }), "a").is_none(), "rows are objects");
    }

    #[test]
    fn the_gate_sees_the_steps() {
        let (ok, _) = parse(BUILTIN, Source::Wagudesk).unwrap();
        let r = ok.into_iter().find(|r| r.id == "factures-echues-par-echeance").unwrap();
        assert!(asking(&r, &crate::tools::DEFAULT_ASK.iter().map(|s| s.to_string()).collect::<Vec<_>>()).is_empty());
        assert_eq!(asking(&r, &["compta_overdue_invoices".to_string()]), vec![1]);
        assert_eq!(asking(&r, &["compta__compta_overdue_invoices".to_string()]), vec![1]);
        assert!(is_run("agent__routine_run") && is_run("routine_run") && !is_run("site__routine_run"));
    }
}
