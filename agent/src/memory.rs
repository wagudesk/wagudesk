//! Memory: what the assistant knows and keeps, in git (mcp-git, through its
//! internal API: GIT_URL, INTERNAL_KEY).
//!
//! - The team's ("orga"): the `workspace` repository (AGENT_ORG_REPO), on
//!   main: `assistant/assistant.toml` (name, brand tone, `improvements`:
//!   false turns the improvement notes off), `assistant/context.md` (what
//!   the assistant knows of the company), `skills/<name>/SKILL.md`,
//!   `assistant/permissions.toml` (the gate's rules, tools.rs; written by
//!   the page « Confirmations » for an admin, never by the assistant). Read
//!   live: a change merged there applies from the next answer. The
//!   assistant writes only `assistant/` and `skills/`, straight on main,
//!   once the user allowed it (the gate: tools.rs ALWAYS_ASK).
//! - Each member's own: their personal repository `user-<login>` (only
//!   they see it): `context.md` (what the assistant knows of them, their
//!   preferences), `skills/`, `notes/`. Written without asking.
//! - wagudesk's common skills, for every team (docs/MEMORY.md M7):
//!   `stack/skills/<name>/SKILL.md`, shipped in the image
//!   (AGENT_SKILLS_DIR), read once at start; read-only. A member's skill
//!   wins over the team's of the same name, the team's over a common one.
//!
//! The system prompt (`render`): the persona template (AGENT_SYSTEM, from
//! `wgd persona`) with {{NOM}} and {{TON_MARQUE}} from assistant.toml and
//! {{MEMOIRE}}: both contexts (cut at their budget, M2), the skills' and
//! the notes' indexes (one line each: notes are read on demand), how to use
//! the memory. Snapshots are kept per commit: one small request per
//! repository and answer to see whether it moved.
//!
//! Tools (`/mcp/memory`, the server `memory`, called on loopback with the
//! member's bearer like `code`): memory_list, memory_read, memory_edit,
//! memory_append, memory_write, memory_delete, the proposals', skill_read,
//! memory_search; with AGENT_MEMORY_CARDS the card tools too (cards.rs:
//! card_list, card_read, card_add, card_edit, card_delete). Sub-agents
//! (docs/MEMORY.md M9) get `/mcp/memory-ro`:
//! reads only (READ_ONLY; the WRITES routes removed); the parent keeps
//! what is worth keeping (tools.rs `Source::set_for`).
//!
//! The page « Mémoire » (memory_api.rs, docs/MEMORY.md §7) uses the same
//! functions as the tools (`page_*`, `history`, `undo`, `proposals`,
//! `accept`, `reject`): a member reads and undoes her own memory, everyone
//! reads the team's, an admin undoes it and decides on proposals. The
//! member's repository always comes from the caller, never from a login
//! given in a request.
//!
//! Search (docs/MEMORY.md §4, M5: lexical only): memory_search looks for
//! words (all in one file) or a "phrase", case and accents ignored, in the
//! member's memory, the team's (assistant/ and skills/ only) and the common
//! skills. Each repository's text files are read once per commit (`corpus`,
//! kept apart from the prompt's snapshot), at most SEARCH_FILES files and
//! SEARCH_BYTES per repository: context, then notes, then skills first;
//! what is left out is said. The member's repository comes from the caller,
//! never from an argument: another member's memory is out of reach (M4).
//!
//! Safe writes (docs/MEMORY.md §5): memory_edit and memory_append change a
//! file as it is on the branch now; memory_write (the whole file) wants the
//! commit memory_read gave (`expect`) and refuses when the file changed
//! since. Every commit names its thread (`Wagu-Thread:`, and `Wagu-Task:`
//! the run of a background task). Content that looks like a secret is
//! refused (`secret`), a context.md over its prompt budget is said in the
//! result (`budget`).

use crate::{App, Member};
use rmcp::model::RequestMetaObject;
use axum::{http::StatusCode, middleware, Router};
use rmcp::{
    handler::server::{router::tool::ToolRouter, tool::Extension, wrapper::Parameters},
    model::{ServerCapabilities, ServerConfig},
    tool, tool_handler, tool_router,
    transport::streamable_http_server::{session::local::LocalSessionManager, StreamableHttpServerConfig, StreamableHttpService},
    ServerHandler,
};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use futures::StreamExt;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Memory as cards (docs/MEMORY.md §12), behind AGENT_MEMORY_CARDS: a
/// child module, it uses this one's client and helpers.
#[path = "cards.rs"]
pub(crate) mod cards;
/// Import from another assistant (docs/BACKLOG.md 16): a child module too.
#[path = "import.rs"]
pub(crate) mod import;

/// Skills and notes read per repository (their titles, for the indexes).
const SKILLS_MAX: usize = 60;
const NOTES_MAX: usize = 60;
const FILE_MAX: usize = 256 * 1024;

/// memory_search reads at most this much of each repository (MEMORY.md §4).
const SEARCH_FILES: usize = 500;
const SEARCH_BYTES: u64 = 2 * 1024 * 1024;
/// Hits returned, lines per file, characters per excerpt, terms per query.
const SEARCH_HITS: usize = 30;
const SEARCH_LINES_PER_FILE: usize = 5;
const EXCERPT: usize = 200;
const SEARCH_TERMS: usize = 8;
/// Repositories whose search corpus stays cached.
const CORPUS_KEEP: usize = 32;
/// Not text: never searched (nor counted as left out).
const BINARY: [&str; 20] = ["png", "jpg", "jpeg", "gif", "webp", "avif", "ico", "pdf", "zip", "gz", "tar", "mp3", "mp4", "mov", "woff", "woff2", "ttf", "otf", "docx", "xlsx"];
/// The prompt budget of each context.md (docs/MEMORY.md M2): cut there in
/// the prompt (said so), and over it the write's result says so (the agent
/// tidies up in the same answer, M10).
const TEAM_CONTEXT_BUDGET: usize = 8 * 1024;
const MY_CONTEXT_BUDGET: usize = 4 * 1024;
/// Each index in the prompt (skills, notes): at most this many lines of at
/// most this many characters (M2), the rest said so.
const INDEX_LINES: usize = 60;
const INDEX_WIDTH: usize = 160;
/// memory_edit and memory_append try again this many times when the branch
/// moved between their read and their commit.
const TRIES: usize = 3;
/// What the assistant may write in the team's repository (assistant/
/// holds its notes, assistant/notes/).
/// tasks/: scheduled tasks (schedule.rs); scripts/: kept, not run yet.
const TEAM_PATHS: [&str; 4] = ["assistant/", "skills/", "tasks/", "scripts/"];
/// A member's proposal for the team's memory: `wagu/memoire-<login>`.
const PROPOSAL: &str = "wagu/memoire-";

/// The memory tools that only read: a sub-agent's set (M9).
/// The card tools (cards.rs) are there only with AGENT_MEMORY_CARDS.
pub const READ_ONLY: &[&str] = &["memory_list", "memory_read", "memory_search", "memory_proposals", "skill_read", "card_list", "card_read"];
/// The memory tools that change something: never a sub-agent's.
pub const WRITES: &[&str] = &["memory_write", "memory_edit", "memory_append", "memory_delete", "memory_accept", "memory_reject", "card_add", "card_edit", "card_delete"];

/// The page's errors: a status and a message for people (French).
pub(crate) type PageError = (StatusCode, String);

fn unreachable(e: String) -> PageError {
    tracing::warn!("memory: {e}");
    (StatusCode::BAD_GATEWAY, "la mémoire ne répond pas (mcp-git) : réessayez dans un instant".into())
}

/// A commit in a memory's history (the page).
#[derive(serde::Serialize, Clone, Debug, PartialEq)]
pub(crate) struct Entry {
    pub commit: String,
    pub short: String,
    pub date: String,
    pub author: String,
    pub subject: String,
    /// Wagu-Thread: the conversation that wrote it.
    pub thread: Option<uuid::Uuid>,
    /// Wagu-Task: the background run that wrote it.
    pub task: Option<uuid::Uuid>,
    /// Wagu-Revert: the commit this one undoes.
    pub reverts: Option<String>,
    /// Undone by a later commit of the history.
    pub undone: bool,
}

/// A member's proposal for the team's memory.
pub(crate) struct Proposal {
    pub login: String,
    pub branch: String,
    /// A card's proposal (`wagu/fiche-<login>/<id>`, cards.rs): its id;
    /// None: a batch of files (`wagu/memoire-<login>`).
    pub card: Option<String>,
    /// Its newest commit: what is shown, and what accept/reject decide on.
    pub head: String,
    /// (status A/M/D, path)
    pub changes: Vec<(String, String)>,
    /// mcp-git's log entries (commit, date, author, subject).
    pub log: Vec<Value>,
}

/// mcp-git's log entries as the page shows them; `undone` from the
/// entries themselves (a Wagu-Revert naming one). Without trailers (an
/// older mcp-git): no links, nothing marked undone.
fn entries(log: &[Value]) -> Vec<Entry> {
    let s = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
    let mut out: Vec<Entry> = log
        .iter()
        .filter_map(|v| {
            let commit = s(v, "commit");
            let t = |k: &str| v.get("trailers").and_then(|t| t.get(k)).and_then(Value::as_str).map(str::trim).filter(|x| !x.is_empty());
            (!commit.is_empty()).then(|| Entry {
                short: commit.chars().take(12).collect(),
                date: s(v, "date"),
                author: s(v, "author"),
                subject: s(v, "subject"),
                thread: t("Wagu-Thread").and_then(|x| uuid::Uuid::parse_str(x).ok()),
                task: t("Wagu-Task").and_then(|x| uuid::Uuid::parse_str(x).ok()),
                reverts: t("Wagu-Revert").map(str::to_string),
                undone: false,
                commit,
            })
        })
        .collect();
    let undone: Vec<String> = out.iter().filter_map(|e| e.reverts.clone()).collect();
    for e in &mut out {
        e.undone = undone.contains(&e.commit);
    }
    out
}

/// A commit id as people pass it: 7 to 40 hex digits.
fn commit_id(c: &str) -> bool {
    (7..=40).contains(&c.len()) && c.chars().all(|x| x.is_ascii_hexdigit())
}

#[derive(Clone, Default)]
struct Skill {
    name: String,
    description: String,
    path: String,
}

/// A note: its path and title (its first line), for the index.
#[derive(Clone, Default)]
struct Note {
    path: String,
    title: String,
}

/// One repository's memory at one commit.
#[derive(Clone, Default)]
struct Snapshot {
    commit: String,
    context: String,
    skills: Vec<Skill>,
    /// SKILL.md files past SKILLS_MAX (not read).
    skills_more: usize,
    /// notes/ (the member's) or assistant/notes/ (the team's).
    notes: Vec<Note>,
    /// Notes past NOTES_MAX (not read).
    notes_more: usize,
    /// tasks/*.md: (path, text), the scheduled tasks (schedule.rs).
    tasks: Vec<(String, String)>,
    tasks_more: usize,
    /// The memory's cards (cards.rs): None without AGENT_MEMORY_CARDS or
    /// when it is not in cards.
    cards: Option<Arc<cards::CardSet>>,
    /// assistant.toml (the team's only).
    name: Option<String>,
    tone: Option<String>,
    improvements: Option<bool>,
    /// permissions.toml's `ask` (the team's only; None: no such file).
    ask: Option<Vec<String>>,
}

/// One repository's searchable files at one commit (memory_search).
#[derive(Clone)]
struct Corpus {
    commit: String,
    /// Path and text, by path.
    files: Arc<Vec<(String, String)>>,
    /// Files left out (over the bounds).
    skipped: usize,
    used: Instant,
}

/// The gate's rules of the team (tools.rs), in its workspace: only the
/// page « Confirmations » writes it (an admin), never the assistant.
pub const PERMISSIONS: &str = "assistant/permissions.toml";

#[derive(Deserialize, serde::Serialize)]
struct PermissionsFile {
    ask: Vec<String>,
}

/// The persona's improvement section (stack/persona/improvements.md,
/// placed there by `wgd persona`): dropped when the team turned it off.
const IMPROVE_START: &str = "<!-- ameliorations -->";
const IMPROVE_END: &str = "<!-- /ameliorations -->";

/// The template with the improvement section kept (markers dropped) or cut.
pub fn improvements_section(template: &str, on: bool) -> String {
    match (template.find(IMPROVE_START), template.find(IMPROVE_END)) {
        (Some(a), Some(b)) if a < b => {
            let inner = if on { template[a + IMPROVE_START.len()..b].trim() } else { "" };
            let (before, after) = (template[..a].trim_end(), template[b + IMPROVE_END.len()..].trim_start());
            [before, inner, after].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join("\n\n")
        }
        _ => template.to_string(),
    }
}

pub struct Memory {
    http: reqwest::Client,
    git: String,
    key: String,
    org: String,
    cache: Mutex<HashMap<String, Snapshot>>,
    /// memory_search's texts, per repository (per commit).
    corpus: Mutex<HashMap<String, Corpus>>,
    /// wagudesk's common skills (AGENT_SKILLS_DIR) and their content.
    common: Vec<(Skill, String)>,
    /// This server's own MCP endpoint, for its client (tools.rs).
    pub mcp_url: String,
    /// The same, reads only (a sub-agent's, M9).
    pub mcp_ro_url: String,
}

#[derive(Deserialize)]
struct Files {
    commit: Option<String>,
    files: Vec<FileEntry>,
}
#[derive(Deserialize, Clone)]
struct FileEntry {
    path: String,
    #[serde(default)]
    size: u64,
}

#[derive(Deserialize, Default)]
struct AssistantFile {
    name: Option<String>,
    brand_tone: Option<String>,
    improvements: Option<bool>,
}

pub fn personal(login: &str) -> String {
    format!("user-{login}")
}

fn is_admin(m: &Member) -> bool {
    m.role == "admin" || m.role == "owner"
}

fn who_json(m: &Member) -> Value {
    json!({ "login": m.login, "email": m.email, "role": m.role })
}

/// `name:` and `description:` of a SKILL.md's front matter (else the
/// folder's name and the first line).
fn skill_meta(path: &str, text: &str) -> Skill {
    let folder = path.trim_end_matches("/SKILL.md").rsplit('/').next().unwrap_or(path).to_string();
    let (mut name, mut description) = (folder, String::new());
    // The header reader of the cards (an unclosed one: all header).
    let t = text.trim_start();
    let (head, body) = match cards::frontmatter(t) {
        Ok(Some(x)) => x,
        Ok(None) => ("", t),
        Err(_) => (t.split_once('\n').map_or("", |(_, rest)| rest), ""),
    };
    for (k, v) in cards::fields(head).into_iter().flatten() {
        match k.as_str() {
            "name" => name = v,
            "description" => description = v,
            _ => {}
        }
    }
    if description.is_empty() {
        description = body.lines().map(str::trim).find(|l| !l.is_empty()).map(|l| l.trim_start_matches('#').trim().to_string()).unwrap_or_default();
    }
    Skill { name, description: description.chars().take(300).collect(), path: path.to_string() }
}

/// wagudesk's common skills: `<dir>/<name>/SKILL.md` (anything else
/// ignored), by name. All readable by skill_read; the prompt's index cuts
/// them like the others (and says so).
fn common_skills(dir: &std::path::Path) -> Vec<(Skill, String)> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut v: Vec<(Skill, String)> = rd
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok().filter(|n| !n.starts_with('.'))?;
            let t = std::fs::read_to_string(e.path().join("SKILL.md")).ok().filter(|t| t.len() <= FILE_MAX)?;
            Some((skill_meta(&format!("{name}/SKILL.md"), &t), t))
        })
        .collect();
    v.sort_by(|a, b| a.0.name.cmp(&b.0.name));
    v
}

/// A note of `dir` for the index: Markdown, not its README.
fn is_note(path: &str, dir: &str) -> bool {
    path.starts_with(dir) && path.ends_with(".md") && !path.rsplit('/').next().unwrap_or_default().eq_ignore_ascii_case("README.md")
}

/// A note's title: its first line that is not empty, without `#`.
fn note_title(text: &str) -> String {
    text.lines().map(|l| l.trim().trim_start_matches('#').trim()).find(|l| !l.is_empty()).unwrap_or("(sans titre)").chars().take(INDEX_WIDTH).collect()
}

/// An index for the prompt: at most INDEX_LINES lines of INDEX_WIDTH
/// characters; what does not fit is said, never dropped silently (M2).
/// `more`: entries not even read; `hint`: where to find the rest.
fn index(lines: &[String], more: usize, hint: &str) -> String {
    let mut out: Vec<String> = lines
        .iter()
        .take(INDEX_LINES)
        .map(|l| if l.chars().count() > INDEX_WIDTH { format!("{}…", l.chars().take(INDEX_WIDTH - 1).collect::<String>()) } else { l.clone() })
        .collect();
    let rest = lines.len() - out.len() + more;
    if rest > 0 {
        out.push(format!("- … et {rest} de plus (coupé : {hint})"));
    }
    out.join("\n")
}

fn cut(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.trim().to_string();
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}\n… (coupé : la suite avec memory_read)", s[..end].trim_end())
}

// ----------------------------------------------------------------- search

/// The files memory_search reads in a repository, most useful first
/// (context, notes, skills, the rest), within SEARCH_FILES and
/// SEARCH_BYTES; and how many were left out. `prefixes`: where to look
/// (the team's: TEAM_PATHS, never the website).
fn pick<'a>(files: &'a [FileEntry], prefixes: &[&str]) -> (Vec<&'a FileEntry>, usize) {
    let rank = |p: &str| match p {
        "context.md" | "assistant/context.md" => 0,
        _ if p.starts_with("notes/") || p.starts_with("assistant/notes/") => 1,
        _ if p.starts_with("skills/") => 2,
        _ => 3,
    };
    let text = |p: &str| !p.rsplit_once('.').is_some_and(|(_, e)| BINARY.contains(&e.to_ascii_lowercase().as_str()));
    let mut v: Vec<&FileEntry> = files.iter().filter(|f| prefixes.iter().any(|p| f.path.starts_with(p)) && text(&f.path)).collect();
    v.sort_by(|a, b| (rank(&a.path), &a.path).cmp(&(rank(&b.path), &b.path)));
    let (mut kept, mut bytes, mut skipped) = (Vec::new(), 0u64, 0);
    for f in v {
        if f.size > FILE_MAX as u64 || kept.len() >= SEARCH_FILES || bytes + f.size > SEARCH_BYTES {
            skipped += 1;
        } else {
            bytes += f.size;
            kept.push(f);
        }
    }
    (kept, skipped)
}

/// Lowercase, without accents (œ → oe, ’ → '), and for each folded
/// character the index of the original one (to cut the excerpt there).
fn fold_map(s: &str) -> (String, Vec<usize>) {
    let (mut out, mut map) = (String::with_capacity(s.len()), Vec::with_capacity(s.len()));
    for (i, c) in s.chars().enumerate() {
        for l in c.to_lowercase() {
            let r = match l {
                'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' => "a",
                'ç' | 'ć' | 'č' => "c",
                'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ė' | 'ę' | 'ě' => "e",
                'ì' | 'í' | 'î' | 'ï' | 'ī' => "i",
                'ñ' | 'ń' => "n",
                'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' => "o",
                'ù' | 'ú' | 'û' | 'ü' | 'ū' | 'ů' => "u",
                'ý' | 'ÿ' => "y",
                'ž' | 'ź' | 'ż' => "z",
                'š' | 'ś' => "s",
                'œ' => "oe",
                'æ' => "ae",
                'ß' => "ss",
                '\u{2019}' | '\u{2018}' => "'",
                // Combining accents (decomposed text).
                '\u{300}'..='\u{36f}' => "",
                _ => {
                    out.push(l);
                    map.push(i);
                    continue;
                }
            };
            for f in r.chars() {
                out.push(f);
                map.push(i);
            }
        }
    }
    (out, map)
}

pub(crate) fn fold(s: &str) -> String {
    fold_map(s).0
}

fn collapse(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A search term, folded.
#[derive(Debug, PartialEq)]
enum Term {
    Word(String),
    Phrase(String),
}

impl Term {
    fn on(&self, folded: &str) -> bool {
        match self {
            Term::Word(w) => folded.contains(w.as_str()),
            Term::Phrase(p) => collapse(folded).contains(p.as_str()),
        }
    }
}

/// A query's terms: each "…" a phrase, the rest words (2 characters or
/// more; ' and - kept inside a word), at most SEARCH_TERMS.
fn terms(q: &str) -> Result<Vec<Term>, String> {
    let mut out: Vec<Term> = Vec::new();
    for (i, part) in q.split('"').enumerate() {
        let part = fold(part);
        let new: Vec<Term> = if i % 2 == 1 {
            vec![Term::Phrase(collapse(&part))]
        } else {
            part.split(|c: char| !(c.is_alphanumeric() || c == '\'' || c == '-'))
                .map(|w| w.trim_matches(['\'', '-']))
                .filter(|w| w.chars().count() >= 2)
                .map(|w| Term::Word(w.to_string()))
                .collect()
        };
        for t in new {
            if !matches!(&t, Term::Phrase(p) if p.is_empty()) && !out.contains(&t) {
                out.push(t);
            }
        }
    }
    out.truncate(SEARCH_TERMS);
    if out.is_empty() {
        return Err("give one or more words, or a \"phrase\"".into());
    }
    Ok(out)
}

#[derive(Debug)]
struct Hit {
    scope: &'static str,
    path: String,
    line: usize,
    excerpt: String,
    score: usize,
}

/// The lines that hold the terms, in the files that hold them all (a
/// file qualifies when each term is on one of its lines); best first:
/// the most terms on the line, a context or note before the rest, "me"
/// before "team" before "common". Not cut (the caller cuts).
fn search(corpus: &[(&'static str, &str, &str)], terms: &[Term]) -> Vec<Hit> {
    let mut hits = Vec::new();
    for &(scope, path, text) in corpus {
        let lines: Vec<(usize, &str, String)> = text.lines().enumerate().map(|(i, l)| (i + 1, l, fold(l))).collect();
        if !terms.iter().all(|t| lines.iter().any(|(_, _, f)| t.on(f))) {
            continue;
        }
        let bonus = usize::from(path.ends_with("context.md") || path.starts_with("notes/") || path.starts_with("assistant/notes/"));
        let mut mine: Vec<Hit> = lines
            .iter()
            .filter_map(|(n, l, f)| {
                let k = terms.iter().filter(|t| t.on(f)).count();
                (k > 0).then(|| Hit { scope, path: path.to_string(), line: *n, excerpt: excerpt(l, terms), score: k + bonus })
            })
            .collect();
        mine.sort_by(|a, b| b.score.cmp(&a.score).then(a.line.cmp(&b.line)));
        mine.truncate(SEARCH_LINES_PER_FILE);
        hits.extend(mine);
    }
    let order = |s: &str| match s {
        "me" => 0,
        "team" => 1,
        _ => 2,
    };
    hits.sort_by(|a, b| b.score.cmp(&a.score).then(order(a.scope).cmp(&order(b.scope))).then(a.path.cmp(&b.path)).then(a.line.cmp(&b.line)));
    hits
}

/// The line as it is (accents kept), trimmed; a long one cut to EXCERPT
/// characters around the first match, with "…" where cut.
fn excerpt(line: &str, terms: &[Term]) -> String {
    let l = line.trim();
    let chars: Vec<char> = l.chars().collect();
    if chars.len() <= EXCERPT {
        return l.to_string();
    }
    let (f, map) = fold_map(l);
    let at = terms
        .iter()
        .filter_map(|t| f.find(match t {
            Term::Word(w) => w.as_str(),
            Term::Phrase(p) => p.split(' ').next().unwrap_or_default(),
        }))
        .min()
        .and_then(|b| map.get(f[..b].chars().count()).copied())
        .unwrap_or(0);
    let start = at.saturating_sub(EXCERPT / 2).min(chars.len() - EXCERPT);
    let end = start + EXCERPT;
    format!("{}{}{}", if start > 0 { "…" } else { "" }, chars[start..end].iter().collect::<String>(), if end < chars.len() { "…" } else { "" })
}

impl Memory {
    /// From the environment (GIT_URL, INTERNAL_KEY; AGENT_ORG_REPO, default
    /// `workspace`). None without mcp-git: no memory, the persona as it is.
    pub fn from_env(listen: &str) -> Option<Arc<Self>> {
        let git = std::env::var("GIT_URL").ok().filter(|u| !u.is_empty())?;
        let key = std::env::var("INTERNAL_KEY").ok().filter(|k| k.len() >= 32)?;
        let port = listen.rsplit_once(':').map_or("3000", |(_, p)| p);
        Some(Arc::new(Self {
            http: reqwest::Client::builder().timeout(Duration::from_secs(20)).build().ok()?,
            git: git.trim_end_matches('/').to_string(),
            key,
            org: std::env::var("AGENT_ORG_REPO").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "workspace".into()),
            cache: Mutex::new(HashMap::new()),
            corpus: Mutex::new(HashMap::new()),
            common: std::env::var("AGENT_SKILLS_DIR").ok().filter(|d| !d.is_empty()).map_or_else(Vec::new, |d| {
                let v = common_skills(std::path::Path::new(&d));
                tracing::info!(dir = d, count = v.len(), "common skills");
                v
            }),
            mcp_url: format!("http://127.0.0.1:{port}/mcp/memory"),
            mcp_ro_url: format!("http://127.0.0.1:{port}/mcp/memory-ro"),
        }))
    }

    async fn get(&self, what: &str, query: &[(&str, &str)]) -> Result<reqwest::Response, String> {
        self.http
            .get(format!("{}/internal/{what}", self.git))
            .header("x-wgd-internal-key", &self.key)
            .query(query)
            .send()
            .await
            .map_err(|e| format!("mcp-git unreachable: {e}"))
    }

    async fn files(&self, repo: &str, dir: &str) -> Result<Files, String> {
        let r = self.get("files", &[("repo", repo), ("path", dir)]).await?;
        if !r.status().is_success() {
            return Err(r.text().await.unwrap_or_default());
        }
        r.json().await.map_err(|e| e.to_string())
    }

    /// A file on main (None: no such file).
    async fn file(&self, repo: &str, path: &str) -> Result<Option<String>, String> {
        self.file_at(repo, "main", path).await
    }

    /// A file at a branch (None: no such file).
    async fn file_at(&self, repo: &str, rev: &str, path: &str) -> Result<Option<String>, String> {
        self.read(repo, rev, path).await.map(|(t, _)| t)
    }

    /// A file at a branch or commit (None: no such file), and the commit
    /// it was read at (mcp-git's x-commit; empty: an empty repository).
    async fn read(&self, repo: &str, rev: &str, path: &str) -> Result<(Option<String>, String), String> {
        let r = self.get("file", &[("repo", repo), ("rev", rev), ("path", path)]).await?;
        let at = r.headers().get("x-commit").and_then(|v| v.to_str().ok()).unwrap_or_default().to_string();
        match r.status().as_u16() {
            200 => {
                let b = r.bytes().await.map_err(|e| e.to_string())?;
                String::from_utf8(b.to_vec()).map(|t| (Some(t), at)).map_err(|_| format!("`{path}` is not a text file"))
            }
            404 => Ok((None, at)),
            _ => Err(r.text().await.unwrap_or_default()),
        }
    }

    /// One commit on main.
    async fn post(&self, what: &str, body: Value) -> Result<Value, String> {
        let r = self
            .http
            .post(format!("{}/internal/{what}", self.git))
            .header("x-wgd-internal-key", &self.key)
            .timeout(Duration::from_secs(120))
            .json(&body)
            .send()
            .await
            .map_err(|e| format!("mcp-git unreachable: {e}"))?;
        let ok = r.status().is_success();
        let text = r.text().await.unwrap_or_default();
        if !ok {
            return Err(text.trim().to_string());
        }
        serde_json::from_str(&text).map_err(|e| e.to_string())
    }

    /// One commit on a branch (None: nothing changed). With `expect`, only
    /// if the branch is still at that commit.
    async fn commit(&self, repo: &str, branch: &str, who: &Member, message: &str, changes: Vec<Value>, expect: Option<&str>) -> Result<Option<String>, String> {
        let mut body = json!({ "repo": repo, "branch": branch, "who": who_json(who), "message": message, "changes": changes });
        if let Some(e) = expect.filter(|e| !e.is_empty()) {
            body["expect"] = json!(e);
        }
        let v = self.post("commit", body).await?;
        Ok(v.get("commit").and_then(Value::as_str).map(str::to_string))
    }

    /// Where a change to a memory goes. Mine, or the team's by an admin:
    /// main. The team's by a member: their proposal (PROPOSAL<login>, made
    /// from main if needed), for an admin to accept (memory_accept).
    async fn target(&self, scope: Scope, m: &Member) -> Result<(String, String), String> {
        Ok(match scope {
            Scope::Me => (personal(&m.login), "main".to_string()),
            Scope::Team if is_admin(m) => (self.org.clone(), "main".to_string()),
            Scope::Team => {
                let b = format!("{PROPOSAL}{}", m.login);
                if !self.branches(&self.org).await?.iter().any(|(n, _)| *n == b) {
                    self.post("branch", json!({ "repo": self.org, "name": b, "from": "main" })).await?;
                }
                (self.org.clone(), b)
            }
        })
    }

    /// A change to a memory, where `target` says (`expect`: the branch's
    /// commit it was made from).
    async fn change(&self, scope: Scope, m: &Member, message: &str, changes: Vec<Value>, expect: Option<&str>) -> Result<String, String> {
        let (repo, branch) = self.target(scope, m).await?;
        self.change_on(&repo, &branch, m, message, changes, expect).await
    }

    async fn change_on(&self, repo: &str, branch: &str, m: &Member, message: &str, changes: Vec<Value>, expect: Option<&str>) -> Result<String, String> {
        let c = self.commit(repo, branch, m, message, changes, expect).await?;
        Ok(match (c, branch) {
            (None, _) => "unchanged".into(),
            (Some(c), "main") => format!("saved ({})", &c[..c.len().min(12)]),
            (Some(_), b) => format!("proposed on {b}: an admin of the team accepts it (memory_accept) before it applies; tell the user"),
        })
    }

    async fn branches(&self, repo: &str) -> Result<Vec<(String, String)>, String> {
        let r = self.get("branches", &[("repo", repo)]).await?;
        if !r.status().is_success() {
            return Err(r.text().await.unwrap_or_default());
        }
        let v: Vec<Value> = r.json().await.map_err(|e| e.to_string())?;
        Ok(v.iter().filter_map(|b| Some((b.get("name")?.as_str()?.to_string(), b.get("commit")?.as_str()?.to_string()))).collect())
    }

    /// A repository's memory, from the cache while main has not moved.
    async fn snapshot(&self, repo: &str, context_path: &str, team: bool) -> Result<Snapshot, String> {
        let all = self.files(repo, "").await?;
        let commit = all.commit.unwrap_or_default();
        if let Some(s) = self.cache.lock().unwrap().get(repo).filter(|s| s.commit == commit) {
            return Ok(s.clone());
        }
        let mut s = Snapshot { commit: commit.clone(), ..Default::default() };
        if !commit.is_empty() {
            s.context = self.file(repo, context_path).await?.unwrap_or_default();
            if team {
                if let Some(t) = self.file(repo, "assistant/assistant.toml").await? {
                    let a: AssistantFile = toml::from_str(&t).unwrap_or_default();
                    (s.name, s.tone, s.improvements) = (a.name, a.brand_tone, a.improvements);
                }
                // Unreadable: the operator's rules apply (and a warning).
                if let Some(t) = self.file(repo, PERMISSIONS).await? {
                    match toml::from_str::<PermissionsFile>(&t) {
                        Ok(p) => s.ask = Some(p.ask.into_iter().filter(|r| crate::tools::valid_rule(r)).collect()),
                        Err(e) => tracing::warn!("{PERMISSIONS}: {e} (the operator's rules apply)"),
                    }
                }
            }
            let skills: Vec<&FileEntry> = all.files.iter().filter(|f| f.path.starts_with("skills/") && f.path.ends_with("/SKILL.md")).collect();
            s.skills_more = skills.len().saturating_sub(SKILLS_MAX);
            for f in skills.into_iter().take(SKILLS_MAX) {
                if let Some(t) = self.file(repo, &f.path).await? {
                    s.skills.push(skill_meta(&f.path, &t));
                }
            }
            let dir = if team { "assistant/notes/" } else { "notes/" };
            let notes: Vec<&FileEntry> = all.files.iter().filter(|f| is_note(&f.path, dir)).collect();
            s.notes_more = notes.len().saturating_sub(NOTES_MAX);
            for f in notes.into_iter().take(NOTES_MAX) {
                if let Some(t) = self.file(repo, &f.path).await? {
                    s.notes.push(Note { path: f.path.clone(), title: note_title(&t) });
                }
            }
            // Every .md under tasks/ (a misplaced one is listed as not running).
            let tasks: Vec<&FileEntry> = all.files.iter().filter(|f| f.path.starts_with("tasks/") && f.path.ends_with(".md")).collect();
            s.tasks_more = tasks.len().saturating_sub(crate::schedule::TASKS_MAX);
            for f in tasks.into_iter().take(crate::schedule::TASKS_MAX) {
                if let Some(t) = self.file(repo, &f.path).await? {
                    s.tasks.push((f.path.clone(), t));
                }
            }
            if cards::enabled() {
                s.cards = self.read_cards(repo, &all.files, &commit, team).await?;
            }
        }
        self.cache.lock().unwrap().insert(repo.to_string(), s.clone());
        Ok(s)
    }

    /// The scheduled tasks' files (tasks/*.md) on main: the team's (None)
    /// or a member's own.
    /// One task's definition on main, with the commit it was read at (its page).
    pub(crate) async fn task_file(&self, login: Option<&str>, path: &str) -> Result<(String, String), String> {
        if !crate::schedule::task_path(path) || path.contains("..") {
            return Err("tâche inconnue".into());
        }
        let repo = match login {
            Some(l) => personal(l),
            None => self.org.clone(),
        };
        let (t, at) = self.read(&repo, "main", path).await?;
        Ok((t.ok_or("tâche inconnue")?, at))
    }

    /// Every task file's path on main now (tasks/*.md, past TASKS_MAX too,
    /// read fresh): the team's (None) or a member's own. Err: the memory
    /// did not answer (nothing is known to be gone). Read with no commit:
    /// an error too (#56; mcp-git makes a member's main on first read, and
    /// the team's is never empty).
    pub(crate) async fn task_paths(&self, login: Option<&str>) -> Result<Vec<String>, String> {
        let repo = match login {
            Some(l) => personal(l),
            None => self.org.clone(),
        };
        let all = self.files(&repo, "").await?;
        if all.commit.is_none() {
            return Err(format!("`{repo}` read with no commit"));
        }
        Ok(all.files.into_iter().map(|f| f.path).filter(|p| p.starts_with("tasks/") && p.ends_with(".md")).collect())
    }

    pub(crate) async fn task_files(&self, login: Option<&str>) -> Result<Vec<(String, String)>, String> {
        let s = match login {
            Some(l) => self.snapshot(&personal(l), "context.md", false).await?,
            None => self.snapshot(&self.org, "assistant/context.md", true).await?,
        };
        Ok(s.tasks)
    }

    /// A task turned on or off (the page): its `enabled` line.
    pub(crate) async fn set_task_enabled(&self, scope: Scope, m: &Member, path: &str, on: bool) -> Result<String, String> {
        let what = if on { "réactivée" } else { "coupée" };
        self.set_task_header(scope, m, path, what, |t| crate::schedule::set_enabled(t, on)).await
    }

    /// A task's instructions changed from its page (audit 3C): the header
    /// kept, the body replaced, checked (it still runs, no secret), where
    /// the member may write (`target`: main for theirs and an admin's, a
    /// proposal for a member on the team's). `expect`: the commit the page
    /// showed (a change meanwhile is refused). Ok((message, proposal)).
    pub(crate) async fn set_task_body(&self, scope: Scope, m: &Member, members: &[Member], path: &str, body: &str, expect: &str) -> Result<(String, bool), String> {
        if !crate::schedule::task_path(path) {
            return Err("tâche inconnue".into());
        }
        no_secret(body)?;
        // Where it will be written: main (mine, an admin's), or the member's
        // proposal, made from main only once the change checked out.
        let (repo, branch) = match scope {
            Scope::Team if !is_admin(m) => (self.org.clone(), format!("{PROPOSAL}{}", m.login)),
            _ => self.target(scope, m).await?,
        };
        let proposal = branch != "main";
        // `expect` is main's commit (the page reads main): checked there.
        let (main_now, main_at) = self.read(&repo, "main", path).await?;
        let main_now = main_now.ok_or("tâche inconnue")?;
        let e = expect.trim();
        if !e.is_empty() && !main_at.starts_with(e) {
            match self.file_at(&repo, e, path).await {
                Ok(Some(then)) if then == main_now => {}
                _ => return Err("la tâche a changé entre-temps : rechargez la page".into()),
            }
        }
        // A proposal builds on its own version of the file when it has one
        // (an earlier proposal), else on main's.
        let has_branch = !proposal || self.branches(&repo).await?.iter().any(|(n, _)| *n == branch);
        let (now, at) = if proposal && has_branch {
            match self.read(&repo, &branch, path).await? {
                (Some(t), a) => (t, a),
                (None, a) => (main_now, a),
            }
        } else {
            (main_now, main_at)
        };
        let new = crate::schedule::with_body(&now, body)?;
        let login = (scope == Scope::Me).then_some(m.login.as_str());
        crate::schedule::parse(path, &new, login)?;
        crate::schedule::check_write(path, &new, Some(&now), login, members)?;
        if !has_branch {
            self.post("branch", json!({ "repo": repo, "name": branch, "from": "main" })).await?;
        }
        let msg = format!("Tâche planifiée, instructions : {path}");
        match self.change_on(&repo, &branch, m, &msg, vec![json!({ "path": path, "content": new })], Some(&at)).await {
            Ok(_) if proposal => Ok((format!("Proposé aux admins : {path} (proposition {branch})"), true)),
            Ok(_) => Ok((format!("{path} : instructions changées"), false)),
            Err(e) if moved(&e) => Err("la tâche a changé entre-temps : rechargez la page".into()),
            Err(e) => Err(e),
        }
    }

    /// A task's schedule changed (the page): its `schedule` (cron) or `at`
    /// (once) line, its `tz` when given, checked.
    pub(crate) async fn set_task_schedule(&self, scope: Scope, m: &Member, path: &str, cron: Option<&str>, at: Option<&str>, tz: Option<&str>) -> Result<String, String> {
        self.set_task_header(scope, m, path, "replanifiée", |t| crate::schedule::set_when(t, cron, at, tz)).await
    }

    /// A task's header changed by `edit`, committed on main if the file did
    /// not move meanwhile, and only if it still parses. The team's: an
    /// admin only (schedule.rs checks it too).
    async fn set_task_header(&self, scope: Scope, m: &Member, path: &str, what: &str, edit: impl FnOnce(&str) -> Result<String, String>) -> Result<String, String> {
        if !crate::schedule::task_path(path) {
            return Err("tâche inconnue".into());
        }
        if scope == Scope::Team && !is_admin(m) {
            return Err("une admin seulement".into());
        }
        let repo = if scope == Scope::Team { self.org.clone() } else { personal(&m.login) };
        let (now, at) = self.read(&repo, "main", path).await?;
        let now = now.ok_or("tâche inconnue")?;
        let new = edit(&now)?;
        let login = (scope == Scope::Me).then_some(m.login.as_str());
        crate::schedule::parse(path, &new, login)?;
        crate::schedule::check_fresh(path, &new, Some(&now), login, chrono::Utc::now())?;
        let msg = format!("Tâche planifiée {what} : {path}");
        match self.change_on(&repo, "main", m, &msg, vec![json!({ "path": path, "content": new })], Some(&at)).await {
            Ok(_) => Ok(format!("{path} {what}")),
            Err(e) if moved(&e) => Err("la tâche a changé entre-temps : rechargez".into()),
            Err(e) => Err(e),
        }
    }

    /// A repository's searchable files, from the cache while main has not
    /// moved; read at the listed commit (a move meanwhile cannot mix two).
    async fn corpus(&self, repo: &str, team: bool) -> Result<Corpus, String> {
        let all = self.files(repo, "").await?;
        let commit = all.commit.unwrap_or_default();
        if let Some(c) = self.corpus.lock().unwrap().get_mut(repo).filter(|c| c.commit == commit) {
            c.used = Instant::now();
            return Ok(c.clone());
        }
        let (picked, skipped) = if commit.is_empty() { (Vec::new(), 0) } else { pick(&all.files, if team { &TEAM_PATHS[..] } else { &[""] }) };
        let paths: Vec<String> = picked.into_iter().map(|f| f.path.clone()).collect();
        let at = commit.as_str();
        let read: Vec<_> = futures::stream::iter(paths)
            .map(|p| async move {
                let r = self.read(repo, at, &p).await;
                (p, r)
            })
            .buffer_unordered(8)
            .collect()
            .await;
        let mut files = Vec::new();
        for (path, r) in read {
            match r {
                Ok((Some(t), _)) => files.push((path, t)),
                Ok((None, _)) => {}
                Err(e) if e.ends_with("is not a text file") => {}
                Err(e) => return Err(e),
            }
        }
        files.sort();
        let c = Corpus { commit, files: Arc::new(files), skipped, used: Instant::now() };
        let mut cache = self.corpus.lock().unwrap();
        cache.insert(repo.to_string(), c.clone());
        if cache.len() > CORPUS_KEEP {
            if let Some(old) = cache.iter().min_by_key(|(_, c)| c.used).map(|(k, _)| k.clone()) {
                cache.remove(&old);
            }
        }
        Ok(c)
    }

    /// The persona template with the memory in it, for this member.
    pub async fn render(&self, template: &str, default_name: &str, m: &Member) -> String {
        // Q4 (cards.rs): her own memory in cards first, once the team's is.
        self.auto_migrate(m).await;
        let org =self.snapshot(&self.org, "assistant/context.md", true).await.unwrap_or_else(|e| {
            tracing::warn!("team memory: {e}");
            Snapshot::default()
        });
        let mine = self.snapshot(&personal(&m.login), "context.md", false).await.unwrap_or_else(|e| {
            tracing::warn!(login = m.login, "personal memory: {e}");
            Snapshot::default()
        });
        let who = if m.name.is_empty() { m.login.clone() } else { m.name.clone() };
        let mut mem = String::new();
        // A memory in cards (cards.rs): its facts and preferences in full
        // within the budget (what a context.md left there uses counts),
        // its notes in the notes' index.
        let in_cards = |s: &Snapshot, whose: &str, team: bool, budget: usize| {
            s.cards.as_ref().map(|set| {
                let legacy = s.context.trim().len().min(budget);
                cards::render(set, whose, team, budget - legacy)
            })
        };
        let org_cards = in_cards(&org, "équipe", true, TEAM_CONTEXT_BUDGET);
        let mine_cards = in_cards(&mine, &format!("à {who}"), false, MY_CONTEXT_BUDGET);
        if let Some((block, _)) = &org_cards {
            mem.push_str(&format!("# Ce que tu sais de l'équipe (ses fiches : assistant/fiches/)\n\n{}\n\n", if block.is_empty() { "(rien encore)" } else { block }));
        }
        if !org.context.trim().is_empty() {
            mem.push_str(&format!("# Ce que tu sais de l'équipe (mémoire de l'équipe : assistant/context.md)\n\n{}\n\n", cut(&org.context, TEAM_CONTEXT_BUDGET)));
        }
        if let Some((block, _)) = &mine_cards {
            mem.push_str(&format!("# Ce que tu sais de {who} (ses fiches : fiches/, lui seul les voit)\n\n{}\n\n", if block.is_empty() { "(rien encore)" } else { block }));
        }
        if mine_cards.is_none() || !mine.context.trim().is_empty() {
            mem.push_str(&format!(
                "# Ce que tu sais de {who} (sa mémoire personnelle : context.md, lui seul la voit)\n\n{}\n\n",
                if mine.context.trim().is_empty() { "(rien encore)".to_string() } else { cut(&mine.context, MY_CONTEXT_BUDGET) }
            ));
        }
        // Skills: the member's, then the team's, then wagudesk's common
        // ones; a name already listed hides the next levels' (M7).
        let mut seen: Vec<&str> = Vec::new();
        let mut skills = Vec::new();
        let common = self.common.iter().map(|(s, _)| s);
        for (s, whose) in mine.skills.iter().map(|s| (s, format!("à {who}"))).chain(org.skills.iter().map(|s| (s, "équipe".into()))).chain(common.map(|s| (s, "commun".into()))) {
            if !seen.iter().any(|n| n.eq_ignore_ascii_case(&s.name)) {
                seen.push(&s.name);
                skills.push(format!("- {} ({whose}) : {}", s.name, s.description));
            }
        }
        if !skills.is_empty() {
            mem.push_str(&format!(
                "# Tes skills\n\nDes façons de faire déjà écrites. Avant une tâche qui correspond, lis le skill avec skill_read et suis-le.\n\n{}\n\n",
                index(&skills, mine.skills_more + org.skills_more, "memory_list, dossier skills/")
            ));
        }
        let card_notes = |c: &Option<(String, Vec<String>)>| c.as_ref().map(|(_, n)| n.clone()).unwrap_or_default();
        let notes: Vec<String> = card_notes(&mine_cards)
            .into_iter()
            .chain(mine.notes.iter().map(|n| format!("- {} (à {who}) : {}", n.path, n.title)))
            .chain(card_notes(&org_cards))
            .chain(org.notes.iter().map(|n| format!("- {} (équipe) : {}", n.path, n.title)))
            .collect();
        let cards_more = mine.cards.as_ref().map_or(0, |c| c.more) + org.cards.as_ref().map_or(0, |c| c.more);
        if !notes.is_empty() || mine.notes_more + org.notes_more + cards_more > 0 {
            let (read, in_cards) = if mine_cards.is_some() || org_cards.is_some() {
                ("card_read pour une fiche [id], memory_read pour un fichier", " Une fiche [id] se lit avec card_read (son id) ; son fichier est fiches/<id>.md (scope \"me\") ou assistant/fiches/<id>.md (scope \"team\").")
            } else {
                ("memory_read", "")
            };
            mem.push_str(&format!(
                "# Tes notes\n\nLe détail rangé par sujet, ici le titre seulement : quand le sujet revient, lis la note avec {read} (scope \"me\" pour celles de {who}, \"team\" pour celles de l'équipe) avant de redemander.{in_cards}\n\n{}\n\n",
                index(&notes, mine.notes_more + org.notes_more + cards_more, "memory_list, dossiers notes/ et assistant/notes/")
            ));
        }
        let (tz, now) = (crate::schedule::tz(), chrono::Utc::now());
        let tasks: Vec<String> = mine
            .tasks
            .iter()
            .map(|(p, t)| crate::schedule::index_line(p, t, Some(&m.login), &format!("à {who}"), now, tz))
            .chain(org.tasks.iter().map(|(p, t)| crate::schedule::index_line(p, t, None, "équipe", now, tz)))
            .collect();
        if !tasks.is_empty() || mine.tasks_more + org.tasks_more > 0 {
            mem.push_str(&format!(
                "# Tes tâches planifiées\n\nElles tournent seules à l'heure dite (heure de l'équipe : {}, sauf fuseau indiqué), au nom de leur propriétaire ; leurs passages sont dans task_history.\n\n{}\n\n",
                tz.name(),
                index(&tasks, mine.tasks_more + org.tasks_more, "memory_list, dossier tasks/")
            ));
        }
        let team_rule = if is_admin(m) {
            "{who} est admin : ses changements s'appliquent tout de suite. Les membres, eux, font des propositions : memory_proposals les montre, memory_accept ou memory_reject les tranche, sur demande de {who}."
                .replace("{who}", &who)
        } else {
            format!("{who} n'est pas admin : ce que tu y écris devient sa proposition, qu'un admin de l'équipe validera ; dis-le-lui.")
        };
        // A memory in cards (cards.rs) is read and written with the card
        // tools; the files' how-to stays for one that is not (yet). With
        // the flag, memory_append is not listed (Q6): memory_edit adds.
        let (tools, add) = if cards::enabled() {
            ("memory_list, memory_read, memory_edit, memory_write et memory_delete", cards::FILES_ADD)
        } else {
            (
                "memory_list, memory_read, memory_append, memory_edit, memory_write et memory_delete",
                "Pour ajouter, memory_append ; pour changer un passage, memory_edit ; memory_write réécrit tout le fichier : lis-le d'abord (memory_read donne le commit à passer en expect).",
            )
        };
        let files_howto = format!(
            "Tu as deux mémoires, des fichiers que tu lis et écris avec {tools} :\n\
             - celle de {who} (scope \"me\") : context.md, ce que tu sais de lui et ses préférences ; notes/<sujet>.md, le détail ; skills/<nom>/SKILL.md. Retiens-y, sans demander, ce qui servira plus tard (une préférence, une habitude, un fait sur son travail).\n\
             - celle de l'équipe (scope \"team\") : assistant/context.md, ce que tu sais de l'entreprise ; assistant/notes/<sujet>.md, le détail ; skills/<nom>/SKILL.md, les façons de faire de l'équipe. Toute l'équipe la voit : n'y mets que ce qui vaut pour tous ; {who} confirme chaque changement. {team_rule}\n\
             Dans l'ordre : un skill qui correspond, puis tes notes ; si rien ne correspond, cherche avec memory_search (des mots ou une « phrase », dans les deux mémoires) et task_history (ses conversations et tâches passées, par titre et résultat) et conversation_search (le texte de leurs messages ; cite le fil d'où vient un extrait), avant de redemander à {who} ce qu'on t'a déjà dit. Une façon de faire qui reviendra devient un skill : quand une tâche en plusieurs étapes vient de réussir, qu'elle reviendra et qu'aucun skill ne la couvre, propose-la une fois, à la fin, avec skill_suggest (rien n'est enregistré sans {who}) ; si {who} demande lui-même un skill, écris-le (en-tête `---` avec name et description, puis les étapes). Un context.md reste court (ce qui sert à chaque fois) ; le détail va dans une note, un sujet par fichier, première ligne `# Titre` (c'est ce que l'index montre). {add} Quand une écriture t'avertit qu'un context.md dépasse son budget, ou qu'il est coupé ci-dessus, range dans la même réponse : le détail dans une note, un résumé à la place ; sinon, pas de grand rangement de toi-même. Ne mets jamais de mot de passe ni de secret en mémoire."
        );
        let howto = if org_cards.is_some() || mine_cards.is_some() { cards::howto(&who, org_cards.is_some(), mine_cards.is_some(), &team_rule) } else { files_howto };
        mem.push_str(&format!(
            "# Ta mémoire\n\n{howto}\n\
             Une tâche qui doit revenir seule (« chaque lundi matin, fais le relevé ») devient une tâche planifiée : tasks/<nom>.md, dans la mémoire de {who} pour lui, dans celle de l'équipe pour l'équipe (owner obligatoire : au nom de qui elle tourne). En-tête entre deux lignes `---` : `schedule: 0 8 * * 1` (cron à cinq champs : minute heure jour mois jour-de-semaine, une seule minute : au plus une fois par heure), ou, pour une seule fois (« vendredi à 9 h »), `at: 2026-12-18 09:00` (date et heure locales, à venir ; elle ne tourne qu'une fois et reste dans l'historique ; ratée de plus de {grace} minutes, serveur arrêté, elle n'est pas rattrapée) ; `tz: Europe/Zurich` si l'heure est celle d'un autre fuseau que celui de l'équipe ({tz}) ; `owner: <login>` (équipe seulement), `enabled: true`, `max_turns: 20` au besoin ; puis les instructions, écrites comme une demande. Écris l'heure locale telle que la personne la dit : jamais convertie en UTC. Une heure qui n'existe pas ou existe deux fois au changement d'heure est refusée pour `at` : propose une autre heure. Une tâche récurrente à une telle heure saute le passage qui n'existe pas et ne tourne qu'une fois quand l'heure se répète : dis-le si c'est le cas. Chaque passage coûte du crédit à l'équipe : propose un rythme raisonnable et fais confirmer l'horaire (le jour, la date et l'heure en toutes lettres). Pour la couper, `enabled: false`. Pour relancer les factures échues (Dolibarr), une tâche peut surveiller l'événement sans toi ni crédit : `event: facture-echue`, `mailbox: <boîte>` (une boîte de mail_accounts), `subject:` au besoin ; le corps est alors le texte du brouillon, avec {{client}}, {{facture}}, {{montant}}, {{reste}}, {{echeance}}, {{jours}} ; wagudesk prépare un brouillon de premier rappel par facture, n'envoie rien et prévient `owner`. scripts/ garde des scripts, mais rien ne les exécute seul pour l'instant.{models}",
            grace = crate::schedule::ONCE_GRACE_MINUTES,
            tz = tz.name(),
            models = format!("{}{}", crate::models::get().prompt_line(), crate::mqtt::prompt_line()),
        ));
        let name = org.name.filter(|n| !n.trim().is_empty()).unwrap_or_else(|| default_name.to_string());
        let tone = org.tone.filter(|t| !t.trim().is_empty()).unwrap_or_else(|| "professionnel et chaleureux".into());
        let out = improvements_section(template, org.improvements != Some(false)).replace("{{NOM}}", &name).replace("{{TON_MARQUE}}", &tone);
        if out.contains("{{MEMOIRE}}") {
            out.replace("{{MEMOIRE}}", mem.trim_end())
        } else {
            format!("{}\n\n{}", out.trim_end(), mem.trim_end())
        }
    }

    /// The team's own gate rules, as of the last snapshot (None: none).
    pub fn team_ask(&self) -> Option<Vec<String>> {
        self.cache.lock().unwrap().get(&self.org).and_then(|s| s.ask.clone())
    }

    /// Whether the improvement notes are on, as of the last snapshot.
    pub fn improvements(&self) -> bool {
        self.cache.lock().unwrap().get(&self.org).is_none_or(|s| s.improvements != Some(false))
    }

    /// Reads the team's settings again (main may have moved).
    pub async fn refresh_team(&self) -> Result<(), String> {
        self.snapshot(&self.org, "assistant/context.md", true).await.map(|_| ())
    }

    /// A file of the team's workspace as it is on main now (None: no such
    /// file): the team's routines (routine.rs).
    pub async fn team_file(&self, path: &str) -> Result<Option<String>, String> {
        self.file(&self.org, path).await
    }

    /// Writes the team's gate rules (None: the file goes, the operator's
    /// rules apply). An admin's change, on main, in their name.
    pub async fn save_permissions(&self, m: &Member, ask: Option<Vec<String>>) -> Result<String, String> {
        admin_only(m)?;
        let content = match &ask {
            Some(a) => Some(format!(
                "# Ce qui demande une confirmation dans le chat (wgd-agent). Modifié\n# depuis la page « Confirmations » par un admin de l'équipe.\n{}",
                toml::to_string(&PermissionsFile { ask: a.clone() }).map_err(|e| e.to_string())?
            )),
            None => None,
        };
        let msg = if ask.is_some() { "Confirmations : règles de l'équipe" } else { "Confirmations : retour aux règles par défaut" };
        let c = self.commit(&self.org, "main", m, msg, vec![json!({ "path": PERMISSIONS, "content": content })], None).await?;
        self.refresh_team().await?;
        Ok(c.map_or_else(|| "unchanged".into(), |c| c[..c.len().min(12)].to_string()))
    }

    // ------------------------------------------- the page « Mémoire » (§7)

    /// The repository of a scope for this member: there is never a login
    /// to pass, a member's memory is only ever her own.
    pub(crate) fn page_repo(&self, scope: Scope, m: &Member) -> String {
        match scope {
            Scope::Me => personal(&m.login),
            Scope::Team => self.org.clone(),
        }
    }

    /// A path the page may show: any of the member's; in the team's, only
    /// the memory (TEAM_PATHS), never the website.
    pub(crate) fn readable(scope: Scope, path: &str) -> Result<String, PageError> {
        let p = clean(path).map_err(|_| (StatusCode::UNPROCESSABLE_ENTITY, format!("chemin invalide : {path}")))?;
        if scope == Scope::Team && !TEAM_PATHS.iter().any(|t| p.starts_with(t)) {
            return Err((StatusCode::UNPROCESSABLE_ENTITY, format!("{p} : hors de la mémoire de l'équipe (assistant/ et skills/)")));
        }
        Ok(p)
    }

    /// The files of a memory on main (the team's: TEAM_PATHS only), with
    /// the commit they were listed at (None: nothing written yet).
    pub(crate) async fn page_files(&self, scope: Scope, m: &Member) -> Result<(Option<String>, Vec<(String, u64)>), PageError> {
        let repo = self.page_repo(scope, m);
        let dirs: &[&str] = if scope == Scope::Team { &TEAM_PATHS } else { &[""] };
        let (mut commit, mut out) = (None, Vec::new());
        for d in dirs {
            let f = self.files(&repo, d.trim_end_matches('/')).await.map_err(unreachable)?;
            commit = commit.or(f.commit);
            out.extend(f.files.into_iter().map(|e| (e.path, e.size)));
        }
        Ok((commit, out))
    }

    /// A file of a memory on main, and the commit it was read at. The
    /// team's scope also reads wagudesk's common skills, as
    /// `common/<name>/SKILL.md` (not git: no commit).
    /// `rev`: a commit instead of main (a card's old version, lot 4).
    pub(crate) async fn page_file(&self, scope: Scope, m: &Member, path: &str, rev: Option<&str>) -> Result<(String, String), PageError> {
        if scope == Scope::Team {
            if let Some(rest) = path.strip_prefix("common/") {
                return self.common.iter().find(|(k, _)| k.path == rest).map(|(_, t)| (t.clone(), String::new())).ok_or((StatusCode::NOT_FOUND, "fichier inconnu".into()));
            }
        }
        let p = Self::readable(scope, path)?;
        let rev = match rev.map(str::trim).filter(|r| !r.is_empty()) {
            Some(r) if commit_id(r) => r,
            Some(_) => return Err((StatusCode::BAD_REQUEST, "rev : 7 à 40 chiffres hexadécimaux".into())),
            None => "main",
        };
        match self.read(&self.page_repo(scope, m), rev, &p).await {
            Ok((Some(t), _)) if t.len() > FILE_MAX => Err((StatusCode::UNPROCESSABLE_ENTITY, format!("{p} : trop grand pour être montré ici"))),
            Ok((Some(t), at)) => Ok((t, at)),
            Ok((None, _)) => Err((StatusCode::NOT_FOUND, "fichier inconnu".into())),
            Err(e) if e.ends_with("is not a text file") => Err((StatusCode::UNPROCESSABLE_ENTITY, format!("{p} : pas un fichier texte"))),
            Err(e) if e.starts_with("mcp-git unreachable") => Err(unreachable(e)),
            // An empty repository: nothing yet.
            Err(_) => Err((StatusCode::NOT_FOUND, "fichier inconnu".into())),
        }
    }

    /// mcp-git's log (None: no such branch or commit, e.g. an empty repository).
    async fn log(&self, query: &[(&str, &str)]) -> Result<Option<Vec<Value>>, PageError> {
        let r = self.get("log", query).await.map_err(unreachable)?;
        if r.status().is_success() {
            return Ok(Some(r.json().await.unwrap_or_default()));
        }
        let e = r.text().await.unwrap_or_default();
        if e.contains("no branch or commit") {
            return Ok(None);
        }
        Err(unreachable(e))
    }

    /// The history of a memory on main, newest first: one file's, or the
    /// whole memory's (the team's: assistant/ and skills/).
    pub(crate) async fn history(&self, scope: Scope, m: &Member, path: Option<&str>, n: u32) -> Result<Vec<Entry>, PageError> {
        let repo = self.page_repo(scope, m);
        let path = match path.map(str::trim).filter(|p| !p.is_empty()) {
            Some(p) => Self::readable(scope, p)?,
            None if scope == Scope::Team => TEAM_PATHS.iter().map(|t| t.trim_end_matches('/')).collect::<Vec<_>>().join(","),
            None => String::new(),
        };
        let n = n.clamp(1, 100).to_string();
        let mut q = vec![("repo", repo.as_str()), ("rev", "main"), ("n", n.as_str())];
        if !path.is_empty() {
            q.push(("path", path.as_str()));
        }
        Ok(self.log(&q).await?.map(|l| entries(&l)).unwrap_or_default())
    }

    /// Undoes one commit of a memory's main (a revert, `Wagu-Revert:
    /// <commit>`): the member's own, or the team's by an admin, and only
    /// a change of the memory itself (never the website nor the
    /// confirmations). Gives the new commit, the one undone, its paths.
    pub(crate) async fn undo(&self, scope: Scope, m: &Member, commit: &str) -> Result<(String, String, Vec<String>), PageError> {
        if scope == Scope::Team && !is_admin(m) {
            return Err((StatusCode::FORBIDDEN, "réservé aux admins de l'équipe".into()));
        }
        let commit = commit.trim();
        if !commit_id(commit) {
            return Err((StatusCode::BAD_REQUEST, "commit : 7 à 40 chiffres hexadécimaux".into()));
        }
        let repo = self.page_repo(scope, m);
        // In this memory (another member's commit is not in hers)…
        let r = self.get("rev", &[("repo", &repo), ("rev", commit)]).await.map_err(unreachable)?;
        if !r.status().is_success() {
            return Err((StatusCode::NOT_FOUND, "changement inconnu dans cette mémoire".into()));
        }
        let full = r.text().await.unwrap_or_default().trim().to_string();
        // …and on its main as it is now (mcp-git's revert does not check).
        let r = self.get("merge-base", &[("repo", &repo), ("from", &full), ("to", "main")]).await.map_err(unreachable)?;
        let base = if r.status().is_success() { r.text().await.unwrap_or_default().trim().to_string() } else { String::new() };
        if base != full {
            return Err((StatusCode::NOT_FOUND, "ce changement n'est pas dans la mémoire en vigueur".into()));
        }
        let one = self.log(&[("repo", &repo), ("rev", &full), ("n", "1")]).await?.unwrap_or_default();
        let one = one.first().ok_or((StatusCode::NOT_FOUND, "changement inconnu dans cette mémoire".into()))?;
        let subject = one.get("subject").and_then(Value::as_str).unwrap_or_default().to_string();
        let Some(parent) = one.get("parents").and_then(Value::as_array).and_then(|p| p.first()).and_then(Value::as_str).map(str::to_string) else {
            return Err((StatusCode::CONFLICT, "la toute première version ne s'annule pas".into()));
        };
        let r = self.get("changes", &[("repo", &repo), ("from", &parent), ("to", &full)]).await.map_err(unreachable)?;
        let changes: Vec<Value> = if r.status().is_success() { r.json().await.unwrap_or_default() } else { return Err(unreachable(r.text().await.unwrap_or_default())) };
        let paths: Vec<String> = changes.iter().filter_map(|c| c.get("path").and_then(Value::as_str).map(str::to_string)).collect();
        if scope == Scope::Team {
            if let Some(p) = paths.iter().find(|p| Tools::writable(Scope::Team, p).is_err()) {
                return Err((StatusCode::UNPROCESSABLE_ENTITY, format!("ce changement touche aussi {p} (hors de la mémoire) : il ne s'annule pas d'ici")));
            }
        }
        let recent = self.log(&[("repo", &repo), ("rev", "main"), ("n", "200")]).await?.unwrap_or_default();
        if entries(&recent).iter().any(|e| e.reverts.as_deref() == Some(full.as_str())) {
            return Err((StatusCode::CONFLICT, "déjà annulé".into()));
        }
        let message = format!("{} : « {} »\n\nWagu-Revert: {full}", if scope == Scope::Me { "Oubli" } else { "Annulation" }, subject.chars().take(160).collect::<String>());
        let v = self.post("revert", json!({ "repo": repo, "branch": "main", "target": full, "who": who_json(m), "message": message })).await.map_err(|e| {
            if e.contains("cannot undo automatically") {
                (StatusCode::CONFLICT, "impossible d'annuler automatiquement : des changements plus récents touchent les mêmes lignes ; demandez à l'assistant de corriger".to_string())
            } else {
                unreachable(e)
            }
        })?;
        let new = v.get("commit").and_then(Value::as_str).unwrap_or_default().to_string();
        Ok((new, full, paths))
    }

    /// The proposals for the team's memory (`all`: everyone's, for an
    /// admin; else the member's own), with their changes since they left
    /// main and their messages. Empty ones are left out.
    pub(crate) async fn proposals(&self, m: &Member, all: bool) -> Result<Vec<Proposal>, String> {
        let org = self.org.clone();
        let mine = format!("{PROPOSAL}{}", m.login);
        let mut out = Vec::new();
        // A batch of files (`wagu/memoire-<login>`), or one card's
        // (`wagu/fiche-<login>/<id>`, cards.rs, Q1).
        let of = |b: &str| -> Option<(String, Option<String>)> {
            match b.strip_prefix(PROPOSAL) {
                Some(l) => Some((l.to_string(), None)),
                None => cards::proposal_of(b).map(|(l, r)| (l, Some(r.id()))),
            }
        };
        for (b, head) in self.branches(&org).await?.into_iter().filter(|(b, _)| of(b).is_some_and(|(l, _)| all || *b == mine || l == m.login)) {
            // At its head as listed (it may move meanwhile: what is shown is
            // what accept/reject decide on), from where it left main.
            let r = self.get("merge-base", &[("repo", &org), ("from", "main"), ("to", &head)]).await?;
            let from = if r.status().is_success() { r.text().await.unwrap_or_default().trim().to_string() } else { "main".into() };
            let changes = self.get("changes", &[("repo", &org), ("from", &from), ("to", &head)]).await?.text().await.unwrap_or_default();
            let log = self.get("log", &[("repo", &org), ("range", &format!("main..{head}")), ("n", "20")]).await?.text().await.unwrap_or_default();
            let changes: Vec<Value> = serde_json::from_str(&changes).unwrap_or_default();
            let changes: Vec<(String, String)> = changes
                .iter()
                .map(|c| (c.get("status").and_then(Value::as_str).unwrap_or("?").to_string(), c.get("path").and_then(Value::as_str).unwrap_or("?").to_string()))
                .collect();
            if changes.is_empty() {
                continue;
            }
            let (login, card) = of(&b).unwrap_or_default();
            out.push(Proposal { login, branch: b.clone(), card, head, changes, log: serde_json::from_str(&log).unwrap_or_default() });
        }
        Ok(out)
    }

    /// What a proposal changes (at `head`, its newest commit as listed),
    /// as a unified diff ("" when mcp-git cannot say).
    pub(crate) async fn proposal_diff(&self, head: &str) -> String {
        let org = self.org.as_str();
        let Ok(r) = self.get("merge-base", &[("repo", org), ("from", "main"), ("to", head)]).await else { return String::new() };
        let from = if r.status().is_success() { r.text().await.unwrap_or_default().trim().to_string() } else { "main".into() };
        match self.get("diff", &[("repo", org), ("from", &from), ("to", head)]).await {
            Ok(r) if r.status().is_success() => r.text().await.unwrap_or_default(),
            _ => String::new(),
        }
    }

    /// A proposal's branch and its head, checked against `expect` (the
    /// head the admin was shown): a change since is refused ("changed:").
    async fn proposal_at(&self, proposal: &str, expect: &str) -> Result<(String, String, Vec<(String, String)>), String> {
        let b = proposal_branch(proposal)?;
        let heads = self.branches(&self.org).await?;
        let head = heads.iter().find(|(n, _)| *n == b).map(|(_, c)| c.clone()).ok_or_else(|| format!("no proposal {b} (memory_proposals)"))?;
        let e = expect.trim();
        if !commit_id(e) || !head.starts_with(e) {
            return Err(format!("changed: {b} is not at {e:?} (its head now: {head}): see it again (memory_proposals) before deciding"));
        }
        Ok((b, head, heads))
    }

    /// An admin accepts a proposal ("wagu/memoire-ana" or "ana") as it was
    /// shown (`expect`: its head then): that commit merged into main (if
    /// main did not move meanwhile), the branch dropped if nothing came
    /// since (else what came since stays proposed).
    pub(crate) async fn accept(&self, m: &Member, proposal: &str, expect: &str, trace: &Trace) -> Result<String, String> {
        admin_only(m)?;
        let (b, head, heads) = self.proposal_at(proposal, expect).await?;
        let org = self.org.clone();
        let main = heads.iter().find(|(n, _)| n == "main").map(|(_, c)| c.clone()).ok_or("no main")?;
        let msg = match cards::proposal_of(&b) {
            // A card's (§12.4): its title, who proposed it, and the thread
            // it came from (else the one deciding).
            Some((login, r)) => {
                let (title, thread) = self.card_proposal_meta(&r, &head).await;
                let thread = thread.or_else(|| trace.thread.map(|t| t.to_string()));
                let t = thread.map(|t| format!("\nWagu-Thread: {t}")).unwrap_or_default();
                format!("Fiche acceptée : {} (proposition de {login})\n\nWagu-Proposal: {login}{t}", title.chars().take(160).collect::<String>())
            }
            None => message(None, format!("Mémoire : proposition de {} acceptée", b.trim_start_matches(PROPOSAL)), trace),
        };
        let v = self.post("merge", json!({ "repo": org, "branch": b, "commit": head, "into": "main", "who": who_json(m), "message": msg })).await?;
        let merged = v.get("commit").and_then(Value::as_str).ok_or("merge: no commit")?.to_string();
        self.post("update", json!({ "repo": org, "branch": "main", "commit": merged, "expect": main })).await?;
        match self.post("branch-delete", json!({ "repo": org, "name": b, "expect": head })).await {
            Ok(_) => Ok(format!("accepted: {b} is in the team's memory now")),
            Err(e) if moved(&e) => Ok(format!("accepted: {b} as shown is in the team's memory now; it changed since, and those newer changes stay proposed (memory_proposals)")),
            Err(e) => Err(e),
        }
    }

    /// An admin rejects a proposal as it was shown (`expect`: its head
    /// then): its branch goes, unless it changed since.
    pub(crate) async fn reject(&self, m: &Member, proposal: &str, expect: &str) -> Result<String, String> {
        admin_only(m)?;
        let (b, head, _) = self.proposal_at(proposal, expect).await?;
        self.post("branch-delete", json!({ "repo": self.org, "name": b, "expect": head })).await.map_err(|e| if moved(&e) { format!("changed: {b} changed meanwhile: see it again (memory_proposals)") } else { e })?;
        Ok(format!("rejected: {b} dropped"))
    }

    /// The team's assistant.toml as read (name, tone, improvement notes)
    /// and wagudesk's common skills, for the page.
    pub(crate) async fn settings(&self) -> Value {
        if let Err(e) = self.refresh_team().await {
            tracing::warn!("memory page: team memory: {e}");
        }
        let s = self.cache.lock().unwrap().get(&self.org).cloned().unwrap_or_default();
        json!({
            "name": s.name,
            "brand_tone": s.tone,
            "improvements": s.improvements != Some(false),
            "common": self.common.iter().map(|(k, _)| json!({ "name": k.name, "description": k.description, "path": format!("common/{}", k.path) })).collect::<Vec<_>>(),
        })
    }
}

/// Without memory: the template's markers filled with defaults.
pub fn render_plain(template: &str, name: &str) -> String {
    improvements_section(template, true).replace("{{NOM}}", name).replace("{{TON_MARQUE}}", "professionnel et chaleureux").replace("\n\n{{MEMOIRE}}", "").replace("{{MEMOIRE}}", "")
}

// ------------------------------------------- skill suggestions (suggest.rs)

/// A skill as the suggestions see it (docs/BACKLOG.md 03): where it lives
/// ("me", "team" or "common"), its name, description and path.
pub(crate) struct SkillRef {
    pub scope: &'static str,
    pub name: String,
    pub description: String,
    /// skills/<folder>/SKILL.md (a common one's too: where a copy would go).
    pub path: String,
}

impl Trace {
    /// A change made from a page, about this conversation.
    pub(crate) fn of_thread(thread: uuid::Uuid) -> Self {
        Trace { thread: Some(thread), task: None }
    }
}

impl Memory {
    /// The member's skills, the team's and the common ones (all of each level).
    pub(crate) async fn skills_of(&self, m: &Member) -> Result<Vec<SkillRef>, String> {
        let mine = self.snapshot(&personal(&m.login), "context.md", false).await.unwrap_or_default();
        let org = self.snapshot(&self.org, "assistant/context.md", true).await?;
        let r = |scope, s: &Skill, path: String| SkillRef { scope, name: s.name.clone(), description: s.description.clone(), path };
        Ok(mine
            .skills
            .iter()
            .map(|s| r("me", s, s.path.clone()))
            .chain(org.skills.iter().map(|s| r("team", s, s.path.clone())))
            .chain(self.common.iter().map(|(s, _)| r("common", s, format!("skills/{}", s.path))))
            .collect())
    }

    /// A skill's text where it lives now (None: no such file).
    pub(crate) async fn skill_text(&self, scope: &str, m: &Member, path: &str) -> Result<Option<String>, String> {
        match scope {
            "me" => self.file(&personal(&m.login), path).await,
            "team" => self.file(&self.org, path).await,
            _ => Ok(self.common.iter().find(|(s, _)| format!("skills/{}", s.path) == path).map(|(_, t)| t.clone())),
        }
    }

    /// A member's pending proposal for the team (issue #46): None for an
    /// admin (her writes go to main) or without a proposal branch; else
    /// the skill's text on that branch (None: not there), where her next
    /// write for the team lands (`save_skill` reads it there).
    pub(crate) async fn skill_proposed(&self, m: &Member, path: &str) -> Result<Option<Option<String>>, String> {
        if is_admin(m) {
            return Ok(None);
        }
        let b = format!("{PROPOSAL}{}", m.login);
        if !self.branches(&self.org).await?.iter().any(|(n, _)| *n == b) {
            return Ok(None);
        }
        self.file_at(&self.org, &b, path).await.map(Some)
    }

    /// A skill the user chose to keep, from its suggestion's card: the
    /// whole file, where `target` says (theirs: main; the team's: main
    /// from an admin, else their proposal). The file must not be there
    /// yet, or be as it was when suggested (`base`). Ok: (proposed, the
    /// commit or the proposal's branch). Errors in French (the page's).
    /// `subject`: the commit's line; `changed`: the error, after the path,
    /// when the file is not as `base` (the catalogue's too: skill_catalog.rs).
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn save_skill(&self, scope: Scope, m: &Member, path: &str, content: &str, base: Option<&str>, trace: &Trace, subject: &str, changed: &str) -> Result<(bool, String), String> {
        if !path.starts_with("skills/") || !path.ends_with("/SKILL.md") || clean(path).is_err() {
            return Err(format!("{path} : pas un skill"));
        }
        if secret(content).is_some() {
            return Err("ce texte ressemble à un secret (mot de passe, clé, coordonnées bancaires) : retirez-le avant d'enregistrer".into());
        }
        if content.trim().is_empty() || content.len() > FILE_MAX {
            return Err(format!("le skill doit avoir un texte, de {} Kio au plus", FILE_MAX / 1024));
        }
        let (repo, branch) = self.target(scope, m).await?;
        let (now, at) = self.read(&repo, &branch, path).await?;
        if now.as_deref().is_some_and(|n| Some(n) != base) {
            return Err(format!("{path} {changed}"));
        }
        let msg = message(None, subject.to_string(), trace);
        let c = self.commit(&repo, &branch, m, &msg, vec![json!({ "path": path, "content": content })], Some(&at)).await.map_err(|e| {
            if moved(&e) { format!("{path} a changé pendant l'enregistrement : réessayez") } else { e }
        })?;
        Ok(match (c, branch.as_str()) {
            (_, b) if b != "main" => (true, b.to_string()),
            (Some(c), _) => (false, c),
            (None, _) => (false, at),
        })
    }
}

// ------------------------------------------------------- write safety net

/// What looks like a secret: the shared filter (lib/secrets), the same as
/// mcp-git's on the personal repositories.
use wgd_secrets::secret;

fn no_secret(text: &str) -> Result<(), String> {
    match secret(text) {
        Some(what) => Err(format!(
            "refused: this looks like {what}. Never keep a password, a key or bank details in memory (the team's is read by everyone, and on GitHub): tell the user to keep it in a password manager, and keep at most where it is (\"in Ana's password manager\")"
        )),
        None => Ok(()),
    }
}

/// Over its prompt budget: what the write's result says (None: fine).
fn budget(scope: Scope, path: &str, size: usize) -> Option<String> {
    let (max, notes) = match (scope, path) {
        (Scope::Team, "assistant/context.md") => (TEAM_CONTEXT_BUDGET, "assistant/notes/<topic>.md"),
        (Scope::Me, "context.md") => (MY_CONTEXT_BUDGET, "notes/<topic>.md"),
        _ => return None,
    };
    (size > max).then(|| {
        format!(
            "\nwarning: {path} is {} KiB, over its {} KiB budget in your instructions: move the detail into a note ({notes}) and keep a short summary here, in this same answer",
            size.div_ceil(1024),
            max / 1024
        )
    })
}

/// The commit message: one line (the model's), then where it comes from
/// (trailers: the thread, and the run of a background task).
fn message(line: Option<&str>, default: String, trace: &Trace) -> String {
    let subject = line.and_then(|l| l.lines().map(str::trim).find(|l| !l.is_empty())).map_or(default, |l| l.chars().take(200).collect());
    let mut t = String::new();
    if let Some(th) = trace.thread {
        t.push_str(&format!("\nWagu-Thread: {th}"));
    }
    if let Some(r) = trace.task {
        t.push_str(&format!("\nWagu-Task: {r}"));
    }
    if t.is_empty() {
        subject
    } else {
        format!("{subject}\n{t}")
    }
}

/// Where a memory call comes from.
#[derive(Default)]
pub(crate) struct Trace {
    thread: Option<uuid::Uuid>,
    /// The run, when the thread is a background task.
    task: Option<uuid::Uuid>,
}

/// `old` replaced by `new` in `text`, when `old` is there exactly once.
fn replace_once(text: &str, old: &str, new: &str) -> Result<String, String> {
    if old.is_empty() {
        return Err("old is empty: give the exact passage to replace (memory_read)".into());
    }
    match text.matches(old).count() {
        1 => Ok(text.replacen(old, new, 1)),
        0 => Err("the passage (old) is not in the file as it is now: read it again (memory_read) and copy it exactly".into()),
        n => Err(format!("the passage (old) is in the file {n} times: give a longer one, found once")),
    }
}

/// `text` added at the end of `current`, on its own line(s).
fn appended(current: &str, text: &str) -> String {
    let mut out = current.to_string();
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(text.trim_end_matches('\n'));
    out.push('\n');
    out
}

/// mcp-git's refusal when the branch moved under a commit with `expect`.
fn moved(e: &str) -> bool {
    e.contains("changed meanwhile")
}

// ------------------------------------------------------------------ tools

/// The memory tools' routes (none without memory).
pub fn router(app: Arc<App>) -> Router {
    let Some(mem) = app.memory.clone() else { return Router::new() };
    let mut config = StreamableHttpServerConfig::default();
    config.allowed_hosts = vec!["127.0.0.1".into(), "localhost".into()];
    let (a, m) = (app.clone(), mem.clone());
    let service = StreamableHttpService::new(move || Ok(Tools::new(a.clone(), m.clone())), Arc::new(LocalSessionManager::default()), config.clone());
    // A sub-agent's (M9): the write tools are not there at all.
    let a = app.clone();
    let read_only = StreamableHttpService::new(move || Ok(Tools::read_only(a.clone(), mem.clone())), Arc::new(LocalSessionManager::default()), config);
    Router::new()
        .route_service("/mcp/memory", service)
        .route_service("/mcp/memory-ro", read_only)
        .layer(middleware::from_fn_with_state(app, crate::vm::auth))
}

#[derive(Deserialize, JsonSchema, Clone, Copy, PartialEq, Debug)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Scope {
    /// The member's own memory (their personal repository).
    Me,
    /// The team's memory (the workspace repository: assistant/ and skills/).
    Team,
}

impl Scope {
    /// As the page's routes name it ("me", "team").
    pub(crate) fn parse(s: &str) -> Option<Scope> {
        match s {
            "me" => Some(Scope::Me),
            "team" => Some(Scope::Team),
            _ => None,
        }
    }
}

#[derive(Deserialize, JsonSchema)]
struct ScopeArgs {
    /// "me" (your memory of this user, private to them) or "team" (the team's: assistant/ with its notes/, skills/).
    scope: Scope,
}

#[derive(Deserialize, JsonSchema)]
struct ReadArgs {
    /// "me" or "team".
    scope: Scope,
    /// File path in that memory, e.g. "context.md" or "notes/fournisseurs.md" (me), "assistant/context.md" or "assistant/notes/horaires.md" (team), "skills/devis/SKILL.md".
    path: String,
    /// Team only: read it as a member's proposal has it (e.g. "wagu/memoire-ana", see memory_proposals). Default: as it applies now.
    #[serde(default)]
    proposal: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct EditArgs {
    /// "me" or "team" (team: only assistant/… and skills/…; the user confirms).
    scope: Scope,
    /// File path in that memory.
    path: String,
    /// The exact passage to replace, as it is in the file now (found once: give enough of it).
    old: String,
    /// What replaces it (empty: the passage goes).
    new: String,
    /// One line saying what changed (the history's message).
    #[serde(default)]
    message: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct AppendArgs {
    /// "me" or "team" (team: only assistant/… and skills/…; the user confirms).
    scope: Scope,
    /// File path in that memory (created if it does not exist).
    path: String,
    /// What to add at the end of the file (Markdown, e.g. "- Préfère les devis en PDF.").
    text: String,
    /// One line saying what changed (the history's message).
    #[serde(default)]
    message: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct ProposalArgs {
    /// The proposal, as memory_proposals lists it (e.g. "wagu/memoire-ana").
    proposal: String,
    /// Its head, as memory_proposals gives it: the decision is about what was seen (refused if it changed since).
    head: String,
}

#[derive(Deserialize, JsonSchema)]
struct NoArgs {}

/// A proposal's branch, from what the assistant gives ("wagu/memoire-ana" or "ana").
fn proposal_branch(p: &str) -> Result<String, String> {
    let p = p.trim();
    // A card's (cards.rs): `wagu/fiche-<login>/<id>`, login and id checked.
    if p.starts_with(cards::PROPOSAL) {
        return cards::proposal_of(p).map(|(l, r)| format!("{}{l}/{}", cards::PROPOSAL, r.id())).ok_or_else(|| format!("not a proposal: {p:?} (memory_proposals)"));
    }
    let login = p.strip_prefix(PROPOSAL).unwrap_or(p);
    if login.is_empty() || !login.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c)) {
        return Err(format!("not a proposal: {p:?} (memory_proposals)"));
    }
    Ok(format!("{PROPOSAL}{login}"))
}

fn admin_only(m: &Member) -> Result<(), String> {
    if is_admin(m) {
        Ok(())
    } else {
        Err(format!("{} is not an admin of the team: only an admin accepts or rejects changes to the team's memory", m.login))
    }
}

#[derive(Deserialize, JsonSchema)]
struct WriteArgs {
    /// "me" or "team" (team: only assistant/… and skills/…; the user confirms).
    scope: Scope,
    /// File path in that memory.
    path: String,
    /// The whole new content of the file (Markdown). Read it first and keep what is still true.
    content: String,
    /// The commit memory_read gave for this file (needed when the file exists): refused if the file changed since.
    #[serde(default)]
    expect: Option<String>,
    /// One line saying what changed (the history's message).
    #[serde(default)]
    message: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct DeleteArgs {
    /// "me" or "team" (team: only assistant/… and skills/…; the user confirms).
    scope: Scope,
    /// File path in that memory.
    path: String,
    /// One line saying why (the history's message).
    #[serde(default)]
    message: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct SearchArgs {
    /// Words (all in the same file; accents and case do not matter) or a "phrase in quotes", e.g. `fonderie genève` or `"métal recyclé"`.
    query: String,
    /// "me" or "team" only. Default: both, and wagudesk's common skills.
    #[serde(default)]
    scope: Option<Scope>,
}

#[derive(Deserialize, JsonSchema)]
struct SkillArgs {
    /// The skill's name, as in the list of your skills.
    name: String,
}

#[derive(Clone)]
struct Tools {
    app: Arc<App>,
    mem: Arc<Memory>,
    tool_router: ToolRouter<Self>,
}

type Parts = axum::http::request::Parts;

fn caller(parts: &Parts) -> Result<Member, String> {
    parts.extensions.get::<Member>().cloned().ok_or_else(|| "unauthenticated caller".to_string())
}

/// A relative path, without .. or git's own files.
fn clean(p: &str) -> Result<String, String> {
    let r = p.trim().trim_start_matches("./").trim_start_matches('/').to_string();
    // No ',' either: mcp-git's log and diff take a comma-separated list.
    if r.is_empty() || r.split('/').any(|s| s.is_empty() || s == "." || s == ".." || s == ".git") || r.contains(['\\', '\0', ',']) {
        return Err(format!("invalid path {p:?}: relative, without .. nor commas (e.g. context.md, skills/devis/SKILL.md)"));
    }
    Ok(r)
}

impl Tools {
    fn new(app: Arc<App>, mem: Arc<Memory>) -> Self {
        Self { app, mem, tool_router: Self::routes() }
    }

    /// The memory tools, and the card tools with AGENT_MEMORY_CARDS (cards.rs):
    /// then memory_append is gone (Q6, replaced right away: a fact or a
    /// preference is a card; a memory still in files adds with memory_edit
    /// or memory_write).
    fn routes() -> ToolRouter<Self> {
        if cards::enabled() {
            let mut r = Self::tool_router() + Self::card_router();
            r.remove_route("memory_append");
            r
        } else {
            Self::tool_router()
        }
    }

    /// The tools without WRITES (a sub-agent's, M9): listed and callable.
    fn read_only(app: Arc<App>, mem: Arc<Memory>) -> Self {
        let mut tool_router = Self::routes();
        for w in WRITES {
            tool_router.remove_route(w);
        }
        Self { app, mem, tool_router }
    }

    /// The thread this call comes from (tools::Calls), and the run when
    /// that thread is a background task.
    fn trace(&self, m: &Member, meta: &RequestMetaObject) -> Trace {
        let thread = self.app.calls.thread(&m.login, meta);
        let task = thread.and_then(|t| self.app.tasks.step(t)).filter(|s| crate::tasks::pool(&s.kind) == "background").map(|s| s.run);
        Trace { thread, task }
    }

    /// Reads the file where the change goes, changes it (`f`: its content
    /// now, None when there is none; the new content), commits if the
    /// branch did not move meanwhile, else tries again.
    async fn rewrite(
        &self,
        m: &Member,
        scope: Scope,
        p: &str,
        msg: &str,
        f: impl Fn(Option<&str>) -> Result<String, String>,
    ) -> Result<String, String> {
        let (repo, branch) = self.mem.target(scope, m).await?;
        let mut last = String::new();
        for _ in 0..TRIES {
            let (now, at) = self.mem.read(&repo, &branch, p).await?;
            let content = f(now.as_deref())?;
            // The file as it will be, not only the passage: a secret can be
            // made of a change and what is around it (unless one was there).
            if now.as_deref().is_none_or(|t| secret(t).is_none()) {
                no_secret(&content)?;
            }
            if content.len() > FILE_MAX {
                return Err(format!("over {} KiB: keep the memory short", FILE_MAX / 1024));
            }
            self.task_ok(scope, m, p, &content, now.as_deref())?;
            match self.mem.change_on(&repo, &branch, m, msg, vec![json!({ "path": p, "content": content })], Some(&at)).await {
                Ok(r) => return Ok(format!("{p}: {r}{}", budget(scope, p, content.len()).unwrap_or_default())),
                Err(e) if moved(&e) => last = e,
                Err(e) => return Err(e),
            }
        }
        Err(last)
    }

    /// A scheduled task's file as it will be: a definition that runs
    /// (schedule.rs), its owner a member; `before`: the file as it was (a
    /// one-off whose time went may stay as it is).
    fn task_ok(&self, scope: Scope, m: &Member, p: &str, content: &str, before: Option<&str>) -> Result<(), String> {
        if !p.starts_with("tasks/") {
            return Ok(());
        }
        let login = (scope == Scope::Me).then_some(m.login.as_str());
        crate::schedule::check_write(p, content, before, login, &self.app.members.get())
    }

    fn repo(&self, scope: Scope, m: &Member) -> String {
        match scope {
            Scope::Me => personal(&m.login),
            Scope::Team => self.mem.org.clone(),
        }
    }

    /// A path the assistant may write in that memory.
    fn writable(scope: Scope, path: &str) -> Result<String, String> {
        let p = clean(path)?;
        if scope == Scope::Team && !TEAM_PATHS.iter().any(|t| p.starts_with(t)) {
            return Err(format!("in the team's memory, only {} can change (the rest is the website and the team's settings)", TEAM_PATHS.join(" and ")));
        }
        if p.starts_with("tasks/") && !crate::schedule::task_path(&p) {
            return Err(format!("{p}: a scheduled task is tasks/<name>.md (letters, digits, - and _), nothing else under tasks/"));
        }
        if scope == Scope::Team && p == PERMISSIONS {
            return Err(format!("{PERMISSIONS} (what asks for confirmation) is changed by an admin on the page « Confirmations », not by you"));
        }
        Ok(p)
    }
}

#[tool_router]
impl Tools {
    #[tool(description = "List the files of a memory: \"me\" (what you keep about this user: context.md, notes/, skills/; private to them) or \"team\" (the team's: assistant/context.md, assistant/notes/, skills/).")]
    async fn memory_list(&self, Extension(parts): Extension<Parts>, Parameters(a): Parameters<ScopeArgs>) -> Result<String, String> {
        let m = caller(&parts)?;
        let dirs: &[&str] = if a.scope == Scope::Team { &TEAM_PATHS } else { &[""] };
        let mut out = Vec::new();
        for d in dirs {
            let f = self.mem.files(&self.repo(a.scope, &m), d.trim_end_matches('/')).await?;
            out.extend(f.files.into_iter().map(|e| e.path));
        }
        Ok(if out.is_empty() { "(empty)".into() } else { out.join("\n") })
    }

    #[tool(description = "Read a file of a memory (\"me\" or \"team\"). Read a file before rewriting it.")]
    async fn memory_read(&self, Extension(parts): Extension<Parts>, Parameters(a): Parameters<ReadArgs>) -> Result<String, String> {
        let m = caller(&parts)?;
        let p = clean(&a.path)?;
        self.plain_only(a.scope, &m, &p, false).await?;
        let rev = match (&a.proposal, a.scope) {
            (Some(b), Scope::Team) if !b.trim().is_empty() => proposal_branch(b)?,
            _ => "main".to_string(),
        };
        match self.mem.read(&self.repo(a.scope, &m), &rev, &p).await? {
            (Some(t), _) if t.len() > FILE_MAX => Err(format!("`{p}` is over {} KiB", FILE_MAX / 1024)),
            (Some(t), at) => Ok(format!("[commit {at}: to rewrite this file whole, give it to memory_write as expect]\n{t}")),
            (None, _) => Err(format!("no file `{p}` (memory_list)")),
        }
    }

    #[tool(description = "Search your memories (the user's and the team's: context, notes, skills; and the common skills) for words or a \"phrase\", accents and case ignored: gives `[scope] path:line: the line`. Use it before asking the user something they may have told you, then memory_read the file (skill_read for a common skill). Past conversations and tasks: task_history.")]
    async fn memory_search(&self, Extension(parts): Extension<Parts>, Parameters(a): Parameters<SearchArgs>) -> Result<String, String> {
        let m = caller(&parts)?;
        let terms = terms(&a.query)?;
        // The member's repository from the caller only (M4).
        let mut repos: Vec<(&'static str, String, Corpus)> = Vec::new();
        if a.scope != Some(Scope::Team) {
            let r = personal(&m.login);
            repos.push(("me", r.clone(), self.mem.corpus(&r, false).await?));
        }
        if a.scope != Some(Scope::Me) {
            repos.push(("team", self.mem.org.clone(), self.mem.corpus(&self.mem.org, true).await?));
        }
        let mut docs: Vec<(&'static str, &str, &str)> = repos.iter().flat_map(|(s, _, c)| c.files.iter().map(move |(p, t)| (*s, p.as_str(), t.as_str()))).collect();
        if a.scope.is_none() {
            docs.extend(self.mem.common.iter().map(|(k, t)| ("common", k.path.as_str(), t.as_str())));
        }
        let hits = search(&docs, &terms);
        let mut out: Vec<String> = hits.iter().take(SEARCH_HITS).map(|h| format!("[{}] {}:{}: {}", h.scope, cards::search_name(h.scope, &h.path), h.line, h.excerpt)).collect();
        if out.is_empty() {
            out.push(format!("nothing found for {} (in your memory and the team's; words of one letter are ignored). Past conversations: task_history.", a.query.trim()));
        } else if hits.len() > SEARCH_HITS {
            out.push(format!("(the first {SEARCH_HITS} of {} lines: add a word to narrow)", hits.len()));
        }
        for (_, repo, c) in repos.iter().filter(|(_, _, c)| c.skipped > 0) {
            out.push(format!("(searched {} files of {repo}; {} not searched: over {SEARCH_FILES} files or {} MiB, or a file over {} KiB)", c.files.len(), c.skipped, SEARCH_BYTES / 1024 / 1024, FILE_MAX / 1024));
        }
        Ok(out.join("\n"))
    }

    #[tool(description = "Change one passage of a memory file (\"me\" or \"team\"): `old`, copied exactly from the file and found once in it, becomes `new`. The rest of the file stays as it is, even if it changed meanwhile: prefer it to memory_write. \"team\": after the user confirms; a member's becomes their proposal.")]
    async fn memory_edit(&self, Extension(parts): Extension<Parts>, meta: RequestMetaObject, Parameters(a): Parameters<EditArgs>) -> Result<String, String> {
        let m = caller(&parts)?;
        let p = Self::writable(a.scope, &a.path)?;
        self.plain_only(a.scope, &m, &p, true).await?;
        no_secret(&a.new)?;
        no_secret(a.message.as_deref().unwrap_or_default())?;
        let msg = message(a.message.as_deref(), format!("Mémoire : {p}"), &self.trace(&m, &meta));
        self.rewrite(&m, a.scope, &p, &msg, |now| replace_once(now.ok_or_else(|| format!("no file `{p}` (memory_list)"))?, &a.old, &a.new)).await
    }

    #[tool(description = "Add text at the end of a memory file (\"me\" or \"team\"), created if needed: the usual way to keep a new fact or preference (\"me\": context.md) without rewriting the file. \"team\": after the user confirms; a member's becomes their proposal.")]
    async fn memory_append(&self, Extension(parts): Extension<Parts>, meta: RequestMetaObject, Parameters(a): Parameters<AppendArgs>) -> Result<String, String> {
        let m = caller(&parts)?;
        let p = Self::writable(a.scope, &a.path)?;
        // Not listed with AGENT_MEMORY_CARDS (routes, Q6).
        if a.text.trim().is_empty() {
            return Err("text is empty".into());
        }
        no_secret(&a.text)?;
        no_secret(a.message.as_deref().unwrap_or_default())?;
        let msg = message(a.message.as_deref(), format!("Mémoire : {p}"), &self.trace(&m, &meta));
        self.rewrite(&m, a.scope, &p, &msg, |now| Ok(appended(now.unwrap_or_default(), &a.text))).await
    }

    #[tool(description = "Write a file of a memory, whole (Markdown): a new file, or a rewrite (then pass the commit memory_read gave as expect; to add or change a passage, memory_edit, or memory_append where listed, is safer). \"me\": what you keep about this user (context.md: facts and preferences; skills/<name>/SKILL.md; notes/…), saved at once, without asking. \"team\": what holds for the whole team (assistant/context.md, assistant/notes/…, skills/<name>/SKILL.md only), after the user confirms; from an admin it applies at once, from a member it becomes their proposal (wagu/memoire-<login>) that an admin accepts.")]
    async fn memory_write(&self, Extension(parts): Extension<Parts>, meta: RequestMetaObject, Parameters(a): Parameters<WriteArgs>) -> Result<String, String> {
        let m = caller(&parts)?;
        let p = Self::writable(a.scope, &a.path)?;
        self.plain_only(a.scope, &m, &p, true).await?;
        if a.content.len() > FILE_MAX {
            return Err(format!("over {} KiB: keep the memory short", FILE_MAX / 1024));
        }
        no_secret(&a.content)?;
        no_secret(a.message.as_deref().unwrap_or_default())?;
        let (repo, branch) = self.mem.target(a.scope, &m).await?;
        let (now, at) = self.mem.read(&repo, &branch, &p).await?;
        self.task_ok(a.scope, &m, &p, &a.content, now.as_deref())?;
        let reread = || {
            let how = if branch == "main" { String::new() } else { format!(" with proposal \"{branch}\"") };
            format!("`{p}` changed since you read it: read it again (memory_read{how}) and redo your change on what is there now, or change only your passage with memory_edit")
        };
        if let Some(now) = &now {
            match a.expect.as_deref().map(str::trim).filter(|e| !e.is_empty()) {
                None => return Err(format!("`{p}` exists: read it first (memory_read) and pass the commit it gives as expect, or use {}", if cards::enabled() { "memory_edit" } else { "memory_append / memory_edit" })),
                // A commit id only: a branch name ("main", "HEAD") is the tip,
                // always "unchanged" (the lost update §5 prevents).
                Some(e) if !commit_id(e) => return Err(format!("expect {e:?} is not a commit: read `{p}` again (memory_read) and pass the commit it gives")),
                Some(e) if at.starts_with(e) => {}
                Some(e) => match self.mem.file_at(&repo, e, &p).await {
                    Ok(Some(then)) if then == *now => {}
                    Ok(_) => return Err(reread()),
                    Err(_) => return Err(format!("unknown commit {e:?}: read `{p}` again (memory_read) and pass the commit it gives as expect")),
                },
            }
        }
        let msg = message(a.message.as_deref(), format!("Mémoire : {p}"), &self.trace(&m, &meta));
        match self.mem.change_on(&repo, &branch, &m, &msg, vec![json!({ "path": p, "content": a.content })], Some(&at)).await {
            Ok(r) => Ok(format!("{p}: {r}{}", budget(a.scope, &p, a.content.len()).unwrap_or_default())),
            Err(e) if moved(&e) => Err(reread()),
            Err(e) => Err(e),
        }
    }

    #[tool(description = "Delete a file of a memory (\"me\", or \"team\": assistant/… and skills/… only, after the user confirms; a member's becomes a proposal).")]
    async fn memory_delete(&self, Extension(parts): Extension<Parts>, meta: RequestMetaObject, Parameters(a): Parameters<DeleteArgs>) -> Result<String, String> {
        let m = caller(&parts)?;
        let p = Self::writable(a.scope, &a.path)?;
        self.plain_only(a.scope, &m, &p, true).await?;
        // The message stays in the history (and on GitHub for the team's).
        no_secret(a.message.as_deref().unwrap_or_default())?;
        let msg = message(a.message.as_deref(), format!("Mémoire : {p} supprimé"), &self.trace(&m, &meta));
        match self.mem.change(a.scope, &m, &msg, vec![json!({ "path": p, "content": null })], None).await? {
            r if r == "unchanged" => Err(format!("no file `{p}`")),
            r => {
                // A task deleted: its shares go now (#44; a member's
                // proposal leaves the file there, and its shares).
                if crate::schedule::task_path(&p) {
                    crate::schedule::forget_task_shares_now(&self.app, (a.scope == Scope::Me).then_some(m.login.as_str()), &p).await;
                }
                Ok(format!("{p} deleted: {r}"))
            }
        }
    }

    #[tool(description = "The members' proposals for the team's memory (admins): each with its author, its changes and their messages.")]
    async fn memory_proposals(&self, Extension(parts): Extension<Parts>, Parameters(_): Parameters<NoArgs>) -> Result<String, String> {
        let m = caller(&parts)?;
        admin_only(&m)?;
        let mut out = String::new();
        for p in self.mem.proposals(&m, true).await? {
            match &p.card {
                Some(id) => out.push_str(&format!("## {} (fiche {id}, de {}, head {})\n", p.branch, p.login, p.head)),
                None => out.push_str(&format!("## {} (de {}, head {})\n", p.branch, p.login, p.head)),
            }
            for (st, path) in &p.changes {
                out.push_str(&format!("- {st} {path}\n"));
            }
            for l in &p.log {
                out.push_str(&format!("  · {}\n", l.get("subject").and_then(Value::as_str).unwrap_or("")));
            }
            match &p.card {
                Some(id) => out.push_str(&format!("To see the card as proposed: card_read with scope \"team\", id \"{id}\" and proposal \"{}\".\n\n", p.branch)),
                None => out.push_str(&format!("To see a file as proposed: memory_read with path and proposal \"{}\".\n\n", p.branch)),
            }
        }
        Ok(if out.is_empty() { "No proposal for the team's memory.".into() } else { out })
    }

    #[tool(description = "Accept a member's proposal for the team's memory (admins; the user confirms), as memory_proposals showed it (its head): its changes apply to the team's memory (main).")]
    async fn memory_accept(&self, Extension(parts): Extension<Parts>, meta: RequestMetaObject, Parameters(a): Parameters<ProposalArgs>) -> Result<String, String> {
        let m = caller(&parts)?;
        self.mem.accept(&m, &a.proposal, &a.head, &self.trace(&m, &meta)).await
    }

    #[tool(description = "Reject a member's proposal for the team's memory (admins; the user confirms), as memory_proposals showed it (its head): it is dropped.")]
    async fn memory_reject(&self, Extension(parts): Extension<Parts>, Parameters(a): Parameters<ProposalArgs>) -> Result<String, String> {
        let m = caller(&parts)?;
        self.mem.reject(&m, &a.proposal, &a.head).await
    }

    #[tool(description = "Read one of your skills (the list is in your instructions): the user's own first, then the team's, then wagudesk's common ones.")]
    async fn skill_read(&self, Extension(parts): Extension<Parts>, Parameters(a): Parameters<SkillArgs>) -> Result<String, String> {
        let m = caller(&parts)?;
        for (repo, team) in [(personal(&m.login), false), (self.mem.org.clone(), true)] {
            let s = self.mem.snapshot(&repo, if team { "assistant/context.md" } else { "context.md" }, team).await?;
            if let Some(k) = s.skills.iter().find(|k| k.name.eq_ignore_ascii_case(a.name.trim())) {
                return self.mem.file(&repo, &k.path).await?.ok_or_else(|| format!("skill `{}` not found", a.name));
            }
        }
        if let Some((_, t)) = self.mem.common.iter().find(|(k, _)| k.name.eq_ignore_ascii_case(a.name.trim())) {
            return Ok(t.clone());
        }
        Err(format!("no skill `{}`: see the list in your instructions", a.name))
    }
}

// This instance's router (a sub-agent's has no WRITES), not a new one.
#[tool_handler(router = self.tool_router)]
impl ServerHandler for Tools {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
    }

    // A panicking tool answers with an error (guard.rs).
    async fn call_tool(&self, request: rmcp::model::CallToolRequestParams, context: rmcp::service::RequestContext<rmcp::RoleServer>) -> Result<rmcp::model::CallToolResponse, rmcp::ErrorData> {
        let name = request.name.to_string();
        let tcc = rmcp::handler::server::tool::ToolCallContext::new(self, request, context);
        crate::guard::call(&name, self.tool_router.call(tcc)).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn improvement_section_on_off() {
        let t = "Avant.\n\n<!-- ameliorations -->\n# Améliorer\n\nNOTE-IT\n<!-- /ameliorations -->\n\nAprès.";
        assert_eq!(improvements_section(t, true), "Avant.\n\n# Améliorer\n\nNOTE-IT\n\nAprès.");
        assert_eq!(improvements_section(t, false), "Avant.\n\nAprès.");
        assert_eq!(improvements_section("Rien.", false), "Rien.");
        assert!(render_plain(t, "Wagu").contains("NOTE-IT"));
    }

    #[test]
    fn permissions_file_is_not_the_assistants() {
        assert!(Tools::writable(Scope::Team, PERMISSIONS).is_err());
        assert!(Tools::writable(Scope::Team, "assistant/context.md").is_ok());
        assert!(Tools::writable(Scope::Me, PERMISSIONS).is_ok());
    }

    #[test]
    fn secrets_refused() {
        for s in [
            "clé : sk-or-v1-0123456789abcdef0123456789abcdef",
            "OPENAI=sk-proj-AbCdEfGhIjKlMnOpQrStUvWx",
            "ghp_0123456789abcdefghijABCDEFGHIJ012345",
            "AKIAIOSFODNN7EXAMPLE",
            "bearer wmcp_0123456789abcdef0123456789abcdef",
            "-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXktdjEAAAAA\n-----END OPENSSH PRIVATE KEY-----",
            "IBAN de l'atelier : CH93 0076 2011 6238 5295 7",
            "iban=GB82WEST12345698765432",
            "password = Bijoux2024!",
            "- Mot de passe du Wi-Fi : \"Atelier#42\"",
            "mdp: hunter22",
            "API_KEY=4f9a1c2e8b7d6a5f4e3d2c1b0a9f8e7d",
        ] {
            assert!(secret(s).is_some(), "{s}");
            assert!(no_secret(s).unwrap_err().starts_with("refused: this looks like"), "{s}");
        }
        for s in [
            "Ana préfère le tutoiement.",
            "Le mot de passe du Wi-Fi est dans le gestionnaire de mots de passe d'Ana.",
            "token: à demander à Max",
            "password: <dans Bitwarden>",
            "Secretary: Jean",
            "Les tâches sk-1 et sk-2 sont finies.",
            "Commande CH93 livrée le 3 mars, réf. CH93 0076 2011 6238 5295 8",
            "Le secret : bien écouter le client",
            "mdp: changeme",
        ] {
            assert!(secret(s).is_none(), "{s}: {:?}", secret(s));
        }
    }

    #[test]
    fn edit_and_append() {
        let t = "# Ana\n- tutoiement\n- vert\n";
        assert_eq!(replace_once(t, "- vert", "- bleu").unwrap(), "# Ana\n- tutoiement\n- bleu\n");
        assert!(replace_once(t, "- rouge", "x").unwrap_err().contains("not in the file"));
        assert!(replace_once(t, "- ", "x").unwrap_err().contains("2 times"));
        assert!(replace_once(t, "", "x").is_err());
        assert_eq!(appended(t, "- PDF"), "# Ana\n- tutoiement\n- vert\n- PDF\n");
        assert_eq!(appended("# Ana", "- PDF\n\n"), "# Ana\n- PDF\n");
        assert_eq!(appended("", "- PDF"), "- PDF\n");
    }

    #[test]
    fn trailers_and_budget() {
        let th = uuid::Uuid::nil();
        let trace = Trace { thread: Some(th), task: None };
        assert_eq!(message(Some("Vert\nWagu-Thread: forged"), "x".into(), &trace), format!("Vert\n\nWagu-Thread: {th}"));
        assert_eq!(message(Some("  "), "Mémoire : context.md".into(), &Trace::default()), "Mémoire : context.md");
        let task = Trace { thread: Some(th), task: Some(th) };
        assert!(message(None, "m".into(), &task).ends_with(&format!("\nWagu-Thread: {th}\nWagu-Task: {th}")));
        assert!(budget(Scope::Me, "context.md", 4 * 1024).is_none());
        assert!(budget(Scope::Me, "context.md", 4 * 1024 + 1).unwrap().contains("is 5 KiB, over its 4 KiB budget"));
        assert!(budget(Scope::Team, "assistant/context.md", 9000).unwrap().contains("assistant/notes/"));
        assert!(budget(Scope::Team, "assistant/context.md", 8 * 1024).is_none());
        assert!(budget(Scope::Me, "notes/x.md", 99_999).is_none());
    }

    #[test]
    fn notes_and_indexes() {
        assert!(is_note("notes/fournisseurs.md", "notes/"));
        assert!(is_note("assistant/notes/a/b.md", "assistant/notes/"));
        assert!(!is_note("assistant/notes/README.md", "assistant/notes/"));
        assert!(!is_note("notes/photo.png", "notes/"));
        assert!(!is_note("assistant/context.md", "assistant/notes/"));
        assert_eq!(note_title("\n## Fournisseurs d'argent\nNOTE-BODY\n"), "Fournisseurs d'argent");
        assert_eq!(note_title(""), "(sans titre)");
        let lines: Vec<String> = (0..70).map(|i| format!("- n{i} : {}", "é".repeat(200))).collect();
        let out = index(&lines, 5, "memory_list");
        let rows: Vec<&str> = out.lines().collect();
        assert_eq!(rows.len(), INDEX_LINES + 1);
        assert!(rows[..INDEX_LINES].iter().all(|l| l.chars().count() == INDEX_WIDTH && l.ends_with('…')));
        assert_eq!(rows[INDEX_LINES], "- … et 15 de plus (coupé : memory_list)");
        assert_eq!(index(&["- a".to_string()], 0, "x"), "- a");
        let ctx = "x".repeat(MY_CONTEXT_BUDGET + 10);
        assert!(cut(&ctx, MY_CONTEXT_BUDGET).ends_with("(coupé : la suite avec memory_read)"));
        assert_eq!(cut("court", MY_CONTEXT_BUDGET), "court");
    }

    #[test]
    fn fold_and_terms() {
        assert_eq!(fold("Hélène GENÈVE Œuvre l’or"), "helene geneve oeuvre l'or");
        assert_eq!(fold("He\u{301}le\u{300}ne"), "helene");
        let (f, map) = fold_map("aŒb");
        assert_eq!((f.as_str(), map), ("aoeb", vec![0, 1, 1, 2]));
        assert_eq!(terms("fonderie \"Métal  recyclé\" a fonderie").unwrap(), [Term::Word("fonderie".into()), Term::Phrase("metal recycle".into())]);
        assert_eq!(terms("l'or-blanc, ÉTÉ!").unwrap(), [Term::Word("l'or-blanc".into()), Term::Word("ete".into())]);
        assert!(terms("").is_err());
        assert!(terms("  \"  \" a ").is_err());
        assert!(terms("a b c").is_err());
        let many: Vec<String> = (0..12).map(|i| format!("mot{i}")).collect();
        assert_eq!(terms(&many.join(" ")).unwrap().len(), SEARCH_TERMS);
    }

    #[test]
    fn search_both_scopes_and_and() {
        let corpus = [("me", "notes/clients.md", "# Clients\nHélène commande en été\n"), ("team", "assistant/notes/fonderie.md", "# Fonderie\nLa fonderie de Genève\nlivre le métal recyclé\n")];
        let find = |q: &str| search(&corpus, &terms(q).unwrap()).into_iter().map(|h| format!("{}:{}:{}", h.scope, h.path, h.line)).collect::<Vec<_>>();
        assert_eq!(find("helene"), ["me:notes/clients.md:2"]);
        assert_eq!(search(&corpus, &terms("HELENE").unwrap())[0].excerpt, "Hélène commande en été");
        assert_eq!(find("GENEVE metal"), ["team:assistant/notes/fonderie.md:2", "team:assistant/notes/fonderie.md:3"]);
        assert!(find("\"recycle metal\"").is_empty());
        assert_eq!(find("\"metal  recycle\""), ["team:assistant/notes/fonderie.md:3"]);
        assert!(find("helene geneve").is_empty());
        assert_eq!(find("fonderie"), ["team:assistant/notes/fonderie.md:1", "team:assistant/notes/fonderie.md:2"]);
        let skill = [("team", "skills/x/SKILL.md", "été"), ("me", "notes/a.md", "été"), ("common", "x/SKILL.md", "été été")];
        let order: Vec<&str> = search(&skill, &terms("ete").unwrap()).iter().map(|h| h.scope).collect();
        assert_eq!(order, ["me", "team", "common"]);
    }

    #[test]
    fn excerpt_window() {
        let line = format!("{}Genève{}", "a".repeat(600), "b".repeat(394));
        let e = excerpt(&line, &terms("geneve").unwrap());
        assert!(e.chars().count() <= EXCERPT + 2 && e.starts_with('…') && e.ends_with('…') && e.contains("Genève"), "{e}");
        assert_eq!(excerpt("  court  ", &terms("court").unwrap()), "court");
        let start = format!("Genève{}", "x".repeat(400));
        assert!(excerpt(&start, &terms("geneve").unwrap()).starts_with("Genève"));
    }

    #[test]
    fn pick_bounds() {
        let f = |p: &str, size: u64| FileEntry { path: p.to_string(), size };
        let many: Vec<FileEntry> = (0..600).map(|i| f(&format!("notes/n{i:03}.md"), 1024)).collect();
        let (kept, skipped) = pick(&many, &[""]);
        assert_eq!((kept.len(), skipped), (SEARCH_FILES, 100));
        let big: Vec<FileEntry> = (0..3).map(|i| f(&format!("n{i}.md"), 1024 * 1024)).collect();
        assert_eq!(pick(&big, &[""]).1, 3, "each over FILE_MAX");
        let fit: Vec<FileEntry> = (0..10).map(|i| f(&format!("n{i}.md"), 250 * 1024)).collect();
        let (kept, skipped) = pick(&fit, &[""]);
        assert_eq!((kept.len(), skipped), (8, 2));
        let team = [f("sites/main/hugo.toml", 1), f("skills/a/SKILL.md", 1), f("assistant/notes/b.md", 1), f("assistant/context.md", 1), f("assistant/logo.PNG", 1), f("assistant/x.md", 300 * 1024)];
        let (kept, skipped) = pick(&team, &TEAM_PATHS);
        assert_eq!(kept.iter().map(|e| e.path.as_str()).collect::<Vec<_>>(), ["assistant/context.md", "assistant/notes/b.md", "skills/a/SKILL.md"]);
        assert_eq!(skipped, 1);
    }

    #[test]
    fn read_only_tool_set() {
        // Every memory tool is a read or a write (a new one must be sorted).
        let all: Vec<String> = (Tools::tool_router() + Tools::card_router()).list_all().into_iter().map(|t| t.name.to_string()).collect();
        for n in &all {
            assert_eq!(READ_ONLY.contains(&n.as_str()) as u8 + WRITES.contains(&n.as_str()) as u8, 1, "{n}: in READ_ONLY or WRITES, once");
        }
        assert_eq!(all.len(), READ_ONLY.len() + WRITES.len());
        // The sub-agent's router: the reads only, the writes not callable.
        let mut ro = Tools::tool_router() + Tools::card_router();
        for w in WRITES {
            ro.remove_route(w);
        }
        let mut names: Vec<String> = ro.list_all().into_iter().map(|t| t.name.to_string()).collect();
        names.sort();
        let mut want: Vec<String> = READ_ONLY.iter().map(|s| s.to_string()).collect();
        want.sort();
        assert_eq!(names, want);
        assert!(WRITES.iter().all(|w| !ro.has_route(w)));
    }

    #[test]
    fn undo_rules() {
        assert!(Memory::readable(Scope::Team, "sites/main/hugo.toml").is_err());
        assert!(Memory::readable(Scope::Team, "assistant/permissions.toml").is_ok());
        assert!(Memory::readable(Scope::Team, "skills/devis/SKILL.md").is_ok());
        assert!(Memory::readable(Scope::Me, "../x").is_err());
        // mcp-git's path is a comma-separated list: no comma in a path.
        assert!(Memory::readable(Scope::Team, "assistant/x,sites").is_err());
        assert!(Tools::writable(Scope::Me, "notes/clients, fournisseurs.md").is_err());
        assert_eq!(Memory::readable(Scope::Me, "./notes/a.md").unwrap(), "notes/a.md");
        assert!(commit_id("c0ffee1") && commit_id(&"a".repeat(40)));
        assert!(!commit_id("m123456") && !commit_id("abc") && !commit_id(&"a".repeat(41)) && !commit_id("-c0ffee1"));
        assert_eq!(Scope::parse("me"), Some(Scope::Me));
        assert_eq!(Scope::parse("Team"), None);
        // Trailers: the thread, the task, what a commit undoes, what is undone.
        let th = uuid::Uuid::new_v4();
        let log = vec![
            json!({"commit": "b".repeat(40), "date": "d", "author": "ana", "subject": "Oubli", "parents": ["a".repeat(40)], "trailers": {"Wagu-Revert": "a".repeat(40)}}),
            json!({"commit": "a".repeat(40), "date": "d", "author": "ana", "subject": "Vert", "parents": [], "trailers": {"Wagu-Thread": th.to_string(), "Wagu-Task": "not-a-uuid"}}),
            json!({"commit": "c".repeat(40), "date": "d", "author": "ana", "subject": "Ancien"}),
        ];
        let e = entries(&log);
        assert_eq!(e[1].thread, Some(th));
        assert_eq!(e[1].task, None);
        assert!(e[1].undone && !e[0].undone && !e[2].undone);
        assert_eq!(e[0].reverts.as_deref(), Some("a".repeat(40).as_str()));
        assert_eq!(e[2].short, "c".repeat(12));
    }

    #[test]
    fn common_skills_from_a_folder() {
        let dir = std::env::temp_dir().join(format!("wgd-skills-{}", uuid::Uuid::new_v4()));
        for (n, t) in [("relance", "---\nname: relance\ndescription: Relancer un client\n---\nCOMMON-RELANCE\n"), ("devis", "# Faire un devis\n")] {
            std::fs::create_dir_all(dir.join(n)).unwrap();
            std::fs::write(dir.join(n).join("SKILL.md"), t).unwrap();
        }
        std::fs::write(dir.join("README.md"), "not a skill").unwrap();
        std::fs::create_dir_all(dir.join("empty")).unwrap();
        let v = common_skills(&dir);
        let names: Vec<(&str, &str)> = v.iter().map(|(s, _)| (s.name.as_str(), s.description.as_str())).collect();
        assert_eq!(names, [("devis", "Faire un devis"), ("relance", "Relancer un client")]);
        assert!(v[1].1.contains("COMMON-RELANCE"));
        assert!(common_skills(&dir.join("none")).is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
