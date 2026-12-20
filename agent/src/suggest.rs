//! Skill suggestions (docs/BACKLOG.md 03): after a task that went well and
//! will come back, the assistant proposes a skill (`skill_suggest`, the
//! built-in server, builtin.rs) in the same run; nothing is written. Its
//! owner sees a card in the thread (ui SkillSuggestion.svelte) and edits
//! it, ignores it, saves it for themselves or for the team: the click is
//! the decision, the write goes through the memory's (memory.rs
//! `save_skill`: theirs on main; the team's on main from an admin, else
//! their proposal an admin accepts, as for memory_write).
//!
//! - one card of four parts: when to use it, steps, checks, when to stop;
//!   refused when it looks like a secret or carries customer contact data
//!   (an e-mail address, a phone number): it must be general;
//! - a skill like it already there (the member's, the team's, a common
//!   one): refused unless the suggestion is its update (`update`), whole,
//!   after reading it; the card then shows what it replaces;
//! - one open per (member, skill); one ignored is not suggested again for
//!   IGNORED_DAYS;
//! - not a sub-agent's (subtasks::PARENT_ONLY); gone with its thread.
//!
//! GET  /api/v1/skill-suggestions/{id} -> {id, thread, name, path, update_of, content, base, status, scope, result, created, decided, admin}
//! POST /api/v1/skill-suggestions/{id} {action: "me"|"team"|"ignore", content?} -> the same, decided
//!      (its owner only: 404 for anyone else; 409 once decided)

use crate::memory::{Scope, SkillRef, Trace, fold};
use crate::{App, Member};
use axum::{
    Json, Router,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::Row;
use std::sync::Arc;
use uuid::Uuid;

const NAME_MAX: usize = 60;
const DESCRIPTION_MAX: usize = 300;
const PART_MAX: usize = 4000;
/// An ignored suggestion is not made again for that long.
const IGNORED_DAYS: i32 = 30;

/// What the model gives (builtin.rs `skill_suggest`).
pub struct Suggestion {
    pub name: String,
    pub description: String,
    pub when: String,
    pub steps: String,
    pub checks: String,
    pub stop: String,
    pub update: Option<String>,
}

/// A folder name: lowercase ASCII, digits and dashes.
pub(crate) fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in fold(name).chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    out.trim_end_matches('-').chars().take(48).collect::<String>().trim_end_matches('-').to_string()
}

/// The words that tell what a skill is about: folded, 4 letters or more,
/// without a plural's s and a few empty ones.
fn words(s: &str) -> Vec<String> {
    const EMPTY: &[&str] = &["pour", "avec", "dans", "quand", "faire", "chez", "sans", "entre", "tous", "toute", "toutes", "cette", "leur", "leurs", "comment", "depuis", "apres", "avant", "selon", "skill"];
    let mut v: Vec<String> = fold(s)
        .split(|c: char| !c.is_alphanumeric())
        .map(|w| w.strip_suffix('s').filter(|r| r.len() >= 4).unwrap_or(w).to_string())
        .filter(|w| w.chars().count() >= 4 && !EMPTY.contains(&w.as_str()))
        .collect();
    v.sort();
    v.dedup();
    v
}

fn jaccard(a: &[String], b: &[String]) -> f64 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let common = a.iter().filter(|w| b.contains(w)).count();
    common as f64 / (a.len() + b.len() - common) as f64
}

/// A skill already there that this one would duplicate: the same folder
/// or name, names mostly the same words, or name and description half.
pub(crate) fn similar<'a>(name: &str, description: &str, skills: &'a [SkillRef]) -> Option<&'a SkillRef> {
    let (s, n, all) = (slug(name), words(name), words(&format!("{name} {description}")));
    skills.iter().find(|k| {
        let folder = k.path.trim_start_matches("skills/").trim_end_matches("/SKILL.md");
        slug(&k.name) == s || folder == s || jaccard(&n, &words(&k.name)) >= 0.66 || jaccard(&all, &words(&format!("{} {}", k.name, k.description))) >= 0.5
    })
}

/// Customer contact data that a general skill has no use for: an e-mail
/// address or a phone number (nine digits or more, with spaces, dots,
/// dashes or slashes between them). None: none seen.
pub(crate) fn contact_data(text: &str) -> Option<&'static str> {
    for w in text.split(|c: char| c.is_whitespace() || "<>()[],;\"'`".contains(c)) {
        if let Some((user, host)) = w.split_once('@') {
            let host = host.trim_end_matches('.');
            if !user.is_empty() && host.contains('.') && !host.starts_with('.') && host.chars().all(|c| c.is_alphanumeric() || c == '.' || c == '-') {
                return Some("an e-mail address");
            }
        }
    }
    // A number written as a phone's: from + or 0 (a date or an amount does not start so).
    let (mut digits, mut gap, mut plus, mut phone) = (0, false, false, false);
    for c in text.chars() {
        if c.is_ascii_digit() {
            if digits == 0 {
                phone = plus || c == '0';
            }
            digits += 1;
            gap = false;
            if digits >= 9 && phone {
                return Some("a phone number");
            }
        } else if " .-/".contains(c) && digits > 0 && !gap {
            gap = true;
        } else {
            plus = c == '+';
            digits = 0;
            gap = false;
        }
    }
    None
}

/// The SKILL.md of a suggestion.
fn compose(name: &str, description: &str, s: &Suggestion) -> String {
    let one = |t: &str| t.replace(['\n', '\r'], " ");
    format!(
        "---\nname: {}\ndescription: {}\n---\n\n## Quand l'utiliser\n\n{}\n\n## Étapes\n\n{}\n\n## Contrôles\n\n{}\n\n## Quand s'arrêter\n\n{}\n",
        one(name),
        one(description),
        s.when.trim(),
        s.steps.trim(),
        s.checks.trim(),
        s.stop.trim()
    )
}

/// The fields as given, checked (the model's errors, in English).
fn check(s: &Suggestion) -> Result<(), String> {
    let parts = [("name", &s.name, NAME_MAX), ("description", &s.description, DESCRIPTION_MAX), ("when", &s.when, PART_MAX), ("steps", &s.steps, PART_MAX), ("checks", &s.checks, PART_MAX), ("stop", &s.stop, PART_MAX)];
    for (k, v, max) in parts {
        if v.trim().is_empty() {
            return Err(format!("{k} is empty: name, description, when, steps, checks and stop, all six"));
        }
        if v.chars().count() > max {
            return Err(format!("{k} is over {max} characters: keep the skill short"));
        }
    }
    if slug(&s.name).is_empty() {
        return Err("name: a few words, letters or digits (e.g. \"relance facture\")".into());
    }
    // Filled for form's sake (« x » everywhere, GitHub #54): each part says something.
    for (k, v) in [("name", &s.name), ("description", &s.description), ("when", &s.when), ("steps", &s.steps), ("checks", &s.checks), ("stop", &s.stop)] {
        if !says_something(v) {
            return Err(format!("{k} says nothing (« {} »): write real words in all six parts, or suggest nothing", v.trim().chars().take(40).collect::<String>()));
        }
    }
    Ok(())
}

/// Whether a part has a word: three letters or more, not one letter
/// repeated (« x », « aaa », « 1. a », « ... » say nothing).
fn says_something(s: &str) -> bool {
    s.split(|c: char| !c.is_alphabetic()).any(|w| {
        let mut c = w.chars();
        let first = c.next();
        w.chars().count() >= 3 && c.any(|x| Some(x) != first)
    })
}

/// skill_suggest: the suggestion recorded for its owner's card; nothing
/// written in memory.
pub async fn suggest(app: &App, m: &Member, thread: Option<Uuid>, s: Suggestion) -> Result<String, String> {
    let mem = app.memory.as_ref().ok_or("no memory here: skills cannot be kept")?;
    let thread = thread.ok_or("skill_suggest works in a conversation or a task only")?;
    check(&s)?;
    let skills = mem.skills_of(m).await?;
    let (name, path, update_of) = match s.update.as_deref().map(str::trim).filter(|u| !u.is_empty()) {
        Some(u) => {
            let k = skills.iter().find(|k| k.name.eq_ignore_ascii_case(u)).ok_or_else(|| format!("no skill `{u}` to update: see the list in your instructions"))?;
            (k.name.clone(), k.path.clone(), Some(k.scope))
        }
        None => {
            if let Some(k) = similar(&s.name, &s.description, &skills) {
                let whose = match k.scope {
                    "me" => "the user's",
                    "team" => "the team's",
                    _ => "a common one",
                };
                return Err(format!(
                    "a skill like it exists: `{}` ({whose}): {}. Do not make a second one: read it (skill_read) and, if yours adds something, call skill_suggest again with update: \"{}\" and the whole skill, improved; else suggest nothing",
                    k.name, k.description, k.name
                ));
            }
            (s.name.trim().to_string(), format!("skills/{}/SKILL.md", slug(&s.name)), None)
        }
    };
    let content = compose(&name, s.description.trim(), &s);
    if let Some(what) = wgd_secrets::secret(&content) {
        return Err(format!("refused: this looks like {what}. A skill never holds a password, a key or bank details: say where they are kept instead"));
    }
    if let Some(what) = contact_data(&content) {
        return Err(format!("refused: the skill has {what}. Make it general: no customer's name, address, phone or amounts; write a placeholder (« l'adresse du client ») instead"));
    }
    let base = match update_of {
        Some(scope) => mem.skill_text(scope, m, &path).await?,
        None => None,
    };
    let pool = app.db.pool();
    let earlier = sqlx::query("select status, created_at from wgd_agent.skill_suggestions where login = $1 and path = $2 and (status = 'open' or (status = 'ignored' and decided_at > now() - make_interval(days => $3))) order by created_at desc limit 1")
        .bind(&m.login)
        .bind(&path)
        .bind(IGNORED_DAYS)
        .fetch_optional(pool)
        .await
        .map_err(|e| e.to_string())?;
    if let Some(r) = earlier {
        let at = r.get::<DateTime<Utc>, _>("created_at").format("%Y-%m-%d");
        return Err(if r.get::<String, _>("status") == "open" {
            format!("already suggested on {at}, still waiting for the user's choice: do not suggest it again")
        } else {
            format!("the user ignored this suggestion (made on {at}): do not suggest it again")
        });
    }
    let id = Uuid::new_v4();
    sqlx::query("insert into wgd_agent.skill_suggestions (id, login, thread_id, name, path, update_of, base, content) values ($1, $2, $3, $4, $5, $6, $7, $8)")
        .bind(id)
        .bind(&m.login)
        .bind(thread)
        .bind(&name)
        .bind(&path)
        .bind(update_of)
        .bind(&base)
        .bind(&content)
        .execute(pool)
        .await
        .map_err(|e| e.to_string())?;
    tracing::info!(login = m.login, %thread, path, update = update_of.unwrap_or(""), "skill suggested");
    Ok(format!(
        "Skill suggestion {id} ({}): shown to the user as a card « Skill proposé ». Nothing is saved until they choose there (edit, ignore, keep it for themselves or for the team). Do not repeat it nor ask about it: end your answer in a line.",
        if update_of.is_some() { format!("an update of `{name}`") } else { format!("new: {path}") }
    ))
}

// ------------------------------------------------------------------ page

pub fn router(app: Arc<App>) -> Router {
    Router::new().route("/api/v1/skill-suggestions/{id}", get(show).post(decide)).with_state(app)
}

fn err(code: StatusCode, msg: &str) -> Response {
    (code, Json(json!({ "error": msg }))).into_response()
}

fn internal(e: impl std::fmt::Display) -> Response {
    tracing::error!("skill suggestions: {e}");
    err(StatusCode::INTERNAL_SERVER_ERROR, "erreur interne")
}

fn is_admin(m: &Member) -> bool {
    m.role == "admin" || m.role == "owner"
}

const COLUMNS: &str = "id, thread_id, name, path, update_of, base, content, status, scope, result, created_at, decided_at";

fn row(r: &sqlx::postgres::PgRow, m: &Member) -> Value {
    json!({
        "id": r.get::<Uuid, _>("id"), "thread": r.get::<Uuid, _>("thread_id"), "name": r.get::<String, _>("name"), "path": r.get::<String, _>("path"),
        "update_of": r.get::<Option<String>, _>("update_of"), "base": r.get::<Option<String>, _>("base"), "content": r.get::<String, _>("content"),
        "status": r.get::<String, _>("status"), "scope": r.get::<Option<String>, _>("scope"), "result": r.get::<Option<String>, _>("result"),
        "created": r.get::<DateTime<Utc>, _>("created_at"), "decided": r.get::<Option<DateTime<Utc>>, _>("decided_at"), "admin": is_admin(m),
    })
}

async fn one(app: &App, m: &Member, id: Uuid) -> Result<Option<sqlx::postgres::PgRow>, sqlx::Error> {
    sqlx::query(&format!("select {COLUMNS} from wgd_agent.skill_suggestions where id = $1 and login = $2")).bind(id).bind(&m.login).fetch_optional(app.db.pool()).await
}

/// GET: the suggestion, its owner's only (anyone else: not found).
async fn show(State(app): State<Arc<App>>, h: HeaderMap, Path(id): Path<Uuid>) -> Response {
    let m = match crate::api::who(&app, &h) {
        Ok(m) => m,
        Err(r) => return r,
    };
    match one(&app, &m, id).await {
        Ok(Some(r)) => Json(row(&r, &m)).into_response(),
        Ok(None) => err(StatusCode::NOT_FOUND, "suggestion introuvable"),
        Err(e) => internal(e),
    }
}

#[derive(Deserialize)]
struct Decision {
    action: String,
    /// The text as edited on the card (default: as suggested).
    #[serde(default)]
    content: Option<String>,
}

/// POST: the owner's decision. Taken once (`deciding` while the write
/// goes; back to open when it fails, with why).
async fn decide(State(app): State<Arc<App>>, h: HeaderMap, Path(id): Path<Uuid>, Json(d): Json<Decision>) -> Response {
    let m = match crate::api::who(&app, &h) {
        Ok(m) => m,
        Err(r) => return r,
    };
    let scope = match d.action.as_str() {
        "me" => Some(Scope::Me),
        "team" => Some(Scope::Team),
        "ignore" => None,
        _ => return err(StatusCode::BAD_REQUEST, "action : me, team ou ignore"),
    };
    let pool = app.db.pool();
    let claimed = match sqlx::query(&format!("update wgd_agent.skill_suggestions set status = 'deciding' where id = $1 and login = $2 and status = 'open' returning {COLUMNS}"))
        .bind(id)
        .bind(&m.login)
        .fetch_optional(pool)
        .await
    {
        Ok(Some(r)) => r,
        Ok(None) => {
            return match one(&app, &m, id).await {
                Ok(Some(_)) => err(StatusCode::CONFLICT, "suggestion déjà tranchée"),
                Ok(None) => err(StatusCode::NOT_FOUND, "suggestion introuvable"),
                Err(e) => internal(e),
            };
        }
        Err(e) => return internal(e),
    };
    let done = |status: &'static str, scope: Option<&'static str>, result: Option<String>, content: String| async move {
        sqlx::query(&format!("update wgd_agent.skill_suggestions set status = $2, scope = $3, result = $4, content = $5, decided_at = now() where id = $1 returning {COLUMNS}"))
            .bind(id)
            .bind(status)
            .bind(scope)
            .bind(result)
            .bind(content)
            .fetch_one(pool)
            .await
    };
    let stored: String = claimed.get("content");
    let Some(scope) = scope else {
        return match done("ignored", None, None, stored).await {
            Ok(r) => Json(row(&r, &m)).into_response(),
            Err(e) => internal(e),
        };
    };
    let content = d.content.filter(|c| !c.trim().is_empty()).unwrap_or(stored);
    let (Some(mem), path, base, thread) = (app.memory.clone(), claimed.get::<String, _>("path"), claimed.get::<Option<String>, _>("base"), claimed.get::<Uuid, _>("thread_id")) else {
        let _ = sqlx::query("update wgd_agent.skill_suggestions set status = 'open' where id = $1").bind(id).execute(pool).await;
        return err(StatusCode::CONFLICT, "la mémoire n'est pas joignable");
    };
    let subject = format!("Skill : {} (suggestion acceptée)", path.trim_start_matches("skills/").trim_end_matches("/SKILL.md"));
    match mem.save_skill(scope, &m, &path, &content, base.as_deref(), &Trace::of_thread(thread), &subject, "a changé depuis la suggestion : demandez à l'assistant de la refaire").await {
        Ok((proposed, at)) => {
            let (status, s) = match (scope, proposed) {
                (_, true) => ("proposed", "team"),
                (Scope::Team, false) => ("saved", "team"),
                (Scope::Me, false) => ("saved", "me"),
            };
            tracing::info!(login = m.login, path, status, scope = s, "skill suggestion kept");
            match done(status, Some(s), Some(at), content).await {
                Ok(r) => Json(row(&r, &m)).into_response(),
                Err(e) => internal(e),
            }
        }
        Err(e) => {
            let _ = sqlx::query("update wgd_agent.skill_suggestions set status = 'open' where id = $1").bind(id).execute(pool).await;
            err(StatusCode::CONFLICT, &e)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn k(scope: &'static str, name: &str, description: &str) -> SkillRef {
        SkillRef { scope, name: name.into(), description: description.into(), path: format!("skills/{}/SKILL.md", slug(name)) }
    }

    fn sug(name: &str) -> Suggestion {
        Suggestion { name: name.into(), description: "Quand une facture est échue".into(), when: "Une facture échue".into(), steps: "1. Ouvrir".into(), checks: "Montant juste".into(), stop: "Litige".into(), update: None }
    }

    #[test]
    fn slugs_and_words() {
        assert_eq!(slug("Relance d'une facture échue"), "relance-d-une-facture-echue");
        assert_eq!(slug("  --  "), "");
        assert_eq!(slug(&"é".repeat(80)).len(), 48);
        assert_eq!(words("Relancer les factures échues, pour le client"), ["client", "echue", "facture", "relancer"]);
    }

    #[test]
    fn similar_skills() {
        let skills = [k("team", "relance-facture", "Relancer un client pour une facture impayée"), k("common", "publier-article", "Publier un article sur le site")];
        // The same folder, the same words in the name, half of name and description.
        assert_eq!(similar("Relance facture", "autre chose", &skills).map(|s| s.scope), Some("team"));
        assert_eq!(similar("relance-factures-impayees", "x", &skills).map(|s| s.name.as_str()), Some("relance-facture"));
        assert_eq!(similar("Article de blog", "Publier un article sur le site web", &skills).map(|s| s.scope), Some("common"));
        // Something else.
        assert!(similar("Inventaire du stock", "Compter le stock en fin de mois", &skills).is_none());
        assert!(similar("Devis", "Faire un devis client", &skills).is_none());
    }

    #[test]
    fn contact_data_seen() {
        assert_eq!(contact_data("Écrire à jean.dupont@client.ch pour confirmer"), Some("an e-mail address"));
        assert_eq!(contact_data("<a@b.co>"), Some("an e-mail address"));
        assert_eq!(contact_data("Appeler le +41 79 123 45 67"), Some("a phone number"));
        assert_eq!(contact_data("Tel 0791234567"), Some("a phone number"));
        assert_eq!(contact_data("1. Ouvrir la facture du 12.12.2026, puis 2. 3. 4."), None);
        assert_eq!(contact_data("Le serveur @wagu, l'adresse du client, 25 % le 2026-12-12 09:00"), None);
    }

    #[test]
    fn checked_and_composed() {
        assert!(check(&sug("Relance")).is_ok());
        let mut s = sug("Relance");
        s.checks = " ".into();
        assert!(check(&s).unwrap_err().starts_with("checks is empty"));
        assert!(check(&sug("…")).unwrap_err().starts_with("name:"));
        let mut s = sug("x");
        s.steps = "a".repeat(PART_MAX + 1);
        assert!(check(&s).unwrap_err().contains("over"));
        let c = compose("Relance", "Quand une facture\nest échue", &sug("Relance"));
        assert!(c.starts_with("---\nname: Relance\ndescription: Quand une facture est échue\n---\n"));
        assert!(["## Quand l'utiliser", "## Étapes\n\n1. Ouvrir", "## Contrôles", "## Quand s'arrêter\n\nLitige\n"].iter().all(|p| c.contains(p)));
        // Filled for form's sake (GitHub #54): refused, the part named.
        let x = Suggestion { name: "x".into(), description: "x".into(), when: "x".into(), steps: "x".into(), checks: "x".into(), stop: "x".into(), update: None };
        assert!(check(&x).unwrap_err().starts_with("name says nothing"));
        let mut s = sug("Relance");
        s.steps = "1. a\n2. b".into();
        assert!(check(&s).unwrap_err().starts_with("steps says nothing"));
        s.steps = "aaa ...".into();
        assert!(check(&s).unwrap_err().starts_with("steps says nothing"));
        // A short real word is enough (« Appeler », « WHEN-03 »).
        s.steps = "Appeler".into();
        s.stop = "WHEN-03".into();
        assert!(check(&s).is_ok());
    }
}
