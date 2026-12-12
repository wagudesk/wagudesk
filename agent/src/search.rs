//! Full-text search of a member's conversations (docs/BACKLOG.md 08): the
//! text of the messages she sees (store.rs `message_text`: the user's and
//! the assistant's texts, no tool calls or results, no thinking), French,
//! accents and case folded, words, "exact phrases" and -excluded words
//! (websearch syntax). Only her own threads and those shared with her
//! while they are (docs/BACKLOG.md 09; `shared_by` names their owner):
//! another member's, even a team task's run an admin may open, never
//! comes out, not even as a snippet; nor a shared one once its invitation
//! is taken back; a deleted thread's messages go with it (on delete
//! cascade).
//!
//! GET /api/v1/search?q=…&limit=… -> {results: [{thread, title, kind,
//! message, role, at, snippet: [{text, hit}], shared_by}], names: {login:
//! name}}: best match first, at most
//! PER_THREAD messages of a thread; `message` is the message's id (the
//! page scrolls to it: /t/{thread}?m={message}). The assistant's tool,
//! `conversation_search` (builtin.rs), reads the same, the calling thread
//! left out.
//!
//! Snippets: Postgres' ts_headline on the folded text (the index's), its
//! excerpt mapped back onto the original text (accents and case as
//! written); when that fails, the folded excerpt as it is.

use crate::App;
use anyhow::Result;
use axum::{
    Json, Router,
    extract::{Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::Row;
use std::sync::Arc;
use uuid::Uuid;

/// Results by default, at most; messages of one thread at most; a query's length.
pub const LIMIT: i64 = 20;
pub const MAX: i64 = 50;
const PER_THREAD: i64 = 3;
const QUERY_MAX: usize = 200;

/// ts_headline's markers around a match (private-use characters: never
/// typed, never in a model's text either in practice).
const START: char = '\u{E000}';
const STOP: char = '\u{E001}';

/// One message found.
#[derive(Serialize, Debug)]
pub struct Hit {
    pub thread: Uuid,
    pub title: Option<String>,
    pub kind: String,
    /// The message's id (oi-kit's), as the thread's page shows it.
    pub message: Option<String>,
    pub role: String,
    pub at: DateTime<Utc>,
    pub snippet: Vec<Seg>,
    /// A thread shared with her: its owner.
    pub shared_by: Option<String>,
}

/// A piece of a snippet: a match (`hit`) or the text around it.
#[derive(Serialize, Debug, PartialEq)]
pub struct Seg {
    pub text: String,
    pub hit: bool,
}

/// The query as searched, or why not: trimmed, not empty, not too long.
pub fn clean(q: &str) -> Result<String, &'static str> {
    let q = q.trim();
    if q.chars().filter(|c| c.is_alphanumeric()).count() < 2 {
        return Err("un mot au moins");
    }
    if q.chars().count() > QUERY_MAX {
        return Err("200 caractères au plus");
    }
    Ok(q.to_string())
}

/// `owner`'s messages matching `query` (cleaned), best first; `exclude`: a
/// thread left out (the one asking).
pub async fn search(app: &App, owner: &str, query: &str, exclude: Option<Uuid>, limit: i64) -> Result<Vec<Hit>> {
    let opts = format!("StartSel={START}, StopSel={STOP}, MaxWords=28, MinWords=10, MaxFragments=1, ShortWord=2");
    let rows = sqlx::query(
        "with q as (select websearch_to_tsquery('french', wgd_agent.fold($2)) as q),
         found as (
           select m.seq, m.thread_id, m.body->>'id' as mid, m.body->>'role' as role, m.created_at, t.title, t.kind, t.owner,
                  ts_rank(m.doc, q.q) as rank,
                  row_number() over (partition by m.thread_id order by ts_rank(m.doc, q.q) desc, m.seq desc) as n
           from wgd_agent.messages m join wgd_agent.threads t on t.id = m.thread_id, q
           where (t.owner = $1 or exists (select 1 from wgd_agent.shared_access s where s.thread_id = t.id and s.login = $1))
             and m.doc @@ q.q and ($3::uuid is null or t.id <> $3)
         ),
         best as (select * from found where n <= $5 order by rank desc, seq desc limit $4)
         select b.thread_id, b.mid, b.role, b.created_at, b.title, b.kind, b.owner, wgd_agent.message_text(m.body) as text,
                ts_headline('french', wgd_agent.fold(wgd_agent.message_text(m.body)), q.q, $6) as hl
         from best b join wgd_agent.messages m on m.seq = b.seq, q
         order by b.rank desc, b.seq desc",
    )
    .bind(owner)
    .bind(query)
    .bind(exclude)
    .bind(limit)
    .bind(PER_THREAD)
    .bind(opts)
    .fetch_all(app.db.pool())
    .await?;
    Ok(rows
        .iter()
        .map(|r| {
            let text: String = r.get("text");
            let hl: String = r.get("hl");
            let thread_owner: String = r.get("owner");
            Hit {
                thread: r.get("thread_id"),
                title: r.get("title"),
                kind: r.get("kind"),
                message: r.get("mid"),
                role: r.get("role"),
                at: r.get("created_at"),
                snippet: snippet(&text, &hl),
                shared_by: (thread_owner != owner).then_some(thread_owner),
            }
        })
        .collect())
}

/// One character as `wgd_agent.fold` makes it (store.rs): œ and æ in two
/// letters, accents off, lowercase (here, beyond ASCII too: both sides
/// are compared folded again).
fn fold_char(c: char) -> String {
    const FROM: &str = "àáâãäåçèéêëìíîïñòóôõöøùúûüýÿÀÁÂÃÄÅÇÈÉÊËÌÍÎÏÑÒÓÔÕÖØÙÚÛÜÝŸ’";
    const TO: &str = "aaaaaaceeeeiiiinoooooouuuuyyaaaaaaceeeeiiiinoooooouuuuyy'";
    match c {
        'œ' | 'Œ' => return "oe".into(),
        'æ' | 'Æ' => return "ae".into(),
        _ => {}
    }
    let c = FROM.chars().position(|x| x == c).and_then(|i| TO.chars().nth(i)).unwrap_or(c);
    let mut low = c.to_lowercase();
    match (low.next(), low.next()) {
        (Some(l), None) => l.to_string(),
        _ => c.to_string(),
    }
}

/// The folded text, and for each of its characters the original one's index.
fn fold_map(s: &[char]) -> (Vec<char>, Vec<usize>) {
    let (mut out, mut map) = (Vec::new(), Vec::new());
    for (i, c) in s.iter().enumerate() {
        for f in fold_char(*c).chars() {
            out.push(f);
            map.push(i);
        }
    }
    (out, map)
}

/// ts_headline's output in pieces (its markers taken out).
fn pieces(hl: &str) -> Vec<Seg> {
    let mut out: Vec<Seg> = Vec::new();
    let (mut cur, mut hit) = (String::new(), false);
    for c in hl.chars() {
        if c == START || c == STOP {
            if !cur.is_empty() {
                out.push(Seg { text: std::mem::take(&mut cur), hit });
            }
            hit = c == START;
        } else {
            cur.push(c);
        }
    }
    if !cur.is_empty() {
        out.push(Seg { text: cur, hit });
    }
    out
}

/// The snippet in the original text: the folded excerpt `hl` found in
/// the folded `text`, each piece mapped back (… where it was cut).
pub fn snippet(text: &str, hl: &str) -> Vec<Seg> {
    let segs = pieces(hl);
    let orig: Vec<char> = text.chars().collect();
    let (folded, map) = fold_map(&orig);
    // The excerpt, folded the same way (ts_headline's is Postgres').
    let want: Vec<Vec<char>> = segs.iter().map(|s| s.text.chars().flat_map(|c| fold_char(c).chars().collect::<Vec<_>>()).collect()).collect();
    let all: Vec<char> = want.iter().flatten().copied().collect();
    let found = if all.is_empty() { None } else { folded.windows(all.len()).position(|w| w == all.as_slice()) };
    let Some(start) = found else { return segs };
    let mut out: Vec<Seg> = Vec::new();
    let (mut pos, mut from) = (start, map[start]);
    if from > 0 {
        out.push(Seg { text: "…".into(), hit: false });
    }
    for (s, w) in segs.iter().zip(&want) {
        if w.is_empty() {
            continue;
        }
        let end = pos + w.len();
        // Up to the original character of the excerpt's last one (a
        // split œ goes whole to the first piece).
        let to = (map[end - 1] + 1).max(from);
        let piece: String = orig[from..to].iter().collect();
        if !piece.is_empty() {
            match out.last_mut() {
                Some(l) if l.hit == s.hit && l.text != "…" => l.text.push_str(&piece),
                _ => out.push(Seg { text: piece, hit: s.hit }),
            }
        }
        pos = end;
        from = to;
    }
    if from < orig.len() {
        out.push(Seg { text: "…".into(), hit: false });
    }
    out
}

/// The snippet as one line for the assistant: matches in **bold**.
pub fn plain(s: &[Seg]) -> String {
    let t: String = s.iter().map(|x| if x.hit { format!("**{}**", x.text) } else { x.text.clone() }).collect();
    t.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn router(app: Arc<App>) -> Router {
    Router::new().route("/api/v1/search", get(list)).with_state(app)
}

#[derive(Deserialize)]
struct Params {
    #[serde(default)]
    q: String,
    #[serde(default)]
    limit: Option<i64>,
}

fn err(code: StatusCode, msg: &str) -> Response {
    (code, Json(json!({ "error": msg }))).into_response()
}

/// GET /api/v1/search?q=…: the member's messages, hers and shared with her (see above).
async fn list(State(app): State<Arc<App>>, h: HeaderMap, Query(p): Query<Params>) -> Response {
    let m = match crate::api::who(&app, &h) {
        Ok(m) => m,
        Err(r) => return r,
    };
    let q = match clean(&p.q) {
        Ok(q) => q,
        Err(e) => return err(StatusCode::UNPROCESSABLE_ENTITY, e),
    };
    match search(&app, &m.login, &q, None, p.limit.unwrap_or(LIMIT).clamp(1, MAX)).await {
        Ok(hits) => {
            // The owners of the threads shared with her, by name.
            let names: serde_json::Map<String, serde_json::Value> = hits.iter().filter_map(|h| h.shared_by.clone()).map(|l| (l.clone(), json!(crate::api::name_of(&app, &l)))).collect();
            Json(json!({ "results": hits, "names": names })).into_response()
        }
        Err(e) => {
            tracing::error!("search: {e:#}");
            err(StatusCode::INTERNAL_SERVER_ERROR, "erreur interne")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seg(t: &str, hit: bool) -> Seg {
        Seg { text: t.into(), hit }
    }

    #[test]
    fn snippet_back_in_the_original() {
        let text = "Bonjour. La livraison du Métal RECYCLÉ arrivera mardi, dit Hélène.";
        let hl = format!("livraison du {START}metal{STOP} {START}recycle{STOP} arrivera mardi");
        assert_eq!(snippet(text, &hl), vec![seg("…", false), seg("livraison du ", false), seg("Métal", true), seg(" ", false), seg("RECYCLÉ", true), seg(" arrivera mardi", false), seg("…", false)]);
        // The whole text: no ellipsis.
        let hl = format!("{START}helene{STOP} vient");
        assert_eq!(snippet("Hélène vient", &hl), vec![seg("Hélène", true), seg(" vient", false)]);
    }

    #[test]
    fn snippet_ligatures_and_apostrophes() {
        let text = "Une Œuvre d’art";
        let hl = format!("une {START}oeuvre{STOP} d'art");
        assert_eq!(snippet(text, &hl), vec![seg("Une ", false), seg("Œuvre", true), seg(" d’art", false)]);
    }

    #[test]
    fn snippet_falls_back_to_the_excerpt() {
        let hl = format!("autre {START}chose{STOP}");
        assert_eq!(snippet("rien à voir", &hl), vec![seg("autre ", false), seg("chose", true)]);
        assert_eq!(snippet("", ""), vec![]);
    }

    #[test]
    fn plain_and_clean() {
        assert_eq!(plain(&[seg("…", false), seg("le ", false), seg("métal", true), seg("\n recyclé", false)]), "…le **métal** recyclé");
        assert_eq!(clean("  \"métal recyclé\" ").unwrap(), "\"métal recyclé\"");
        assert!(clean(" a ").is_err() && clean("\"\"").is_err() && clean(&"x".repeat(201)).is_err());
    }
}
