//! Memory as cards (docs/MEMORY.md §12, lot 1: the format and reading).
//! A child of memory.rs (`memory::cards`): it uses its client and helpers.
//!
//! A card is one thing remembered, of one kind, with a title: one file,
//! `assistant/fiches/<id>.md` in the team's workspace, `fiches/<id>.md` in
//! a member's own repository. A header between two `---` lines, then the
//! body (Markdown):
//!
//! ```text
//! ---
//! kind: fait               (fait, preference or note)
//! title: Horaires de la boutique
//! tags: boutique, clients  (optional, comma separated)
//! pin: true                (optional: a note always in the prompt)
//! source: conversation     (set by the server: conversation, tache, page, …)
//! thread: 0b7c1e52-…       (set by the server)
//! created: 2026-12-12      (set by the server)
//! updated: 2026-12-14
//! ---
//! Du mardi au samedi, 9 h – 18 h 30.
//! ```
//!
//! No author in the header (git knows it, Q5). Reading is tolerant: a file
//! without a header is a note (title: its first line), a key we do not know
//! is kept as it is (`extra`, written back in place), and a header we
//! cannot read (an unknown kind, no title, a line that is not `key: value`)
//! makes the card « à réparer » (`broken`): shown with its raw text and in
//! the prompt as a note titled by its id, never dropped. The id is the
//! file's name, never rewritten (changing the title keeps the path).
//! Skills (`skills/<name>/SKILL.md`) and scheduled tasks (`tasks/<name>.md`)
//! are listed as cards of kind `skill` and `tache` (ids `skill/<name>`,
//! `tache/<name>`), where they are.
//!
//! Behind AGENT_MEMORY_CARDS (a team's opt-in, customer.toml `memory =
//! "cards"` later): without it nothing changes. With it, a memory whose
//! cards folder holds a `.md` file is « in cards »: the prompt shows its
//! facts and preferences in full within the context budget (stable order:
//! pinned, preferences, facts, then by id), the rest by title, and its notes
//! in the notes' index (`render`). Writing cards (tools, page) is lot 2;
//! `validate`, `slug` and `to_text` are ready for it.

// The writing half (validate, slug, to_text, advice) has its callers in
// lot 2; tested here.
#![allow(dead_code)]

use super::*;
use std::sync::OnceLock;

/// Cards read per repository (beyond: said in the index).
pub(crate) const CARDS_MAX: usize = 300;
/// A title: one line, at most this many characters.
pub(crate) const TITLE_MAX: usize = 100;
/// A fact's or a preference's body: advised, and at most (bytes).
pub(crate) const SHORT_ADVISED: usize = 600;
pub(crate) const SHORT_MAX: usize = 2 * 1024;
/// A note's body, at most (bytes).
pub(crate) const NOTE_MAX: usize = 64 * 1024;
/// An id (a file name without `.md`), at most this many characters.
pub(crate) const ID_MAX: usize = 48;
const TAGS_MAX: usize = 12;
const TAG_MAX: usize = 40;
/// Ids a card never takes: a card's proposal branch is
/// `wagu/fiche-<login>/<id>`, a skill's `wagu/fiche-<login>/skill/<name>`
/// (git cannot have both `…/skill` and `…/skill/x`); README.md is the
/// folder's how-to.
const RESERVED: [&str; 3] = ["skill", "tache", "readme"];
/// Where a card may come from (`source:`, set by the server).
const SOURCES: [&str; 6] = ["conversation", "tache", "page", "migration", "github", "espace-de-code"];
/// The header's keys this module knows, in the order they are written.
const KNOWN: [&str; 8] = ["kind", "title", "tags", "pin", "source", "thread", "created", "updated"];

/// AGENT_MEMORY_CARDS: 1, on, true, yes or cards (read once).
pub fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("AGENT_MEMORY_CARDS").is_ok_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "on" | "true" | "yes" | "cards")))
}

/// The cards' folder of a memory.
pub(crate) fn dir(team: bool) -> &'static str {
    if team { "assistant/fiches/" } else { "fiches/" }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Kind {
    Fait,
    Preference,
    Note,
    Skill,
    Tache,
}

impl Kind {
    /// A card's `kind:` (case and accents ignored: « Préférence »). Skills
    /// and tasks are not cards of the cards' folder.
    pub(crate) fn parse(s: &str) -> Option<Kind> {
        match fold(s.trim()).as_str() {
            "fait" => Some(Kind::Fait),
            "preference" => Some(Kind::Preference),
            "note" => Some(Kind::Note),
            _ => None,
        }
    }

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Kind::Fait => "fait",
            Kind::Preference => "preference",
            Kind::Note => "note",
            Kind::Skill => "skill",
            Kind::Tache => "tache",
        }
    }

    /// As the prompt says it.
    fn label(self) -> &'static str {
        match self {
            Kind::Fait => "fait",
            Kind::Preference => "préférence",
            Kind::Note => "note",
            Kind::Skill => "skill",
            Kind::Tache => "tâche",
        }
    }
}

/// One card, as read.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub(crate) struct Card {
    pub id: String,
    pub path: String,
    pub kind: Kind,
    pub title: String,
    pub tags: Vec<String>,
    pub pin: bool,
    /// Kept for facts, preferences, pinned notes and broken cards (the
    /// prompt and the page need it); a note's is read on demand. A skill's:
    /// its description.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    pub source: Option<String>,
    pub thread: Option<String>,
    pub created: Option<String>,
    pub updated: Option<String>,
    /// Keys we do not know, in their order: written back as they were.
    #[serde(skip)]
    pub extra: Vec<(String, String)>,
    /// Why the card is « à réparer » (None: it reads well).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub broken: Option<String>,
}

impl Card {
    pub(crate) fn new(id: &str, path: &str, kind: Kind, title: &str, body: &str) -> Card {
        Card {
            id: id.into(),
            path: path.into(),
            kind,
            title: title.into(),
            tags: Vec::new(),
            pin: false,
            body: Some(body.into()),
            source: None,
            thread: None,
            created: None,
            updated: None,
            extra: Vec::new(),
            broken: None,
        }
    }

    /// In the prompt in full (within the budget): facts, preferences and
    /// pinned notes that read well.
    fn in_full(&self) -> bool {
        self.broken.is_none() && (matches!(self.kind, Kind::Fait | Kind::Preference) || (self.kind == Kind::Note && self.pin))
    }
}

/// A memory's cards at one commit (the snapshot's).
#[derive(Clone, Debug, Default)]
pub(crate) struct CardSet {
    /// By id.
    pub cards: Vec<Card>,
    /// Cards past CARDS_MAX (not read).
    pub more: usize,
}

// ------------------------------------------------------------------ format

/// The header and the body of a text that starts with a `---` line (a
/// byte-order mark and blank lines before it ignored): Ok(None) without
/// one, Err when it is never closed. Shared by cards and SKILL.md
/// (`skill_meta`); `schedule::parse` has its own, stricter reader.
pub(crate) fn frontmatter(text: &str) -> Result<Option<(&str, &str)>, &'static str> {
    let t = text.trim_start_matches('\u{feff}').trim_start_matches(['\n', '\r']);
    let (first, rest) = t.split_once('\n').unwrap_or((t, ""));
    if first.trim() != "---" {
        return Ok(None);
    }
    let mut off = 0;
    for line in rest.split_inclusive('\n') {
        if line.trim() == "---" {
            return Ok(Some((&rest[..off], &rest[off + line.len()..])));
        }
        off += line.len();
    }
    Err("the header has no closing `---`")
}

/// The `key: value` lines of a header, in order (blank lines and `#`
/// comments skipped); a line that is not one: Err(the line). A value in
/// quotes loses one pair of them.
pub(crate) fn fields(head: &str) -> Vec<Result<(String, String), String>> {
    head.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|line| {
            let (k, v) = line.split_once(':').ok_or_else(|| line.to_string())?;
            let k = k.trim();
            if k.is_empty() || k.contains(char::is_whitespace) {
                return Err(line.to_string());
            }
            let v = v.trim();
            let v = v.strip_prefix('"').and_then(|x| x.strip_suffix('"')).or_else(|| v.strip_prefix('\'').and_then(|x| x.strip_suffix('\''))).unwrap_or(v);
            Ok((k.to_string(), v.to_string()))
        })
        .collect()
}

/// A value as written in a header: in double quotes when reading it back
/// would change it (quotes around it, spaces at its ends).
fn quote(v: &str) -> String {
    let quoted = |q: char| v.len() >= 2 && v.starts_with(q) && v.ends_with(q);
    if v != v.trim() || quoted('"') || quoted('\'') { format!("\"{v}\"") } else { v.to_string() }
}

fn yes_no(v: &str) -> Option<bool> {
    match v.trim().to_ascii_lowercase().as_str() {
        "true" | "yes" | "oui" | "on" => Some(true),
        "false" | "no" | "non" | "off" | "" => Some(false),
        _ => None,
    }
}

/// A title from a body: its first line that is not empty, without `#`.
fn first_line(body: &str) -> Option<String> {
    body.lines().map(|l| l.trim().trim_start_matches('#').trim()).find(|l| !l.is_empty()).map(|l| l.chars().take(TITLE_MAX).collect())
}

/// The id of a card's file: its name without `.md` (None: not a card's
/// path in `dir`).
pub(crate) fn id_of(path: &str, dir: &str) -> Option<String> {
    let name = path.strip_prefix(dir)?.strip_suffix(".md")?;
    (!name.is_empty() && !name.contains('/') && !name.starts_with('.') && !name.eq_ignore_ascii_case("readme")).then(|| name.to_string())
}

/// A card from its file; never fails (tolerant reading, see the module).
pub(crate) fn parse(path: &str, id: &str, text: &str) -> Card {
    let mut c = Card::new(id, path, Kind::Note, id, text);
    let (head, body) = match frontmatter(text) {
        Ok(None) => {
            c.title = first_line(text).unwrap_or_else(|| id.to_string());
            return c;
        }
        Err(_) => {
            c.broken = Some("l'en-tête n'a pas de ligne `---` de fin".into());
            return c;
        }
        Ok(Some(x)) => x,
    };
    let mut problems = Vec::new();
    let (mut kind, mut title) = (None, None);
    for f in fields(head) {
        let (k, v) = match f {
            Ok(kv) => kv,
            Err(line) => {
                problems.push(format!("ligne illisible : {line}"));
                continue;
            }
        };
        let opt = |v: String| Some(v).filter(|v| !v.is_empty());
        match k.as_str() {
            "kind" => match Kind::parse(&v) {
                Some(x) => kind = Some(x),
                None => problems.push(format!("genre inconnu : {v} (fait, preference ou note)")),
            },
            "title" => title = opt(v),
            "tags" => c.tags = v.split(',').map(str::trim).filter(|t| !t.is_empty()).map(str::to_string).collect(),
            "pin" => match yes_no(&v) {
                Some(b) => c.pin = b,
                None => problems.push(format!("pin : true ou false, pas {v}")),
            },
            "source" => c.source = opt(v),
            "thread" => c.thread = opt(v),
            "created" => c.created = opt(v),
            "updated" => c.updated = opt(v),
            _ => c.extra.push((k, v)),
        }
    }
    match title {
        Some(t) => c.title = t,
        None => problems.push("titre vide".into()),
    }
    if !problems.is_empty() {
        // Shown with its raw text; in the prompt as a note titled by its id.
        c.title = id.to_string();
        c.broken = Some(problems.join(" ; "));
        return c;
    }
    // No kind: a note (a header written by hand).
    c.kind = kind.unwrap_or(Kind::Note);
    c.body = Some(body.to_string());
    c
}

/// A card's file (facts, preferences, notes): the known keys in their
/// order, then the unknown ones as they were, then the body.
pub(crate) fn to_text(c: &Card) -> String {
    let mut head = vec![("kind", c.kind.as_str().to_string()), ("title", c.title.clone())];
    if !c.tags.is_empty() {
        head.push(("tags", c.tags.join(", ")));
    }
    if c.pin {
        head.push(("pin", "true".into()));
    }
    for (k, v) in [("source", &c.source), ("thread", &c.thread), ("created", &c.created), ("updated", &c.updated)] {
        if let Some(v) = v {
            head.push((k, v.clone()));
        }
    }
    let mut out = String::from("---\n");
    for (k, v) in head.iter().map(|(k, v)| (*k, v.as_str())).chain(c.extra.iter().map(|(k, v)| (k.as_str(), v.as_str()))) {
        out.push_str(&format!("{k}: {}\n", quote(v)));
    }
    out.push_str("---\n");
    let body = c.body.as_deref().unwrap_or_default().trim_end();
    if !body.is_empty() {
        out.push_str(body);
        out.push('\n');
    }
    out
}

/// A card as it may be written (by a tool or the page, lot 2): Err says
/// what to change, for the model (English, like the tools' other refusals).
pub(crate) fn validate(c: &Card) -> Result<(), String> {
    if !matches!(c.kind, Kind::Fait | Kind::Preference | Kind::Note) {
        return Err(format!("kind {}: a card of the cards' folder is fait, preference or note", c.kind.as_str()));
    }
    let title = c.title.trim();
    if title.is_empty() {
        return Err("a card needs a title (one line)".into());
    }
    if title.contains(['\n', '\r']) || title.chars().count() > TITLE_MAX {
        return Err(format!("the title: one line of at most {TITLE_MAX} characters"));
    }
    if c.tags.len() > TAGS_MAX {
        return Err(format!("at most {TAGS_MAX} tags"));
    }
    if let Some(t) = c.tags.iter().find(|t| t.trim().is_empty() || t.contains([',', '\n', '\r']) || t.chars().count() > TAG_MAX) {
        return Err(format!("tag {t:?}: a word or two, no comma, at most {TAG_MAX} characters"));
    }
    let body = c.body.as_deref().unwrap_or_default();
    if body.trim().is_empty() {
        return Err("a card needs a body: what to remember".into());
    }
    let max = if c.kind == Kind::Note { NOTE_MAX } else { SHORT_MAX };
    if body.len() > max {
        return Err(if c.kind == Kind::Note {
            format!("a note is at most {} KiB: split it by subject", NOTE_MAX / 1024)
        } else {
            format!("a {} is at most {} KiB: make it a note and keep a summary here", c.kind.label(), SHORT_MAX / 1024)
        });
    }
    if let Some(s) = c.source.as_deref().filter(|s| !SOURCES.contains(s)) {
        return Err(format!("source {s:?}: one of {}", SOURCES.join(", ")));
    }
    if let Some(t) = c.thread.as_deref().filter(|t| uuid::Uuid::parse_str(t).is_err()) {
        return Err(format!("thread {t:?}: a conversation's id"));
    }
    for d in [&c.created, &c.updated].into_iter().flatten() {
        if chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").is_err() {
            return Err(format!("date {d:?}: YYYY-MM-DD"));
        }
    }
    for (k, v) in &c.extra {
        if KNOWN.contains(&k.as_str()) || k.is_empty() || !k.chars().all(|x| x.is_ascii_lowercase() || x.is_ascii_digit() || x == '_' || x == '-') || v.contains(['\n', '\r']) {
            return Err(format!("header key {k:?}: lowercase letters, digits, - and _, its value on one line"));
        }
    }
    Ok(())
}

/// What a write's result says about a card that is valid but too long for
/// its kind (M10: the agent tidies up in the same answer).
pub(crate) fn advice(c: &Card) -> Option<String> {
    let n = c.body.as_deref().unwrap_or_default().trim().chars().count();
    (matches!(c.kind, Kind::Fait | Kind::Preference) && n > SHORT_ADVISED)
        .then(|| format!("this {} is {n} characters (advised: {SHORT_ADVISED}): make the detail a note and keep a summary here", c.kind.label()))
}

/// A card's id as it may be written: [a-z0-9-], ID_MAX at most, no `-` at
/// its ends, not reserved.
pub(crate) fn valid_id(id: &str) -> bool {
    (1..=ID_MAX).contains(&id.len())
        && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && !id.starts_with('-')
        && !id.ends_with('-')
        && !RESERVED.contains(&id)
}

/// A new card's id from its title: folded (accents, case), [a-z0-9-],
/// ID_MAX at most; `-2`, `-3`… when `taken` says so or the name is reserved.
pub(crate) fn slug(title: &str, taken: impl Fn(&str) -> bool) -> String {
    let mut s = String::new();
    for c in fold(title).chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            s.push(c);
        } else if !s.ends_with('-') && !s.is_empty() {
            s.push('-');
        }
    }
    let trim = |s: &str, max: usize| s.chars().take(max).collect::<String>().trim_end_matches('-').to_string();
    let mut base = trim(&s, ID_MAX);
    if base.is_empty() {
        base = "fiche".into();
    }
    if !RESERVED.contains(&base.as_str()) && !taken(&base) {
        return base;
    }
    (2..)
        .map(|n| {
            let suffix = format!("-{n}");
            format!("{}{suffix}", trim(&base, ID_MAX - suffix.len()))
        })
        .find(|id| !taken(id))
        .unwrap_or(base)
}

// ----------------------------------------------------------------- prompt

/// One card in full, for the prompt: `- [id] (préférence) Titre : corps`
/// (the body's next lines indented).
fn full_line(c: &Card) -> String {
    let marker = match c.kind {
        Kind::Preference => "(préférence) ",
        Kind::Note => "(note épinglée) ",
        _ => "",
    };
    let body = c.body.as_deref().unwrap_or_default().trim().lines().map(str::trim_end).collect::<Vec<_>>().join("\n  ");
    if body.is_empty() { format!("- [{}] {marker}{}", c.id, c.title) } else { format!("- [{}] {marker}{} : {body}", c.id, c.title) }
}

/// What the prompt shows of a memory in cards: the block of facts and
/// preferences (and pinned notes) in full within `budget` bytes, in a
/// stable order (pinned, preferences, facts, then by id: the prompt moves
/// little from one answer to the next); past the budget, the rest by title
/// only, never dropped silently. And the notes' index lines (`whose`:
/// « à Ana », « équipe »), a broken card among them, marked.
pub(crate) fn render(set: &CardSet, whose: &str, team: bool, budget: usize) -> (String, Vec<String>) {
    let mut full: Vec<&Card> = set.cards.iter().filter(|c| c.in_full()).collect();
    let rank = |c: &Card| if c.pin { 0 } else if c.kind == Kind::Preference { 1 } else { 2 };
    full.sort_by(|a, b| (rank(a), &a.id).cmp(&(rank(b), &b.id)));
    let (mut lines, mut titles, mut used) = (Vec::new(), Vec::new(), 0);
    for c in full {
        let l = full_line(c);
        // Once one does not fit, the next ones go by title too (stable).
        if titles.is_empty() && used + l.len() + 1 <= budget {
            used += l.len() + 1;
            lines.push(l);
        } else {
            titles.push(format!("- [{}] ({}) {}", c.id, c.kind.label(), c.title));
        }
    }
    let mut block = lines.join("\n");
    if !titles.is_empty() {
        let d = dir(team);
        block.push_str(&format!(
            "{}Titre seulement (le budget du prompt est plein ; le détail avec memory_read, fichier {d}<id>.md) :\n{}",
            if block.is_empty() { "" } else { "\n\n" },
            index(&titles, 0, &format!("memory_list, dossier {d}"))
        ));
    }
    let notes = set
        .cards
        .iter()
        .filter(|c| !c.in_full())
        .map(|c| match &c.broken {
            Some(why) => format!("- [{}] ({whose}) : {} (à réparer : {why})", c.id, c.title),
            None => format!("- [{}] ({whose}) : {}", c.id, c.title),
        })
        .collect();
    (block, notes)
}

// ----------------------------------------------------------------- reading

impl Memory {
    /// A repository's cards at `commit` (None: not in cards, its folder has
    /// no `.md` file), read 8 at a time; a note's body is not kept.
    pub(super) async fn read_cards(&self, repo: &str, files: &[FileEntry], commit: &str, team: bool) -> Result<Option<Arc<CardSet>>, String> {
        let d = dir(team);
        let mds: Vec<&FileEntry> = files.iter().filter(|f| f.path.starts_with(d) && f.path.ends_with(".md") && !f.path[d.len()..].contains('/')).collect();
        if mds.is_empty() {
            return Ok(None);
        }
        // Owned items: the stream's closure takes no borrowed argument.
        let mut list: Vec<(String, String, u64)> = mds.into_iter().filter_map(|f| Some((id_of(&f.path, d)?, f.path.clone(), f.size))).collect();
        list.sort();
        let more = list.len().saturating_sub(CARDS_MAX);
        let read: Vec<_> = futures::stream::iter(list.into_iter().take(CARDS_MAX))
            .map(|(id, path, size)| async move {
                let r = if size > FILE_MAX as u64 { Ok((None, "big".to_string())) } else { self.read(repo, commit, &path).await };
                (id, path, r)
            })
            .buffer_unordered(8)
            .collect()
            .await;
        let mut cards = Vec::new();
        for (id, path, r) in read {
            let mut c = match r {
                Ok((Some(t), _)) => parse(&path, &id, &t),
                Ok((None, why)) if why == "big" => Card { body: None, broken: Some(format!("trop grand (plus de {} Kio)", FILE_MAX / 1024)), ..Card::new(&id, &path, Kind::Note, &id, "") },
                Ok((None, _)) => continue,
                Err(e) if e.ends_with("is not a text file") => Card { body: None, broken: Some("pas un fichier texte".into()), ..Card::new(&id, &path, Kind::Note, &id, "") },
                Err(e) => return Err(e),
            };
            if c.kind == Kind::Note && !c.pin && c.broken.is_none() {
                c.body = None;
            }
            cards.push(c);
        }
        cards.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(Some(Arc::new(CardSet { cards, more })))
    }

    /// A memory as the page lists it in cards (GET /{scope}/cards): the
    /// commit, whether it is in cards, its cards (the cards' folder, then
    /// skills, then tasks) and what is left of the files' format (a
    /// context.md, notes/).
    pub(crate) async fn page_cards(&self, scope: Scope, m: &Member) -> Result<(String, bool, Vec<Card>, Vec<String>, usize), PageError> {
        let team = scope == Scope::Team;
        let repo = self.page_repo(scope, m);
        let s = self.snapshot(&repo, if team { "assistant/context.md" } else { "context.md" }, team).await.map_err(unreachable)?;
        let mut out: Vec<Card> = s.cards.as_ref().map(|c| c.cards.clone()).unwrap_or_default();
        for k in &s.skills {
            let folder = k.path.trim_start_matches("skills/").trim_end_matches("/SKILL.md");
            out.push(Card::new(&format!("skill/{folder}"), &k.path, Kind::Skill, &k.name, &k.description));
        }
        let login = (!team).then_some(m.login.as_str());
        for (path, text) in &s.tasks {
            let name = path.trim_start_matches("tasks/").trim_end_matches(".md");
            let mut c = Card::new(&format!("tache/{name}"), path, Kind::Tache, name, "");
            c.body = None;
            match crate::schedule::parse(path, text, login) {
                Ok(d) => c.title = d.title,
                Err(e) => c.broken = Some(e),
            }
            out.push(c);
        }
        let mut legacy = Vec::new();
        if !s.context.trim().is_empty() {
            legacy.push(if team { "assistant/context.md" } else { "context.md" }.to_string());
        }
        legacy.extend(s.notes.iter().map(|n| n.path.clone()));
        Ok((s.commit.clone(), s.cards.is_some(), out, legacy, s.cards.as_ref().map_or(0, |c| c.more)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HORAIRES: &str = "---\nkind: fait\ntitle: Horaires de la boutique\ntags: boutique, clients\nsource: conversation\nthread: 0b7c1e52-0000-4000-8000-000000000001\ncreated: 2026-12-12\nupdated: 2026-12-14\n---\nDu mardi au samedi, 9 h – 18 h 30.\nFermé le lundi.\n";

    #[test]
    fn header_round_trip() {
        let c = parse("assistant/fiches/horaires-boutique.md", "horaires-boutique", HORAIRES);
        assert_eq!(c.broken, None);
        assert_eq!((c.kind, c.title.as_str(), c.tags.clone(), c.pin), (Kind::Fait, "Horaires de la boutique", vec!["boutique".to_string(), "clients".into()], false));
        assert_eq!(c.created.as_deref(), Some("2026-12-12"));
        assert_eq!(c.body.as_deref(), Some("Du mardi au samedi, 9 h – 18 h 30.\nFermé le lundi.\n"));
        // Canonical text: written back byte for byte.
        assert_eq!(to_text(&c), HORAIRES);
        assert!(validate(&c).is_ok());
        // Unknown keys kept, in place after the known ones; quotes that
        // matter survive; a value with a colon too.
        let t = "---\ntitle: \"  Tutoiement \"\nkind: Préférence\ncouleur: bleu\npin: oui\nvu-le: 2026: oui\n---\nTutoyer Ana.";
        let c = parse("fiches/tutoiement.md", "tutoiement", t);
        assert_eq!((c.kind, c.title.as_str(), c.pin), (Kind::Preference, "  Tutoiement ", true));
        assert_eq!(c.extra, vec![("couleur".to_string(), "bleu".to_string()), ("vu-le".into(), "2026: oui".into())]);
        let back = to_text(&c);
        assert_eq!(back, "---\nkind: preference\ntitle: \"  Tutoiement \"\npin: true\ncouleur: bleu\nvu-le: 2026: oui\n---\nTutoyer Ana.\n");
        // Read back: the same card (the body ends its line), written the same.
        let again = parse("fiches/tutoiement.md", "tutoiement", &back);
        assert_eq!(Card { body: Some("Tutoyer Ana.".into()), ..again.clone() }, c);
        assert_eq!(to_text(&again), back);
        let mut q = c.clone();
        q.title = "\"cité\"".into();
        assert_eq!(parse("fiches/t.md", "tutoiement", &to_text(&q)).title, "\"cité\"");
    }

    #[test]
    fn tolerant_reading() {
        // No header: a note, titled by its first line, its text whole.
        let c = parse("fiches/cadeaux.md", "cadeaux", "\n## Idées cadeaux\nUn livre.\n");
        assert_eq!((c.kind, c.title.as_str(), c.broken.as_deref()), (Kind::Note, "Idées cadeaux", None));
        assert_eq!(c.body.as_deref(), Some("\n## Idées cadeaux\nUn livre.\n"));
        // A header without kind: a note; a BOM and CRLF read.
        let c = parse("fiches/x.md", "x", "\u{feff}---\r\ntitle: Fournisseurs\r\n---\r\nArgent : Dupont.\r\n");
        assert_eq!((c.kind, c.title.as_str(), c.broken.as_deref()), (Kind::Note, "Fournisseurs", None));
        assert_eq!(c.body.as_deref(), Some("Argent : Dupont.\r\n"));
        // Empty file, empty header.
        assert_eq!(parse("fiches/vide.md", "vide", "").title, "vide");
        let c = parse("fiches/e.md", "e", "---\n---\nCorps\n");
        assert_eq!(c.broken.as_deref(), Some("titre vide"));
    }

    #[test]
    fn broken_card_kept() {
        for (text, why) in [
            ("---\nkind: contact\ntitle: Paul\n---\nTél.\n", "genre inconnu : contact (fait, preference ou note)"),
            ("---\nkind: fait\ntitle:\n---\nx\n", "titre vide"),
            ("---\nkind: fait\ntitle: T\nceci n'est pas une clé\n---\nx\n", "ligne illisible : ceci n'est pas une clé"),
            ("---\nkind: fait\ntitle: T\npin: peut-être\n---\nx\n", "pin : true ou false, pas peut-être"),
            ("---\nkind: fait\ntitle: T\nx\n", "l'en-tête n'a pas de ligne `---` de fin"),
        ] {
            let c = parse("fiches/paul.md", "paul", text);
            assert_eq!(c.broken.as_deref(), Some(why), "{text}");
            // Never dropped: a note titled by its id, its raw text kept.
            assert_eq!((c.kind, c.title.as_str(), c.body.as_deref()), (Kind::Note, "paul", Some(text)));
        }
        let set = CardSet { cards: vec![parse("fiches/paul.md", "paul", "---\nkind: contact\ntitle: Paul\n---\nx\n")], more: 0 };
        let (block, notes) = render(&set, "à Ana", false, 4096);
        assert_eq!(block, "");
        assert_eq!(notes, vec!["- [paul] (à Ana) : paul (à réparer : genre inconnu : contact (fait, preference ou note))".to_string()]);
    }

    #[test]
    fn frontmatter_and_fields() {
        assert_eq!(frontmatter("pas d'en-tête"), Ok(None));
        assert_eq!(frontmatter("\n---\na: 1\n---\nbody"), Ok(Some(("a: 1\n", "body"))));
        assert_eq!(frontmatter("---  \na: 1\n ---\n"), Ok(Some(("a: 1\n", ""))));
        assert!(frontmatter("---\na: 1\n").is_err());
        let f = fields("a: 1\n# comment\n\nb : 'x'\nc d: 2\nnope\n");
        assert_eq!(f, vec![Ok(("a".into(), "1".into())), Ok(("b".into(), "x".into())), Err("c d: 2".into()), Err("nope".into())]);
    }

    #[test]
    fn ids() {
        let none = |_: &str| false;
        assert_eq!(slug("Horaires de la boutique", none), "horaires-de-la-boutique");
        assert_eq!(slug("  Préférence : « vouvoyer » les clients ! ", none), "preference-vouvoyer-les-clients");
        assert_eq!(slug("Œuvres & cœur", none), "oeuvres-coeur");
        assert_eq!(slug("!!!", none), "fiche");
        assert_eq!(slug("Skill", none), "skill-2");
        assert_eq!(slug("tâche", none), "tache-2");
        let long = slug(&"abcdefghij ".repeat(10), none);
        assert!(long.len() <= ID_MAX && !long.ends_with('-'), "{long}");
        let taken = |id: &str| ["tva", "tva-2"].contains(&id);
        assert_eq!(slug("TVA", taken), "tva-3");
        let full = |id: &str| id.len() == ID_MAX && !id.contains("-2");
        let s = slug(&"x".repeat(80), full);
        assert_eq!(s, format!("{}-2", "x".repeat(ID_MAX - 2)));
        for id in ["tva", "horaires-boutique", "a1"] {
            assert!(valid_id(id), "{id}");
        }
        for id in ["", "-a", "a-", "Tva", "a_b", "skill", "readme", "a".repeat(49).as_str()] {
            assert!(!valid_id(id), "{id}");
        }
        assert_eq!(id_of("fiches/tva.md", "fiches/"), Some("tva".into()));
        assert_eq!(id_of("fiches/README.md", "fiches/"), None);
        assert_eq!(id_of("fiches/sous/x.md", "fiches/"), None);
        assert_eq!(id_of("assistant/fiches/x.txt", "assistant/fiches/"), None);
    }

    #[test]
    fn validation_for_writes() {
        let ok = Card::new("tva", "fiches/tva.md", Kind::Fait, "TVA", "8,1 %");
        assert!(validate(&ok).is_ok());
        let bad = |f: &dyn Fn(&mut Card)| {
            let mut c = ok.clone();
            f(&mut c);
            validate(&c).unwrap_err()
        };
        assert!(bad(&|c| c.title = " ".into()).contains("title"));
        assert!(bad(&|c| c.title = "a\nb".into()).contains("one line"));
        assert!(bad(&|c| c.title = "t".repeat(101)).contains("100"));
        assert!(bad(&|c| c.kind = Kind::Skill).contains("fait, preference or note"));
        assert!(bad(&|c| c.body = Some("  ".into())).contains("body"));
        assert!(bad(&|c| c.body = Some("x".repeat(SHORT_MAX + 1))).contains("make it a note"));
        assert!(bad(&|c| c.tags = vec!["a,b".into()]).contains("tag"));
        assert!(bad(&|c| c.source = Some("ailleurs".into())).contains("source"));
        assert!(bad(&|c| c.thread = Some("x".into())).contains("thread"));
        assert!(bad(&|c| c.created = Some("12/12/2026".into())).contains("YYYY-MM-DD"));
        assert!(bad(&|c| c.extra = vec![("title".into(), "x".into())]).contains("header key"));
        let mut note = ok.clone();
        note.kind = Kind::Note;
        note.body = Some("x".repeat(SHORT_MAX + 1));
        assert!(validate(&note).is_ok());
        assert_eq!(advice(&note), None);
        let mut long = ok.clone();
        long.body = Some("x".repeat(SHORT_ADVISED + 1));
        assert!(validate(&long).is_ok() && advice(&long).is_some_and(|a| a.contains("make the detail a note")));
    }

    fn card(id: &str, kind: Kind, pin: bool, body: &str) -> Card {
        Card { pin, ..Card::new(id, &format!("fiches/{id}.md"), kind, &format!("Titre {id}"), body) }
    }

    #[test]
    fn prompt_order() {
        let set = CardSet {
            cards: vec![card("b-fait", Kind::Fait, false, "B"), card("a-fait", Kind::Fait, false, "A"), card("z-pref", Kind::Preference, false, "Z\nsuite"), card("n-epinglee", Kind::Note, true, "N"), card("note", Kind::Note, false, "")],
            more: 0,
        };
        let (block, notes) = render(&set, "équipe", true, 8192);
        assert_eq!(block, "- [n-epinglee] (note épinglée) Titre n-epinglee : N\n- [z-pref] (préférence) Titre z-pref : Z\n  suite\n- [a-fait] Titre a-fait : A\n- [b-fait] Titre b-fait : B");
        assert_eq!(notes, vec!["- [note] (équipe) : Titre note".to_string()]);
        // The same whatever order they were read in.
        let mut rev = set.clone();
        rev.cards.reverse();
        assert_eq!(render(&rev, "équipe", true, 8192).0, block);
    }

    #[test]
    fn budget_then_titles() {
        let set = CardSet { cards: (0..5).map(|i| card(&format!("f{i}"), Kind::Fait, false, &"x".repeat(100))).collect(), more: 0 };
        // Each line is 118 bytes (+1): two fit in 250, the rest by title.
        let (block, _) = render(&set, "à Ana", false, 250);
        assert!(block.starts_with("- [f0] Titre f0 : x") && block.contains("\n- [f1] Titre f1 : x"), "{block}");
        assert!(block.contains("Titre seulement (le budget du prompt est plein ; le détail avec memory_read, fichier fiches/<id>.md) :\n- [f2] (fait) Titre f2\n- [f3] (fait) Titre f3\n- [f4] (fait) Titre f4"), "{block}");
        assert!(!block.contains("[f2] Titre f2 : "));
        // Nothing fits: titles only. And the index's own cut (60 lines).
        let many = CardSet { cards: (0..70).map(|i| card(&format!("f{i:02}"), Kind::Fait, false, "x")).collect(), more: 0 };
        let (block, _) = render(&many, "à Ana", false, 0);
        assert!(block.starts_with("Titre seulement") && block.ends_with("- … et 10 de plus (coupé : memory_list, dossier fiches/)"), "{block}");
        // A big one first stops the next ones too: a stable cut.
        let mut v = vec![card("a", Kind::Fait, false, &"x".repeat(500))];
        v.push(card("b", Kind::Fait, false, "petit"));
        let (block, _) = render(&CardSet { cards: v, more: 0 }, "à Ana", false, 100);
        assert!(block.contains("- [a] (fait) Titre a\n- [b] (fait) Titre b"), "{block}");
    }
}
