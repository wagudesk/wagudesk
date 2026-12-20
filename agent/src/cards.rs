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
//! in the notes' index (`render`).
//!
//! Lot 2, the card tools (server `memory`, with the flag only): card_list,
//! card_read (reads; a sub-agent's too), card_add, card_edit, card_delete
//! (writes; the team's behind the gate, tools.rs ALWAYS_ASK). They speak
//! in (scope, id) and the server writes the header (`source`, `thread`,
//! dates). Mine, or the team's by an admin: on main. The team's by a
//! member: one branch per card, `wagu/fiche-<login>/<id>` (Q1, §12.4),
//! made from main at her first write on that card and holding only it;
//! an admin accepts it (memory_accept, or the page's API: merged at the
//! head shown) or rejects it (the branch deleted). In a memory in cards
//! the memory_* tools only change plain files (scripts/, the files next
//! to a SKILL.md) and memory_append is gone (Q6, `plain_only`); in a
//! memory not in cards yet, card_* refuse and memory_* work as before.
//!
//! Lot 3, the migration (§12.5): `migrate` turns a context.md and notes/
//! into cards, deterministic and without the model (`split_context`: the
//! text never rewritten); the page previews it, then one commit
//! `Wagu-Migration: 1` (POST /{scope}/migrate; the team's by an admin,
//! refused while a member's proposal touches its context.md or notes).
//! « Revenir aux fichiers » reverts that commit, or rewrites the files from
//! the cards (`unmigrate`). A member's own memory passes by itself before
//! her prompt once the team's is in cards (`auto_migrate`, Q4), unless she
//! undid it (`.fiches-annule`).
//!
//! Lot 5, the page's editor (M12, §12.6): `page_card` creates, changes or
//! deletes a card through `card_change` like the tools (French refusals,
//! `source: page`); `card_proposal_view` reads a card's proposal field by
//! field (before / after, a conflict when main changed the card since the
//! branch left) and `replace_card` writes the proposal's card on main for
//! a conflict (« Remplacer par la proposition »).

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
const SOURCES: [&str; 7] = ["conversation", "tache", "page", "migration", "github", "espace-de-code", "import"];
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
/// (`skill_meta`) and the scheduled tasks (`schedule::parse`, stricter: its `---` first).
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
#[allow(dead_code)] // the page's card routes (lot 5); slug gives one.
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
    let (lines, over, _) = fit(set, budget);
    let titles: Vec<String> = over.iter().map(|c| format!("- [{}] ({}) {}", c.id, c.kind.label(), c.title)).collect();
    let mut block = lines.join("\n");
    if !titles.is_empty() {
        let d = dir(team);
        block.push_str(&format!(
            "{}Titre seulement (le budget du prompt est plein ; le détail avec card_read, son id) :\n{}",
            if block.is_empty() { "" } else { "\n\n" },
            index(&titles, 0, &format!("card_list, dossier {d}"))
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

/// The cards the prompt shows in full within `budget` bytes, in its
/// stable order (pinned, preferences, facts, then by id): their lines, the
/// cards past the budget (by title only: once one does not fit, the next
/// ones too, stable) and the bytes used. `render` and the page's gauge.
fn fit(set: &CardSet, budget: usize) -> (Vec<String>, Vec<&Card>, usize) {
    let mut full: Vec<&Card> = set.cards.iter().filter(|c| c.in_full()).collect();
    let rank = |c: &Card| if c.pin { 0 } else if c.kind == Kind::Preference { 1 } else { 2 };
    full.sort_by(|a, b| (rank(a), &a.id).cmp(&(rank(b), &b.id)));
    let (mut lines, mut over, mut used) = (Vec::new(), Vec::new(), 0);
    for c in full {
        let l = full_line(c);
        if over.is_empty() && used + l.len() + 1 <= budget {
            used += l.len() + 1;
            lines.push(l);
        } else {
            over.push(c);
        }
    }
    (lines, over, used)
}

/// The page's gauge (GET /{scope}/cards, lot 4): how much of the prompt's
/// budget the facts and preferences use (a context.md left there counts
/// first, like `Memory::render`), and the cards shown by title only.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub(crate) struct Budget {
    pub used: usize,
    pub max: usize,
    /// What a context.md left there takes of it.
    pub legacy: usize,
    /// The ids « titre seulement ».
    pub titles: Vec<String>,
}

pub(crate) fn budget(set: &CardSet, context: &str, max: usize) -> Budget {
    let legacy = context.trim().len().min(max);
    let (_, over, used) = fit(set, max - legacy);
    Budget { used: legacy + used, max, legacy, titles: over.iter().map(|c| c.id.clone()).collect() }
}

/// How to change a memory still in files when the flag is on: memory_append
/// is not listed then (Q6), memory_edit adds after a passage.
pub(crate) const FILES_ADD: &str = "Pour ajouter, memory_edit : old, la dernière ligne du fichier (ou le passage après lequel ajouter) telle quelle ; new, la même suivie de l'ajout. Pour changer un passage, memory_edit ; memory_write réécrit tout le fichier (ou en crée un) : lis-le d'abord (memory_read donne le commit à passer en expect).";

/// How to use the memory (`render`'s « Ta mémoire ») when one of them is
/// in cards (`team`, `me`): the card tools; a memory not in cards yet
/// keeps its files and the memory_* tools (§12.3: per memory).
pub(crate) fn howto(who: &str, team: bool, me: bool, team_rule: &str) -> String {
    let me_line = if me {
        format!("- celle de {who} (scope \"me\"), en fiches (fiches/<id>.md) : ce que tu sais de lui, ses préférences, le détail de ses sujets, plus ses skills et ses tâches planifiées. Retiens-y, sans demander, ce qui servira plus tard (une préférence, une habitude, un fait sur son travail).")
    } else {
        format!("- celle de {who} (scope \"me\"), encore en fichiers : context.md, notes/<sujet>.md, skills/<nom>/SKILL.md, avec les outils memory_*. Retiens-y, sans demander, ce qui servira plus tard (une préférence, une habitude, un fait sur son travail).")
    };
    let team_line = if team {
        format!("- celle de l'équipe (scope \"team\"), en fiches (assistant/fiches/<id>.md) : ce que tu sais de l'entreprise, ses règles, le détail de ses sujets, plus ses skills et ses tâches planifiées. Toute l'équipe la voit : n'y mets que ce qui vaut pour tous ; {who} confirme chaque changement. {team_rule} Une proposition porte sur une seule fiche.")
    } else {
        format!("- celle de l'équipe (scope \"team\"), encore en fichiers : assistant/context.md, assistant/notes/<sujet>.md, skills/<nom>/SKILL.md, avec les outils memory_*. Toute l'équipe la voit : n'y mets que ce qui vaut pour tous ; {who} confirme chaque changement. {team_rule}")
    };
    let files = if team && me {
        String::new()
    } else {
        format!(" Dans une mémoire encore en fichiers : un context.md reste court (ce qui sert à chaque fois), le détail va dans une note (un sujet par fichier, première ligne `# Titre`). {FILES_ADD}")
    };
    format!(
        "Tu as deux mémoires :\n{me_line}\n{team_line}\n\
         Une fiche est une chose retenue, d'un genre : fait (ce qui est vrai : horaires, offre, qui fait quoi), preference (comment faire : le ton, un format aimé, une règle de la maison) ou note (le détail d'un sujet) ; un skill (une façon de faire) et une tâche planifiée sont des fiches aussi (genres skill et tache). card_list les liste, card_read en lit une (par son id, [id] ci-dessus). Pour retenir, card_add (kind, title, body : un fait ou une préférence en une ou deux phrases, le détail dans une note ; un skill : fields.description et ses étapes en body ; une tâche : fields schedule ou at, tz, owner, enabled, max_turns, ses instructions en body, règles ci-dessous) ; pour changer un passage, card_edit avec old et new ; pour réécrire le corps, card_edit avec body et expect (le commit que card_read donne) ; pour oublier, card_delete. Le serveur pose l'id, les dates et d'où vient la fiche. Dans une mémoire en fiches, les outils memory_* ne servent plus qu'aux fichiers simples (scripts/, les fichiers à côté d'un SKILL.md) et refusent une fiche.{files}\n\
         Dans l'ordre : un skill qui correspond, puis tes fiches et tes notes ; si rien ne correspond, cherche avec memory_search (des mots ou une « phrase », dans les deux mémoires), task_history (ses conversations et tâches passées, par titre et résultat) et conversation_search (le texte de leurs messages ; cite le fil d'où vient un extrait), avant de redemander à {who} ce qu'on t'a déjà dit. Une façon de faire qui reviendra devient un skill : quand une tâche en plusieurs étapes vient de réussir, qu'elle reviendra et qu'aucun skill ne la couvre, propose-la une fois, à la fin, avec skill_suggest (rien n'est enregistré sans {who}) ; si {who} demande lui-même un skill, card_add. Quand une écriture t'avertit qu'une fiche est trop longue pour son genre, ou qu'une fiche est en « titre seulement » ci-dessus, range dans la même réponse : le détail dans une note, un résumé à la place ; sinon, pas de grand rangement de toi-même. Ne mets jamais de mot de passe ni de secret en mémoire."
    )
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
    pub(crate) async fn page_cards(&self, scope: Scope, m: &Member) -> Result<PageCards, PageError> {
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
        let max = if team { TEAM_CONTEXT_BUDGET } else { MY_CONTEXT_BUDGET };
        Ok(PageCards {
            commit: s.commit.clone(),
            in_cards: s.cards.is_some(),
            cards: out,
            legacy,
            more: s.cards.as_ref().map_or(0, |c| c.more),
            budget: s.cards.as_ref().map(|set| budget(set, &s.context, max)),
        })
    }
}

/// A memory as the page lists it in cards (`Memory::page_cards`).
pub(crate) struct PageCards {
    pub commit: String,
    /// Its cards' folder holds a card.
    pub in_cards: bool,
    /// The cards' folder, then the skills, then the tasks.
    pub cards: Vec<Card>,
    /// What is left of the files' format (a context.md, notes/).
    pub legacy: Vec<String>,
    /// Cards past CARDS_MAX (not read).
    pub more: usize,
    /// In cards: the prompt's budget (lot 4's gauge).
    pub budget: Option<Budget>,
}

// ------------------------------------------------------------------ writing

/// A member's proposal for one card of the team's memory (Q1, §12.4):
/// `wagu/fiche-<login>/<id>` (a skill `…/skill/<name>`, a task
/// `…/tache/<name>`), made from main at her first write on that card.
pub(crate) const PROPOSAL: &str = "wagu/fiche-";

/// A card as the tools name it: one of the cards' folder (`horaires`), a
/// skill (`skill/devis`) or a scheduled task (`tache/stock`).
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Ref {
    Card(String),
    Skill(String),
    Tache(String),
}

/// A name as a file or a branch may carry it: letters, digits, `.`, `-`
/// and `_`, not starting with a dot.
fn plain_name(n: &str, max: usize) -> bool {
    (1..=max).contains(&n.len()) && !n.starts_with('.') && !n.contains("..") && n.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

impl Ref {
    /// From what the model gives (a card's id as listed). A card written by
    /// hand may have another spelling than `slug` gives: any plain name.
    pub(crate) fn parse(id: &str) -> Result<Ref, String> {
        let id = id.trim().trim_end_matches(".md");
        let r = if let Some(n) = id.strip_prefix("skill/") {
            plain_name(n, 64).then(|| Ref::Skill(n.to_string()))
        } else if let Some(n) = id.strip_prefix("tache/") {
            crate::schedule::task_path(&format!("tasks/{n}.md")).then(|| Ref::Tache(n.to_string()))
        } else {
            (plain_name(id, 100) && !id.eq_ignore_ascii_case("readme")).then(|| Ref::Card(id.to_string()))
        };
        r.ok_or_else(|| format!("no card {id:?}: an id as card_list gives it (e.g. \"horaires-boutique\", \"skill/devis\", \"tache/stock\")"))
    }

    pub(crate) fn id(&self) -> String {
        match self {
            Ref::Card(n) => n.clone(),
            Ref::Skill(n) => format!("skill/{n}"),
            Ref::Tache(n) => format!("tache/{n}"),
        }
    }

    /// Its file (a skill: its SKILL.md, its folder goes with it).
    pub(crate) fn path(&self, team: bool) -> String {
        match self {
            Ref::Card(n) => format!("{}{n}.md", dir(team)),
            Ref::Skill(n) => format!("skills/{n}/SKILL.md"),
            Ref::Tache(n) => format!("tasks/{n}.md"),
        }
    }
}

/// A card's proposal branch ("wagu/fiche-ana/tva"): its login and its
/// card, checked (None: not one).
pub(crate) fn proposal_of(b: &str) -> Option<(String, Ref)> {
    let (login, id) = b.strip_prefix(PROPOSAL)?.split_once('/')?;
    if !plain_name(login, 64) {
        return None;
    }
    Some((login.to_string(), Ref::parse(id).ok()?))
}

/// The paths of a memory that are cards (written with card_* only once it
/// is in cards, Q6): its cards' folder, a SKILL.md, a task; and for a
/// write (`write`), a context.md and the notes too (one left there after
/// the migration is still read by memory_read, never written).
pub(crate) fn card_path(scope: Scope, p: &str, write: bool) -> bool {
    let team = scope == Scope::Team;
    let (ctx, notes) = if team { ("assistant/context.md", "assistant/notes/") } else { ("context.md", "notes/") };
    let card = p.starts_with(dir(team)) || (p.starts_with("skills/") && p.ends_with("/SKILL.md")) || (p.starts_with("tasks/") && p.ends_with(".md"));
    card || (write && (p == ctx || p.starts_with(notes)))
}

/// memory_search's name for a hit: a card of the cards' folder is
/// `fiche <id>` (with the flag), anything else its path.
pub(crate) fn search_name(scope: &str, path: &str) -> String {
    let team = match scope {
        "me" => false,
        "team" => true,
        _ => return path.to_string(),
    };
    match id_of(path, dir(team)).filter(|_| enabled()) {
        Some(id) => format!("fiche {id}"),
        None => path.to_string(),
    }
}

/// Today in the team's zone: a card's `created` and `updated`.
pub(crate) fn today() -> String {
    chrono::Utc::now().with_timezone(&crate::schedule::tz()).format("%Y-%m-%d").to_string()
}

/// A header's `key` set to `value` (None: its line goes), the other lines
/// kept as they are; added at the end when absent. Err without a header.
fn set_key(text: &str, key: &str, value: Option<&str>) -> Result<String, String> {
    let (head, body) = match frontmatter(text) {
        Ok(Some(x)) => x,
        _ => return Err("the file has no header between two `---` lines: change it with old/new".into()),
    };
    let mut lines: Vec<String> = Vec::new();
    let mut found = false;
    for l in head.lines() {
        if l.split_once(':').is_some_and(|(k, _)| k.trim() == key) {
            found = true;
            if let Some(v) = value {
                lines.push(format!("{key}: {}", quote(v)));
            }
        } else {
            lines.push(l.trim_end_matches('\r').to_string());
        }
    }
    if let (false, Some(v)) = (found, value) {
        lines.push(format!("{key}: {}", quote(v)));
    }
    Ok(format!("---\n{}\n---\n{}", lines.join("\n"), body.trim_start_matches(['\r', '\n'])))
}

/// A skill's SKILL.md: its name (the folder), its description, its steps.
pub(crate) fn skill_text(name: &str, description: &str, body: &str) -> Result<String, String> {
    let d = description.trim();
    if d.is_empty() || d.contains(['\n', '\r']) || d.chars().count() > 300 {
        return Err("a skill needs fields.description: one line (at most 300 characters) saying when to use it".into());
    }
    if body.trim().is_empty() {
        return Err("a skill needs a body: its steps".into());
    }
    Ok(format!("---\nname: {name}\ndescription: {}\n---\n{}\n", quote(d), body.trim_end()))
}

/// A task's header keys a card_add or card_edit may set (`fields`).
const TASK_KEYS: [&str; 7] = ["schedule", "at", "tz", "owner", "enabled", "max_turns", "model"];

/// `fields` as given (strings, or numbers and booleans written as JSON).
fn field_values(fields: &Option<serde_json::Map<String, Value>>) -> Vec<(String, String)> {
    fields
        .iter()
        .flatten()
        .map(|(k, v)| (k.clone(), v.as_str().map_or_else(|| if v.is_null() { String::new() } else { v.to_string() }, str::to_string)))
        .collect()
}

/// A task's file from card_add: its title, `fields`, its instructions.
fn task_text(title: &str, fields: &[(String, String)], body: &str) -> Result<String, String> {
    let mut head = vec![format!("title: {}", quote(title.trim()))];
    for (k, v) in fields {
        if !TASK_KEYS.contains(&k.as_str()) {
            return Err(format!("fields.{k}: a task takes {}", TASK_KEYS.join(", ")));
        }
        if v.contains(['\n', '\r']) {
            return Err(format!("fields.{k}: one line"));
        }
        head.push(format!("{k}: {}", quote(v.trim())));
    }
    Ok(format!("---\n{}\n---\n{}\n", head.join("\n"), body.trim_end()))
}

/// What the page's editor writes (lot 5): a new card, a change of one, or
/// its deletion.
pub(crate) enum PageWrite<'a> {
    Add,
    Edit(&'a str),
    Delete(&'a str),
}

/// The page's editor's fields (POST /{scope}/cards[/{id}[/delete]]): those
/// given replace the card's; `expect` for a change or a delete.
#[derive(Deserialize, Default)]
pub(crate) struct PageCardReq {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub tags: Option<Vec<String>>,
    #[serde(default)]
    pub pin: Option<bool>,
    #[serde(default)]
    pub body: Option<String>,
    #[serde(default)]
    pub expect: Option<String>,
}

/// A page's refusal already said in French (`card_change`'s closure speaks
/// in Strings): this prefix, then the message.
const FR: &str = "fr: ";

/// A card as the page's editor may write it, said in French for people
/// (`validate` speaks to the model).
pub(crate) fn page_check(c: &Card) -> Result<(), String> {
    let title = c.title.trim();
    if title.is_empty() {
        return Err("Il faut un titre.".into());
    }
    if title.contains(['\n', '\r']) || title.chars().count() > TITLE_MAX {
        return Err(format!("Le titre : une ligne de {TITLE_MAX} caractères au plus."));
    }
    if c.tags.len() > TAGS_MAX {
        return Err(format!("{TAGS_MAX} étiquettes au plus."));
    }
    if let Some(t) = c.tags.iter().find(|t| t.contains([',', '\n', '\r']) || t.chars().count() > TAG_MAX) {
        return Err(format!("L'étiquette « {t} » : un mot ou deux, sans virgule, {TAG_MAX} caractères au plus."));
    }
    let body = c.body.as_deref().unwrap_or_default();
    if body.trim().is_empty() {
        return Err("Il faut un texte : ce que l'assistant doit retenir.".into());
    }
    if c.kind == Kind::Note && body.len() > NOTE_MAX {
        return Err(format!("Une note fait {} Kio au plus : découpez-la par sujet.", NOTE_MAX / 1024));
    }
    if c.kind != Kind::Note && body.len() > SHORT_MAX {
        return Err(format!("Un fait ou une préférence fait {} Kio au plus : faites-en une note et gardez un résumé ici.", SHORT_MAX / 1024));
    }
    Ok(())
}

/// `card_change`'s refusals as the page says them.
fn page_err(e: String) -> PageError {
    if let Some(fr) = e.strip_prefix(FR) {
        (StatusCode::UNPROCESSABLE_ENTITY, fr.to_string())
    } else if e.contains("changed since you read it") || e.starts_with("unknown commit") || e.starts_with("expect ") {
        (StatusCode::CONFLICT, "La fiche a changé depuis que vous l'avez ouverte (l'assistant ou quelqu'un d'autre l'a modifiée) : elle est rechargée, refaites votre changement sur la version actuelle.".into())
    } else if e.starts_with("refused") {
        (StatusCode::UNPROCESSABLE_ENTITY, "Refusé : cela ressemble à un mot de passe, une clé ou des coordonnées bancaires. Rien de tel en mémoire : gardez-le dans un gestionnaire de mots de passe.".into())
    } else if e.starts_with("over ") {
        (StatusCode::UNPROCESSABLE_ENTITY, "Trop grand pour la mémoire : raccourcissez.".into())
    } else if e.starts_with("no card") {
        (StatusCode::NOT_FOUND, "Fiche inconnue (supprimée entre-temps ?) : rechargez la page.".into())
    } else {
        unreachable(e)
    }
}

/// A card's file as the proposals show it: its fields and its body (a
/// skill's or a task's: its header's name or title, then its body).
/// Null: no such file there.
fn card_view(r: &Ref, path: &str, text: Option<&str>) -> Value {
    let Some(t) = text else { return Value::Null };
    match r {
        Ref::Card(id) => {
            let c = parse(path, id, t);
            json!({ "kind": c.kind, "title": c.title, "tags": c.tags, "pin": c.pin, "body": c.body.unwrap_or_default(), "broken": c.broken })
        }
        _ => {
            let (head, body) = match frontmatter(t) {
                Ok(Some(x)) => x,
                _ => ("", t),
            };
            let title = fields(head).into_iter().flatten().find(|(k, _)| k == "title" || k == "name").map(|(_, v)| v).unwrap_or_else(|| r.id());
            let kind = if matches!(r, Ref::Skill(_)) { Kind::Skill } else { Kind::Tache };
            json!({ "kind": kind, "title": title, "tags": [], "pin": false, "body": body.trim_start_matches(['\r', '\n']) })
        }
    }
}

impl Memory {
    /// Whether a memory is in cards now (with the flag; the snapshot's).
    pub(crate) async fn in_cards(&self, scope: Scope, m: &Member) -> Result<bool, String> {
        if !enabled() {
            return Ok(false);
        }
        let team = scope == Scope::Team;
        let s = self.snapshot(&self.page_repo(scope, m), if team { "assistant/context.md" } else { "context.md" }, team).await?;
        Ok(s.cards.is_some())
    }

    /// Where a card's change goes: mine, or the team's by an admin, main;
    /// the team's by a member, the card's own branch (§12.4). And whether
    /// that branch is there already (else it is made from main at commit).
    async fn card_target(&self, scope: Scope, m: &Member, r: &Ref) -> Result<(String, String, bool), String> {
        Ok(match scope {
            Scope::Me => (personal(&m.login), "main".into(), true),
            Scope::Team if is_admin(m) => (self.org.clone(), "main".into(), true),
            Scope::Team => {
                let b = format!("{PROPOSAL}{}/{}", m.login, r.id());
                let there = self.branches(&self.org).await?.iter().any(|(n, _)| *n == b);
                (self.org.clone(), b, there)
            }
        })
    }

    /// One change of a card, where `card_target` says, from its file as it
    /// is there now (`f`: its text now, None when there is none → its new
    /// text, None: it goes, with the paths `also`). `expect`: the commit
    /// card_read gave (a change since is refused); without it, tried again
    /// when the branch moves meanwhile. Ok: `<path>: saved (<12 hex>)` (the
    /// « Retenu » card's contract, like `change_on`) or `<path>: proposed
    /// on <branch>…`. The card's branch only ever holds that card.
    async fn card_change(&self, scope: Scope, m: &Member, r: &Ref, msg: &str, expect: Option<&str>, also: &[String], f: impl Fn(Option<&str>) -> Result<Option<String>, String>) -> Result<String, String> {
        let path = r.path(scope == Scope::Team);
        let expect = expect.map(str::trim).filter(|e| !e.is_empty());
        let reread = || format!("card {} changed since you read it: read it again (card_read) and redo your change on what is there now, or change only your passage (old/new)", r.id());
        let mut last = String::new();
        for _ in 0..TRIES {
            let (repo, branch, there) = self.card_target(scope, m, r).await?;
            let (now, at) = self.read(&repo, if there { &branch } else { "main" }, &path).await?;
            if let Some(e) = expect {
                if !commit_id(e) {
                    return Err(format!("expect {e:?} is not a commit: read the card again (card_read) and pass the commit it gives"));
                }
                if !at.starts_with(e) {
                    match self.file_at(&repo, e, &path).await {
                        Ok(then) if then == now => {}
                        Ok(_) => return Err(reread()),
                        Err(_) => return Err(format!("unknown commit {e:?}: read the card again (card_read) and pass the commit it gives as expect")),
                    }
                }
            }
            let new = f(now.as_deref())?;
            if let Some(t) = &new {
                // The file as it will be (unless a secret was there already).
                if now.as_deref().is_none_or(|n| secret(n).is_none()) {
                    no_secret(t)?;
                }
                if t.len() > FILE_MAX {
                    return Err(format!("over {} KiB: keep the memory short", FILE_MAX / 1024));
                }
            }
            let mut changes = vec![json!({ "path": path, "content": new })];
            if new.is_none() {
                changes.extend(also.iter().filter(|p| **p != path).map(|p| json!({ "path": p, "content": null })));
            }
            if !there {
                self.post("branch", json!({ "repo": repo, "name": branch, "from": "main" })).await?;
            }
            match self.commit(&repo, &branch, m, msg, changes, Some(&at)).await {
                Ok(None) => return Ok(format!("{path}: unchanged")),
                Ok(Some(c)) if branch == "main" => return Ok(format!("{path}: saved ({})", &c[..c.len().min(12)])),
                Ok(Some(_)) => return Ok(format!("{path}: proposed on {branch}: an admin of the team accepts this card (memory_accept, proposal \"{branch}\") before it applies; tell the user")),
                Err(e) if moved(&e) && expect.is_none() => last = e,
                Err(e) if moved(&e) => return Err(reread()),
                Err(e) => return Err(e),
            }
        }
        Err(last)
    }

    /// POST /{scope}/cards/{id}/restore (§12.4, lot 4), « Revenir à cette
    /// version »: the card's text at `commit` written back as a new commit
    /// (not a git revert: a commit that touched several cards, like the
    /// migration, does not block), where `card_target` says: mine or the
    /// team's by an admin on main, the team's by a member a proposal on the
    /// card's branch. `expect`: the commit the page read the card at (a
    /// change since: 409). Trailer `Wagu-Restore: <commit>` (not
    /// Wagu-Revert: that one marks a commit undone, the migration's too).
    pub(crate) async fn page_restore(&self, scope: Scope, m: &Member, id: &str, commit: &str, expect: Option<&str>) -> Result<Value, PageError> {
        let r = Ref::parse(id).map_err(|_| (StatusCode::NOT_FOUND, "fiche inconnue".to_string()))?;
        let commit = commit.trim();
        if !commit_id(commit) {
            return Err((StatusCode::BAD_REQUEST, "commit : 7 à 40 chiffres hexadécimaux".into()));
        }
        if !self.in_cards(scope, m).await.map_err(unreachable)? {
            return Err((StatusCode::CONFLICT, "cette mémoire n'est pas en fiches".into()));
        }
        let repo = self.page_repo(scope, m);
        let path = r.path(scope == Scope::Team);
        // A version of this memory's main (another repository's commit is not in it).
        let full = match self.get("rev", &[("repo", &repo), ("rev", commit)]).await.map_err(unreachable)? {
            res if res.status().is_success() => res.text().await.unwrap_or_default().trim().to_string(),
            _ => return Err((StatusCode::NOT_FOUND, "version inconnue dans cette mémoire".into())),
        };
        let base = match self.get("merge-base", &[("repo", &repo), ("from", &full), ("to", "main")]).await.map_err(unreachable)? {
            res if res.status().is_success() => res.text().await.unwrap_or_default().trim().to_string(),
            _ => String::new(),
        };
        if base != full {
            return Err((StatusCode::NOT_FOUND, "cette version n'est pas dans l'historique de la mémoire".into()));
        }
        let old = match self.file_at(&repo, &full, &path).await {
            Ok(Some(t)) => t,
            Ok(None) => return Err((StatusCode::CONFLICT, "à cette version, la fiche n'existait pas".into())),
            Err(e) if e.ends_with("is not a text file") => return Err((StatusCode::UNPROCESSABLE_ENTITY, "pas un fichier texte".into())),
            Err(e) => return Err(unreachable(e)),
        };
        let short = &full[..full.len().min(7)];
        let msg = format!("Fiche {} : retour à la version {short}\n\nWagu-Restore: {full}", r.id());
        let res = self.card_change(scope, m, &r, &msg, expect, &[], |_| Ok(Some(old.clone()))).await.map_err(|e| {
            if e.contains("changed since you read it") {
                (StatusCode::CONFLICT, "la fiche a changé depuis : rechargez".to_string())
            } else if e.starts_with("refused") {
                (StatusCode::UNPROCESSABLE_ENTITY, "refusé : cette version contient ce qui ressemble à un mot de passe, une clé ou des coordonnées bancaires".to_string())
            } else if e.starts_with("over ") {
                (StatusCode::UNPROCESSABLE_ENTITY, "cette version est trop grande pour la mémoire".to_string())
            } else {
                unreachable(e)
            }
        })?;
        tracing::info!(login = m.login, scope = ?scope, card = r.id(), commit = full, "memory card restored");
        let (status, message) = if res.ends_with(": unchanged") {
            ("unchanged", "La fiche est déjà telle qu'à cette version.".to_string())
        } else if res.contains(": proposed on ") {
            ("proposed", "Proposé : un admin de l'équipe accepte ce retour en arrière avant qu'il s'applique.".to_string())
        } else {
            ("saved", format!("La fiche est revenue à la version {short}."))
        };
        Ok(json!({ "status": status, "message": message, "id": r.id() }))
    }

    /// POST /{scope}/cards (create), /{scope}/cards/{id} (change) and
    /// /{scope}/cards/{id}/delete (§12.6, M12, lot 5): the page's editor,
    /// through `card_change` like the tools: main for one's own memory and
    /// for an admin, the card's proposal (`wagu/fiche-<login>/<id>`) for a
    /// member on the team. The server sets the id, `source: page` (a new
    /// card; a card keeps where it came from), the dates; `no_secret`,
    /// `validate` and CARDS_MAX as for the tools. A change or a delete
    /// carries `expect` (the commit the page read the card at: a change
    /// since is a 409). Skills and tasks: their body only here (a task's
    /// schedule stays on its page).
    pub(crate) async fn page_card(&self, scope: Scope, m: &Member, members: &[Member], what: PageWrite<'_>, req: PageCardReq) -> Result<Value, PageError> {
        if !self.in_cards(scope, m).await.map_err(unreachable)? {
            return Err((StatusCode::CONFLICT, "cette mémoire n'est pas en fiches".into()));
        }
        let team = scope == Scope::Team;
        let tags: Option<Vec<String>> = req.tags.as_ref().map(|v| {
            let mut out: Vec<String> = Vec::new();
            for t in v.iter().map(|t| t.trim()).filter(|t| !t.is_empty()) {
                if !out.iter().any(|o| o == t) {
                    out.push(t.to_string());
                }
            }
            out
        });
        for t in [&req.title, &req.body].into_iter().flatten() {
            no_secret(t).map_err(page_err)?;
        }
        if let Some(t) = &tags {
            no_secret(&t.join(", ")).map_err(page_err)?;
        }
        let expect = req.expect.as_deref().map(str::trim).filter(|e| !e.is_empty());
        let need_expect = || (StatusCode::BAD_REQUEST, "expect : le commit auquel la page a lu la fiche".to_string());
        let unknown = || (StatusCode::NOT_FOUND, "fiche inconnue".to_string());
        let (r, verb, res) = match what {
            PageWrite::Add => {
                let kind = req
                    .kind
                    .as_deref()
                    .and_then(Kind::parse)
                    .ok_or_else(|| (StatusCode::BAD_REQUEST, "genre : fait, préférence ou note (un skill ou une tâche se crée avec l'assistant)".to_string()))?;
                let repo = self.page_repo(scope, m);
                let files: Vec<String> = self.files(&repo, "").await.map_err(unreachable)?.files.into_iter().map(|f| f.path).collect();
                // An id a member proposes already is taken too (a branch per card).
                let proposed: Vec<String> = if team { self.branches(&repo).await.map_err(unreachable)?.into_iter().filter_map(|(b, _)| proposal_of(&b).map(|(_, r)| r.id())).collect() } else { Vec::new() };
                let d = dir(team);
                let n = files.iter().filter(|p| id_of(p, d).is_some()).count();
                if n >= CARDS_MAX {
                    return Err((StatusCode::CONFLICT, format!("Cette mémoire a déjà {n} fiches (au plus {CARDS_MAX}) : rangez ou regroupez-en d'abord.")));
                }
                let title = req.title.as_deref().unwrap_or_default().trim().to_string();
                let id = slug(&title, |x| files.iter().any(|p| *p == format!("{d}{x}.md")) || proposed.iter().any(|p| p == x));
                let mut c = Card::new(&id, &format!("{d}{id}.md"), kind, &title, req.body.as_deref().unwrap_or_default());
                c.tags = tags.unwrap_or_default();
                c.pin = req.pin.unwrap_or(false);
                c.source = Some("page".into());
                c.created = Some(today());
                c.updated = c.created.clone();
                page_check(&c).map_err(|e| (StatusCode::UNPROCESSABLE_ENTITY, e))?;
                validate(&c).map_err(|e| (StatusCode::UNPROCESSABLE_ENTITY, format!("La fiche n'est pas valide : {e}")))?;
                let text = to_text(&c);
                let r = Ref::Card(id);
                let msg = format!("Fiche ajoutée : {title}");
                let res = self
                    .card_change(scope, m, &r, &msg, None, &[], |now| match now {
                        Some(_) => Err(format!("{FR}Une fiche du même nom vient d'être écrite : rechargez la page.")),
                        None => Ok(Some(text.clone())),
                    })
                    .await;
                (r, "add", res)
            }
            PageWrite::Edit(id) => {
                let r = Ref::parse(id).map_err(|_| unknown())?;
                let expect = expect.ok_or_else(need_expect)?;
                let path = r.path(team);
                let login = (!team).then_some(m.login.as_str());
                let edit = |now: Option<&str>| -> Result<Option<String>, String> {
                    let now = now.ok_or_else(|| format!("no card {}", r.id()))?;
                    match &r {
                        Ref::Card(id) => {
                            let mut c = parse(&path, id, now);
                            // A card « à réparer » is written whole again (its raw text is its body).
                            c.broken = None;
                            if let Some(b) = &req.body {
                                c.body = Some(b.clone());
                            }
                            if let Some(t) = &req.title {
                                c.title = t.trim().to_string();
                            }
                            if let Some(k) = &req.kind {
                                c.kind = Kind::parse(k).ok_or_else(|| format!("{FR}Le genre d'une fiche : fait, préférence ou note."))?;
                            }
                            if let Some(t) = &tags {
                                c.tags = t.clone();
                            }
                            if let Some(p) = req.pin {
                                c.pin = p;
                            }
                            c.source.get_or_insert_with(|| "page".into());
                            c.updated = Some(today());
                            page_check(&c).map_err(|e| format!("{FR}{e}"))?;
                            validate(&c).map_err(|e| format!("{FR}La fiche n'est pas valide : {e}"))?;
                            Ok(Some(to_text(&c)))
                        }
                        Ref::Skill(_) | Ref::Tache(_) => {
                            if req.title.is_some() || req.kind.is_some() || req.tags.is_some() || req.pin.is_some() {
                                return Err(format!("{FR}Un skill ou une tâche : seul son texte se change ici (son nom et sa description avec l'assistant, le planning d'une tâche sur sa page)."));
                            }
                            let b = req.body.as_deref().unwrap_or_default();
                            if b.trim().is_empty() {
                                return Err(format!("{FR}Il faut un texte : ses étapes ou ses instructions."));
                            }
                            if let Ref::Tache(_) = r {
                                let t = crate::schedule::with_body(now, b).map_err(|e| format!("{FR}{e}"))?;
                                crate::schedule::check_write(&path, &t, Some(now), login, members).map_err(|e| format!("{FR}{e}"))?;
                                Ok(Some(t))
                            } else {
                                let head = match frontmatter(now) {
                                    Ok(Some((h, _))) => format!("---\n{h}---\n"),
                                    _ => String::new(),
                                };
                                Ok(Some(format!("{head}{}\n", b.trim_end())))
                            }
                        }
                    }
                };
                let msg = format!("Fiche modifiée : {}", r.id());
                let res = self.card_change(scope, m, &r, &msg, Some(expect), &[], edit).await;
                (r, "edit", res)
            }
            PageWrite::Delete(id) => {
                let r = Ref::parse(id).map_err(|_| unknown())?;
                let expect = expect.ok_or_else(need_expect)?;
                // A skill's folder goes whole (its files on main).
                let also: Vec<String> = match &r {
                    Ref::Skill(n) => self.files(&self.page_repo(scope, m), &format!("skills/{n}")).await.map_err(unreachable)?.files.into_iter().map(|f| f.path).collect(),
                    _ => Vec::new(),
                };
                let msg = format!("Fiche supprimée : {}", r.id());
                let res = self
                    .card_change(scope, m, &r, &msg, Some(expect), &also, |now| match now {
                        Some(_) => Ok(None),
                        None => Err(format!("no card {}", r.id())),
                    })
                    .await;
                (r, "delete", res)
            }
        };
        let res = res.map_err(page_err)?;
        let status = if res.ends_with(": unchanged") {
            "unchanged"
        } else if res.contains(": proposed on ") {
            "proposed"
        } else {
            "saved"
        };
        tracing::info!(login = m.login, scope = ?scope, card = r.id(), verb, status, "memory card written from the page");
        let message = match (verb, status) {
            (_, "unchanged") => "Rien n'a changé.",
            ("add", "proposed") => "Proposée : un admin de l'équipe accepte cette fiche avant qu'elle s'applique.",
            ("add", _) => "Fiche ajoutée.",
            ("edit", "proposed") => "Proposé : votre changement attend un admin de l'équipe.",
            ("edit", _) => "Fiche enregistrée.",
            (_, "proposed") => "Suppression proposée : un admin de l'équipe la confirme.",
            _ => "Fiche supprimée.",
        };
        Ok(json!({ "status": status, "message": message, "id": r.id() }))
    }

    /// A card's proposal as the page shows it (§12.4): the card on main
    /// (`before`), at the head shown (`after`) and where the branch left
    /// main (`base`, with a conflict only); `change` (added, modified,
    /// deleted), `same` (main has it already: « déjà dans la mémoire »),
    /// `conflict` (main changed the card since the branch left), `main`
    /// (the commit main was read at: « Remplacer » checks it).
    pub(crate) async fn card_proposal_view(&self, id: &str, head: &str) -> Result<Value, String> {
        let r = Ref::parse(id)?;
        let path = r.path(true);
        let org = self.org.clone();
        let (now, main) = self.read(&org, "main", &path).await?;
        let after = self.file_at(&org, head, &path).await?;
        let res = self.get("merge-base", &[("repo", &org), ("from", "main"), ("to", head)]).await?;
        let from = if res.status().is_success() { res.text().await.unwrap_or_default().trim().to_string() } else { String::new() };
        let base = if from.is_empty() { now.clone() } else { self.file_at(&org, &from, &path).await? };
        let same = now == after;
        let conflict = !same && base != now;
        let change = match (&now, &after) {
            (None, Some(_)) => "added",
            (Some(_), None) => "deleted",
            _ => "modified",
        };
        Ok(json!({
            "change": change,
            "same": same,
            "conflict": conflict,
            "main": main,
            "before": card_view(&r, &path, now.as_deref()),
            "after": card_view(&r, &path, after.as_deref()),
            "base": if conflict { card_view(&r, &path, base.as_deref()) } else { Value::Null },
        }))
    }

    /// « Remplacer par la proposition » (§12.4, a conflict): the card as the
    /// head shown (`expect`) has it, written on main in one commit (on main
    /// as read), then the branch deleted (unless it moved meanwhile: what
    /// came since stays proposed). `main_seen`: the main the page showed;
    /// the card changed there since: refused ("main changed:").
    pub(crate) async fn replace_card(&self, m: &Member, login: &str, id: &str, expect: &str, main_seen: Option<&str>) -> Result<String, String> {
        admin_only(m)?;
        let r = Ref::parse(id)?;
        let (b, head, heads) = self.proposal_at(&format!("{PROPOSAL}{login}/{}", r.id()), expect).await?;
        let main = heads.iter().find(|(n, _)| n == "main").map(|(_, c)| c.clone()).ok_or("no main")?;
        let org = self.org.clone();
        let path = r.path(true);
        let text = self.file_at(&org, &head, &path).await?;
        if let Some(seen) = main_seen.map(str::trim).filter(|s| !s.is_empty() && !main.starts_with(*s)) {
            let then = self.file_at(&org, seen, &path).await.map_err(|_| "main changed: unknown commit".to_string())?;
            if then != self.file_at(&org, &main, &path).await? {
                return Err("main changed: the card changed on main since it was shown".into());
            }
        }
        let (title, thread) = self.card_proposal_meta(&r, &head).await;
        let t = thread.map(|t| format!("\nWagu-Thread: {t}")).unwrap_or_default();
        let msg = format!("Fiche remplacée par la proposition : {} (proposition de {login})\n\nWagu-Proposal: {login}{t}", title.chars().take(160).collect::<String>());
        self.commit(&org, "main", m, &msg, vec![json!({ "path": path, "content": text })], Some(&main))
            .await
            .map_err(|e| if moved(&e) { "main changed: main moved meanwhile".to_string() } else { e })?;
        match self.post("branch-delete", json!({ "repo": org, "name": b, "expect": head })).await {
            Ok(_) => Ok(format!("replaced: {b}")),
            Err(e) if moved(&e) => Ok(format!("replaced: {b} as shown; it changed since, and those newer changes stay proposed")),
            Err(e) => Err(e),
        }
    }

    /// The title and the original thread of a card's proposal (the accept
    /// commit's message, §12.4): its card at `head`, its log's trailers.
    pub(super) async fn card_proposal_meta(&self, r: &Ref, head: &str) -> (String, Option<String>) {
        let path = r.path(true);
        let title = match (r, self.file_at(&self.org, head, &path).await) {
            (Ref::Card(id), Ok(Some(t))) => parse(&path, id, &t).title,
            // A deletion: the title main has.
            (Ref::Card(id), Ok(None)) => match self.file(&self.org, &path).await {
                Ok(Some(t)) => parse(&path, id, &t).title,
                _ => r.id(),
            },
            _ => r.id(),
        };
        let thread = match self.get("log", &[("repo", &self.org), ("range", &format!("main..{head}")), ("n", "20")]).await {
            Ok(res) => res.json::<Vec<Value>>().await.unwrap_or_default().iter().rev().find_map(|l| l.get("trailers")?.get("Wagu-Thread")?.as_str().map(str::to_string)),
            Err(_) => None,
        };
        (title, thread)
    }
}

// --------------------------------------------------------------- migration

/// The trailer of the one commit that puts a memory in cards (§12.5).
pub(crate) const MIGRATION: &str = "Wagu-Migration";
/// With it: done by itself, at a member's first message (Q4).
const AUTO: &str = "Wagu-Migration-Auto";
/// At the root of a member's repository: her migration was undone
/// (« Annuler »), not redone by itself (Q4); a migration from the page
/// removes it.
pub(crate) const ANNULE: &str = ".fiches-annule";
/// A title taken from a piece of text: at most this many characters.
const TITLE_CUT: usize = 60;
/// What makes a piece of a context.md a preference: its first words
/// (folded), a closed list, no guessing (§12.5).
const PREFERENCE: [&str; 12] = ["prefer", "toujours", "jamais", "ne pas ", "ne jamais", "ne plus ", "tutoi", "tutoy", "vouvoi", "vouvoy", "on tutoi", "on vouvoi"];

fn context_path(team: bool) -> &'static str {
    if team { "assistant/context.md" } else { "context.md" }
}

fn notes_dir(team: bool) -> &'static str {
    if team { "assistant/notes/" } else { "notes/" }
}

/// Whether a memory's files make it « in cards »: a `.md` right in its
/// cards' folder (its README.md too).
fn has_cards(paths: &[String], team: bool) -> bool {
    let d = dir(team);
    paths.iter().any(|p| p.starts_with(d) && p.ends_with(".md") && !p[d.len()..].contains('/'))
}

/// A piece of a context.md, as `split_context` cuts it: what came before
/// its text in the file (a section's heading line, a list item's marker),
/// its title, its text (never rewritten) and its kind.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Piece {
    pub lead: String,
    pub title: String,
    pub body: String,
    pub kind: Kind,
}

/// A heading that may start a section (`# ` or `## `): its level, its text.
fn heading(line: &str) -> Option<(usize, String)> {
    let t = line.trim_end();
    let n = t.chars().take_while(|c| *c == '#').count();
    let rest = &t[n..];
    ((1..=2).contains(&n) && (rest.is_empty() || rest.starts_with([' ', '\t']))).then(|| (n, rest.trim().trim_end_matches('#').trim().to_string()))
}

/// A top-level list item (`- `, `* `, `+ `, `1. `, `1) `): its marker.
fn item(line: &str) -> Option<&str> {
    let ind = line.len() - line.trim_start_matches(' ').len();
    if ind > 1 {
        return None;
    }
    let t = &line[ind..];
    if t.len() >= 2 && t.starts_with(['-', '*', '+']) && t[1..].starts_with(' ') {
        return Some(&t[..1]);
    }
    let d = t.chars().take_while(char::is_ascii_digit).count();
    ((1..=3).contains(&d) && (t[d..].starts_with(". ") || t[d..].starts_with(") "))).then(|| &t[..d + 1])
}

fn fence(line: &str) -> bool {
    let t = line.trim_start();
    t.starts_with("```") || t.starts_with("~~~")
}

/// A title from a piece's text: its first line without Markdown marks, cut
/// at a word near TITLE_CUT characters.
fn title_of(text: &str) -> String {
    let line = text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or_default();
    let clean = line.trim_start_matches('#').replace(['*', '`'], "").replace("__", "");
    let clean = clean.trim().trim_end_matches(':').trim();
    if clean.is_empty() {
        return "Sans titre".into();
    }
    if clean.chars().count() <= TITLE_CUT {
        return clean.to_string();
    }
    let cut: String = clean.chars().take(TITLE_CUT).collect();
    let cut = match cut.rfind(' ') {
        Some(i) if i > TITLE_CUT / 3 => &cut[..i],
        _ => cut.as_str(),
    };
    format!("{}…", cut.trim_end_matches([',', ';', ':', '.', ' ']))
}

fn preference(text: &str) -> bool {
    let f = fold(text.trim_start_matches(|c: char| !c.is_alphanumeric()));
    PREFERENCE.iter().any(|w| f.starts_with(w))
}

/// Lines without the blank ones at both ends, joined.
fn joined(lines: &[&str]) -> String {
    let start = lines.iter().position(|l| !l.trim().is_empty()).unwrap_or(lines.len());
    let end = lines.iter().rposition(|l| !l.trim().is_empty()).map_or(start, |i| i + 1);
    lines[start..end].join("\n").trim_end().to_string()
}

pub(crate) fn piece(lead: &str, title: &str, body: String) -> Piece {
    let title = if title.trim().is_empty() { title_of(&body) } else { title.chars().take(TITLE_MAX).collect::<String>().trim().to_string() };
    let kind = if body.chars().count() > SHORT_ADVISED {
        Kind::Note
    } else if preference(&title) || preference(&body) {
        Kind::Preference
    } else {
        Kind::Fait
    };
    Piece { lead: lead.to_string(), title, body, kind }
}

/// A paragraph outside any section: its top-level list items one by one
/// (a paragraph that starts with one), or the whole paragraph.
fn paragraph(lines: &[&str], out: &mut Vec<Piece>) {
    let text = joined(lines);
    if text.is_empty() {
        return;
    }
    if lines.first().and_then(|l| item(l)).is_none() {
        out.push(piece("", "", text));
        return;
    }
    let mut items: Vec<(String, Vec<String>)> = Vec::new();
    let mut code = false;
    for l in lines {
        match item(l).filter(|_| !code) {
            Some(marker) => {
                let at = l.find(marker).unwrap_or(0) + marker.len();
                items.push((marker.to_string(), vec![l[at..].trim_start().to_string()]));
            }
            None => items.last_mut().map(|(_, b)| b.push(l.to_string())).unwrap_or_default(),
        }
        if fence(l) {
            code = !code;
        }
    }
    for (marker, body) in items {
        let body: Vec<&str> = body.iter().map(String::as_str).collect();
        let body = joined(&body);
        if !body.is_empty() {
            out.push(piece(&marker, "", body));
        }
    }
}

/// A context.md cut in pieces, deterministic and without the model
/// (§12.5, Q3): a section (`## Titre`; `# Titre` in a file without `##`
/// that has two of them or more: a lone `# ` is the file's title) is one
/// piece titled by its heading; outside a section, each top-level list
/// item, or each paragraph. A piece over SHORT_ADVISED characters is a
/// note, one over NOTE_MAX is cut at a line into notes « (2) », « (3) »…;
/// one that starts with a word of PREFERENCE is a preference, else a fact.
/// The text is never rewritten: each piece's lead then its body, in order,
/// give the file back (but for blank space). Code blocks are never cut.
pub(crate) fn split_context(text: &str) -> Vec<Piece> {
    let text = text.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    // The sections' level (0: none).
    let (mut code, mut ones, mut twos) = (false, 0, 0);
    for line in text.lines() {
        if fence(line) {
            code = !code;
        } else if !code {
            match heading(line) {
                Some((1, _)) => ones += 1,
                Some(_) => twos += 1,
                None => {}
            }
        }
    }
    let level = if twos > 0 { 2 } else if ones > 1 { 1 } else { 0 };
    // (its heading line and title; None before the first heading), its lines.
    let mut sections: Vec<(Option<(String, String)>, Vec<&str>)> = vec![(None, Vec::new())];
    let mut code = false;
    for line in text.lines() {
        if fence(line) {
            code = !code;
        } else if !code {
            if let Some((_, h)) = heading(line).filter(|(n, _)| *n == level) {
                sections.push((Some((line.trim_end().to_string(), h)), Vec::new()));
                continue;
            }
        }
        sections.last_mut().map(|s| s.1.push(line)).unwrap_or_default();
    }
    let mut out = Vec::new();
    for (head, lines) in sections {
        match head {
            Some((line, title)) => {
                let body = joined(&lines);
                // A heading with nothing under it (a file's title): its line is the text.
                out.push(if body.is_empty() { piece("", &title, line) } else { piece(&line, &title, body) });
            }
            None => {
                let (mut para, mut code) = (Vec::new(), false);
                for l in lines {
                    if !code && l.trim().is_empty() {
                        paragraph(&para, &mut out);
                        para.clear();
                    } else if !code && heading(l).is_some() {
                        // A heading that starts no section (a file's title): alone.
                        paragraph(&para, &mut out);
                        paragraph(&[l], &mut out);
                        para.clear();
                    } else {
                        para.push(l);
                    }
                    if fence(l) {
                        code = !code;
                    }
                }
                paragraph(&para, &mut out);
            }
        }
    }
    // A piece too long even for a note: cut at a line (at a character for
    // a single line that long).
    out.into_iter()
        .flat_map(|p| {
            if p.body.len() <= NOTE_MAX {
                return vec![p];
            }
            let mut parts: Vec<String> = vec![String::new()];
            for l in p.body.split_inclusive('\n') {
                let mut l = l;
                while !l.is_empty() {
                    let last = parts.last_mut().expect("one part");
                    let room = NOTE_MAX - last.len();
                    if l.len() <= room {
                        last.push_str(l);
                        break;
                    }
                    if !last.is_empty() && l.len() <= NOTE_MAX {
                        parts.push(String::new());
                        continue;
                    }
                    let mut cut = room;
                    while !l.is_char_boundary(cut) {
                        cut -= 1;
                    }
                    last.push_str(&l[..cut]);
                    parts.push(String::new());
                    l = &l[cut..];
                }
            }
            parts
                .into_iter()
                .filter(|b| !b.trim().is_empty())
                .enumerate()
                .map(|(i, b)| Piece { lead: if i == 0 { p.lead.clone() } else { String::new() }, title: if i == 0 { p.title.clone() } else { format!("{} ({})", p.title, i + 1) }, body: b.trim_end().to_string(), kind: Kind::Note })
                .collect()
        })
        .collect()
}

/// `target` (a link's) from the folder `from`: a path of the repository
/// (None: it climbs out of it).
fn resolve(from: &str, target: &str) -> Option<String> {
    let mut parts: Vec<&str> = from.split('/').filter(|s| !s.is_empty()).collect();
    for s in target.split('/') {
        match s {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            x => parts.push(x),
        }
    }
    Some(parts.join("/"))
}

/// `to` (a path of the repository) as a relative link from the folder `from`.
fn relative(from: &str, to: &str) -> String {
    let a: Vec<&str> = from.split('/').filter(|s| !s.is_empty()).collect();
    let b: Vec<&str> = to.split('/').collect();
    let common = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let mut parts = vec![".."; a.len() - common];
    parts.extend(&b[common..]);
    parts.join("/")
}

/// A note's relative links (`](target)`), from its old folder to its new
/// one: `moved` says where a target is now (an attachment left in notes/:
/// where it was; another note: its card), None leaves the link as it is.
fn relink(text: &str, from: &str, to: &str, moved: impl Fn(&str) -> Option<String>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find("](") {
        out.push_str(&rest[..i + 2]);
        rest = &rest[i + 2..];
        let Some(end) = rest.find(')') else { break };
        let inner = &rest[..end];
        let (target, tail) = inner.split_at(inner.find(' ').unwrap_or(inner.len()));
        let (path, anchor) = target.split_at(target.find('#').unwrap_or(target.len()));
        let external = path.is_empty() || path.contains("://") || path.starts_with(['/', '<']) || path.starts_with("mailto:") || path.starts_with("tel:");
        match (!external).then(|| resolve(from, path)).flatten().and_then(|p| moved(&p)) {
            Some(new) => out.push_str(&format!("{}{anchor}{tail}", relative(to, &new))),
            None => out.push_str(inner),
        }
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

/// What a migration does (§12.5): the cards it writes, its changes for the
/// one commit (a path, its new text or None: removed), the files it
/// removes, the files it leaves as they are (« Autres fichiers »: unknown
/// files, an attachment in notes/).
#[derive(Debug, Default)]
pub(crate) struct Migration {
    pub cards: Vec<Card>,
    pub changes: Vec<(String, Option<String>)>,
    pub removed: Vec<String>,
    pub kept: Vec<String>,
}

/// The how-to of a cards' folder (not a card).
fn readme(team: bool) -> String {
    let whom = if team { "de l'équipe" } else { "de vous (vous seul les voyez)" };
    format!(
        "# Les fiches\n\nCe que l'assistant sait {whom}, une chose par fichier : une fiche. En tête de chaque fiche, entre deux lignes `---` : `kind` (fait, preference ou note), `title`, au besoin `tags` et `pin` ; puis le texte, en Markdown.\n\nL'assistant les écrit avec ses outils de fiche ; on peut aussi en écrire une à la main. Ce fichier-ci n'est pas une fiche.\n"
    )
}

/// A memory's files as cards (§12.5, deterministic, without the model):
/// each note of `notes` (path, text) becomes a `note` card under its own
/// name when it can (same text under another path, a header added: git
/// sees a rename, history follows), its relative links adjusted; the
/// `context` is cut by `split_context`, one card per piece; `files` (the
/// repository's paths) say which ids are taken and what is left as it is.
/// The cards' folder gets its README.md; a member's ANNULE goes.
pub(crate) fn migrate(team: bool, context: Option<&str>, notes: &[(String, String)], files: &[String], today: &str) -> Migration {
    let (d, nd) = (dir(team), notes_dir(team));
    let mut taken: Vec<String> = files.iter().filter_map(|p| id_of(p, d)).collect();
    let free = |taken: &[String], id: &str| !taken.iter().any(|t| t.eq_ignore_ascii_case(id));
    let mut m = Migration::default();
    let stamp = |c: &mut Card| {
        c.source = Some("migration".into());
        c.created = Some(today.to_string());
        c.updated = c.created.clone();
    };
    // Notes first: they keep their names (where each one goes).
    let mut notes = notes.to_vec();
    notes.sort();
    let mut moves: Vec<(String, String)> = Vec::new();
    for (path, _) in &notes {
        let stem = path.strip_prefix(nd).unwrap_or(path).trim_end_matches(".md").replace('/', "-");
        let id = if plain_name(&stem, ID_MAX) && !RESERVED.contains(&stem.to_ascii_lowercase().as_str()) && free(&taken, &stem) { stem } else { slug(&stem, |x| !free(&taken, x)) };
        taken.push(id.clone());
        moves.push((path.clone(), format!("{d}{id}.md")));
    }
    for ((path, text), (_, new)) in notes.iter().zip(&moves) {
        let id = id_of(new, d).unwrap_or_default();
        let from = &path[..path.rfind('/').map_or(0, |i| i + 1)];
        let text = relink(text, from, d, |p| moves.iter().find(|(o, _)| o == p).map(|(_, n)| n.clone()).or_else(|| files.iter().any(|f| f == p).then(|| p.to_string())));
        let content = match frontmatter(&text) {
            Ok(None) => {
                let mut c = parse(new, &id, &text);
                stamp(&mut c);
                c.body = Some(text.trim_start_matches(['\r', '\n']).to_string());
                to_text(&c)
            }
            // Already a card's header (written by hand), or a broken one: as it is.
            _ => text,
        };
        m.cards.push(parse(new, &id, &content));
        m.changes.push((path.clone(), None));
        m.changes.push((new.clone(), Some(content)));
        m.removed.push(path.clone());
    }
    if let Some(ctx) = context {
        for p in split_context(ctx) {
            let id = slug(&p.title, |x| !free(&taken, x));
            taken.push(id.clone());
            let path = format!("{d}{id}.md");
            let mut c = Card::new(&id, &path, p.kind, &p.title, &p.body);
            stamp(&mut c);
            m.changes.push((path, Some(to_text(&c))));
            m.cards.push(c);
        }
        m.changes.push((context_path(team).to_string(), None));
        m.removed.push(context_path(team).to_string());
    }
    if !files.iter().any(|p| p.eq_ignore_ascii_case(&format!("{d}README.md"))) {
        m.changes.push((format!("{d}README.md"), Some(readme(team))));
    }
    if !team && files.iter().any(|p| p == ANNULE) {
        m.changes.push((ANNULE.to_string(), None));
    }
    // What stays as it is: in the memory (the team's: assistant/), neither
    // moved nor of a known kind (settings, cards, skills, tasks, scripts, a README).
    let known = |p: &str| {
        let name = p.rsplit('/').next().unwrap_or(p);
        name.eq_ignore_ascii_case("README.md")
            || p.starts_with(d)
            || p == ANNULE
            || (team && (p == "assistant/assistant.toml" || p == PERMISSIONS))
            || (!team && ["skills/", "tasks/", "scripts/"].iter().any(|k| p.starts_with(k)))
    };
    m.kept = files.iter().filter(|p| (!team || p.starts_with("assistant/")) && !m.removed.contains(p) && !known(p)).cloned().collect();
    m.kept.sort();
    m
}

/// « Revenir aux fichiers » when the migration's commit cannot simply be
/// reverted (§12.5): a context.md from the facts and preferences (the
/// prompt's order, a section each, after what a context.md there holds),
/// each note (and a card « à réparer ») back in notes/ (a `# Titre` first
/// when its text does not start with it), the cards' folder emptied of its
/// `.md` files. Nothing is lost; the shape may change.
pub(crate) fn unmigrate(team: bool, cards: &[Card], context: Option<&str>, files: &[String]) -> Vec<(String, Option<String>)> {
    let (d, nd) = (dir(team), notes_dir(team));
    let short = |c: &Card| c.broken.is_none() && matches!(c.kind, Kind::Fait | Kind::Preference);
    let mut full: Vec<&Card> = cards.iter().filter(|c| short(c)).collect();
    let rank = |c: &Card| if c.pin { 0 } else if c.kind == Kind::Preference { 1 } else { 2 };
    full.sort_by(|a, b| (rank(a), &a.id).cmp(&(rank(b), &b.id)));
    let mut out = Vec::new();
    let mut ctx = context.unwrap_or_default().trim_end().to_string();
    for c in full {
        if !ctx.is_empty() {
            ctx.push_str("\n\n");
        }
        ctx.push_str(&format!("## {}\n\n{}", c.title.trim(), c.body.as_deref().unwrap_or_default().trim()));
    }
    if !ctx.is_empty() {
        ctx.push('\n');
        out.push((context_path(team).to_string(), Some(ctx)));
    }
    let mut taken: Vec<String> = files.iter().filter(|p| p.starts_with(nd)).cloned().collect();
    for c in cards.iter().filter(|c| !short(c)) {
        let mut p = format!("{nd}{}.md", c.id);
        let mut n = 2;
        while taken.contains(&p) {
            p = format!("{nd}{}-{n}.md", c.id);
            n += 1;
        }
        taken.push(p.clone());
        let body = c.body.as_deref().unwrap_or_default();
        let mut text = if c.broken.is_none() && first_line(body).as_deref() != Some(c.title.trim()) { format!("# {}\n\n{}", c.title.trim(), body.trim_start_matches(['\r', '\n'])) } else { body.to_string() };
        if !text.ends_with('\n') {
            text.push('\n');
        }
        out.push((p, Some(text)));
    }
    out.extend(files.iter().filter(|p| p.starts_with(d) && p.ends_with(".md") && !p[d.len()..].contains('/')).map(|p| (p.clone(), None)));
    out
}

/// A memory's latest migration (from its main's history).
#[derive(Clone, Debug, serde::Serialize)]
pub(crate) struct Migrated {
    pub commit: String,
    pub date: String,
    /// Done by itself at a member's first message (Q4).
    pub auto: bool,
    /// Reverted or turned back into files since.
    pub undone: bool,
}

/// A migration's plan, at the commit of main it was read at.
pub(crate) struct Plan {
    pub commit: String,
    pub m: Migration,
}

impl Memory {
    /// What a migration of this repository would do now (Err: it is in
    /// cards already, or mcp-git failed).
    async fn migration_plan(&self, repo: &str, team: bool) -> Result<Plan, String> {
        let all = self.files(repo, "").await?;
        let commit = all.commit.clone().unwrap_or_default();
        let paths: Vec<String> = all.files.iter().map(|f| f.path.clone()).collect();
        if has_cards(&paths, team) {
            return Err("already in cards".into());
        }
        let ctx = context_path(team);
        let context = if paths.iter().any(|p| p == ctx) { self.file_at(repo, &commit, ctx).await? } else { None };
        // The notes as text (a binary one stays where it is, with the attachments).
        let nd = notes_dir(team);
        let list: Vec<String> = all.files.iter().filter(|f| is_note(&f.path, nd) && f.size <= FILE_MAX as u64).map(|f| f.path.clone()).collect();
        let at = commit.as_str();
        let read: Vec<_> = futures::stream::iter(list)
            .map(|p| async move {
                let r = self.read(repo, at, &p).await;
                (p, r)
            })
            .buffer_unordered(8)
            .collect()
            .await;
        let mut notes = Vec::new();
        for (p, r) in read {
            match r {
                Ok((Some(t), _)) => notes.push((p, t)),
                Ok((None, _)) => {}
                Err(e) if e.ends_with("is not a text file") => {}
                Err(e) => return Err(e),
            }
        }
        Ok(Plan { m: migrate(team, context.as_deref(), &notes, &paths, &today()), commit })
    }

    /// The one commit of a migration, on main as the plan read it.
    async fn migration_commit(&self, repo: &str, m: &Member, plan: &Plan, auto: bool) -> Result<String, String> {
        let changes = plan.m.changes.iter().map(|(p, c)| json!({ "path": p, "content": c })).collect();
        let msg = if auto { format!("Mémoire passée en fiches (seule, au premier message)\n\n{MIGRATION}: 1\n{AUTO}: 1") } else { format!("Mémoire passée en fiches\n\n{MIGRATION}: 1") };
        self.commit(repo, "main", m, &msg, changes, Some(&plan.commit)).await?.ok_or_else(|| "nothing to change".to_string())
    }

    /// An open proposal of files (`wagu/memoire-<login>`) that touches the
    /// team's context.md or notes: the team's migration waits until it is
    /// decided (§12.4). The message for the page.
    async fn migration_blocked(&self, m: &Member) -> Result<Option<String>, String> {
        let nd = notes_dir(true);
        Ok(self.proposals(m, true).await?.iter().filter(|p| p.card.is_none()).find_map(|p| {
            p.changes
                .iter()
                .find(|(_, path)| path == context_path(true) || path.starts_with(nd))
                .map(|(_, path)| format!("une proposition de {} touche {path} : tranchez-la d'abord (Propositions), puis passez la mémoire de l'équipe en fiches", p.login))
        }))
    }

    /// Q4: a member's own memory passes in cards by itself, at her first
    /// message once the team's is in cards (before the prompt is made),
    /// unless she undid it (ANNULE). Never fails the answer: a problem is
    /// logged, and tried again at the next message.
    pub(super) async fn auto_migrate(&self, m: &Member) {
        if !enabled() {
            return;
        }
        let repo = personal(&m.login);
        let r: Result<Option<String>, String> = async {
            if self.snapshot(&self.org, context_path(true), true).await?.cards.is_none() {
                return Ok(None);
            }
            let mine = self.snapshot(&repo, context_path(false), false).await?;
            if mine.cards.is_some() || mine.commit.is_empty() || self.file(&repo, ANNULE).await?.is_some() {
                return Ok(None);
            }
            let plan = self.migration_plan(&repo, false).await?;
            self.migration_commit(&repo, m, &plan, true).await.map(Some)
        }
        .await;
        match r {
            Ok(Some(c)) => tracing::info!(login = m.login, commit = c, "personal memory passed in cards"),
            Ok(None) => {}
            Err(e) => tracing::warn!(login = m.login, "personal memory to cards: {e}"),
        }
    }

    /// A memory's latest migration: the newest commit with MIGRATION in
    /// the history of its cards' folder, undone when a later one reverts it.
    pub(crate) async fn last_migration(&self, scope: Scope, m: &Member) -> Result<Option<Migrated>, PageError> {
        let team = scope == Scope::Team;
        let repo = self.page_repo(scope, m);
        let log = self.log(&[("repo", &repo), ("rev", "main"), ("n", "100"), ("path", dir(team).trim_end_matches('/'))]).await?.unwrap_or_default();
        let t = |v: &Value, k: &str| v.get("trailers").and_then(|t| t.get(k)).and_then(Value::as_str).map(|s| s.trim().to_string());
        let s = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
        let Some(v) = log.iter().find(|v| t(v, MIGRATION).is_some()) else { return Ok(None) };
        let commit = s(v, "commit");
        let undone = log.iter().any(|x| t(x, "Wagu-Revert").is_some_and(|r| !r.is_empty() && commit.starts_with(&r)));
        Ok(Some(Migrated { date: s(v, "date"), auto: t(v, AUTO).is_some(), undone, commit }))
    }

    /// POST /{scope}/migrate (§12.5): the preview (`dry_run`: the cards it
    /// would write, the files it removes and keeps, what blocks it), or the
    /// one commit, on main as the preview showed it (`expect`). The team's
    /// by an admin, refused while a member's proposal of files touches its
    /// context.md or notes; a member's own by herself (ANNULE removed).
    pub(crate) async fn page_migrate(&self, scope: Scope, m: &Member, dry_run: bool, expect: Option<&str>) -> Result<Value, PageError> {
        let team = scope == Scope::Team;
        if team && !is_admin(m) {
            return Err((StatusCode::FORBIDDEN, "réservé aux admins de l'équipe".into()));
        }
        let repo = self.page_repo(scope, m);
        let plan = match self.migration_plan(&repo, team).await {
            Ok(p) => p,
            Err(e) if e == "already in cards" => return Err((StatusCode::CONFLICT, "cette mémoire est déjà en fiches".into())),
            Err(e) => return Err(unreachable(e)),
        };
        let blocked = if team { self.migration_blocked(m).await.map_err(unreachable)? } else { None };
        if dry_run {
            return Ok(json!({
                "scope": if team { "team" } else { "me" },
                "commit": plan.commit,
                "cards": plan.m.cards,
                "removed": plan.m.removed,
                "kept": plan.m.kept,
                "blocked": blocked,
            }));
        }
        if let Some(b) = blocked {
            return Err((StatusCode::CONFLICT, format!("Pas encore : {b}.")));
        }
        let e = expect.map(str::trim).unwrap_or_default();
        if !commit_id(e) {
            return Err((StatusCode::BAD_REQUEST, "expect : le commit de l'aperçu".into()));
        }
        let stale = || (StatusCode::CONFLICT, "la mémoire a changé depuis l'aperçu : rechargez pour voir le nouvel aperçu".to_string());
        if !plan.commit.starts_with(e) {
            return Err(stale());
        }
        let c = self.migration_commit(&repo, m, &plan, false).await.map_err(|e| if moved(&e) { stale() } else { unreachable(e) })?;
        tracing::info!(login = m.login, scope = ?scope, commit = c, cards = plan.m.cards.len(), "memory passed in cards");
        let n = plan.m.cards.len();
        Ok(json!({
            "commit": c,
            "cards": n,
            "message": format!("Mémoire passée en fiches : {n} fiche{}. « Revenir aux fichiers » la remet comme avant.", if n > 1 { "s" } else { "" }),
        }))
    }

    /// POST /{scope}/migrate/undo, « Revenir aux fichiers » (and the
    /// notice's « Annuler », §12.5): the migration's commit reverted when
    /// nothing touched the cards since (the files back byte for byte),
    /// else a context.md and notes rewritten from the cards as they are
    /// (`unmigrate`). A member's own memory then holds ANNULE: not redone
    /// by itself. The team's by an admin.
    pub(crate) async fn page_unmigrate(&self, scope: Scope, m: &Member) -> Result<Value, PageError> {
        let team = scope == Scope::Team;
        if team && !is_admin(m) {
            return Err((StatusCode::FORBIDDEN, "réservé aux admins de l'équipe".into()));
        }
        let repo = self.page_repo(scope, m);
        let d = dir(team);
        let last = self.last_migration(scope, m).await?.filter(|l| !l.undone);
        let all = self.files(&repo, "").await.map_err(unreachable)?;
        if !has_cards(&all.files.iter().map(|f| f.path.clone()).collect::<Vec<_>>(), team) {
            return Err((StatusCode::CONFLICT, "cette mémoire n'est pas en fiches".into()));
        }
        // Untouched since: the revert gives the files back as they were.
        if let Some(l) = &last {
            let since = self.log(&[("repo", &repo), ("range", &format!("{}..main", l.commit)), ("n", "1"), ("path", d.trim_end_matches('/'))]).await?.unwrap_or_default();
            if since.is_empty() {
                match self.undo(scope, m, &l.commit).await {
                    Ok((new, _, _)) => {
                        if !team {
                            self.commit(&repo, "main", m, "Mémoire : revenue aux fichiers, pas repassée en fiches toute seule", vec![json!({ "path": ANNULE, "content": "" })], Some(&new))
                                .await
                                .map_err(unreachable)?;
                        }
                        return Ok(json!({ "how": "revert", "commit": new, "message": "Revenue aux fichiers, comme avant le passage en fiches." }));
                    }
                    Err((StatusCode::CONFLICT, _)) => {}
                    Err(e) => return Err(e),
                }
            }
        }
        let all = self.files(&repo, "").await.map_err(unreachable)?;
        let commit = all.commit.clone().unwrap_or_default();
        let paths: Vec<String> = all.files.iter().map(|f| f.path.clone()).collect();
        let mut cards = Vec::new();
        for p in paths.iter().filter(|p| p.starts_with(d)) {
            let Some(id) = id_of(p, d) else { continue };
            match self.read(&repo, &commit, p).await {
                Ok((Some(t), _)) => cards.push(parse(p, &id, &t)),
                Ok((None, _)) | Err(_) => {}
            }
        }
        let ctx = context_path(team);
        let context = if paths.iter().any(|p| p == ctx) { self.file_at(&repo, &commit, ctx).await.map_err(unreachable)? } else { None };
        let mut changes: Vec<Value> = unmigrate(team, &cards, context.as_deref(), &paths).into_iter().map(|(p, c)| json!({ "path": p, "content": c })).collect();
        if !team && !paths.iter().any(|p| p == ANNULE) {
            changes.push(json!({ "path": ANNULE, "content": "" }));
        }
        let revert = last.map(|l| format!("\n\nWagu-Revert: {}", l.commit)).unwrap_or_default();
        let new = self
            .commit(&repo, "main", m, &format!("Mémoire revenue aux fichiers (depuis les fiches){revert}"), changes, Some(&commit))
            .await
            .map_err(|e| if moved(&e) { (StatusCode::CONFLICT, "la mémoire a changé entre-temps : réessayez".to_string()) } else { unreachable(e) })?
            .unwrap_or_default();
        Ok(json!({ "how": "rewrite", "commit": new, "message": "Revenue aux fichiers : un context.md et des notes refaits depuis les fiches (rien n'est perdu, la forme peut changer)." }))
    }
}

// ------------------------------------------------------------------- tools

#[derive(Deserialize, JsonSchema)]
struct CardListArgs {
    /// "me" or "team". Default: both.
    #[serde(default)]
    scope: Option<Scope>,
    /// Only this kind: fait, preference, note, skill or tache.
    #[serde(default)]
    kind: Option<String>,
    /// Only the cards with this tag.
    #[serde(default)]
    tag: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct CardReadArgs {
    /// "me" or "team".
    scope: Scope,
    /// The card's id, as in your instructions or card_list: "horaires-boutique", "skill/devis", "tache/stock".
    id: String,
    /// Team only: read it as a member's proposal has it ("wagu/fiche-ana/<id>", see memory_proposals).
    #[serde(default)]
    proposal: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct CardAddArgs {
    /// "me" (this user's, saved at once) or "team" (the whole team's: the user confirms; a member's becomes her proposal).
    scope: Scope,
    /// fait (what is true), preference (how to do: tone, format, a house rule), note (the detail of a subject), skill (a procedure) or tache (a scheduled task).
    kind: String,
    /// One line, at most 100 characters (a skill's or a task's: its name comes from it).
    title: String,
    /// What to remember (Markdown): a fact or a preference in a sentence or two; a note's detail; a skill's steps; a task's instructions.
    body: String,
    /// A few words to sort the cards (facts, preferences, notes).
    #[serde(default)]
    tags: Option<Vec<String>>,
    /// A note always in the prompt (facts and preferences are already).
    #[serde(default)]
    pin: Option<bool>,
    /// A skill: {"description": "when to use it"}. A task: {"schedule": "0 8 * * 1"} or {"at": "2026-12-18 09:00"}, and tz, owner (team), enabled, max_turns, model.
    #[serde(default)]
    fields: Option<serde_json::Map<String, Value>>,
}

#[derive(Deserialize, JsonSchema)]
struct CardEditArgs {
    /// "me" or "team" (the user confirms; a member's becomes her proposal for this card).
    scope: Scope,
    /// The card's id (card_list).
    id: String,
    /// An exact passage of the body (a skill or a task: of its file), found once, replaced by `new`.
    #[serde(default)]
    old: Option<String>,
    /// What replaces `old` (empty: the passage goes).
    #[serde(default)]
    new: Option<String>,
    /// The whole new body: needs expect (the commit card_read gave).
    #[serde(default)]
    body: Option<String>,
    /// A new title (one line).
    #[serde(default)]
    title: Option<String>,
    /// fait, preference or note (a skill or a task stays one).
    #[serde(default)]
    kind: Option<String>,
    /// The tags, all of them ([] removes them).
    #[serde(default)]
    tags: Option<Vec<String>>,
    #[serde(default)]
    pin: Option<bool>,
    /// A skill: description. A task: schedule, at, tz, owner, enabled, max_turns, model ("" removes one).
    #[serde(default)]
    fields: Option<serde_json::Map<String, Value>>,
    /// The commit card_read gave: refused if the card changed since.
    #[serde(default)]
    expect: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct CardDeleteArgs {
    /// "me" or "team" (the user confirms; a member's becomes her proposal).
    scope: Scope,
    /// The card's id (card_list); a skill's whole folder goes.
    id: String,
    /// One line saying why (the history's message).
    #[serde(default)]
    message: Option<String>,
}

impl Tools {
    /// A card tool's memory must be in cards (§12.3: per memory).
    async fn cards_only(&self, scope: Scope, m: &Member) -> Result<(), String> {
        if self.mem.in_cards(scope, m).await? {
            return Ok(());
        }
        Err(match scope {
            Scope::Team => "the team's memory is not in cards yet: use the memory_* tools on its files (assistant/context.md, assistant/notes/, skills/, tasks/)".into(),
            Scope::Me => "this user's memory is not in cards yet: use the memory_* tools on its files (context.md, notes/, skills/, tasks/)".into(),
        })
    }

    /// The memory_* tools on a memory in cards: plain files only (Q6).
    pub(super) async fn plain_only(&self, scope: Scope, m: &Member, p: &str, write: bool) -> Result<(), String> {
        if !enabled() || !card_path(scope, p, write) || !self.mem.in_cards(scope, m).await? {
            return Ok(());
        }
        Err(format!("{p}: this memory is in cards: card_read / card_add / card_edit / card_delete (the memory_* tools only change plain files there: scripts/, the files next to a SKILL.md)"))
    }

    /// Where a card comes from (`source`, set by the server): a run of a
    /// background task, or a conversation.
    fn source(trace: &Trace) -> &'static str {
        if trace.task.is_some() { "tache" } else { "conversation" }
    }
}

#[tool_router(router = card_router, vis = "pub(super)")]
impl Tools {
    #[tool(description = "List the cards of a memory in cards (\"me\", \"team\", or both): id, kind, title, tags, last change. Kinds: fait, preference, note, skill, tache.")]
    async fn card_list(&self, Extension(parts): Extension<Parts>, Parameters(a): Parameters<CardListArgs>) -> Result<String, String> {
        let m = caller(&parts)?;
        let mut out = Vec::new();
        for scope in [Scope::Me, Scope::Team].into_iter().filter(|s| a.scope.is_none_or(|x| x == *s)) {
            let name = if scope == Scope::Me { "me" } else { "team" };
            if !self.mem.in_cards(scope, &m).await? {
                out.push(format!("[{name}] not in cards yet (its files: memory_list)"));
                continue;
            }
            let PageCards { cards, more, .. } = self.mem.page_cards(scope, &m).await.map_err(|e| e.1)?;
            let kind = a.kind.as_deref().map(|k| fold(k.trim()));
            let tag = a.tag.as_deref().map(|t| fold(t.trim()));
            let mut n = 0;
            for c in cards.iter().filter(|c| kind.as_deref().is_none_or(|k| c.kind.as_str() == k)).filter(|c| tag.as_deref().is_none_or(|t| c.tags.iter().any(|x| fold(x) == t))) {
                n += 1;
                let tags = if c.tags.is_empty() { String::new() } else { format!(" · {}", c.tags.join(", ")) };
                let when = c.updated.as_deref().or(c.created.as_deref()).map(|d| format!(" · {d}")).unwrap_or_default();
                let broken = c.broken.as_deref().map(|b| format!(" (à réparer : {b})")).unwrap_or_default();
                out.push(format!("[{name}] {} ({}) {}{tags}{when}{broken}", c.id, c.kind.as_str(), c.title));
            }
            if n == 0 {
                out.push(format!("[{name}] no card{}", if kind.is_some() || tag.is_some() { " of that kind or tag" } else { "" }));
            }
            if more > 0 {
                out.push(format!("[{name}] … and {more} cards past {CARDS_MAX}, not read"));
            }
        }
        Ok(out.join("\n"))
    }

    #[tool(description = "Read a card (\"me\" or \"team\", its id): its header and body, the commit first (pass it to card_edit as expect to replace the body whole). A member's own proposal for a team card is read as proposed.")]
    async fn card_read(&self, Extension(parts): Extension<Parts>, Parameters(a): Parameters<CardReadArgs>) -> Result<String, String> {
        let m = caller(&parts)?;
        self.cards_only(a.scope, &m).await?;
        let r = Ref::parse(&a.id)?;
        let path = r.path(a.scope == Scope::Team);
        let (repo, rev) = match (a.scope, a.proposal.as_deref().map(str::trim).filter(|p| !p.is_empty())) {
            (Scope::Team, Some(p)) => (self.mem.org.clone(), proposal_branch(p)?),
            _ => {
                let (repo, b, there) = self.mem.card_target(a.scope, &m, &r).await?;
                (repo, if there { b } else { "main".into() })
            }
        };
        let note = if rev == "main" { String::new() } else { format!(", as proposed on {rev}, not in the team's memory yet") };
        match self.mem.read(&repo, &rev, &path).await? {
            (Some(t), _) if t.len() > FILE_MAX => Err(format!("card {} is over {} KiB", r.id(), FILE_MAX / 1024)),
            (Some(t), at) => Ok(format!("[commit {at}: card {} ({path}){note}; to replace its body whole, give it to card_edit as expect]\n{t}", r.id())),
            (None, _) => Err(format!("no card {} (card_list)", r.id())),
        }
    }

    #[tool(description = "Remember something as a new card. \"me\": what you keep about this user, saved at once, without asking (a preference, a habit, a fact about their work). \"team\": what holds for the whole team, after the user confirms; from a member it becomes her proposal for that card. kind: fait, preference or note (title + body), skill (title: its name, fields.description, body: the steps) or tache (a scheduled task: fields.schedule or fields.at, owner for the team's; body: the instructions). The server sets the id, the dates, the source.")]
    async fn card_add(&self, Extension(parts): Extension<Parts>, meta: RequestMetaObject, Parameters(a): Parameters<CardAddArgs>) -> Result<String, String> {
        let m = caller(&parts)?;
        self.cards_only(a.scope, &m).await?;
        let team = a.scope == Scope::Team;
        let trace = self.trace(&m, &meta);
        no_secret(&a.title)?;
        no_secret(&a.body)?;
        let repo = self.repo(a.scope, &m);
        let files: Vec<String> = self.mem.files(&repo, "").await?.files.into_iter().map(|f| f.path).collect();
        // An id another member proposes already is taken too (a branch per card).
        let proposed: Vec<String> = if team { self.mem.branches(&repo).await?.into_iter().filter_map(|(b, _)| proposal_of(&b).map(|(_, r)| r.id())).collect() } else { Vec::new() };
        let fields = field_values(&a.fields);
        let (r, text, card) = match fold(a.kind.trim()).as_str() {
            "skill" => {
                if let Some((k, _)) = fields.iter().find(|(k, _)| k != "description") {
                    return Err(format!("fields.{k}: a skill takes description"));
                }
                let name = slug(&a.title, |n| files.iter().any(|p| p.starts_with(&format!("skills/{n}/"))) || proposed.contains(&format!("skill/{n}")));
                let d = fields.iter().find(|(k, _)| k == "description").map(|(_, v)| v.clone()).unwrap_or_default();
                let t = skill_text(&name, &d, &a.body)?;
                (Ref::Skill(name), t, None)
            }
            "tache" | "task" => {
                let name = slug(&a.title, |n| files.iter().any(|p| *p == format!("tasks/{n}.md")) || proposed.contains(&format!("tache/{n}")));
                let t = task_text(&a.title, &fields, &a.body)?;
                (Ref::Tache(name), t, None)
            }
            k => {
                let kind = Kind::parse(k).ok_or_else(|| format!("kind {k:?}: fait, preference, note, skill or tache"))?;
                if !fields.is_empty() {
                    return Err("fields: for a skill or a task only (a card has title, body, tags, pin)".into());
                }
                let d = dir(team);
                let n = files.iter().filter(|p| id_of(p, d).is_some()).count();
                if n >= CARDS_MAX {
                    return Err(format!("{n} cards already (at most {CARDS_MAX}): tidy up or group some (card_edit, card_delete) first"));
                }
                let id = slug(&a.title, |n| files.iter().any(|p| *p == format!("{d}{n}.md")) || proposed.iter().any(|p| p == n));
                let mut c = Card::new(&id, &format!("{d}{id}.md"), kind, a.title.trim(), &a.body);
                c.tags = a.tags.clone().unwrap_or_default().into_iter().map(|t| t.trim().to_string()).filter(|t| !t.is_empty()).collect();
                c.pin = a.pin.unwrap_or(false);
                c.source = Some(Self::source(&trace).into());
                c.thread = trace.thread.map(|t| t.to_string());
                c.created = Some(today());
                c.updated = c.created.clone();
                validate(&c)?;
                (Ref::Card(id), to_text(&c), Some(c))
            }
        };
        if let Ref::Tache(_) = r {
            let login = (!team).then_some(m.login.as_str());
            crate::schedule::check_write(&r.path(team), &text, None, login, &self.app.members.get())?;
        }
        let msg = message(None, format!("Fiche ajoutée : {}", a.title.trim()), &trace);
        let res = self
            .mem
            .card_change(a.scope, &m, &r, &msg, None, &[], |now| match now {
                Some(_) => Err(format!("card {} was just written by someone else: card_list, then card_edit", r.id())),
                None => Ok(Some(text.clone())),
            })
            .await?;
        let advice = card.as_ref().and_then(advice).map(|w| format!("\nwarning: {w}, in this same answer")).unwrap_or_default();
        Ok(format!("{res}\ncard: {}:{}{advice}", if team { "team" } else { "me" }, r.id()))
    }

    #[tool(description = "Change a card (\"me\" or \"team\", its id): an exact passage (old → new; the rest kept even if it changed meanwhile), or the whole body (body, with expect: the commit card_read gave), and/or its title, kind (fait, preference, note), tags, pin; a skill's description, a task's schedule/at/tz/owner/enabled/max_turns (fields). \"team\": after the user confirms; from a member it becomes her proposal for that card.")]
    async fn card_edit(&self, Extension(parts): Extension<Parts>, meta: RequestMetaObject, Parameters(a): Parameters<CardEditArgs>) -> Result<String, String> {
        let m = caller(&parts)?;
        self.cards_only(a.scope, &m).await?;
        let team = a.scope == Scope::Team;
        let r = Ref::parse(&a.id)?;
        let trace = self.trace(&m, &meta);
        for t in [&a.new, &a.body, &a.title].into_iter().flatten() {
            no_secret(t)?;
        }
        if let Some(t) = &a.tags {
            no_secret(&t.join(", "))?;
        }
        if a.old.is_some() && a.body.is_some() {
            return Err("old/new or body, not both".into());
        }
        if a.body.is_some() && a.expect.as_deref().is_none_or(|e| e.trim().is_empty()) {
            return Err("body replaces the whole body: read the card first (card_read) and pass the commit it gives as expect, or change a passage with old/new".into());
        }
        let fields = field_values(&a.fields);
        let members = self.app.members.get();
        let login = (!team).then_some(m.login.as_str());
        let path = r.path(team);
        let edit = |now: Option<&str>| -> Result<Option<String>, String> {
            let now = now.ok_or_else(|| format!("no card {} (card_list)", r.id()))?;
            let swap = |t: &str| match &a.old {
                Some(old) => replace_once(t, old, a.new.as_deref().unwrap_or_default()).map_err(|e| e.replace("memory_read", "card_read")),
                None => Ok(t.to_string()),
            };
            match &r {
                Ref::Card(id) => {
                    let mut c = parse(&path, id, now);
                    if let Some(why) = c.broken.clone().filter(|_| a.body.is_none()) {
                        return Err(format!("card {id} is « à réparer » ({why}): rewrite it whole (title, kind, body with expect)"));
                    }
                    if !fields.is_empty() {
                        return Err("fields: for a skill or a task only".into());
                    }
                    c.broken = None;
                    c.body = Some(match &a.body {
                        Some(b) => b.clone(),
                        None => swap(c.body.as_deref().unwrap_or_default())?,
                    });
                    if let Some(t) = &a.title {
                        c.title = t.trim().to_string();
                    }
                    if let Some(k) = &a.kind {
                        c.kind = Kind::parse(k).ok_or_else(|| format!("kind {k:?}: a card stays fait, preference or note (a skill or a task is another card)"))?;
                    }
                    if let Some(t) = &a.tags {
                        c.tags = t.iter().map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect();
                    }
                    if let Some(p) = a.pin {
                        c.pin = p;
                    }
                    c.source.get_or_insert_with(|| Self::source(&trace).into());
                    if let Some(th) = trace.thread {
                        c.thread = Some(th.to_string());
                    }
                    c.updated = Some(today());
                    validate(&c)?;
                    Ok(Some(to_text(&c)))
                }
                Ref::Skill(_) => {
                    if a.title.is_some() || a.kind.is_some() || a.tags.is_some() || a.pin.is_some() {
                        return Err("a skill's name is its id and its kind stays skill: change its description (fields) or its steps (old/new, body)".into());
                    }
                    let mut t = swap(now)?;
                    if let Some(b) = &a.body {
                        let head = match frontmatter(&t) {
                            Ok(Some((h, _))) => format!("---\n{h}---\n"),
                            _ => String::new(),
                        };
                        t = format!("{head}{}\n", b.trim_end());
                    }
                    for (k, v) in &fields {
                        if k != "description" {
                            return Err(format!("fields.{k}: a skill takes description"));
                        }
                        t = set_key(&t, "description", Some(v.trim()).filter(|v| !v.is_empty()))?;
                    }
                    Ok(Some(t))
                }
                Ref::Tache(_) => {
                    if a.kind.is_some() || a.tags.is_some() || a.pin.is_some() {
                        return Err("a task's kind stays tache: change its instructions (old/new, body), title or fields".into());
                    }
                    let mut t = swap(now)?;
                    if let Some(b) = &a.body {
                        t = crate::schedule::with_body(&t, b)?;
                    }
                    if let Some(title) = &a.title {
                        t = set_key(&t, "title", Some(title.trim()))?;
                    }
                    for (k, v) in &fields {
                        if !TASK_KEYS.contains(&k.as_str()) {
                            return Err(format!("fields.{k}: a task takes {}", TASK_KEYS.join(", ")));
                        }
                        let v = Some(v.trim()).filter(|v| !v.is_empty());
                        // A recurring schedule or a one-off, not both.
                        match k.as_str() {
                            "schedule" if v.is_some() => t = set_key(&t, "at", None)?,
                            "at" if v.is_some() => t = set_key(&t, "schedule", None)?,
                            _ => {}
                        }
                        t = set_key(&t, k, v)?;
                    }
                    crate::schedule::check_write(&path, &t, Some(now), login, &members)?;
                    Ok(Some(t))
                }
            }
        };
        let msg = message(None, format!("Fiche modifiée : {}", r.id()), &trace);
        let res = self.mem.card_change(a.scope, &m, &r, &msg, a.expect.as_deref(), &[], edit).await?;
        Ok(format!("{res}\ncard: {}:{}", if team { "team" } else { "me" }, r.id()))
    }

    #[tool(description = "Delete a card (\"me\" or \"team\", its id; a skill: its whole folder). \"team\": after the user confirms; from a member it becomes her proposal for that card.")]
    async fn card_delete(&self, Extension(parts): Extension<Parts>, meta: RequestMetaObject, Parameters(a): Parameters<CardDeleteArgs>) -> Result<String, String> {
        let m = caller(&parts)?;
        self.cards_only(a.scope, &m).await?;
        let r = Ref::parse(&a.id)?;
        // The message stays in the history (and on GitHub for the team's).
        no_secret(a.message.as_deref().unwrap_or_default())?;
        let msg = message(a.message.as_deref(), format!("Fiche supprimée : {}", r.id()), &self.trace(&m, &meta));
        // A skill's folder goes whole (its files on main: a card's branch
        // only ever changes its SKILL.md).
        let also: Vec<String> = match &r {
            Ref::Skill(n) => self.mem.files(&self.repo(a.scope, &m), &format!("skills/{n}")).await?.files.into_iter().map(|f| f.path).collect(),
            _ => Vec::new(),
        };
        let res = self
            .mem
            .card_change(a.scope, &m, &r, &msg, None, &also, |now| match now {
                Some(_) => Ok(None),
                None => Err(format!("no card {} (card_list)", r.id())),
            })
            .await?;
        // A task deleted: its shares go now (#44; a member's proposal
        // leaves the file there, and its shares).
        if let Ref::Tache(_) = &r {
            crate::schedule::forget_task_shares_now(&self.app, (a.scope == Scope::Me).then_some(m.login.as_str()), &r.path(a.scope == Scope::Team)).await;
        }
        Ok(format!("{res}\ncard deleted: {}", r.id()))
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

    #[test]
    fn page_editor_checks_and_views() {
        // The page's words are French (validate's are the model's).
        let ok = Card::new("tva", "fiches/tva.md", Kind::Fait, "TVA", "8,1 %");
        assert!(page_check(&ok).is_ok());
        let bad = |f: &dyn Fn(&mut Card)| {
            let mut c = ok.clone();
            f(&mut c);
            page_check(&c).unwrap_err()
        };
        assert!(bad(&|c| c.title = " ".into()).contains("Il faut un titre"));
        assert!(bad(&|c| c.title = "t".repeat(101)).contains("100 caractères"));
        assert!(bad(&|c| c.body = Some(" ".into())).contains("Il faut un texte"));
        assert!(bad(&|c| c.body = Some("x".repeat(SHORT_MAX + 1))).contains("faites-en une note"));
        assert!(bad(&|c| c.tags = vec!["a,b".into()]).contains("sans virgule"));
        assert!(bad(&|c| c.tags = (0..13).map(|i| i.to_string()).collect()).contains("12 étiquettes"));
        // card_change's refusals, said for people.
        assert_eq!(page_err(format!("{FR}Le genre.")), (StatusCode::UNPROCESSABLE_ENTITY, "Le genre.".to_string()));
        assert_eq!(page_err("card x changed since you read it: …".into()).0, StatusCode::CONFLICT);
        assert_eq!(page_err("refused: this looks like a key".into()).0, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(page_err("no card x".into()).0, StatusCode::NOT_FOUND);
        // A proposal's views: a card's fields and body; a skill's name and body.
        let v = card_view(&Ref::Card("horaires".into()), "assistant/fiches/horaires.md", Some(HORAIRES));
        assert_eq!((v["kind"].as_str(), v["title"].as_str(), v["tags"][1].as_str(), v["pin"].as_bool()), (Some("fait"), Some("Horaires de la boutique"), Some("clients"), Some(false)));
        assert!(v["body"].as_str().unwrap().starts_with("Du mardi"));
        let s = card_view(&Ref::Skill("devis".into()), "skills/devis/SKILL.md", Some("---\nname: devis\ndescription: Un devis\n---\n\n1. Étapes\n"));
        assert_eq!((s["kind"].as_str(), s["title"].as_str(), s["body"].as_str()), (Some("skill"), Some("devis"), Some("1. Étapes\n")));
        assert!(card_view(&Ref::Card("x".into()), "fiches/x.md", None).is_null());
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
        assert!(block.contains("Titre seulement (le budget du prompt est plein ; le détail avec card_read, son id) :\n- [f2] (fait) Titre f2\n- [f3] (fait) Titre f3\n- [f4] (fait) Titre f4"), "{block}");
        assert!(!block.contains("[f2] Titre f2 : "));
        // Nothing fits: titles only. And the index's own cut (60 lines).
        let many = CardSet { cards: (0..70).map(|i| card(&format!("f{i:02}"), Kind::Fait, false, "x")).collect(), more: 0 };
        let (block, _) = render(&many, "à Ana", false, 0);
        assert!(block.starts_with("Titre seulement") && block.ends_with("- … et 10 de plus (coupé : card_list, dossier fiches/)"), "{block}");
        // A big one first stops the next ones too: a stable cut.
        let mut v = vec![card("a", Kind::Fait, false, &"x".repeat(500))];
        v.push(card("b", Kind::Fait, false, "petit"));
        let (block, _) = render(&CardSet { cards: v, more: 0 }, "à Ana", false, 100);
        assert!(block.contains("- [a] (fait) Titre a\n- [b] (fait) Titre b"), "{block}");
    }

    #[test]
    fn budget_gauge() {
        // The page's gauge says what the prompt does: same cut, same order.
        let mut v: Vec<Card> = (0..5).map(|i| card(&format!("f{i}"), Kind::Fait, false, &"x".repeat(100))).collect();
        v.push(card("n", Kind::Note, false, "une note"));
        let set = CardSet { cards: v, more: 0 };
        assert_eq!(budget(&set, "", 250), Budget { used: 238, max: 250, legacy: 0, titles: vec!["f2".into(), "f3".into(), "f4".into()] });
        // A context.md left there counts first (trimmed), then one card fits.
        assert_eq!(budget(&set, "  ctx  \n", 130), Budget { used: 122, max: 130, legacy: 3, titles: vec!["f1".into(), "f2".into(), "f3".into(), "f4".into()] });
        // Bigger than the budget: all of it, nothing in full.
        let b = budget(&set, &"c".repeat(400), 250);
        assert!(b.used == 250 && b.legacy == 250 && b.titles.len() == 5, "{b:?}");
    }

    #[test]
    fn refs_and_branches() {
        assert_eq!(Ref::parse("horaires-boutique").unwrap().path(true), "assistant/fiches/horaires-boutique.md");
        assert_eq!(Ref::parse("tva.md").unwrap().path(false), "fiches/tva.md");
        assert_eq!(Ref::parse("skill/devis").unwrap().path(true), "skills/devis/SKILL.md");
        assert_eq!(Ref::parse(" tache/stock ").unwrap(), Ref::Tache("stock".into()));
        assert_eq!(Ref::parse("tache/stock").unwrap().path(false), "tasks/stock.md");
        // A card written by hand keeps its spelling.
        assert_eq!(Ref::parse("Idees_2").unwrap().id(), "Idees_2");
        for bad in ["", "README", "a/b", "../x", ".cache", "skill/", "skill/a/b", "tache/a b", "a,b", "x y"] {
            assert!(Ref::parse(bad).is_err(), "{bad:?}");
        }
        assert_eq!(proposal_of("wagu/fiche-ana/horaires"), Some(("ana".into(), Ref::Card("horaires".into()))));
        assert_eq!(proposal_of("wagu/fiche-ana/skill/devis"), Some(("ana".into(), Ref::Skill("devis".into()))));
        for b in ["wagu/fiche-ana", "wagu/fiche-/x", "wagu/memoire-ana", "wagu/fiche-a b/x", "wagu/fiche-ana/a/b"] {
            assert_eq!(proposal_of(b), None, "{b}");
        }
        // memory.rs: memory_read / memory_accept take a card's branch too.
        assert_eq!(super::super::proposal_branch(" wagu/fiche-ana/tache/stock ").unwrap(), "wagu/fiche-ana/tache/stock");
        assert!(super::super::proposal_branch("wagu/fiche-ana/../x").is_err());
        assert_eq!(super::super::proposal_branch("ana").unwrap(), "wagu/memoire-ana");
    }

    #[test]
    fn card_paths_for_memory_tools() {
        // Q6: in a memory in cards, memory_* write plain files only.
        for p in ["fiches/x.md", "context.md", "notes/a.md", "skills/devis/SKILL.md", "tasks/stock.md"] {
            assert!(card_path(Scope::Me, p, true), "{p}");
        }
        for p in ["scripts/a.sh", "skills/devis/modele.md", "autre.md", "assistant/context.md"] {
            assert!(!card_path(Scope::Me, p, true), "{p}");
        }
        for p in ["assistant/fiches/x.md", "assistant/context.md", "assistant/notes/a.md", "skills/a/SKILL.md", "tasks/t.md"] {
            assert!(card_path(Scope::Team, p, true), "{p}");
        }
        assert!(!card_path(Scope::Team, "scripts/x.py", true) && !card_path(Scope::Team, "context.md", true));
        // Read: a context.md or a note left there after the migration is read.
        assert!(!card_path(Scope::Me, "context.md", false) && !card_path(Scope::Team, "assistant/notes/a.md", false));
        assert!(card_path(Scope::Me, "fiches/x.md", false) && card_path(Scope::Team, "skills/a/SKILL.md", false));
        // Without the flag (tests): the path as it is.
        assert_eq!(search_name("me", "fiches/x.md"), "fiches/x.md");
        assert_eq!(search_name("common", "devis/SKILL.md"), "devis/SKILL.md");
    }

    #[test]
    fn skill_and_task_files() {
        let s = skill_text("devis", "Faire un devis", "1. Lire.\n2. Écrire.\n\n").unwrap();
        assert_eq!(s, "---\nname: devis\ndescription: Faire un devis\n---\n1. Lire.\n2. Écrire.\n");
        assert_eq!(skill_meta("skills/devis/SKILL.md", &s).description, "Faire un devis");
        assert!(skill_text("devis", "", "x").unwrap_err().contains("description"));
        assert!(skill_text("devis", "d", " ").unwrap_err().contains("steps"));
        let f = vec![("schedule".to_string(), "0 8 * * 1".to_string()), ("owner".into(), "ana".into())];
        let t = task_text("Relevé du lundi", &f, "Lis les mails.").unwrap();
        assert_eq!(t, "---\ntitle: Relevé du lundi\nschedule: 0 8 * * 1\nowner: ana\n---\nLis les mails.\n");
        let d = crate::schedule::parse("tasks/releve.md", &t, None).unwrap();
        assert_eq!((d.title.as_str(), d.owner.as_str()), ("Relevé du lundi", "ana"));
        assert!(task_text("x", &[("color".into(), "red".into())], "b").unwrap_err().contains("fields.color"));
        // set_key: replace, add, remove; other lines (a comment) kept.
        let h = "---\nschedule: 0 8 * * 1\n# note\nowner: ana\n---\nCorps.\n";
        assert_eq!(set_key(h, "owner", Some("max")).unwrap(), "---\nschedule: 0 8 * * 1\n# note\nowner: max\n---\nCorps.\n");
        assert_eq!(set_key(h, "enabled", Some("false")).unwrap(), "---\nschedule: 0 8 * * 1\n# note\nowner: ana\nenabled: false\n---\nCorps.\n");
        assert_eq!(set_key(h, "schedule", None).unwrap(), "---\n# note\nowner: ana\n---\nCorps.\n");
        assert!(set_key("pas d'en-tête", "a", Some("b")).is_err());
        let v = field_values(&Some(serde_json::from_value(json!({"enabled": false, "max_turns": 12, "tz": "Europe/Zurich"})).unwrap()));
        assert!(v.contains(&("enabled".into(), "false".into())) && v.contains(&("max_turns".into(), "12".into())));
    }

    #[test]
    fn howto_follows_each_memory() {
        let both = howto("Ana", true, true, "Ana est admin.");
        assert!(both.contains("card_add") && both.contains("card_edit") && both.contains("card_read") && !both.contains("memory_append"), "{both}");
        assert!(both.contains("en fiches (fiches/<id>.md)") && both.contains("en fiches (assistant/fiches/<id>.md)") && both.contains("Ana est admin."));
        // The team's not in cards yet: its files and the memory_* tools.
        let mixed = howto("Ana", false, true, "Ana n'est pas admin.");
        assert!(mixed.contains("encore en fichiers : assistant/context.md") && mixed.contains("en fiches (fiches/<id>.md)"), "{mixed}");
        // memory_append is not listed with the flag (Q6): memory_edit adds.
        assert!(!mixed.contains("memory_append") && mixed.contains("Pour ajouter, memory_edit"), "{mixed}");
    }

    /// The new team's template in cards (template/workspace/assistant/fiches,
    /// wgd keeps it for `memory = "cards"`): its README is the one the
    /// migration writes, its card a short fact.
    #[test]
    fn template_in_cards() {
        assert_eq!(include_str!("../../template/workspace/assistant/fiches/README.md"), readme(true));
        let t = include_str!("../../template/workspace/assistant/fiches/l-equipe.md").replace("{{WGD_CUSTOMER_NAME}}", "La Goutte d'Or");
        let c = parse("assistant/fiches/l-equipe.md", "l-equipe", &t);
        assert!(c.broken.is_none() && c.kind == Kind::Fait && c.title == "La Goutte d'Or en bref", "{c:?}");
        assert!(c.body.as_deref().is_some_and(|b| b.contains("métier") && b.len() <= 600));
        let files = ["assistant/fiches/README.md".to_string(), "assistant/fiches/l-equipe.md".to_string()];
        assert!(has_cards(&files, true));
    }

    /// The pieces, lead then body, give the text back (but for blank space).
    fn recovered(pieces: &[Piece], text: &str) {
        let back = pieces.iter().map(|p| format!("{} {}", p.lead, p.body)).collect::<Vec<_>>().join(" ");
        assert_eq!(collapse(&back), collapse(text));
    }

    const CONTEXT: &str = "# Contexte de l'atelier\n\nL'Atelier fait des bijoux en argent,\nà Genève.\n\n- Tutoie Ana, toujours.\n- Livraison le vendredi\n  (sauf en août).\n1. Préfère les mails courts.\n\n## Horaires\n\nDu mardi au samedi.\n\n```\n# pas un titre\n\n- pas un élément\n```\n\n## Préférences\n\n- Jamais de démarchage.\n##Pas-un-titre\n";

    #[test]
    fn context_split_in_pieces() {
        let p = split_context(CONTEXT);
        let got: Vec<(&str, &str, Kind)> = p.iter().map(|p| (p.lead.as_str(), p.title.as_str(), p.kind)).collect();
        // Before the first section: the file's title, each paragraph, each
        // top-level item (with its continuation lines); then the sections.
        assert_eq!(
            got,
            vec![
                ("", "Contexte de l'atelier", Kind::Fait),
                ("", "L'Atelier fait des bijoux en argent,", Kind::Fait),
                ("-", "Tutoie Ana, toujours.", Kind::Preference),
                ("-", "Livraison le vendredi", Kind::Fait),
                ("1.", "Préfère les mails courts.", Kind::Preference),
                ("## Horaires", "Horaires", Kind::Fait),
                ("## Préférences", "Préférences", Kind::Preference),
            ]
        );
        assert_eq!((p[0].body.as_str(), p[1].body.as_str(), p[3].body.as_str()), ("# Contexte de l'atelier", "L'Atelier fait des bijoux en argent,\nà Genève.", "Livraison le vendredi\n  (sauf en août)."));
        // A code block is never cut, a heading in it not one; `##x` is no heading.
        assert!(p[5].body.contains("```\n# pas un titre\n\n- pas un élément\n```"), "{:?}", p[5]);
        assert_eq!(p[6].body, "- Jamais de démarchage.\n##Pas-un-titre");
        recovered(&p, CONTEXT);
        // A lone `# ` is a title: the list under it cut item by item; two
        // of them (and no `##`): sections.
        let p = split_context("# Ana\n- Préfère le matin.\n- Habite Genève.\n");
        assert_eq!(p.iter().map(|p| (p.lead.as_str(), p.body.as_str())).collect::<Vec<_>>(), [("", "# Ana"), ("-", "Préfère le matin."), ("-", "Habite Genève.")]);
        let p = split_context("# Horaires\nLe matin.\n# Ventes\n- Beaucoup.\n- En ligne.\n");
        assert_eq!(p.iter().map(|p| (p.title.as_str(), p.body.as_str())).collect::<Vec<_>>(), [("Horaires", "Le matin."), ("Ventes", "- Beaucoup.\n- En ligne.")]);
        // A heading with nothing under it: its line is the text. Empty, CRLF, BOM.
        let p = split_context("\u{feff}## Titre seul\r\n## Ventes\r\nBeaucoup.\r\n");
        assert_eq!((p[0].title.as_str(), p[0].body.as_str(), p[1].body.as_str()), ("Titre seul", "## Titre seul", "Beaucoup."));
        assert!(split_context(" \n\n").is_empty());
    }

    #[test]
    fn context_long_pieces() {
        // Over 600 characters: a note; a long first line: a title cut at a word.
        let long = format!("Les fournisseurs habituels de l'atelier, avec leurs délais et leurs conditions : {}", "argent, ".repeat(80));
        let p = split_context(&format!("{long}\n\nCourt.\n"));
        assert_eq!((p[0].kind, p[1].kind), (Kind::Note, Kind::Fait));
        assert_eq!(p[0].title, "Les fournisseurs habituels de l'atelier, avec leurs délais…");
        assert!(p[0].title.chars().count() <= TITLE_CUT + 1);
        // Over NOTE_MAX: cut at a line, « (2) »…, nothing lost.
        let line = format!("{}\n", "x".repeat(1000));
        let huge = format!("## Archives\n{}", line.repeat(150));
        let p = split_context(&huge);
        assert_eq!(p.iter().map(|p| p.title.as_str()).collect::<Vec<_>>(), ["Archives", "Archives (2)", "Archives (3)"]);
        assert!(p.iter().all(|p| p.body.len() <= NOTE_MAX && p.kind == Kind::Note && p.body.lines().all(|l| l.len() == 1000)));
        recovered(&p, &huge);
        // One line longer than a note: cut at a character.
        let one = "é".repeat(NOTE_MAX);
        let p = split_context(&one);
        assert_eq!(p.len(), 2);
        assert_eq!(p.iter().map(|p| p.body.as_str()).collect::<String>(), one);
        // Every card it gives may be written.
        for p in split_context(CONTEXT) {
            assert!(validate(&Card::new("x", "fiches/x.md", p.kind, &p.title, &p.body)).is_ok(), "{p:?}");
        }
    }

    #[test]
    fn migration_of_a_memory() {
        let files: Vec<String> = ["context.md", "notes/fournisseurs.md", "notes/Idées-2.md", "notes/sous/skill.md", "notes/README.md", "notes/plan.pdf", "skills/devis/SKILL.md", "tasks/stock.md", "scripts/x.sh", "photo.jpg", "fiches/tutoyer-ana.md.bak", ".fiches-annule"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let notes = vec![
            ("notes/fournisseurs.md".to_string(), "# Fournisseurs\nVoir [le plan](plan.pdf \"Plan\"), [les idées](./Idées-2.md#haut), [ailleurs](https://x.ch/a.md) et [le devis](../skills/devis/SKILL.md).\n".to_string()),
            ("notes/Idées-2.md".to_string(), "\n## Idées\nUn livre.\n".to_string()),
            ("notes/sous/skill.md".to_string(), "---\nkind: note\ntitle: Déjà une fiche\ncouleur: bleu\n---\nTexte.\n".to_string()),
        ];
        let m = migrate(false, Some("- Tutoie Ana.\n- Tutoie Ana.\n"), &notes, &files, "2026-12-12");
        let ids: Vec<&str> = m.cards.iter().map(|c| c.id.as_str()).collect();
        // Notes keep their names (a reserved or unsafe one gets a slug), then the context's pieces.
        assert_eq!(ids, ["idees-2", "fournisseurs", "sous-skill", "tutoie-ana", "tutoie-ana-2"]);
        let text = |p: &str| m.changes.iter().find(|(x, _)| x == p).and_then(|(_, t)| t.clone()).unwrap_or_else(|| panic!("{p}"));
        // A note: its text unchanged under a header, its links from its new folder.
        assert_eq!(
            text("fiches/fournisseurs.md"),
            "---\nkind: note\ntitle: Fournisseurs\nsource: migration\ncreated: 2026-12-12\nupdated: 2026-12-12\n---\n# Fournisseurs\nVoir [le plan](../notes/plan.pdf \"Plan\"), [les idées](idees-2.md#haut), [ailleurs](https://x.ch/a.md) et [le devis](../skills/devis/SKILL.md).\n"
        );
        assert_eq!(text("fiches/idees-2.md"), "---\nkind: note\ntitle: Idées\nsource: migration\ncreated: 2026-12-12\nupdated: 2026-12-12\n---\n## Idées\nUn livre.\n");
        // One with a header already: moved as it is (its unknown key too).
        assert_eq!(text("fiches/sous-skill.md"), notes[2].1);
        assert_eq!(text("fiches/tutoie-ana.md"), "---\nkind: preference\ntitle: Tutoie Ana.\nsource: migration\ncreated: 2026-12-12\nupdated: 2026-12-12\n---\nTutoie Ana.\n");
        assert!(m.cards.iter().all(|c| c.source.as_deref() == Some("migration") || c.id == "sous-skill"));
        // Read back as written; the context's pieces valid.
        for c in &m.cards {
            let back = parse(&c.path, &c.id, &text(&c.path));
            assert_eq!((back.kind, &back.title, back.broken.as_deref()), (c.kind, &c.title, None));
            if c.kind != Kind::Note {
                assert!(validate(c).is_ok());
            }
        }
        // Removed: the context and the notes; the README written; ANNULE gone.
        assert_eq!(m.removed, ["notes/Idées-2.md", "notes/fournisseurs.md", "notes/sous/skill.md", "context.md"]);
        assert!(m.changes.contains(&("context.md".into(), None)) && m.changes.contains(&(ANNULE.into(), None)));
        assert!(text("fiches/README.md").starts_with("# Les fiches\n"));
        assert!(has_cards(&m.changes.iter().filter(|(_, t)| t.is_some()).map(|(p, _)| p.clone()).collect::<Vec<_>>(), false));
        // Untouched and listed: the attachment, an unknown file, an odd one in fiches/ not.
        assert_eq!(m.kept, ["notes/plan.pdf", "photo.jpg"]);
        // The team's: under assistant/, the website not listed; a README there already kept.
        let tf: Vec<String> = ["assistant/context.md", "assistant/assistant.toml", "assistant/permissions.toml", "assistant/notes/a.md", "assistant/fiches/README.md", "assistant/logo.svg", "sites/main/hugo.toml"].iter().map(|s| s.to_string()).collect();
        let t = migrate(true, Some("Une boutique.\n"), &[("assistant/notes/a.md".into(), "# A\n".into())], &tf, "2026-12-12");
        assert_eq!(t.cards.iter().map(|c| c.path.as_str()).collect::<Vec<_>>(), ["assistant/fiches/a.md", "assistant/fiches/une-boutique.md"]);
        assert!(!t.changes.iter().any(|(p, _)| p.ends_with("README.md")));
        assert_eq!(t.kept, ["assistant/logo.svg"]);
        // Nothing to migrate: the folder's README alone (a memory in cards).
        let e = migrate(false, None, &[], &[], "2026-12-12");
        assert_eq!(e.changes.iter().map(|(p, _)| p.as_str()).collect::<Vec<_>>(), ["fiches/README.md"]);
    }

    #[test]
    fn back_to_files() {
        let mut fact = Card::new("horaires", "fiches/horaires.md", Kind::Fait, "Horaires", "Du mardi au samedi.\n");
        fact.source = Some("migration".into());
        let pref = Card::new("vous", "fiches/vous.md", Kind::Preference, "Vouvoyer", "On vouvoie.");
        let note = Card::new("fournisseurs", "fiches/fournisseurs.md", Kind::Note, "Fournisseurs", "# Fournisseurs\nArgent.\n");
        let added = Card::new("tva", "fiches/tva.md", Kind::Note, "TVA", "8,1 %");
        let broken = parse("fiches/paul.md", "paul", "---\nkind: contact\ntitle: Paul\n---\nTél.\n");
        let files: Vec<String> = ["fiches/horaires.md", "fiches/vous.md", "fiches/fournisseurs.md", "fiches/tva.md", "fiches/paul.md", "fiches/README.md", "fiches/img/x.png", "notes/tva.md"].iter().map(|s| s.to_string()).collect();
        let ch = unmigrate(false, &[fact, pref, note, added, broken.clone()], Some("Déjà là.\n"), &files);
        let get = |p: &str| ch.iter().find(|(x, _)| x == p).map(|(_, t)| t.clone());
        // Preferences then facts, a section each, after what was there.
        assert_eq!(get("context.md"), Some(Some("Déjà là.\n\n## Vouvoyer\n\nOn vouvoie.\n\n## Horaires\n\nDu mardi au samedi.\n".into())));
        assert_eq!(get("notes/fournisseurs.md"), Some(Some("# Fournisseurs\nArgent.\n".into())));
        // A title first when the text does not start with it; a name taken: -2.
        assert_eq!(get("notes/tva-2.md"), Some(Some("# TVA\n\n8,1 %\n".into())));
        assert_eq!(get("notes/paul.md"), Some(Some(broken.body.clone().unwrap())));
        // Every card's file goes, the README too; a file in a sub-folder stays.
        for p in ["fiches/horaires.md", "fiches/vous.md", "fiches/fournisseurs.md", "fiches/tva.md", "fiches/paul.md", "fiches/README.md"] {
            assert_eq!(get(p), Some(None), "{p}");
        }
        assert_eq!(get("fiches/img/x.png"), None);
        // A migration then back: the same facts and notes.
        let m = migrate(false, Some(CONTEXT), &[("notes/a.md".into(), "# A\nTexte A.\n".into())], &["context.md".into(), "notes/a.md".into()], "2026-12-12");
        let after: Vec<String> = m.changes.iter().filter(|(_, t)| t.is_some()).map(|(p, _)| p.clone()).collect();
        let cards: Vec<Card> = m.changes.iter().filter_map(|(p, t)| Some(parse(p, &id_of(p, "fiches/")?, t.as_ref()?))).collect();
        let back = unmigrate(false, &cards, None, &after);
        let ctx = back.iter().find(|(p, _)| p == "context.md").and_then(|(_, t)| t.clone()).unwrap();
        for w in ["Tutoie Ana, toujours.", "Du mardi au samedi.", "# pas un titre", "Jamais de démarchage."] {
            assert!(ctx.contains(w), "{w}: {ctx}");
        }
        assert!(back.contains(&("notes/a.md".into(), Some("# A\nTexte A.\n".into()))));
    }

    #[test]
    fn links_and_paths() {
        assert_eq!(resolve("notes/sous/", "../plan.pdf").as_deref(), Some("notes/plan.pdf"));
        assert_eq!(resolve("notes/", "../../x"), None);
        assert_eq!(relative("assistant/fiches/", "assistant/notes/plan.pdf"), "../notes/plan.pdf");
        assert_eq!(relative("fiches/", "fiches/b.md"), "b.md");
        // An unknown target, an unclosed link: as they are.
        let t = "[a](nope.md) [b](plan.pdf) [c](";
        assert_eq!(relink(t, "notes/", "fiches/", |p| (p == "notes/plan.pdf").then(|| p.to_string())), "[a](nope.md) [b](../notes/plan.pdf) [c](");
        assert_eq!(item("- a"), Some("-"));
        assert_eq!(item("12) a"), Some("12)"));
        assert_eq!((item("  - a"), item("---"), item("**gras**"), item("2026. an")), (None, None, None, None));
        assert_eq!((heading("## A ##"), heading("### B"), heading("#tag")), (Some((2, "A".into())), None, None));
    }
}
