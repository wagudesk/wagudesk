//! Scheduled tasks (docs/BACKGROUND.md §5, docs/MEMORY.md lot 6): their
//! definitions live in the memory, `tasks/<name>.md` in the team's
//! workspace (an admin's, or a member's proposal an admin accepts: D6) or
//! in a member's own repository (theirs). A header, then the instructions:
//!
//! ```text
//! ---
//! schedule: 0 8 * * 1      (cron, 5 fields, in its time zone: tz)
//! at: 2026-12-18 09:00     (instead of schedule: once, at that local time)
//! tz: Europe/Zurich        (optional; else the team's: AGENT_TZ)
//! owner: ana               (the team's only: on whose behalf it runs)
//! title: Relevé du lundi   (optional; else the first `# ` line, else the name)
//! enabled: true            (optional, default true)
//! max_turns: 20            (optional, 1-200; else AGENT_MAX_TURNS)
//! model: mistral           (optional: one of the team's models, models.rs;
//!                           else the team's)
//! event: facture-echue     (optional: a business event, watched without
//! mailbox: compta           the model, dunning.rs; the body is then the
//! subject: Rappel …         drafts' text)
//! event: mqtt:capteurs/porte (instead of schedule: a message on that MQTT
//! action: notify             topic starts it, mqtt.rs; notify (the body is
//! payload: ouverte|fermee     the notification) or assistant; payload: the
//!                             contents expected, else any text)
//! ---
//! Ce que l'assistant fait, comme on le lui écrirait.
//! ```
//!
//! At most once an hour (one minute in the minute field): a task costs the
//! team's credit at each run. The scheduler (one loop, every 20 s) reads
//! the definitions from the memory's snapshots (per commit, memory.rs),
//! and for each minute that matches starts a thread of kind `scheduled`
//! for its owner (their rights, their memory), once: the key (task,
//! minute) is unique in wgd_agent.schedule_runs, so a restart does not run
//! it twice; a minute missed while the agent was down is not caught up.
//! The loop walks UTC minutes and reads each one in the task's own zone:
//! a local minute a clock change skips never comes (the run is skipped),
//! one it repeats comes twice but has one key (one run, at the first).
//! A one-off (`at`) starts once its time has come, within
//! ONCE_GRACE_MINUTES (a restart, the loop's pace), never later: a server
//! down far past it does not run it late. Its local time must happen once
//! in its zone: one a clock change skips or repeats is refused (parse),
//! not guessed. A one-off written for a time gone is refused
//! (check_fresh); one whose time went stays, its run in the history.
//! « Lancer maintenant » starts one at once (its owner, an admin for the
//! team's). Scripts (`scripts/`) are kept in the memory, not run yet: that
//! needs the server's VM (BACKGROUND.md lot 4).
//!
//! The same loop forgets the threads of a departed member 30 days after
//! they left (AGENT_DEPARTED_DAYS; M6): a login with threads but no longer
//! in the members is noted in wgd_agent.departed, and taken off if it
//! comes back.
//!
//! GET  /api/v1/schedules                         -> {tz, tasks:[…], can_admin}
//! POST /api/v1/schedules/run     {scope, path}   -> {thread}
//! POST /api/v1/schedules/enabled {scope, path, enabled} -> {ok, message}
//! POST /api/v1/schedules/schedule {scope, path, schedule | at, tz?} -> {ok, message}
//! GET  /api/v1/schedules/preview?schedule=|at=&tz= -> {tz, next, text, notes}
//! GET  /api/v1/schedules/task?scope=&path=&of=   -> the task's page (`of`: the
//!      member whose own task it is, when shared with me)
//! PUT  /api/v1/schedules/shares {scope, path, login, role, acknowledged}
//!      (the member it runs as: shares its runs, docs/BACKLOG.md 09)
//! DELETE /api/v1/schedules/shares {scope, path, login, of?, owner?} (she, or
//!      herself; `owner`: an invitation to a former owner's runs, taken back
//!      by an admin or that former owner)

use crate::memory::Scope;
use crate::{App, Member};
use axum::{
    Json, Router,
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use chrono::{DateTime, Datelike, Duration, LocalResult, NaiveDate, NaiveDateTime, TimeZone, Timelike, Utc};
use chrono_tz::Tz;
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::Row;
use std::sync::Arc;
use uuid::Uuid;

/// Definitions read per repository.
pub const TASKS_MAX: usize = 30;
const MAX_TURNS_CAP: u32 = 200;
const BODY_MAX: usize = 8 * 1024;
/// How late a one-off may still start (a restart, the loop's pace); past
/// that it is not caught up.
pub const ONCE_GRACE_MINUTES: i64 = 10;

// ------------------------------------------------------------------ cron

/// A cron schedule: minute, hour, day of month, month, day of week.
#[derive(Clone, Debug, PartialEq)]
pub struct Cron {
    min: u64,
    hour: u32,
    dom: u32,
    mon: u16,
    dow: u8,
    /// `*` in the day fields: then the other one alone decides (cron's
    /// rule: both restricted, either matches).
    dom_any: bool,
    dow_any: bool,
    pub src: String,
}

const MONTHS: [&str; 12] = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];
const DAYS: [&str; 7] = ["sun", "mon", "tue", "wed", "thu", "fri", "sat"];

fn field(s: &str, lo: u32, hi: u32, names: &[&str], what: &str) -> Result<(u64, bool), String> {
    // The field as the person reads it (these errors are shown on the page).
    let name = match what {
        "minute" => "minute",
        "hour" => "heure",
        "day of month" => "jour du mois",
        "month" => "mois",
        _ => "jour de la semaine",
    };
    let num = |t: &str| -> Result<u32, String> {
        let t = t.to_ascii_lowercase();
        if let Some(i) = names.iter().position(|n| *n == t) {
            return Ok(i as u32 + if names.len() == 12 { 1 } else { 0 });
        }
        t.parse::<u32>().map_err(|_| format!("horaire, {name} : {t:?} n'est pas un nombre"))
    };
    let mut bits = 0u64;
    for item in s.split(',') {
        let (range, step) = match item.split_once('/') {
            Some((r, st)) => (r, st.parse::<u32>().ok().filter(|n| *n > 0).ok_or_else(|| format!("horaire, {name} : pas de {st:?} invalide"))?),
            None => (item, 1),
        };
        let (a, b) = if range == "*" {
            (lo, hi)
        } else if let Some((a, b)) = range.split_once('-') {
            (num(a)?, num(b)?)
        } else {
            let a = num(range)?;
            (a, if item.contains('/') { hi } else { a })
        };
        // Sunday is 0 or 7.
        let (a, b) = if what == "day of week" { (a, b.min(7)) } else { (a, b) };
        if a < lo || b > hi.max(if what == "day of week" { 7 } else { hi }) || a > b {
            return Err(format!("horaire, {name} : {range:?} hors de {lo}-{hi}"));
        }
        let mut v = a;
        while v <= b {
            bits |= 1 << (if what == "day of week" && v == 7 { 0 } else { v });
            v += step;
        }
    }
    Ok((bits, s == "*"))
}

impl Cron {
    pub fn parse(src: &str) -> Result<Cron, String> {
        let s = src.trim();
        let expanded = match s {
            "@hourly" => "0 * * * *",
            "@daily" | "@midnight" => "0 0 * * *",
            "@weekly" => "0 0 * * 0",
            "@monthly" => "0 0 1 * *",
            "@yearly" | "@annually" => "0 0 1 1 *",
            _ => s,
        };
        let f: Vec<&str> = expanded.split_whitespace().collect();
        if f.len() != 5 {
            return Err(format!("horaire {s:?} : cinq champs (minute heure jour mois jour-de-la-semaine), par exemple \"0 8 * * 1\" pour le lundi à 8 h"));
        }
        let (min, _) = field(f[0], 0, 59, &[], "minute")?;
        // Once an hour at most: each run costs the team's credit.
        if min.count_ones() != 1 {
            return Err(format!("horaire {s:?} : une seule minute (par exemple 0 ou 30) : une tâche tourne au plus une fois par heure"));
        }
        let (hour, _) = field(f[1], 0, 23, &[], "hour")?;
        let (dom, dom_any) = field(f[2], 1, 31, &[], "day of month")?;
        let (mon, _) = field(f[3], 1, 12, &MONTHS, "month")?;
        let (dow, dow_any) = field(f[4], 0, 6, &DAYS, "day of week")?;
        Ok(Cron { min, hour: hour as u32, dom: dom as u32, mon: mon as u16, dow: dow as u8, dom_any, dow_any, src: s.to_string() })
    }

    fn day(&self, d: NaiveDate) -> bool {
        if self.mon & (1 << d.month()) == 0 {
            return false;
        }
        let dom = self.dom & (1 << d.day()) != 0;
        let dow = self.dow & (1 << d.weekday().num_days_from_sunday()) != 0;
        match (self.dom_any, self.dow_any) {
            (true, true) => true,
            (true, false) => dow,
            (false, true) => dom,
            (false, false) => dom || dow,
        }
    }

    /// The schedule in words, for people (« chaque lundi à 08:00 »,
    /// « le 1er du mois à 10:00 »); the cron itself when it is not one of
    /// the usual shapes.
    pub fn describe(&self) -> String {
        const DAY_NAMES: [&str; 7] = ["dimanche", "lundi", "mardi", "mercredi", "jeudi", "vendredi", "samedi"];
        const MONTH_NAMES: [&str; 12] = ["janvier", "février", "mars", "avril", "mai", "juin", "juillet", "août", "septembre", "octobre", "novembre", "décembre"];
        let bits = |v: u64, lo: u32, hi: u32| (lo..=hi).filter(|i| v >> i & 1 == 1).collect::<Vec<u32>>();
        let and = |v: Vec<String>| match v.len() {
            0 => String::new(),
            1 => v[0].clone(),
            n => format!("{} et {}", v[..n - 1].join(", "), v[n - 1]),
        };
        let raw = || self.src.clone();
        let mins = bits(self.min, 0, 59);
        let hours = bits(self.hour as u64, 0, 23);
        let [m] = mins[..] else { return raw() };
        let every_hour = hours.len() == 24;
        let time = if every_hour {
            format!("toutes les heures à :{m:02}")
        } else if hours.len() <= 4 {
            format!("à {}", and(hours.iter().map(|h| format!("{h:02}:{m:02}")).collect()))
        } else {
            return raw();
        };
        let days = match (self.dom_any, self.dow_any) {
            (true, true) => (!every_hour).then(|| "tous les jours".to_string()),
            (true, false) => {
                // Monday first, as people say it.
                let mut d = bits(self.dow as u64, 0, 6);
                d.sort_by_key(|x| (x + 6) % 7);
                Some(match &d[..] {
                    [1, 2, 3, 4, 5] => "du lundi au vendredi".into(),
                    [6, 0] => "le week-end".into(),
                    [x] => format!("chaque {}", DAY_NAMES[*x as usize]),
                    _ => format!("chaque {}", and(d.iter().map(|x| DAY_NAMES[*x as usize].to_string()).collect())),
                })
            }
            (false, true) => {
                let d = bits(self.dom as u64, 1, 31);
                let n = |x: u32| if x == 1 { "1er".to_string() } else { x.to_string() };
                match d.len() {
                    1 => Some(format!("le {} du mois", n(d[0]))),
                    2 | 3 => Some(format!("les {} du mois", and(d.iter().map(|x| n(*x)).collect()))),
                    _ => return raw(),
                }
            }
            (false, false) => return raw(),
        };
        let months = bits(self.mon as u64, 1, 12);
        let month = match months.len() {
            12 => String::new(),
            1..=3 => format!(" en {}", and(months.iter().map(|x| MONTH_NAMES[*x as usize - 1].to_string()).collect())),
            _ => return raw(),
        };
        match days {
            Some(d) => format!("{d}{month} {time}"),
            None => format!("{time}{month}"),
        }
    }

    /// Does this minute (local time, seconds ignored) match?
    pub fn matches(&self, t: NaiveDateTime) -> bool {
        self.min & (1 << t.minute()) != 0 && self.hour & (1 << t.hour()) != 0 && self.day(t.date())
    }

    /// The next run after `t` (local minutes of `tz`; a minute a clock
    /// change skips is skipped, one it repeats runs at the first).
    pub fn next_after(&self, t: DateTime<Utc>, tz: Tz) -> Option<DateTime<Utc>> {
        let local = t.with_timezone(&tz).naive_local();
        let start = local.with_second(0)?.with_nanosecond(0)? + Duration::minutes(1);
        let mut d = start.date();
        for _ in 0..(366 * 5) {
            if self.day(d) {
                for h in (0..24).filter(|h| self.hour & (1 << h) != 0) {
                    for m in (0..60).filter(|m| self.min & (1 << m) != 0) {
                        let c = d.and_hms_opt(h, m, 0)?;
                        if c < start {
                            continue;
                        }
                        // A repeated minute runs at its first occurrence, not
                        // again at the second (then the first is behind `t`).
                        if let Some(u) = tz.from_local_datetime(&c).earliest().map(|u| u.with_timezone(&Utc)).filter(|u| *u > t) {
                            return Some(u);
                        }
                    }
                }
            }
            d = d.succ_opt()?;
        }
        None
    }
}

impl Cron {
    /// The coming year's runs a clock change touches in `tz`, said before
    /// saving (the rule is not applied silently): a minute skipped (that
    /// run is skipped), a minute repeated (one run, at the first).
    pub fn dst_notes(&self, tz: Tz, now: DateTime<Utc>) -> Vec<String> {
        let mut out = Vec::new();
        let mut d = now.with_timezone(&tz).date_naive();
        for _ in 0..400 {
            if self.day(d) {
                'day: for h in (0..24).filter(|h| self.hour & (1 << h) != 0) {
                    for m in (0..60).filter(|m| self.min & (1 << m) != 0) {
                        let Some(l) = d.and_hms_opt(h, m, 0) else { continue };
                        let note = match tz.from_local_datetime(&l) {
                            LocalResult::None => format!("{} n'existe pas à {} (on avance l'heure) : ce passage est sauté", date_fr(l), tz.name()),
                            LocalResult::Ambiguous(..) => format!("{} a lieu deux fois à {} (on recule l'heure) : un seul passage, au premier", date_fr(l), tz.name()),
                            LocalResult::Single(_) => continue,
                        };
                        out.push(note);
                        // One note a day is enough (an hourly task).
                        break 'day;
                    }
                }
                if out.len() >= 4 {
                    break;
                }
            }
            let Some(n) = d.succ_opt() else { break };
            d = n;
        }
        out
    }
}

/// A local date and time (`at:`): "2026-12-18 09:00" (or with a T).
pub fn parse_at(v: &str) -> Result<NaiveDateTime, String> {
    let v = v.trim();
    NaiveDateTime::parse_from_str(v, "%Y-%m-%d %H:%M")
        .or_else(|_| NaiveDateTime::parse_from_str(v, "%Y-%m-%dT%H:%M"))
        .map_err(|_| format!("at {v:?} : une date et une heure locales, par exemple `at: 2026-12-18 09:00`"))
}

/// A named zone (`tz:`), e.g. Europe/Zurich.
pub fn parse_tz(v: &str) -> Result<Tz, String> {
    v.trim().parse::<Tz>().map_err(|_| format!("tz {:?} : un fuseau horaire nommé, par exemple Europe/Zurich ou America/New_York", v.trim()))
}

/// A local time of `tz` that happens exactly once; one a clock change
/// skips or repeats is refused, with a time that would do.
pub fn local_utc(at: NaiveDateTime, tz: Tz) -> Result<DateTime<Utc>, String> {
    let other = || {
        let o = at + Duration::hours(1);
        match tz.from_local_datetime(&o) {
            LocalResult::Single(_) => format!(", par exemple {:02}:{:02}", o.hour(), o.minute()),
            _ => String::new(),
        }
    };
    match tz.from_local_datetime(&at) {
        LocalResult::Single(t) => Ok(t.with_timezone(&Utc)),
        LocalResult::None => Err(format!("{} n'existe pas à {} : on avance l'heure ce jour-là. Choisissez une autre heure{}", date_fr(at), tz.name(), other())),
        LocalResult::Ambiguous(..) => Err(format!("{} a lieu deux fois à {} : on recule l'heure ce jour-là. Choisissez une autre heure{}", date_fr(at), tz.name(), other())),
    }
}

// ----------------------------------------------------------- definitions

/// When a task runs: a cron, or once at a local date and time.
#[derive(Clone, Debug, PartialEq)]
pub enum When {
    Cron(Cron),
    Once(NaiveDateTime),
    /// No clock: a device's message starts it (`event: mqtt:<topic>`, mqtt.rs).
    Event,
}

/// A task definition, as read from the memory.
#[derive(Clone, Debug)]
pub struct Def {
    /// The repository's member (Me), or the team (None).
    pub repo_login: Option<String>,
    pub path: String,
    pub title: String,
    pub when: When,
    /// Its zone (`tz:`, else the team's).
    pub tz: Tz,
    /// `tz:` written in the file.
    pub tz_set: bool,
    pub owner: String,
    pub enabled: bool,
    pub max_turns: Option<u32>,
    /// `model:`, a short name of the team's models (models.rs; checked
    /// at the write, check_write); None: the team's model.
    pub model: Option<String>,
    pub body: String,
    /// A business event the task watches instead of asking the model
    /// (dunning.rs): `event: facture-echue`.
    pub event: Option<String>,
    /// The mailbox its drafts go to (`mailbox:`, an id of mail_accounts).
    pub mailbox: Option<String>,
    /// The drafts' subject (`subject:`), with the same {fields} as the body.
    pub subject: Option<String>,
    /// An MQTT event's `action:` (mqtt.rs): notify (None) or assistant.
    pub action: Option<String>,
    /// An MQTT event's `payload:`, the contents it expects (empty: any text).
    pub payload: Vec<String>,
}

impl Def {
    /// Its key in wgd_agent.schedule_runs.
    pub fn key(&self) -> String {
        match &self.repo_login {
            Some(l) => format!("me:{l}:{}", self.path),
            None => format!("team:{}", self.path),
        }
    }

    /// The next run after `t`: the cron's, or the one-off's while to come.
    pub fn next_after(&self, t: DateTime<Utc>) -> Option<DateTime<Utc>> {
        match &self.when {
            When::Cron(c) => c.next_after(t, self.tz),
            When::Once(a) => self.tz.from_local_datetime(a).single().map(|u| u.with_timezone(&Utc)).filter(|u| *u > t),
            When::Event => None,
        }
    }

    /// The header's words: the cron, or "at 2026-12-18 09:00".
    pub fn src(&self) -> String {
        match &self.when {
            When::Cron(c) => c.src.clone(),
            When::Once(a) => format!("at {}", a.format("%Y-%m-%d %H:%M")),
            When::Event => format!("event: {}", self.event.as_deref().unwrap_or_default()),
        }
    }

    /// For people: « chaque lundi à 08:00 », « une seule fois, le ven. 18
    /// déc. 2026 à 09:00 ».
    pub fn describe(&self) -> String {
        match &self.when {
            When::Cron(c) => c.describe(),
            When::Once(a) => once_fr(*a),
            When::Event => format!("à chaque message sur {}", crate::mqtt::topic_of(self).unwrap_or_default()),
        }
    }

    pub fn once(&self) -> Option<NaiveDateTime> {
        match &self.when {
            When::Once(a) => Some(*a),
            When::Cron(_) | When::Event => None,
        }
    }

    /// The one-off whose time has come (within the grace): its local time.
    pub fn due_once(&self, now: DateTime<Utc>) -> Option<NaiveDateTime> {
        let a = self.once()?;
        let u = self.tz.from_local_datetime(&a).single()?.with_timezone(&Utc);
        (u <= now && now - u <= Duration::minutes(ONCE_GRACE_MINUTES)).then_some(a)
    }

    /// The clock changes its schedule meets (Cron::dst_notes).
    pub fn notes(&self, now: DateTime<Utc>) -> Vec<String> {
        match &self.when {
            When::Cron(c) => c.dst_notes(self.tz, now),
            When::Once(_) | When::Event => vec![],
        }
    }
}

/// `tasks/<name>.md`, a name of letters, digits, - and _.
pub fn task_path(p: &str) -> bool {
    p.strip_prefix("tasks/").and_then(|n| n.strip_suffix(".md")).is_some_and(|n| {
        !n.is_empty() && n.len() <= 64 && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') && !n.starts_with('-')
    })
}

/// A task's model for its page and list: {name, label, allowed} (allowed
/// false: no longer one of the team's, its runs take the team's); null:
/// the team's model.
fn model_json(d: &Def) -> Value {
    match &d.model {
        Some(n) => match crate::models::get().find(n) {
            Some(c) => json!({ "name": c.name, "label": c.label(), "allowed": true }),
            None => json!({ "name": n, "label": n, "allowed": false }),
        },
        None => Value::Null,
    }
}

/// A definition from its file. `repo_login`: the member whose own memory
/// holds it (None: the team's).
pub fn parse(path: &str, text: &str, repo_login: Option<&str>) -> Result<Def, String> {
    if !task_path(path) {
        return Err(format!("{path}: a task is tasks/<name>.md (letters, digits, - and _)"));
    }
    let name = &path["tasks/".len()..path.len() - 3];
    // The header reader shared with the cards and SKILL.md (memory.rs
    // `cards::frontmatter`); a task starts with its `---` line (only a
    // byte-order mark before it), as set_enabled/set_when/with_body want.
    let t = text.trim_start_matches('\u{feff}');
    let starts = t.strip_prefix("---").is_some_and(|r| r.starts_with('\n') || r.starts_with("\r\n"));
    let (head, body) = match crate::memory::cards::frontmatter(t) {
        Ok(Some((h, b))) if starts => (h, b.trim()),
        Err(_) if starts => return Err(format!("{path}: the header has no closing `---`")),
        _ => return Err(format!("{path}: starts with a header between two `---` lines (schedule, owner…)")),
    };
    let (mut schedule, mut owner, mut title, mut enabled, mut max_turns, mut at, mut zone) = (None, None, None, true, None, None, None);
    let (mut event, mut mailbox, mut subject, mut model) = (None, None, None, None);
    let (mut action, mut payload) = (None, Vec::new());
    for f in crate::memory::cards::fields(head) {
        let (k, v) = f.map_err(|line| format!("{path}: {line:?} is not `key: value`"))?;
        let v = v.trim();
        match k.as_str() {
            "schedule" => schedule = Some(Cron::parse(v)?),
            "at" => at = Some(parse_at(v).map_err(|e| format!("{path}: {e}"))?),
            "tz" => zone = Some(parse_tz(v).map_err(|e| format!("{path}: {e}"))?),
            "owner" => owner = Some(v.to_string()),
            "title" => title = Some(v.to_string()).filter(|x| !x.is_empty()),
            "enabled" => {
                enabled = match v.to_ascii_lowercase().as_str() {
                    "true" | "yes" | "oui" | "on" => true,
                    "false" | "no" | "non" | "off" => false,
                    _ => return Err(format!("{path}: enabled is true or false")),
                }
            }
            "max_turns" => {
                max_turns = Some(v.parse::<u32>().ok().filter(|n| (1..=MAX_TURNS_CAP).contains(n)).ok_or_else(|| format!("{path}: max_turns from 1 to {MAX_TURNS_CAP}"))?)
            }
            "event" => {
                if let Some(t) = v.strip_prefix("mqtt:") {
                    crate::mqtt::check_filter(t.trim()).map_err(|e| format!("{path}: event: mqtt:{t}: {e}"))?;
                    event = Some(format!("mqtt:{}", t.trim()));
                    continue;
                }
                if !crate::dunning::EVENTS.contains(&v) {
                    return Err(format!("{path}: event: {v:?} is not an event wagudesk watches ({}, mqtt:<topic>)", crate::dunning::EVENTS.join(", ")));
                }
                event = Some(v.to_string());
            }
            "action" => match v {
                "notify" | "assistant" => action = Some(v.to_string()),
                _ => return Err(format!("{path}: action: notify (a notification, no model) or assistant (a run of the assistant)")),
            },
            "payload" => payload = v.split('|').map(str::trim).filter(|x| !x.is_empty()).map(|x| x.chars().take(100).collect()).collect(),
            "mailbox" => mailbox = Some(v.to_string()).filter(|x| !x.is_empty()),
            "subject" => subject = Some(v.to_string()).filter(|x| !x.is_empty()),
            "model" if v.is_empty() => {}
            "model" => {
                // `:` and `/`: a team's own `provider:model` (providers.rs).
                if v.len() > 200 || !v.chars().all(|c| c.is_ascii_alphanumeric() || "-_.:/@".contains(c)) {
                    return Err(format!("{path}: model: the name of one of the team's models (e.g. `model: mistral`, or `provider:model` on the team's own providers)"));
                }
                model = Some(v.to_ascii_lowercase());
            }
            other => return Err(format!("{path}: unknown key {other:?} (schedule, at, tz, owner, title, enabled, max_turns, model, event, mailbox, subject, action, payload)")),
        }
    }
    let (tz_set, tz) = (zone.is_some(), zone.unwrap_or_else(tz));
    let mqtt = event.as_deref().is_some_and(|e| e.starts_with("mqtt:"));
    let when = match (schedule, at) {
        (None, None) if mqtt => When::Event,
        (_, _) if mqtt => return Err(format!("{path}: an MQTT event starts the task: no schedule nor at")),
        (Some(c), None) => When::Cron(c),
        (None, Some(a)) => {
            local_utc(a, tz).map_err(|e| format!("{path}: {e}"))?;
            When::Once(a)
        }
        (Some(_), Some(_)) => return Err(format!("{path}: schedule (recurring) or at (once), not both")),
        (None, None) => return Err(format!("{path}: no schedule (e.g. `schedule: 0 8 * * 1`, Mondays at 8:00, or `at: 2026-12-18 09:00`, once)")),
    };
    if (event.is_none() || mqtt) && (mailbox.is_some() || subject.is_some()) {
        return Err(format!("{path}: mailbox and subject go with an event (e.g. `event: facture-echue`)"));
    }
    if !mqtt && (action.is_some() || !payload.is_empty()) {
        return Err(format!("{path}: action and payload go with an MQTT event (`event: mqtt:<topic>`)"));
    }
    if body.is_empty() {
        return Err(format!("{path}: no instructions after the header"));
    }
    if body.len() > BODY_MAX {
        return Err(format!("{path}: instructions over {} KiB: put the detail in a skill or a note, and name it", BODY_MAX / 1024));
    }
    let owner = match (repo_login, owner) {
        (Some(l), None) => l.to_string(),
        (Some(l), Some(o)) if o == l => o,
        (Some(l), Some(o)) => return Err(format!("{path}: in {l}'s own memory a task runs for {l}, not {o:?} (leave owner out)")),
        (None, Some(o)) if !o.is_empty() => o,
        (None, _) => return Err(format!("{path}: a team task says on whose behalf it runs: `owner: <login>`")),
    };
    let title = title.or_else(|| body.lines().find_map(|l| l.strip_prefix("# ")).map(|l| l.trim().to_string())).unwrap_or_else(|| name.to_string());
    Ok(Def {
        repo_login: repo_login.map(str::to_string),
        path: path.to_string(),
        title: title.chars().take(80).collect(),
        when,
        tz,
        tz_set,
        owner,
        enabled,
        max_turns,
        model,
        body: body.to_string(),
        event,
        mailbox,
        subject,
        action: action.filter(|a| a != "notify"),
        payload,
    })
}

/// A write to tasks/: the file must be a definition that runs (memory.rs,
/// before each commit). `before`: the file as it was; `members`: the
/// team's logins.
pub fn check_write(path: &str, text: &str, before: Option<&str>, repo_login: Option<&str>, members: &[Member]) -> Result<(), String> {
    let d = parse(path, text, repo_login)?;
    if !members.iter().any(|m| m.login == d.owner) {
        return Err(format!("{path}: owner {:?} is not a member of the team", d.owner));
    }
    // A model the team may not choose is refused (one written before the
    // list changed stays: its runs go on the team's model, said so).
    if let Some(m) = &d.model {
        let had = before.and_then(|b| parse(path, b, repo_login).ok()).and_then(|b| b.model);
        if had.as_ref() != Some(m) {
            crate::models::get().check(m).map_err(|e| format!("{path}: {e}"))?;
        }
    }
    // An MQTT event: the module on and its topic allowed (one kept as it
    // was stays, even if the list changed: it is then only ignored).
    if let Some(t) = crate::mqtt::topic_of(&d) {
        let had = before.and_then(|b| parse(path, b, repo_login).ok()).and_then(|b| b.event);
        if had.as_ref() != d.event.as_ref() {
            crate::mqtt::check_task_topic(t).map_err(|e| format!("{path}: {e}"))?;
        }
    }
    check_fresh(path, text, before, repo_login, Utc::now())
}

/// A one-off written for a time already gone would never run: refused.
/// One whose time went while it was there (it ran, or was missed) may be
/// kept as it is (its instructions changed, turned off).
pub fn check_fresh(path: &str, text: &str, before: Option<&str>, repo_login: Option<&str>, now: DateTime<Utc>) -> Result<(), String> {
    let d = parse(path, text, repo_login)?;
    let When::Once(a) = d.when else { return Ok(()) };
    if local_utc(a, d.tz)? + Duration::minutes(1) > now {
        return Ok(());
    }
    if before.and_then(|b| parse(path, b, repo_login).ok()).is_some_and(|b| b.when == d.when && b.tz == d.tz) {
        return Ok(());
    }
    Err(format!("{path}: {} ({}) est déjà passé : une tâche ponctuelle se planifie à une date à venir", date_fr(a), d.tz.name()))
}

/// The header with `enabled` set (added after `schedule` when absent).
pub fn set_enabled(text: &str, on: bool) -> Result<String, String> {
    let Some(rest) = text.strip_prefix("---\n") else { return Err("no header".into()) };
    let end = rest.find("\n---").ok_or("no header end")?;
    let (head, tail) = rest.split_at(end);
    let mut lines: Vec<String> = head.lines().filter(|l| !l.trim_start().starts_with("enabled:")).map(str::to_string).collect();
    let at = lines.iter().position(|l| l.trim_start().starts_with("schedule:")).map_or(lines.len(), |i| i + 1);
    lines.insert(at, format!("enabled: {on}"));
    Ok(format!("---\n{}{tail}", lines.join("\n")))
}

/// The definition run by a cron (`schedule`, checked first: one minute, at
/// most hourly) or once (`at`), in place of either. `zone`: written when given and not the team's (or when a `tz`
/// line was there); None keeps the `tz` line as it is.
pub fn set_when(text: &str, cron: Option<&str>, at: Option<&str>, zone: Option<&str>) -> Result<String, String> {
    let some = |v: Option<&str>| v.map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
    let (cron, at, zone) = (some(cron), some(at), some(zone));
    if [&cron, &at, &zone].iter().copied().flatten().any(|v| v.contains(['\n', '"'])) {
        return Err("schedule : une seule ligne, sans guillemets".into());
    }
    let line = match (&cron, &at) {
        (Some(c), None) => {
            Cron::parse(c)?;
            format!("schedule: \"{c}\"")
        }
        (None, Some(a)) => format!("at: {}", parse_at(a)?.format("%Y-%m-%d %H:%M")),
        _ => return Err("un horaire (schedule) ou une date (at), l'un des deux".into()),
    };
    if let Some(z) = &zone {
        parse_tz(z)?;
    }
    let Some(rest) = text.strip_prefix("---\n") else { return Err("no header".into()) };
    let end = rest.find("\n---").ok_or("no header end")?;
    let (head, tail) = rest.split_at(end);
    let key = |l: &str, k: &str| l.trim_start().strip_prefix(k).is_some_and(|r| r.trim_start().starts_with(':'));
    let (mut lines, mut at_line, mut had_tz) = (Vec::new(), None, false);
    for l in head.lines() {
        if key(l, "schedule") || key(l, "at") {
            at_line.get_or_insert(lines.len());
        } else if zone.is_some() && key(l, "tz") {
            had_tz = true;
        } else {
            lines.push(l.to_string());
        }
    }
    let i = at_line.unwrap_or(0);
    lines.insert(i, line);
    if let Some(z) = zone.filter(|z| had_tz || z.as_str() != tz().name()) {
        lines.insert(i + 1, format!("tz: {z}"));
    }
    Ok(format!("---\n{}{tail}", lines.join("\n")))
}

/// The definition with other instructions (its body); the header kept.
pub fn with_body(text: &str, body: &str) -> Result<String, String> {
    // As parse(): a BOM and CRLF line ends are fine (written back as LF).
    let text = text.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    let Some(rest) = text.strip_prefix("---\n") else { return Err("la tâche n'a pas d'en-tête entre deux lignes `---`".into()) };
    let end = rest.find("\n---").ok_or("l'en-tête de la tâche n'a pas de `---` de fin")?;
    let head = &rest[..end];
    let body = body.trim();
    if body.is_empty() {
        return Err("les instructions : ce que l'assistant doit faire".into());
    }
    // A title taken from the old body's first heading (no `title:`) stays
    // the task's title: written in the header when the new body has none.
    let old_body = rest[end..].trim_start_matches('\n').trim_start_matches("---").trim_start();
    let has_title = head.lines().any(|l| l.trim_start().starts_with("title:"));
    let heading = |b: &str| b.lines().map(str::trim).find(|l| !l.is_empty()).and_then(|l| l.strip_prefix("# ")).map(|t| t.trim().to_string());
    let head = match (has_title, heading(old_body), heading(body)) {
        (false, Some(t), None) => format!("{head}\ntitle: {t}"),
        _ => head.to_string(),
    };
    Ok(format!("---\n{head}\n---\n{body}\n"))
}

pub fn tz() -> Tz {
    std::env::var("AGENT_TZ").ok().and_then(|s| s.trim().parse().ok()).unwrap_or(chrono_tz::Europe::Zurich)
}

const WEEKDAYS: [&str; 7] = ["lun.", "mar.", "mer.", "jeu.", "ven.", "sam.", "dim."];
const MONTHS_FR: [&str; 12] = ["janv.", "févr.", "mars", "avr.", "mai", "juin", "juil.", "août", "sept.", "oct.", "nov.", "déc."];

/// "lun. 14 déc. 08:00", in the team's time.
pub fn when_fr(t: DateTime<Utc>, tz: Tz) -> String {
    let l = t.with_timezone(&tz);
    format!("{} {} {} {:02}:{:02}", WEEKDAYS[l.weekday().num_days_from_monday() as usize], l.day(), MONTHS_FR[l.month0() as usize], l.hour(), l.minute())
}

/// "dim. 28 mars 2027 02:30": a local date and time, with its year.
pub fn date_fr(l: NaiveDateTime) -> String {
    format!("{} {} {} {} {:02}:{:02}", WEEKDAYS[l.weekday().num_days_from_monday() as usize], l.day(), MONTHS_FR[l.month0() as usize], l.year(), l.hour(), l.minute())
}

/// « une seule fois, le ven. 18 déc. 2026 à 09:00 ».
pub fn once_fr(l: NaiveDateTime) -> String {
    format!("une seule fois, le {} {} {} {} à {:02}:{:02}", WEEKDAYS[l.weekday().num_days_from_monday() as usize], l.day(), MONTHS_FR[l.month0() as usize], l.year(), l.hour(), l.minute())
}

/// One line per task for the prompt's index (memory.rs render). `tz`: the
/// team's (a task's own zone is named when it differs).
pub fn index_line(path: &str, text: &str, repo_login: Option<&str>, whose: &str, now: DateTime<Utc>, tz: Tz) -> String {
    match parse(path, text, repo_login) {
        Ok(d) => {
            let state = if !d.enabled {
                "coupée".to_string()
            } else {
                match (d.next_after(now), d.once()) {
                    _ if d.when == When::Event => d.describe(),
                    (Some(n), _) => format!("prochaine : {}", when_fr(n, d.tz)),
                    (None, Some(_)) => "passée".into(),
                    (None, None) => "jamais".into(),
                }
            };
            let owner = if repo_login.is_none() { format!(", au nom de {}", d.owner) } else { String::new() };
            let zone = if d.tz != tz { format!(", {}", d.tz.name()) } else { String::new() };
            format!("- {path} ({whose}{owner}, `{}`{zone}, {state}) : {}", d.src(), d.title)
        }
        Err(e) => format!("- {path} ({whose}, NE TOURNE PAS : {e})"),
    }
}

// ------------------------------------------------------------- scheduler

/// The definitions now: the team's, then each member's.
pub(crate) async fn all_defs(app: &App) -> Vec<Result<Def, (String, Option<String>, String)>> {
    let Some(mem) = app.memory.clone() else { return vec![] };
    let mut out = Vec::new();
    match mem.task_files(None).await {
        Ok(files) => out.extend(files.into_iter().map(|(p, t)| parse(&p, &t, None).map_err(|e| (p, None, e)))),
        Err(e) => tracing::warn!("scheduled tasks of the team: {e}"),
    }
    for m in app.members.get().iter() {
        match mem.task_files(Some(&m.login)).await {
            Ok(files) => out.extend(files.into_iter().map(|(p, t)| parse(&p, &t, Some(&m.login)).map_err(|e| (p, Some(m.login.clone()), e)))),
            Err(e) => tracing::warn!(login = m.login, "scheduled tasks: {e}"),
        }
    }
    out
}

/// The invitations to tasks whose file is gone go (#44): the team's
/// memory and each member's own, each only when it could be read (a
/// memory that does not answer keeps its shares). Each invitee loses the
/// runs they opened (share::settle) and her lists are told. A task goes
/// only once seen gone at two sweeps in a row (#56: a memory answering
/// wrong once takes nothing); its own task (`sweep_shares`, at start then
/// every SHARES_SWEEP), apart from the runs. A task card deleted from the
/// page: `forget_task_shares_now`.
pub async fn forget_gone_shares(app: &Arc<App>) {
    static SEEN_GONE: std::sync::Mutex<Option<std::collections::HashMap<String, std::collections::HashSet<String>>>> = std::sync::Mutex::new(None);
    let Some(mem) = app.memory.clone() else { return };
    let mut scopes: Vec<(String, Option<String>)> = vec![("team:".into(), None)];
    scopes.extend(app.members.get().iter().map(|m| (format!("me:{}:", m.login), Some(m.login.clone()))));
    for (prefix, login) in scopes {
        let paths = match mem.task_paths(login.as_deref()).await {
            Ok(p) => p,
            Err(e) => {
                tracing::warn!(prefix, "task shares: memory not read: {e}");
                continue;
            }
        };
        let shared = match app.db.shared_task_keys(&prefix).await {
            Ok(x) => x,
            Err(e) => {
                tracing::warn!(prefix, "task shares: {e:#}");
                continue;
            }
        };
        let alive: std::collections::HashSet<String> = paths.iter().map(|p| format!("{prefix}{p}")).collect();
        let gone = {
            let mut g = SEEN_GONE.lock().unwrap_or_else(|e| e.into_inner());
            confirm_gone(g.get_or_insert_with(Default::default).entry(prefix.clone()).or_default(), &shared, &alive)
        };
        forget_task_shares(app, &gone).await;
    }
}

/// The shared tasks gone now (`shared` not in `alive`) that were already
/// gone at the last sweep (`seen`, updated: the ones gone for the first
/// time). A task back meanwhile starts over.
fn confirm_gone(seen: &mut std::collections::HashSet<String>, shared: &[String], alive: &std::collections::HashSet<String>) -> Vec<String> {
    let now: std::collections::HashSet<String> = shared.iter().filter(|k| !alive.contains(*k)).cloned().collect();
    let sure: Vec<String> = now.iter().filter(|k| seen.contains(*k)).cloned().collect();
    *seen = now.into_iter().filter(|k| !sure.contains(k)).collect();
    sure
}

/// A task card deleted from the page (#44): its shares go at once, once
/// its file is read gone (a member's deletion of a team task is only
/// proposed: the task stays, and so do its shares).
pub async fn forget_task_shares_now(app: &Arc<App>, login: Option<&str>, path: &str) {
    let Some(mem) = app.memory.clone() else { return };
    let key = match login {
        Some(l) => format!("me:{l}:{path}"),
        None => format!("team:{path}"),
    };
    match mem.task_paths(login).await {
        Ok(paths) if !paths.iter().any(|p| p == path) => forget_task_shares(app, &[key]).await,
        Ok(_) => {}
        Err(e) => tracing::warn!(task = key, "task shares: memory not read: {e}"),
    }
}

/// The invitations to these tasks (their keys) go, each invitee's runs
/// settled and her lists told.
async fn forget_task_shares(app: &Arc<App>, keys: &[String]) {
    if keys.is_empty() {
        return;
    }
    let (opened, gone) = match app.db.forget_gone_task_shares(keys).await {
        Ok(x) => x,
        Err(e) => {
            tracing::warn!("task shares: {e:#}");
            return;
        }
    };
    for (thread, l) in opened {
        let owner: Option<String> = sqlx::query_scalar("select owner from wgd_agent.threads where id = $1").bind(thread).fetch_optional(app.db.pool()).await.ok().flatten();
        crate::share::settle(app, &[thread], &l, owner.as_deref().unwrap_or("")).await;
    }
    for (key, l) in gone {
        tracing::info!(task = key, login = l, "task gone: its share taken back");
        app.tasks.send_to(&l, "threads", json!({ "task": key, "revoked": true }));
    }
}

/// How often the shares of tasks gone are looked for (#56: 5 minutes;
/// AGENT_SHARES_SWEEP_SECS, for the tests).
fn shares_sweep() -> std::time::Duration {
    let s = std::env::var("AGENT_SHARES_SWEEP_SECS").ok().and_then(|s| s.trim().parse::<u64>().ok()).filter(|s| *s > 0).unwrap_or(300);
    std::time::Duration::from_secs(s)
}

/// The sweep of the shares of tasks gone, on its own (#56: never in the
/// way of the runs): at start, then every `shares_sweep()`.
fn sweep_shares(app: Arc<App>) {
    tokio::spawn(async move {
        let mut t = tokio::time::interval(shares_sweep());
        t.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            t.tick().await;
            forget_gone_shares(&app).await;
        }
    });
}

/// The keys (`team:<path>`) of the team's tasks `login` is in charge of
/// now (their `owner:`): the journal shows her their runs (journal.rs).
pub async fn team_tasks_of(app: &App, login: &str) -> Vec<String> {
    let Some(mem) = app.memory.clone() else { return vec![] };
    match mem.task_files(None).await {
        Ok(files) => files.into_iter().filter_map(|(p, t)| parse(&p, &t, None).ok()).filter(|d| d.owner == login).map(|d| d.key()).collect(),
        Err(e) => {
            tracing::warn!("scheduled tasks of the team: {e}");
            vec![]
        }
    }
}

/// A run of the task is still going (queued, running, or waiting for a
/// confirmation): no second one (BACKLOG.md 02).
#[derive(Debug)]
pub struct Busy(pub Uuid);

impl std::fmt::Display for Busy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "un passage de cette tâche est déjà en cours")
    }
}

impl std::error::Error for Busy {}

/// Starts a run of `d` (trigger: schedule, manual) once for `due`; None:
/// already started for it; Err(Busy): a run of it still going.
pub async fn start(app: &Arc<App>, d: &Def, due: &str, trigger: &'static str) -> anyhow::Result<Option<Uuid>> {
    start_with(app, d, due, trigger, None).await
}

/// start(), for an MQTT event with the message that started it (mqtt.rs).
pub async fn start_with(app: &Arc<App>, d: &Def, due: &str, trigger: &'static str, received: Option<&crate::mqtt::Received>) -> anyhow::Result<Option<Uuid>> {
    if !app.members.get().iter().any(|m| m.login == d.owner) {
        anyhow::bail!("{} n'est plus membre de l'équipe", d.owner);
    }
    let thread = Uuid::new_v4();
    let mut tx = app.db.pool().begin().await?;
    // One start of a task at a time (two clicks, the loop and a click).
    sqlx::query("select pg_advisory_xact_lock(hashtext($1))").bind(d.key()).execute(&mut *tx).await?;
    // Already started for this due time (a repeated minute, a one-off seen
    // again within its grace): nothing, before the « still going » check.
    let started: bool = sqlx::query_scalar("select exists(select 1 from wgd_agent.schedule_runs where task = $1 and due = $2)").bind(d.key()).bind(due).fetch_one(&mut *tx).await?;
    if started {
        return Ok(None);
    }
    let going: Option<Uuid> = sqlx::query_scalar(
        "select s.thread_id from wgd_agent.schedule_runs s join wgd_agent.threads t on t.id = s.thread_id
         where s.task = $1 and (t.status is null or t.status in ('queued', 'running', 'waiting')) limit 1",
    )
    .bind(d.key())
    .fetch_optional(&mut *tx)
    .await?;
    if let Some(t) = going {
        return Err(Busy(t).into());
    }
    let r = sqlx::query("insert into wgd_agent.schedule_runs (task, due, owner, trigger) values ($1, $2, $3, $4) on conflict do nothing")
        .bind(d.key())
        .bind(due)
        .bind(&d.owner)
        .bind(trigger)
        .execute(&mut *tx)
        .await?;
    if r.rows_affected() == 0 {
        return Ok(None);
    }
    sqlx::query("insert into wgd_agent.threads (id, owner, title, kind, max_turns, event, model) values ($1, $2, $3, 'scheduled', $4, $5, $6)")
        .bind(thread)
        .bind(&d.owner)
        .bind(format!("⏰ {}", d.title))
        .bind(d.max_turns.map(|n| n as i32))
        .bind(&d.event)
        .bind(&d.model)
        .execute(&mut *tx)
        .await?;
    sqlx::query("update wgd_agent.schedule_runs set thread_id = $3 where task = $1 and due = $2").bind(d.key()).bind(due).bind(thread).execute(&mut *tx).await?;
    tx.commit().await?;
    let whose = match &d.repo_login {
        Some(_) => "ta mémoire".to_string(),
        None => "la mémoire de l'équipe".to_string(),
    };
    let how = if trigger == "manual" { "lancée à la main".to_string() } else { format!("planifiée `{}`", d.src()) };
    let mqtt = crate::mqtt::topic_of(d).is_some();
    let text = match &d.event {
        // A device's message (mqtt.rs): what came, as data.
        Some(_) if mqtt => crate::mqtt::opening(d, &whose, received),
        // Watched by wgd-agent itself (dunning.rs): no model, no credit.
        Some(_) => format!(
            "Tâche « {} » ({whose} : {}, {how}) : relance des factures échues. Wagudesk lit la comptabilité et prépare lui-même un brouillon de premier rappel par facture, sans l'assistant ; rien n'est envoyé.",
            d.title, d.path
        ),
        None => format!(
            "Tâche planifiée « {} » ({whose} : {}, {how}). Personne ne suit cette conversation en direct : fais la tâche, puis termine par un court compte rendu (ce qui a été fait, ce qui attend une décision).\n\n{}",
            d.title, d.path, d.body
        ),
    };
    let message = oi_kit_provider_types::conversation::message::Message::user().with_text(text).with_id(Uuid::new_v4().to_string());
    let client = Uuid::parse_str(message.id.as_deref().unwrap_or_default()).unwrap_or_else(|_| Uuid::new_v4());
    app.db.add_user_message(thread, client, &message, &d.title, None).await?;
    let live = app.live(thread);
    if let Some(cancel) = live.start() {
        match d.event {
            Some(_) if mqtt && !crate::mqtt::assistant(d) => {
                tokio::spawn(crate::mqtt::run_notify(app.clone(), thread, d.clone(), received.cloned(), live, cancel, trigger));
            }
            Some(_) if mqtt => {
                tokio::spawn(crate::run::run_task(app.clone(), thread, d.owner.clone(), live, cancel, trigger));
            }
            Some(_) => {
                tokio::spawn(crate::dunning::run(app.clone(), thread, d.clone(), live, cancel, trigger));
            }
            None => {
                tokio::spawn(crate::run::run_task(app.clone(), thread, d.owner.clone(), live, cancel, trigger));
            }
        }
    }
    tracing::info!(task = d.key(), owner = d.owner, due, trigger, %thread, "scheduled task started");
    Ok(Some(thread))
}

/// A scheduled start; its due time is the local minute in the task's zone
/// (the key: a minute a clock change repeats has one).
async fn fire(app: &Arc<App>, d: &Def, local: NaiveDateTime) {
    match start(app, d, &local.format("%Y-%m-%dT%H:%M").to_string(), "schedule").await {
        Err(e) if e.downcast_ref::<Busy>().is_some() => tracing::info!(task = d.key(), "skipped: its last run is still going"),
        Err(e) => tracing::warn!(task = d.key(), "scheduled task not started: {e:#}"),
        Ok(_) => {}
    }
}

/// The loop: every 20 s, the UTC minutes since the last look (at most 5,
/// none twice), each read in the task's zone; the one-offs whose time has
/// come (within ONCE_GRACE_MINUTES); each hour, the departed members'
/// threads.
pub fn spawn(app: Arc<App>) {
    if app.memory.is_none() {
        return;
    }
    sweep_shares(app.clone());
    tokio::spawn(async move {
        let mut last: Option<DateTime<Utc>> = None;
        let mut purged: Option<std::time::Instant> = None;
        let mut t = tokio::time::interval(std::time::Duration::from_secs(20));
        loop {
            t.tick().await;
            let now = Utc::now();
            let Some(minute) = now.with_second(0).and_then(|x| x.with_nanosecond(0)) else { continue };
            let from = match last {
                Some(l) if l >= minute => continue,
                Some(l) => (l + Duration::minutes(1)).max(minute - Duration::minutes(4)),
                None => minute,
            };
            last = Some(minute);
            let defs = all_defs(&app).await;
            let mut m = from;
            while m <= minute {
                for d in defs.iter().flatten().filter(|d| d.enabled) {
                    let When::Cron(c) = &d.when else { continue };
                    let local = m.with_timezone(&d.tz).naive_local();
                    if c.matches(local) {
                        fire(&app, d, local).await;
                    }
                }
                m += Duration::minutes(1);
            }
            for d in defs.iter().flatten().filter(|d| d.enabled) {
                if let Some(local) = d.due_once(now) {
                    fire(&app, d, local).await;
                }
            }
            if purged.is_none_or(|p| p.elapsed().as_secs() >= 3600) {
                purged = Some(std::time::Instant::now());
                if let Err(e) = departed(&app).await {
                    tracing::warn!("departed members: {e:#}");
                }
                if let Err(e) = crate::notify::purge(&app).await {
                    tracing::warn!("old notifications: {e:#}");
                }
                if let Err(e) = crate::journal::purge(&app).await {
                    tracing::warn!("old journal entries: {e:#}");
                }
            }
        }
    });
}

fn departed_days() -> i32 {
    std::env::var("AGENT_DEPARTED_DAYS").ok().and_then(|v| v.trim().parse().ok()).filter(|d| *d >= 1).unwrap_or(30)
}

/// Threads of logins gone from the members: noted, then deleted after
/// AGENT_DEPARTED_DAYS (M6). Nothing when the members cannot be read.
async fn departed(app: &App) -> anyhow::Result<()> {
    let logins: Vec<String> = app.members.get().iter().map(|m| m.login.clone()).collect();
    if logins.is_empty() {
        return Ok(());
    }
    let db = app.db.pool();
    sqlx::query("delete from wgd_agent.departed where login = any($1)").bind(&logins).execute(db).await?;
    sqlx::query("insert into wgd_agent.departed (login) select distinct owner from wgd_agent.threads where owner <> all($1) on conflict do nothing").bind(&logins).execute(db).await?;
    let gone = sqlx::query("delete from wgd_agent.threads where owner in (select login from wgd_agent.departed where since < now() - make_interval(days => $1))")
        .bind(departed_days())
        .execute(db)
        .await?;
    if gone.rows_affected() > 0 {
        tracing::info!(threads = gone.rows_affected(), "departed members' threads deleted");
    }
    Ok(())
}

// ------------------------------------------------------------------- API

pub fn router(app: Arc<App>) -> Router {
    Router::new()
        .route("/api/v1/schedules", get(list))
        .route("/api/v1/schedules/run", post(run_now))
        .route("/api/v1/schedules/enabled", post(enabled))
        .route("/api/v1/schedules/schedule", post(reschedule))
        .route("/api/v1/schedules/preview", get(preview))
        .route("/api/v1/schedules/task", get(task_page))
        .route("/api/v1/schedules/body", post(set_body))
        .route("/api/v1/schedules/shares", axum::routing::put(share_task).delete(unshare_task))
        .with_state(app)
}

fn err(code: StatusCode, msg: &str) -> Response {
    (code, Json(json!({ "error": msg }))).into_response()
}

/// A change the memory refused: 422, but an unknown task is 404 like
/// everywhere else (def_of).
fn refused(e: &str) -> Response {
    let code = if e == "tâche inconnue" { StatusCode::NOT_FOUND } else { StatusCode::UNPROCESSABLE_ENTITY };
    err(code, e)
}

fn is_admin(m: &Member) -> bool {
    m.role == "admin" || m.role == "owner"
}

/// May `m` see the runs of `d` (and start one)? Theirs; the team's: its
/// owner and the admins (M4).
fn may_run(m: &Member, d: &Def) -> bool {
    match &d.repo_login {
        Some(l) => *l == m.login,
        None => d.owner == m.login || is_admin(m),
    }
}

async fn last_run(app: &App, key: &str) -> anyhow::Result<Option<Value>> {
    let r = sqlx::query(
        "select s.created_at, s.trigger, s.thread_id, t.status, t.summary, t.owner from wgd_agent.schedule_runs s
         left join wgd_agent.threads t on t.id = s.thread_id where s.task = $1 order by s.created_at desc limit 1",
    )
    .bind(key)
    .fetch_optional(app.db.pool())
    .await?;
    Ok(r.map(|r| {
        json!({ "at": r.get::<DateTime<Utc>, _>("created_at"), "trigger": r.get::<String, _>("trigger"), "thread": r.get::<Option<Uuid>, _>("thread_id"),
                "status": r.get::<Option<String>, _>("status"), "summary": r.get::<Option<String>, _>("summary"), "owner": r.get::<Option<String>, _>("owner") })
    }))
}

/// GET /api/v1/schedules: the team's tasks, mine, and the other members'
/// own tasks shared with me (docs/BACKLOG.md 09: `of`, `shared`).
async fn list(State(app): State<Arc<App>>, h: HeaderMap) -> Response {
    let m = match crate::api::who(&app, &h) {
        Ok(m) => m,
        Err(r) => return r,
    };
    let Some(mem) = app.memory.clone() else { return err(StatusCode::CONFLICT, "la mémoire n'est pas joignable") };
    let tz = tz();
    let now = Utc::now();
    let shared_with_me = app.db.tasks_shared_with(&m.login).await.unwrap_or_default();
    // (repository's member, scope, whose own task when not mine, path, text)
    let mut sources: Vec<(Option<String>, &'static str, Option<String>, String, String)> = Vec::new();
    for (login, scope) in [(None, "team"), (Some(m.login.clone()), "me")] {
        let files = match mem.task_files(login.as_deref()).await {
            Ok(f) => f,
            Err(e) => {
                tracing::warn!("schedules: {e}");
                return err(StatusCode::BAD_GATEWAY, "la mémoire ne répond pas (mcp-git) : réessayez dans un instant");
            }
        };
        sources.extend(files.into_iter().map(|(p, t)| (login.clone(), scope, None, p, t)));
    }
    let mut seen_keys = std::collections::HashSet::new();
    for i in &shared_with_me {
        if let Some(("me", Some(o), p)) = key_parts(&i.task) {
            if seen_keys.insert(i.task.clone()) {
                // Gone from her memory: nothing to show.
                if let Ok((t, _)) = mem.task_file(Some(&o), &p).await {
                    sources.push((Some(o.clone()), "me", Some(o), p, t));
                }
            }
        }
    }
    let mut out = Vec::new();
    for (login, scope, of, path, text) in sources {
        match parse(&path, &text, login.as_deref()) {
            Ok(d) => {
                let see = may_run(&m, &d);
                let key = d.key();
                let sharers: Vec<&crate::store::TaskInvite> = shared_with_me.iter().filter(|i| i.task == key).collect();
                let by_sharer = |o: Option<&str>| o.is_some_and(|o| sharers.iter().any(|i| i.owner == o));
                let mut last = if see || !sharers.is_empty() { last_run(&app, &key).await.unwrap_or(None) } else { None };
                // An invitee: only a run it was shared for.
                if !see && last.as_ref().is_some_and(|l| !by_sharer(l["owner"].as_str())) {
                    last = None;
                }
                // The thread opens for its owner, (read only) for an admin when it is the team's, for an invitee.
                if let Some(l) = last.as_mut().filter(|l| l["owner"].as_str() != Some(&m.login) && !(scope == "team" && is_admin(&m)) && !by_sharer(l["owner"].as_str())) {
                    l["thread"] = Value::Null;
                }
                let next = if d.enabled { d.next_after(now) } else { None };
                // `by`: who invited (the member it runs as, or an admin for the team's); `owner`: whose runs.
                let shared = sharers.first().map(|i| json!({ "by": i.shared_by, "by_name": crate::api::name_of(&app, &i.shared_by), "owner": i.owner, "role": i.role.as_str() }));
                out.push(json!({
                    "scope": scope, "of": of, "path": d.path, "title": d.title, "schedule_text": d.describe(), "owner": d.owner, "enabled": d.enabled,
                    "max_turns": d.max_turns, "model": model_json(&d), "next": next, "next_text": next.map(|n| when_fr(n, d.tz)),
                    "tz": d.tz.name(), "tz_set": d.tz_set, "notes": d.notes(now),
                    "schedule": match &d.when { When::Cron(c) => Some(c.src.clone()), When::Once(_) | When::Event => None },
                    "at": d.once().map(|a| a.format("%Y-%m-%d %H:%M").to_string()),
                    // A one-off whose time went (it stays, its run in the history).
                    "passed": d.once().is_some() && d.next_after(now).is_none(),
                    "owner_member": app.members.get().iter().any(|x| x.login == d.owner),
                    "event": d.event, "mailbox": d.mailbox, "action": d.action, "payload": d.payload, "shared": shared,
                    "last": last, "can_run": see, "can_toggle": of.is_none() && (scope == "me" || is_admin(&m)),
                }))
            }
            // Someone else's broken task: not hers to fix, not shown.
            Err(_) if of.is_some() => {}
            Err(e) => out.push(json!({ "scope": scope, "path": path, "error": e, "can_run": false, "can_toggle": false })),
        }
    }
    Json(json!({ "tz": tz.name(), "tasks": out, "can_admin": is_admin(&m) })).into_response()
}

#[derive(Deserialize)]
struct Which {
    scope: String,
    path: String,
    #[serde(default)]
    enabled: Option<bool>,
    #[serde(default)]
    schedule: Option<String>,
    #[serde(default)]
    at: Option<String>,
    #[serde(default)]
    tz: Option<String>,
}

/// The definition the request names, read now.
async fn def_of(app: &App, m: &Member, w: &Which) -> Result<Def, Response> {
    let mem = app.memory.clone().ok_or_else(|| err(StatusCode::CONFLICT, "la mémoire n'est pas joignable"))?;
    let login = match w.scope.as_str() {
        "me" => Some(m.login.as_str()),
        "team" => None,
        _ => return Err(err(StatusCode::NOT_FOUND, "mémoire inconnue (me ou team)")),
    };
    let files = mem.task_files(login).await.map_err(|_| err(StatusCode::BAD_GATEWAY, "la mémoire ne répond pas (mcp-git)"))?;
    let (p, t) = files.into_iter().find(|(p, _)| *p == w.path).ok_or_else(|| err(StatusCode::NOT_FOUND, "tâche inconnue"))?;
    parse(&p, &t, login).map_err(|e| err(StatusCode::UNPROCESSABLE_ENTITY, &e))
}

async fn run_now(State(app): State<Arc<App>>, h: HeaderMap, Json(w): Json<Which>) -> Response {
    let m = match crate::api::who(&app, &h) {
        Ok(m) => m,
        Err(r) => return r,
    };
    let d = match def_of(&app, &m, &w).await {
        Ok(d) => d,
        Err(r) => return r,
    };
    if !may_run(&m, &d) {
        return err(StatusCode::FORBIDDEN, "seuls la personne au nom de qui elle tourne et les admins lancent cette tâche");
    }
    match start(&app, &d, &format!("manual:{}", Uuid::new_v4()), "manual").await {
        Ok(thread) => Json(json!({ "thread": thread, "mine": d.owner == m.login })).into_response(),
        Err(e) => match e.downcast_ref::<Busy>() {
            // Its thread: for its owner, and an admin for the team's (read only).
            Some(Busy(t)) => (StatusCode::CONFLICT, Json(json!({ "error": "un passage de cette tâche est déjà en cours : attendez qu'il finisse", "thread": (d.owner == m.login || (d.repo_login.is_none() && is_admin(&m))).then_some(*t) }))).into_response(),
            None => err(StatusCode::CONFLICT, &format!("{e:#}")),
        },
    }
}

async fn enabled(State(app): State<Arc<App>>, h: HeaderMap, Json(w): Json<Which>) -> Response {
    let m = match crate::api::who(&app, &h) {
        Ok(m) => m,
        Err(r) => return r,
    };
    let Some(on) = w.enabled else { return err(StatusCode::BAD_REQUEST, "enabled: true ou false") };
    if w.scope == "team" && !is_admin(&m) {
        return err(StatusCode::FORBIDDEN, "une tâche de l'équipe se coupe par une admin (ou demandez à l'assistant : ce sera une proposition)");
    }
    let Some(mem) = app.memory.clone() else { return err(StatusCode::CONFLICT, "la mémoire n'est pas joignable") };
    let scope = if w.scope == "team" { Scope::Team } else { Scope::Me };
    match mem.set_task_enabled(scope, &m, &w.path, on).await {
        Ok(msg) => Json(json!({ "ok": true, "message": msg })).into_response(),
        Err(e) => refused(&e),
    }
}

/// A new schedule (the page): a cron or a one-off (`at`), its zone; same
/// rights as turning it off; checked, then committed (the next run follows
/// it, a run going on is not touched).
async fn reschedule(State(app): State<Arc<App>>, h: HeaderMap, Json(w): Json<Which>) -> Response {
    let m = match crate::api::who(&app, &h) {
        Ok(m) => m,
        Err(r) => return r,
    };
    let filled = |v: &Option<String>| v.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
    let (cron, at) = (filled(&w.schedule), filled(&w.at));
    if cron.is_some() == at.is_some() {
        return err(StatusCode::BAD_REQUEST, "schedule (l'horaire, cron) ou at (une date et une heure), l'un des deux");
    }
    if w.scope == "team" && !is_admin(&m) {
        return err(StatusCode::FORBIDDEN, "l'horaire d'une tâche de l'équipe se change par une admin (ou demandez à l'assistant : ce sera une proposition)");
    }
    let Some(mem) = app.memory.clone() else { return err(StatusCode::CONFLICT, "la mémoire n'est pas joignable") };
    let scope = if w.scope == "team" { Scope::Team } else { Scope::Me };
    match mem.set_task_schedule(scope, &m, &w.path, cron.as_deref(), at.as_deref(), filled(&w.tz).as_deref()).await {
        Ok(msg) => Json(json!({ "ok": true, "message": msg })).into_response(),
        Err(e) => refused(&e),
    }
}

#[derive(Deserialize)]
struct Preview {
    #[serde(default)]
    schedule: String,
    #[serde(default)]
    at: String,
    #[serde(default)]
    tz: String,
}

/// The next runs of a schedule (a cron, or a one-off: `at`) in its zone
/// (`tz`, else the team's), before saving it, with the clock changes it
/// meets (notes); or why it would not run (a local time skipped or
/// repeated, a one-off already gone).
async fn preview(State(app): State<Arc<App>>, h: HeaderMap, axum::extract::Query(p): axum::extract::Query<Preview>) -> Response {
    if let Err(r) = crate::api::who(&app, &h) {
        return r;
    }
    let tz = if p.tz.trim().is_empty() {
        tz()
    } else {
        match parse_tz(&p.tz) {
            Ok(z) => z,
            Err(e) => return err(StatusCode::UNPROCESSABLE_ENTITY, &e),
        }
    };
    let now = Utc::now();
    if !p.at.trim().is_empty() {
        let at = match parse_at(&p.at) {
            Ok(a) => a,
            Err(e) => return err(StatusCode::UNPROCESSABLE_ENTITY, &e),
        };
        return match local_utc(at, tz) {
            Err(e) => err(StatusCode::UNPROCESSABLE_ENTITY, &e),
            Ok(u) if u + Duration::minutes(1) <= now => err(StatusCode::UNPROCESSABLE_ENTITY, &format!("{} ({}) est déjà passé : choisissez une date à venir", date_fr(at), tz.name())),
            Ok(_) => Json(json!({ "tz": tz.name(), "next": [date_fr(at)], "text": once_fr(at), "notes": [] })).into_response(),
        };
    }
    let c = match Cron::parse(&p.schedule) {
        Ok(c) => c,
        Err(e) => return err(StatusCode::UNPROCESSABLE_ENTITY, &e),
    };
    let mut next = Vec::new();
    let mut at = now;
    while next.len() < 3 {
        let Some(n) = c.next_after(at, tz) else { break };
        next.push(when_fr(n, tz));
        at = n;
    }
    Json(json!({ "tz": tz.name(), "next": next, "text": c.describe(), "notes": c.dst_notes(tz, now) })).into_response()
}

#[derive(Deserialize)]
struct TaskQuery {
    scope: String,
    path: String,
    /// Another member's own task shared with me: whose.
    #[serde(default)]
    of: Option<String>,
}

/// GET /api/v1/schedules/task?scope=&path= (audit 3C): one task's page:
/// its definition and instructions (with the commit they were read at),
/// its next runs, and its runs (for whoever may see them: may_run), each
/// with its state, cost, duration, and its thread for its owner (an admin
/// too for the team's: read only).
async fn task_page(State(app): State<Arc<App>>, h: HeaderMap, axum::extract::Query(q): axum::extract::Query<TaskQuery>) -> Response {
    let m = match crate::api::who(&app, &h) {
        Ok(m) => m,
        Err(r) => return r,
    };
    let Some(mem) = app.memory.clone() else { return err(StatusCode::CONFLICT, "la mémoire n'est pas joignable") };
    // Another member's own task: only shared with me (else unknown, as any).
    let of = q.of.as_deref().map(str::trim).filter(|o| !o.is_empty() && *o != m.login);
    let login = match (q.scope.as_str(), of) {
        ("me", None) => Some(m.login.as_str()),
        ("me", Some(o)) => Some(o),
        ("team", None) => None,
        _ => return err(StatusCode::NOT_FOUND, "mémoire inconnue (me ou team)"),
    };
    // Only a task's file (tasks/<name>.md): not a door to the rest of a memory.
    if !task_path(&q.path) || q.path.contains("..") {
        return err(StatusCode::NOT_FOUND, "tâche inconnue");
    }
    if let Some(o) = of {
        match app.db.task_shared_to(&format!("me:{o}:{}", q.path), &m.login).await {
            Ok(s) if s.iter().any(|i| i.owner == o) => {}
            Ok(_) => return err(StatusCode::NOT_FOUND, "tâche inconnue"),
            Err(e) => {
                tracing::error!("task page: {e:#}");
                return err(StatusCode::INTERNAL_SERVER_ERROR, "erreur interne");
            }
        }
    }
    let (text, commit) = match mem.task_file(login, &q.path).await {
        Ok(x) => x,
        Err(e) => return err(StatusCode::NOT_FOUND, &e),
    };
    let d = match parse(&q.path, &text, login) {
        Ok(d) => d,
        // Never the raw text: the error says what is wrong.
        Err(e) => return Json(json!({ "scope": q.scope, "path": q.path, "error": e, "commit": commit })).into_response(),
    };
    let tz = d.tz;
    let now = Utc::now();
    let mut next = Vec::new();
    let mut at = now;
    while d.enabled && next.len() < 5 {
        let Some(n) = d.next_after(at) else { break };
        next.push(json!({ "at": n, "text": when_fr(n, tz) }));
        at = n;
    }
    let see = may_run(&m, &d);
    // Shared with me (docs/BACKLOG.md 09): by whom (the runs as that member
    // are open to me), how.
    let shared = app.db.task_shared_to(&d.key(), &m.login).await.unwrap_or_default();
    let by_sharer = |owner: Option<&str>| owner.is_some_and(|o| shared.iter().any(|i| i.owner == o));
    let mut runs = Vec::new();
    if see || !shared.is_empty() {
        let rows = sqlx::query(
            "select s.created_at, s.trigger, s.thread_id, t.status, t.summary, t.owner,
                    (select coalesce(sum(r.cost), 0) from wgd_agent.runs r where r.thread_id = s.thread_id) as cost,
                    (select string_agg(distinct m, ', ') from wgd_agent.runs r, unnest(string_to_array(r.model, ', ')) m where r.thread_id = s.thread_id) as model,
                    (select extract(epoch from max(coalesce(r.ended_at, now())) - min(r.started_at)) from wgd_agent.runs r where r.thread_id = s.thread_id)::float8 as seconds
             from wgd_agent.schedule_runs s left join wgd_agent.threads t on t.id = s.thread_id
             where s.task = $1 order by s.created_at desc limit 30",
        )
        .bind(d.key())
        .fetch_all(app.db.pool())
        .await
        .unwrap_or_default();
        let open = |owner: Option<&str>| owner == Some(m.login.as_str()) || (d.repo_login.is_none() && is_admin(&m)) || by_sharer(owner);
        for r in rows {
            let owner: Option<String> = r.get("owner");
            // An invitee sees the runs it was shared for, not the others.
            if !see && !by_sharer(owner.as_deref()) {
                continue;
            }
            runs.push(json!({
                "at": r.get::<DateTime<Utc>, _>("created_at"), "at_text": when_fr(r.get::<DateTime<Utc>, _>("created_at"), tz),
                "trigger": r.get::<String, _>("trigger"), "status": r.get::<Option<String>, _>("status"), "summary": r.get::<Option<String>, _>("summary"),
                "cost": r.get::<f64, _>("cost"), "seconds": r.get::<Option<f64>, _>("seconds"),
                "model": crate::tasks::model_labels(r.get::<Option<String>, _>("model").as_deref()),
                "thread": if open(owner.as_deref()) { json!(r.get::<Option<Uuid>, _>("thread_id")) } else { Value::Null },
            }));
        }
    }
    // Who may change its instructions here: one's own; the team's, an admin
    // (on main) or a member (as a proposal); not someone else's own task.
    let edit = if of.is_some() { "none" } else if q.scope == "me" || is_admin(&m) { "direct" } else { "proposal" };
    let sharing = match task_sharing(&app, &m, &d, &shared).await {
        Ok(v) => v,
        Err(e) => return internal(e),
    };
    Json(json!({
        "scope": q.scope, "of": of, "path": d.path, "title": d.title, "schedule": d.src(), "schedule_text": d.describe(), "owner": d.owner,
        "enabled": d.enabled, "max_turns": d.max_turns, "model": model_json(&d), "body": d.body.trim(), "commit": commit, "tz": tz.name(), "tz_set": d.tz_set,
        "once": d.once().is_some(), "passed": d.once().is_some() && d.next_after(now).is_none(), "notes": d.notes(now),
        "next": next, "runs": runs, "can_run": see, "can_toggle": of.is_none() && (q.scope == "me" || is_admin(&m)), "edit": edit,
        "history": see || !shared.is_empty(), "sharing": sharing,
        "event": d.event, "action": d.action, "payload": d.payload,
        "cooldown_s": crate::mqtt::config().map(|c| c.cooldown.as_secs()),
    }))
    .into_response()
}

/// May `m` share `d` (its runs as its owner)? The member it runs as; for
/// the team's, an admin too, on the owner's behalf (docs/BACKLOG.md 09,
/// follow-up). Never another member's own task.
fn may_share(m: &Member, d: &Def) -> bool {
    (d.owner == m.login && may_run(m, d)) || (d.repo_login.is_none() && is_admin(m))
}

/// May `m` see and take back the invitations of `d` to the runs that ran
/// as `owner`? Its current owner's: whoever may share it (may_share). A
/// former owner's (a team task changed owner; they still open her past
/// runs, docs/BACKLOG.md 09): an admin, and that former owner herself
/// (still a member: she shared them). Never on another member's own task.
fn may_unshare_for(m: &Member, d: &Def, owner: &str) -> bool {
    if owner == d.owner {
        return may_share(m, d);
    }
    d.repo_login.is_none() && (is_admin(m) || owner == m.login)
}

/// A task's sharing as `m` sees it on its page: for whoever may share it
/// (may_share), the invitations to its owner's runs (each with who made
/// it: she or an admin) and the members one may invite (`manage`;
/// `on_behalf`: an admin sharing another's runs); for an invitee, who
/// shared it with her, whose runs, and how (`mine`); `past`: the
/// invitations still opening a former owner's runs (a team task changed
/// owner), for whoever may take them back (may_unshare_for: an admin, all
/// of them; a former owner, hers), each with that owner.
async fn task_sharing(app: &App, m: &Member, d: &Def, shared: &[crate::store::TaskInvite]) -> anyhow::Result<Value> {
    let name = |l: &str| crate::api::name_of(app, l);
    let manage = may_share(m, d);
    let past: Vec<Value> = if d.repo_login.is_none() {
        app.db
            .task_shares_all(&d.key())
            .await?
            .iter()
            .filter(|(o, _)| *o != d.owner && may_unshare_for(m, d, o))
            .map(|(o, s)| json!({ "owner": o, "owner_name": name(o), "login": s.login, "name": name(&s.login), "role": s.role, "at": s.at, "shared_by": s.shared_by, "shared_by_name": name(&s.shared_by) }))
            .collect()
    } else {
        vec![]
    };
    let (shares, members) = if manage {
        let s = app.db.task_shares(&d.key(), &d.owner).await?;
        let members: Vec<Value> = app
            .members
            .get()
            .iter()
            .filter(|x| x.login != m.login && x.login != d.owner && !s.iter().any(|y| y.login == x.login))
            .map(|x| json!({ "login": x.login, "name": name(&x.login) }))
            .collect();
        let shares = s.iter().map(|s| json!({ "login": s.login, "name": name(&s.login), "role": s.role, "at": s.at, "shared_by": s.shared_by, "shared_by_name": name(&s.shared_by) })).collect::<Vec<_>>();
        (shares, members)
    } else {
        (vec![], vec![])
    };
    let mine: Vec<Value> = shared
        .iter()
        .filter(|i| i.owner != m.login)
        .map(|i| json!({ "shared_by": i.shared_by, "shared_by_name": name(&i.shared_by), "owner": i.owner, "owner_name": name(&i.owner), "role": i.role.as_str() }))
        .collect();
    Ok(json!({ "manage": manage, "on_behalf": manage && d.owner != m.login, "shares": shares, "past": past, "members": members, "mine": mine, "owner": d.owner, "owner_name": name(&d.owner) }))
}

/// A task's key in parts: (scope, the member whose own task it is, path).
pub fn key_parts(key: &str) -> Option<(&'static str, Option<String>, String)> {
    if let Some(p) = key.strip_prefix("team:") {
        return Some(("team", None, p.to_string()));
    }
    let (l, p) = key.strip_prefix("me:")?.split_once(':')?;
    Some(("me", Some(l.to_string()), p.to_string()))
}

/// The task a thread is a run of, in parts (key_parts); None: not one.
pub async fn task_of_thread(app: &App, thread: Uuid) -> anyhow::Result<Option<(&'static str, Option<String>, String)>> {
    let key: Option<String> = sqlx::query_scalar("select task from wgd_agent.schedule_runs where thread_id = $1").bind(thread).fetch_optional(app.db.pool()).await?;
    Ok(key.as_deref().and_then(key_parts))
}

#[derive(Deserialize)]
struct TaskShareReq {
    scope: String,
    path: String,
    login: String,
    #[serde(default)]
    role: String,
    /// The page warned that its runs, their tool results and its instructions become visible.
    #[serde(default)]
    acknowledged: bool,
    /// Leaving another member's own task: whose.
    #[serde(default)]
    of: Option<String>,
    /// Taking an invitation back: the owner whose runs it opens, when not
    /// the task's current one (a team task changed owner; may_unshare_for).
    #[serde(default)]
    owner: Option<String>,
}

impl TaskShareReq {
    fn which(&self) -> Which {
        Which { scope: self.scope.clone(), path: self.path.clone(), enabled: None, schedule: None, at: None, tz: None }
    }
}

/// The task `m` may share (may_share: 403 for anyone else; another
/// member's own task is not even found, def_of reads `m`'s).
async fn sharable_def(app: &App, m: &Member, r: &TaskShareReq) -> Result<Def, Response> {
    let d = def_of(app, m, &r.which()).await?;
    if !may_share(m, &d) {
        return Err(err(StatusCode::FORBIDDEN, "seuls la personne au nom de qui la tâche tourne et, pour une tâche d'équipe, les admins la partagent"));
    }
    Ok(d)
}

/// The last run of `key` that ran as `owner` (a notification points to a thread).
async fn last_run_as(app: &App, key: &str, owner: &str) -> Option<Uuid> {
    sqlx::query_scalar("select s.thread_id from wgd_agent.schedule_runs s join wgd_agent.threads t on t.id = s.thread_id where s.task = $1 and t.owner = $2 order by s.created_at desc limit 1")
        .bind(key)
        .bind(owner)
        .fetch_optional(app.db.pool())
        .await
        .ok()
        .flatten()
}

/// PUT /api/v1/schedules/shares: the member a task runs as, or an admin
/// for a team task (on her behalf), shares its runs (every one that ran
/// as that member, past and to come: an admin's own threads never) and
/// its page with another member, to read them or take part; or changes
/// her right. An admin's invitation: its owner sees it, is told, and may
/// take it back.
async fn share_task(State(app): State<Arc<App>>, h: HeaderMap, Json(r): Json<TaskShareReq>) -> Response {
    use crate::store::Role;
    let m = match crate::api::who(&app, &h) {
        Ok(m) => m,
        Err(r) => return r,
    };
    let d = match sharable_def(&app, &m, &r).await {
        Ok(d) => d,
        Err(r) => return r,
    };
    let Some(role) = Role::parse(&r.role) else { return err(StatusCode::UNPROCESSABLE_ENTITY, "droit : read ou write") };
    if r.login == m.login || r.login == d.owner || !app.members.get().iter().any(|x| x.login == r.login) {
        return err(StatusCode::UNPROCESSABLE_ENTITY, "pas un autre membre de l'équipe");
    }
    if !app.members.get().iter().any(|x| x.login == d.owner) {
        return err(StatusCode::UNPROCESSABLE_ENTITY, "la personne au nom de qui la tâche tourne n'est plus membre de l'équipe");
    }
    let key = d.key();
    let known = match app.db.task_shares(&key, &d.owner).await {
        Ok(s) => s.iter().any(|s| s.login == r.login),
        Err(e) => return internal(e),
    };
    if !known && !r.acknowledged {
        return err(StatusCode::UNPROCESSABLE_ENTITY, "à confirmer : les passages de la tâche, les résultats d'outils qu'ils contiennent et ses instructions seront visibles de cette personne");
    }
    let new = match app.db.task_share(&key, &d.owner, &m.login, &r.login, role).await {
        Ok(n) => n,
        Err(e) => return internal(e),
    };
    tracing::info!(task = key, owner = d.owner, by = m.login, login = r.login, role = role.as_str(), new, "task shared");
    if new {
        let name = |l: &str| crate::api::name_of(&app, l);
        let right = if role == Role::Write { "participer" } else { "lire" };
        if let Some(t) = last_run_as(&app, &key, &d.owner).await {
            let what = if m.login == d.owner {
                format!("{} vous a partagé la tâche « {} » : {right}", name(&m.login), d.title)
            } else {
                format!("{} vous a partagé la tâche « {} » (ses passages au nom de {}) : {right}", name(&m.login), d.title, name(&d.owner))
            };
            crate::notify::tell(&app, &r.login, t, Uuid::new_v4(), "shared", Some(&format!("⏰ {}", d.title)), "scheduled", Some(&what)).await;
            // An admin shared her runs: the owner is told too.
            if m.login != d.owner {
                let what = format!("{} a partagé vos passages de la tâche « {} » avec {} : {right}", name(&m.login), d.title, name(&r.login));
                crate::notify::tell(&app, &d.owner, t, Uuid::new_v4(), "share_admin", Some(&format!("⏰ {}", d.title)), "scheduled", Some(&what)).await;
            }
        }
    } else if role == Role::Read {
        // Down to reading: in each run, her run going stops, a gate waiting for her is refused.
        let threads: Vec<Uuid> = sqlx::query_scalar("select distinct thread_id from wgd_agent.shared_access where task = $1 and login = $2 and shared_by = $3")
            .bind(&key)
            .bind(&r.login)
            .bind(&d.owner)
            .fetch_all(app.db.pool())
            .await
            .unwrap_or_default();
        crate::share::settle(&app, &threads, &r.login, &m.login).await;
    }
    app.tasks.send_to(&r.login, "threads", json!({ "task": key }));
    match task_sharing(&app, &m, &d, &[]).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => internal(e),
    }
}

/// DELETE /api/v1/schedules/shares: the member a task runs as, or an
/// admin for a team task, takes an invitation to its owner's runs back
/// (whoever made it), or an invitee leaves (`login` herself; `of`: whose
/// own task it is). Her access to its runs goes (share::settle), unless
/// another share still gives one.
async fn unshare_task(State(app): State<Arc<App>>, h: HeaderMap, Json(r): Json<TaskShareReq>) -> Response {
    let m = match crate::api::who(&app, &h) {
        Ok(m) => m,
        Err(r) => return r,
    };
    if !task_path(&r.path) || r.path.contains("..") {
        return err(StatusCode::NOT_FOUND, "tâche inconnue");
    }
    let (key, owner, d) = if r.login == m.login {
        let key = match (r.scope.as_str(), r.of.as_deref().map(str::trim).filter(|o| !o.is_empty())) {
            ("team", None) => format!("team:{}", r.path),
            ("me", Some(o)) if o != m.login => format!("me:{o}:{}", r.path),
            _ => return err(StatusCode::NOT_FOUND, "tâche inconnue"),
        };
        (key, None, None)
    } else {
        let d = match def_of(&app, &m, &r.which()).await {
            Ok(d) => d,
            // The task is gone (#44): whoever could share it still takes
            // its invitations back (her own task; an admin, the team's),
            // before the scheduler's next look does.
            Err(e) if e.status() == StatusCode::NOT_FOUND && matches!(r.scope.as_str(), "me" | "team") => {
                let key = if r.scope == "me" { format!("me:{}:{}", m.login, r.path) } else { format!("team:{}", r.path) };
                // Whose runs: hers; an admin's on a team task, anyone's (`owner`, else all).
                let owner = if r.scope == "team" && is_admin(&m) {
                    r.owner.as_deref().map(str::trim).filter(|o| !o.is_empty()).map(str::to_string)
                } else {
                    Some(m.login.clone())
                };
                let threads = match app.db.task_unshare(&key, owner.as_deref(), &r.login).await {
                    Ok(Some(t)) => t,
                    Ok(None) => return e,
                    Err(e) => return internal(e),
                };
                tracing::info!(task = key, by = m.login, login = r.login, runs = threads.len(), "share of a task gone taken back");
                crate::share::settle(&app, &threads, &r.login, &m.login).await;
                app.tasks.send_to(&r.login, "threads", json!({ "task": key, "revoked": true }));
                return Json(json!({ "gone": true, "shares": [] })).into_response();
            }
            Err(r) => return r,
        };
        // Whose runs the invitation opens: the current owner's, or a former one's.
        let owner = r.owner.as_deref().map(str::trim).filter(|o| !o.is_empty()).unwrap_or(&d.owner).to_string();
        if !may_unshare_for(&m, &d, &owner) {
            return err(StatusCode::FORBIDDEN, "seuls la personne au nom de qui la tâche tourne et, pour une tâche d'équipe, les admins (et un ancien propriétaire, pour ses passages) retirent un partage");
        }
        (d.key(), Some(owner), Some(d))
    };
    let threads = match app.db.task_unshare(&key, owner.as_deref(), &r.login).await {
        Ok(Some(t)) => t,
        Ok(None) => return err(StatusCode::NOT_FOUND, "pas invitée"),
        Err(e) => return internal(e),
    };
    tracing::info!(task = key, by = m.login, login = r.login, runs = threads.len(), "task share taken back");
    crate::share::settle(&app, &threads, &r.login, &m.login).await;
    // An admin took back an invitation to another's runs: she is told
    // (a former owner too, while still a member).
    if let (Some(d), Some(o)) = (d.as_ref(), owner.as_deref().filter(|o| *o != m.login)) {
        if app.members.get().iter().any(|x| x.login == o) {
            if let Some(t) = last_run_as(&app, &key, o).await {
                let what = format!("{} a retiré à {} l'accès à vos passages de la tâche « {} »", crate::api::name_of(&app, &m.login), crate::api::name_of(&app, &r.login), d.title);
                crate::notify::tell(&app, o, t, Uuid::new_v4(), "share_admin", Some(&format!("⏰ {}", d.title)), "scheduled", Some(&what)).await;
            }
        }
    }
    app.tasks.send_to(&r.login, "threads", json!({ "task": key, "revoked": true }));
    match d {
        None => Json(json!({ "left": true })).into_response(),
        Some(d) => match task_sharing(&app, &m, &d, &[]).await {
            Ok(v) => Json(v).into_response(),
            Err(e) => internal(e),
        },
    }
}

fn internal(e: impl std::fmt::Display) -> Response {
    tracing::error!("schedules: {e}");
    err(StatusCode::INTERNAL_SERVER_ERROR, "erreur interne")
}

#[derive(Deserialize)]
struct BodyChange {
    scope: String,
    path: String,
    body: String,
    #[serde(default)]
    expect: String,
}

/// POST /api/v1/schedules/body: the task's new instructions, from its page.
async fn set_body(State(app): State<Arc<App>>, h: HeaderMap, Json(b): Json<BodyChange>) -> Response {
    let m = match crate::api::who(&app, &h) {
        Ok(m) => m,
        Err(r) => return r,
    };
    let Some(mem) = app.memory.clone() else { return err(StatusCode::CONFLICT, "la mémoire n'est pas joignable") };
    let scope = match b.scope.as_str() {
        "me" => Scope::Me,
        "team" => Scope::Team,
        _ => return err(StatusCode::NOT_FOUND, "mémoire inconnue (me ou team)"),
    };
    let members = app.members.get();
    match mem.set_task_body(scope, &m, &members, &b.path, &b.body, &b.expect).await {
        Ok((message, proposal)) => Json(json!({ "ok": true, "message": message, "proposal": proposal })).into_response(),
        Err(e) => refused(&e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap()
    }

    #[test]
    fn task_keys() {
        // A task's key back into its page's address (a shared task's runs, docs/BACKLOG.md 09).
        let d = parse("tasks/releve.md", "---\nschedule: 0 8 * * 1\n---\nFais le relevé.", Some("ana")).unwrap();
        assert_eq!(d.key(), "me:ana:tasks/releve.md");
        assert_eq!(key_parts(&d.key()), Some(("me", Some("ana".to_string()), "tasks/releve.md".to_string())));
        let d = parse("tasks/releve.md", "---\nschedule: 0 8 * * 1\nowner: ana\n---\nFais le relevé.", None).unwrap();
        assert_eq!(key_parts(&d.key()), Some(("team", None, "tasks/releve.md".to_string())));
        // A path with a colon stays whole; a login cannot have one.
        assert_eq!(key_parts("me:lea:tasks/a:b.md"), Some(("me", Some("lea".to_string()), "tasks/a:b.md".to_string())));
        assert_eq!(key_parts("other:x"), None);
        assert_eq!(key_parts("me:nopath"), None);
    }

    #[test]
    fn cron_fields() {
        let c = Cron::parse("0 8 * * 1").unwrap();
        assert!(c.matches(at("2026-12-14 08:00"))); // a Monday
        assert!(!c.matches(at("2026-12-15 08:00")));
        assert!(!c.matches(at("2026-12-14 08:01")));
        let c = Cron::parse("30 7-9/2 1,15 * *").unwrap();
        assert!(c.matches(at("2026-12-01 07:30")) && c.matches(at("2026-12-15 09:30")) && !c.matches(at("2026-12-15 08:30")));
        // Both day fields restricted: either.
        let c = Cron::parse("0 9 1 * fri").unwrap();
        assert!(c.matches(at("2027-01-01 09:00")) && c.matches(at("2026-12-11 09:00")) && !c.matches(at("2026-12-10 09:00")));
        assert!(Cron::parse("0 9 * * 7").unwrap().matches(at("2026-12-13 09:00"))); // Sunday as 7
        assert!(Cron::parse("0 9 * dec mon-fri").unwrap().matches(at("2026-12-11 09:00")));
        assert_eq!(Cron::parse("@daily").unwrap(), Cron { src: "@daily".into(), ..Cron::parse("0 0 * * *").unwrap() });
        for bad in ["* * * * *", "*/15 * * * *", "0 8 * *", "0 24 * * *", "0 8 32 * *", "0 8 * * 8", "x 8 * * *", "0 5-3 * * *"] {
            assert!(Cron::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn next_run_in_the_teams_time() {
        let tz = chrono_tz::Europe::Zurich;
        let c = Cron::parse("0 8 * * 1").unwrap();
        let now = Utc.with_ymd_and_hms(2026, 12, 11, 12, 0, 0).unwrap();
        // Monday 14 Dec, 08:00 in Zurich = 07:00 UTC (winter).
        assert_eq!(c.next_after(now, tz), Some(Utc.with_ymd_and_hms(2026, 12, 14, 7, 0, 0).unwrap()));
        assert_eq!(when_fr(c.next_after(now, tz).unwrap(), tz), "lun. 14 déc. 08:00");
        // 02:30 does not exist on 28 March 2027 (spring forward): the next day.
        let c = Cron::parse("30 2 * * *").unwrap();
        let n = c.next_after(Utc.with_ymd_and_hms(2027, 3, 27, 12, 0, 0).unwrap(), tz).unwrap();
        assert_eq!(n, Utc.with_ymd_and_hms(2027, 3, 29, 0, 30, 0).unwrap());
        // 31st of February: never.
        assert_eq!(Cron::parse("0 8 31 2 *").unwrap().next_after(now, tz), None);
    }

    #[test]
    fn definitions() {
        let team = "---\nschedule: \"0 8 * * 1\"\nowner: ana\nmax_turns: 12\n---\n# Relevé du lundi\n\nLis les mails non lus.\n";
        let d = parse("tasks/releve.md", team, None).unwrap();
        assert_eq!((d.owner.as_str(), d.title.as_str(), d.enabled, d.max_turns, d.repo_login.as_deref()), ("ana", "Relevé du lundi", true, Some(12), None));
        assert_eq!(d.key(), "team:tasks/releve.md");
        assert!(parse("tasks/releve.md", "---\nschedule: 0 8 * * 1\n---\nx", None).unwrap_err().contains("owner"));
        let me = parse("tasks/x.md", "---\nschedule: 0 8 * * *\nenabled: non\ntitle: Moi\n---\nFais ça.", Some("bob")).unwrap();
        assert_eq!((me.owner.as_str(), me.enabled, me.title.as_str(), me.key()), ("bob", false, "Moi", "me:bob:tasks/x.md".to_string()));
        assert!(parse("tasks/x.md", "---\nschedule: 0 8 * * *\nowner: ana\n---\nx", Some("bob")).is_err());
        for (p, t) in [
            ("tasks/a/b.md", "---\nschedule: 0 8 * * *\n---\nx"),
            ("tasks/x.txt", "---\nschedule: 0 8 * * *\n---\nx"),
            ("tasks/x.md", "schedule: 0 8 * * *\nx"),
            ("tasks/x.md", "---\nschedule: 0 8 * * *\n---\n"),
            ("tasks/x.md", "---\nschedule: 0 8 * * *\ncolor: red\n---\nx"),
            ("tasks/x.md", "---\nschedule: 0 8 * * *\nmax_turns: 999\n---\nx"),
            ("tasks/x.md", "---\nschedule: * * * * *\n---\nx"),
        ] {
            assert!(parse(p, t, Some("bob")).is_err(), "{p} {t:?}");
        }
        let members = vec![Member { login: "ana".into(), email: String::new(), name: String::new(), role: "member".into(), bearer: String::new() }];
        assert!(check_write("tasks/releve.md", team, None, None, &members).is_ok());
        assert!(check_write("tasks/releve.md", &team.replace("ana", "zoe"), None, None, &members).unwrap_err().contains("not a member"));
        // `model:` (docs/BACKLOG.md 14): a short name; this process has no
        // list (AGENT_LLM_MODELS unset), so a new one is refused at the
        // write, and one already there is kept when the rest changes.
        let with = team.replace("max_turns: 12\n", "max_turns: 12\nmodel: Mistral\n");
        assert_eq!(parse("tasks/releve.md", &with, None).unwrap().model.as_deref(), Some("mistral"));
        assert!(parse("tasks/releve.md", &team.replace("max_turns: 12\n", "model: gpt 9\n"), None).is_err());
        assert!(check_write("tasks/releve.md", &with, None, None, &members).unwrap_err().contains("model"));
        assert!(check_write("tasks/releve.md", &with.replace("Lis les", "Lis tous les"), Some(&with), None, &members).is_ok());
    }

    #[test]
    fn who_may_share_a_task() {
        let m = |login: &str, role: &str| Member { login: login.into(), email: String::new(), name: String::new(), role: role.into(), bearer: String::new() };
        let team = parse("tasks/r.md", "---\nschedule: 0 8 * * 1\nowner: lea\n---\nx", None).unwrap();
        let own = parse("tasks/r.md", "---\nschedule: 0 8 * * 1\n---\nx", Some("lea")).unwrap();
        // The team's: its owner, an admin (on her behalf); not another member.
        assert!(may_share(&m("lea", "member"), &team));
        assert!(may_share(&m("ana", "admin"), &team));
        assert!(may_share(&m("ana", "owner"), &team));
        assert!(!may_share(&m("max", "member"), &team));
        // A member's own: hers only, never an admin's.
        assert!(may_share(&m("lea", "member"), &own));
        assert!(!may_share(&m("ana", "admin"), &own));
    }

    #[test]
    fn schedule_in_words() {
        let d = |s: &str| Cron::parse(s).unwrap().describe();
        assert_eq!(d("0 8 * * 1"), "chaque lundi à 08:00");
        assert_eq!(d("30 17 * * mon-fri"), "du lundi au vendredi à 17:30");
        assert_eq!(d("0 10 1 * *"), "le 1er du mois à 10:00");
        assert_eq!(d("0 9 1,15 * *"), "les 1er et 15 du mois à 09:00");
        assert_eq!(d("@daily"), "tous les jours à 00:00");
        assert_eq!(d("15 * * * *"), "toutes les heures à :15");
        assert_eq!(d("0 8,12,18 * * *"), "tous les jours à 08:00, 12:00 et 18:00");
        assert_eq!(d("0 9 * * sat,sun"), "le week-end à 09:00");
        assert_eq!(d("0 9 * * 2,4"), "chaque mardi et jeudi à 09:00");
        assert_eq!(d("0 9 * dec *"), "tous les jours en décembre à 09:00");
        assert_eq!(d("0 9 1 * fri"), "0 9 1 * fri", "both day fields: the cron itself");
        assert_eq!(d("0 */2 * * *"), "0 */2 * * *", "too many hours: the cron itself");
    }

    #[test]
    fn new_instructions_keep_the_title() {
        let t = "---\nschedule: 0 8 * * 1\n---\n# Relevé du lundi\nFais le relevé.\n";
        let n = with_body(t, "Fais le relevé et envoie-le.").unwrap();
        assert_eq!(n, "---\nschedule: 0 8 * * 1\ntitle: Relevé du lundi\n---\nFais le relevé et envoie-le.\n");
        assert_eq!(parse("tasks/releve.md", &n, Some("ana")).unwrap().title, "Relevé du lundi");
        // Its own heading, or a title in the header: kept as they are.
        assert_eq!(with_body(t, "# Relevé\nAutre.").unwrap(), "---\nschedule: 0 8 * * 1\n---\n# Relevé\nAutre.\n");
        let h = "---\nschedule: 0 8 * * 1\ntitle: Stock\n---\nCompte.\n";
        assert_eq!(with_body(h, "Recompte.").unwrap(), "---\nschedule: 0 8 * * 1\ntitle: Stock\n---\nRecompte.\n");
        assert!(with_body(h, "  ").is_err());
        // CRLF, as parse() takes it.
        let c = "---\r\nschedule: 0 8 * * 1\r\ntitle: Stock\r\n---\r\nCompte.\r\n";
        assert_eq!(with_body(c, "Recompte.").unwrap(), "---\nschedule: 0 8 * * 1\ntitle: Stock\n---\nRecompte.\n");
        assert!(with_body("Pas d'en-tête.", "X").unwrap_err().contains("en-tête"));
    }

    #[test]
    fn shares_go_on_second_sight() {
        // #56: a task seen gone once (a memory answering wrong) keeps its
        // shares; seen gone twice in a row, they go; back meanwhile, it starts over.
        let mut seen = std::collections::HashSet::new();
        let shared = ["team:tasks/a.md".to_string(), "team:tasks/b.md".to_string()];
        let none = std::collections::HashSet::new();
        let a_only: std::collections::HashSet<String> = ["team:tasks/a.md".to_string()].into();
        assert!(confirm_gone(&mut seen, &shared, &none).is_empty());
        assert!(confirm_gone(&mut seen, &shared, &a_only).iter().eq(["team:tasks/b.md"].iter()));
        let both: std::collections::HashSet<String> = shared.iter().cloned().collect();
        let mut seen = std::collections::HashSet::new();
        assert!(confirm_gone(&mut seen, &shared, &none).is_empty());
        assert!(confirm_gone(&mut seen, &shared, &both).is_empty());
        assert!(confirm_gone(&mut seen, &shared, &none).is_empty(), "back meanwhile: starts over");
        assert_eq!(confirm_gone(&mut seen, &shared, &none).len(), 2);
    }

    #[test]
    fn task_paths_only() {
        assert!(task_path("tasks/releve.md"));
        for p in ["index.html", "assistant/context.md", "tasks/../index.md", "tasks/a/b.md", "tasks/.md", "tasks/x.txt"] {
            assert!(!task_path(p), "{p}");
        }
    }

    #[test]
    fn reschedule() {
        let t = "---\nschedule: 0 8 * * 1\nowner: lea\nenabled: false\n---\nCorps.\n";
        let n = set_when(t, Some(" 30 9 * * fri "), None, None).unwrap();
        assert_eq!(n, "---\nschedule: \"30 9 * * fri\"\nowner: lea\nenabled: false\n---\nCorps.\n");
        let d = parse("tasks/x.md", &n, None).unwrap();
        assert_eq!((d.src().as_str(), d.enabled, d.body.trim()), ("30 9 * * fri", false, "Corps."));
        assert!(set_when(t, Some("* * * * *"), None, None).unwrap_err().contains("une seule minute"));
        assert!(set_when(t, Some("0 8 * *"), None, None).is_err());
        assert!(set_when(t, Some("0 8 * * 1\"\nowner: max"), None, None).is_err());
    }

    #[test]
    fn toggle() {
        let t = "---\nschedule: 0 8 * * 1\nowner: ana\n---\nx\n";
        let off = set_enabled(t, false).unwrap();
        assert_eq!(off, "---\nschedule: 0 8 * * 1\nenabled: false\nowner: ana\n---\nx\n");
        assert!(!parse("tasks/a.md", &off, None).unwrap().enabled);
        let on = set_enabled(&off, true).unwrap();
        assert!(on.contains("enabled: true") && !on.contains("enabled: false") && parse("tasks/a.md", &on, None).unwrap().enabled);
    }

    #[test]
    fn index_lines() {
        let tz = chrono_tz::Europe::Zurich;
        let now = Utc.with_ymd_and_hms(2026, 12, 11, 12, 0, 0).unwrap();
        let l = index_line("tasks/r.md", "---\nschedule: 0 8 * * 1\nowner: ana\n---\n# Relevé\nx", None, "équipe", now, tz);
        assert_eq!(l, "- tasks/r.md (équipe, au nom de ana, `0 8 * * 1`, prochaine : lun. 14 déc. 08:00) : Relevé");
        assert!(index_line("tasks/r.md", "nope", None, "équipe", now, tz).contains("NE TOURNE PAS"));
        // A one-off, in another zone: named; once gone, « passée ».
        let once = "---\nat: 2026-12-18 09:00\ntz: America/New_York\n---\n# Appel\nx";
        assert_eq!(index_line("tasks/o.md", once, Some("ana"), "à ana", now, tz), "- tasks/o.md (à ana, `at 2026-12-18 09:00`, America/New_York, prochaine : ven. 18 déc. 09:00) : Appel");
        let later = Utc.with_ymd_and_hms(2026, 12, 19, 0, 0, 0).unwrap();
        assert!(index_line("tasks/o.md", once, Some("ana"), "à ana", later, tz).ends_with("passée) : Appel"));
    }

    fn def(text: &str) -> Result<Def, String> {
        parse("tasks/t.md", text, Some("ana"))
    }

    #[test]
    fn one_off() {
        let d = def("---\nat: 2026-12-18 09:00\n---\nAppelle le fournisseur.").unwrap();
        // No tz: the team's (AGENT_TZ unset in tests: Europe/Zurich).
        assert_eq!((d.once(), d.tz, d.tz_set), (Some(at("2026-12-18 09:00")), chrono_tz::Europe::Zurich, false));
        assert_eq!(d.describe(), "une seule fois, le ven. 18 déc. 2026 à 09:00");
        assert_eq!(d.src(), "at 2026-12-18 09:00");
        let run = Utc.with_ymd_and_hms(2026, 12, 18, 8, 0, 0).unwrap(); // 09:00 in Zurich (winter)
        assert_eq!(d.next_after(run - Duration::days(3)), Some(run));
        // Once: nothing after it.
        assert_eq!(d.next_after(run), None);
        // Due from its time, within the grace, never after.
        assert_eq!(d.due_once(run - Duration::seconds(1)), None);
        assert_eq!(d.due_once(run + Duration::seconds(20)), Some(at("2026-12-18 09:00")));
        assert_eq!(d.due_once(run + Duration::minutes(ONCE_GRACE_MINUTES)), Some(at("2026-12-18 09:00")));
        assert_eq!(d.due_once(run + Duration::minutes(ONCE_GRACE_MINUTES) + Duration::seconds(1)), None, "far past: not caught up");
        assert_eq!(def("---\nat: 2026-12-18T09:00\n---\nx").unwrap().once(), d.once());
        // Its own zone.
        let ny = def("---\nat: 2026-12-18 09:00\ntz: America/New_York\n---\nx").unwrap();
        assert_eq!((ny.tz_set, ny.next_after(run)), (true, Some(Utc.with_ymd_and_hms(2026, 12, 18, 14, 0, 0).unwrap())));
        for (bad, why) in [
            ("---\nat: 2026-12-18\n---\nx", "date et une heure"),
            ("---\nat: 18.12.2026 09:00\n---\nx", "date et une heure"),
            ("---\nat: 2026-12-18 09:00\nschedule: 0 9 * * *\n---\nx", "not both"),
            ("---\nat: 2026-12-18 09:00\ntz: Europe/Zurch\n---\nx", "fuseau"),
            ("---\ntitle: x\n---\nx", "no schedule"),
        ] {
            assert!(def(bad).unwrap_err().contains(why), "{bad}: {:?}", def(bad));
        }
    }

    #[test]
    fn clock_changes() {
        let zh = chrono_tz::Europe::Zurich;
        // 09:00 in Zurich stays 09:00 across the spring change (UTC moves).
        let c = Cron::parse("0 9 * * *").unwrap();
        assert_eq!(c.next_after(Utc.with_ymd_and_hms(2027, 3, 27, 12, 0, 0).unwrap(), zh), Some(Utc.with_ymd_and_hms(2027, 3, 28, 7, 0, 0).unwrap()));
        assert_eq!(c.next_after(Utc.with_ymd_and_hms(2027, 3, 26, 12, 0, 0).unwrap(), zh), Some(Utc.with_ymd_and_hms(2027, 3, 27, 8, 0, 0).unwrap()));
        // A one-off at a time skipped or repeated: refused, with one that does.
        let gap = def("---\nat: 2027-03-28 02:30\n---\nx").unwrap_err();
        assert!(gap.contains("dim. 28 mars 2027 02:30 n'existe pas à Europe/Zurich") && gap.contains("par exemple 03:30"), "{gap}");
        let twice = def("---\nat: 2027-10-31 02:30\n---\nx").unwrap_err();
        assert!(twice.contains("dim. 31 oct. 2027 02:30 a lieu deux fois à Europe/Zurich") && twice.contains("par exemple 03:30"), "{twice}");
        // Elsewhere that day the hour is fine; in New York the change is another day.
        assert!(def("---\nat: 2027-03-28 02:30\ntz: America/New_York\n---\nx").is_ok());
        assert!(def("---\nat: 2027-03-14 02:30\ntz: America/New_York\n---\nx").unwrap_err().contains("n'existe pas à America/New_York"));
        // A repeated minute runs once, at the first: not again from between the two.
        let c = Cron::parse("30 2 * * *").unwrap();
        let first = Utc.with_ymd_and_hms(2027, 10, 31, 0, 30, 0).unwrap(); // 02:30 CEST
        assert_eq!(c.next_after(Utc.with_ymd_and_hms(2027, 10, 30, 12, 0, 0).unwrap(), zh), Some(first));
        let between = Utc.with_ymd_and_hms(2027, 10, 31, 1, 10, 0).unwrap(); // 02:10 CET, the second time
        assert_eq!(c.next_after(between, zh), Some(Utc.with_ymd_and_hms(2027, 11, 1, 1, 30, 0).unwrap()));
        // Both UTC minutes read as the same local minute: one key (the loop's due).
        let local = |u: DateTime<Utc>| u.with_timezone(&zh).naive_local();
        assert_eq!(local(first), local(first + Duration::hours(1)));
        assert!(c.matches(local(first)));
        // The notes say it before saving.
        let notes = c.dst_notes(zh, Utc.with_ymd_and_hms(2026, 12, 12, 12, 0, 0).unwrap());
        assert_eq!(notes, vec![
            "dim. 28 mars 2027 02:30 n'existe pas à Europe/Zurich (on avance l'heure) : ce passage est sauté".to_string(),
            "dim. 31 oct. 2027 02:30 a lieu deux fois à Europe/Zurich (on recule l'heure) : un seul passage, au premier".to_string(),
        ]);
        assert!(Cron::parse("0 9 * * *").unwrap().dst_notes(zh, first).is_empty());
        // Hourly: one note a day.
        assert_eq!(Cron::parse("0 * * * *").unwrap().dst_notes(zh, Utc.with_ymd_and_hms(2026, 12, 12, 12, 0, 0).unwrap()).len(), 2);
    }

    #[test]
    fn written_for_a_time_gone() {
        let now = Utc.with_ymd_and_hms(2026, 12, 18, 12, 0, 0).unwrap();
        let past = "---\nat: 2026-12-18 09:00\n---\nx";
        let soon = "---\nat: 2026-12-18 14:00\n---\nx";
        assert!(check_fresh("tasks/t.md", soon, None, Some("ana"), now).is_ok());
        assert!(check_fresh("tasks/t.md", past, None, Some("ana"), now).unwrap_err().contains("ven. 18 déc. 2026 09:00 (Europe/Zurich) est déjà passé"));
        // Moved there: refused; kept as it was (new instructions, off): fine.
        assert!(check_fresh("tasks/t.md", past, Some(soon), Some("ana"), now).is_err());
        assert!(check_fresh("tasks/t.md", "---\nat: 2026-12-18 09:00\nenabled: false\n---\ny", Some(past), Some("ana"), now).is_ok());
        assert!(check_fresh("tasks/t.md", "---\nschedule: 0 9 * * *\n---\nx", None, Some("ana"), now).is_ok());
    }

    #[test]
    fn set_when_lines() {
        let t = "---\nschedule: 0 8 * * 1\nowner: lea\nenabled: false\n---\nCorps.\n";
        // To a one-off: the schedule line replaced, in place.
        let o = set_when(t, None, Some("2027-01-08 09:00"), None).unwrap();
        assert_eq!(o, "---\nat: 2027-01-08 09:00\nowner: lea\nenabled: false\n---\nCorps.\n");
        // Its zone: written when not the team's, after it.
        let ny = set_when(&o, None, Some("2027-01-08T10:30"), Some("America/New_York")).unwrap();
        assert_eq!(ny, "---\nat: 2027-01-08 10:30\ntz: America/New_York\nowner: lea\nenabled: false\n---\nCorps.\n");
        // Back to a cron in the team's zone: the tz line follows (it was written).
        let back = set_when(&ny, Some("0 9 * * *"), None, Some("Europe/Zurich")).unwrap();
        assert_eq!(back, "---\nschedule: \"0 9 * * *\"\ntz: Europe/Zurich\nowner: lea\nenabled: false\n---\nCorps.\n");
        // The team's zone, none written: nothing added; no zone given: kept.
        assert_eq!(set_when(t, Some("0 9 * * *"), None, Some("Europe/Zurich")).unwrap(), "---\nschedule: \"0 9 * * *\"\nowner: lea\nenabled: false\n---\nCorps.\n");
        assert!(set_when(&ny, Some("0 9 * * *"), None, None).unwrap().contains("tz: America/New_York"));
        for (c, a, z) in [(None, None, None), (Some("0 9 * * *"), Some("2027-01-08 09:00"), None), (None, Some("demain"), None), (None, Some("2027-01-08 09:00"), Some("Mars/Base")), (None, Some("2027-01-08 09:00\"\nowner: max"), None)] {
            assert!(set_when(t, c, a, z).is_err(), "{c:?} {a:?} {z:?}");
        }
    }
}
