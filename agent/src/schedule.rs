//! Scheduled tasks (docs/BACKGROUND.md §5, docs/MEMORY.md lot 6): their
//! definitions live in the memory, `tasks/<name>.md` in the team's
//! workspace (an admin's, or a member's proposal an admin accepts: D6) or
//! in a member's own repository (theirs). A header, then the instructions:
//!
//! ```text
//! ---
//! schedule: 0 8 * * 1      (cron, 5 fields, the team's time: AGENT_TZ)
//! owner: ana               (the team's only: on whose behalf it runs)
//! title: Relevé du lundi   (optional; else the first `# ` line, else the name)
//! enabled: true            (optional, default true)
//! max_turns: 20            (optional, 1-200; else AGENT_MAX_TURNS)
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

use crate::memory::Scope;
use crate::{App, Member};
use axum::{
    Json, Router,
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use chrono::{DateTime, Datelike, Duration, NaiveDate, NaiveDateTime, TimeZone, Timelike, Utc};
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
    let num = |t: &str| -> Result<u32, String> {
        let t = t.to_ascii_lowercase();
        if let Some(i) = names.iter().position(|n| *n == t) {
            return Ok(i as u32 + if names.len() == 12 { 1 } else { 0 });
        }
        t.parse::<u32>().map_err(|_| format!("{what}: {t:?} is not a number"))
    };
    let mut bits = 0u64;
    for item in s.split(',') {
        let (range, step) = match item.split_once('/') {
            Some((r, st)) => (r, st.parse::<u32>().ok().filter(|n| *n > 0).ok_or_else(|| format!("{what}: step {st:?}"))?),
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
            return Err(format!("{what}: {range:?} out of {lo}-{hi}"));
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
            return Err(format!("schedule {s:?}: five fields (minute hour day month weekday), e.g. \"0 8 * * 1\" for Mondays at 8:00"));
        }
        let (min, _) = field(f[0], 0, 59, &[], "minute")?;
        // Once an hour at most: each run costs the team's credit.
        if min.count_ones() != 1 {
            return Err(format!("schedule {s:?}: one minute only (e.g. 0 or 30): a task runs at most once an hour"));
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
    /// change skips is skipped).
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
                        if let Some(u) = tz.from_local_datetime(&c).earliest() {
                            return Some(u.with_timezone(&Utc));
                        }
                    }
                }
            }
            d = d.succ_opt()?;
        }
        None
    }
}

// ----------------------------------------------------------- definitions

/// A task definition, as read from the memory.
#[derive(Clone, Debug)]
pub struct Def {
    /// The repository's member (Me), or the team (None).
    pub repo_login: Option<String>,
    pub path: String,
    pub title: String,
    pub cron: Cron,
    pub owner: String,
    pub enabled: bool,
    pub max_turns: Option<u32>,
    pub body: String,
}

impl Def {
    /// Its key in wgd_agent.schedule_runs.
    pub fn key(&self) -> String {
        match &self.repo_login {
            Some(l) => format!("me:{l}:{}", self.path),
            None => format!("team:{}", self.path),
        }
    }
}

/// `tasks/<name>.md`, a name of letters, digits, - and _.
pub fn task_path(p: &str) -> bool {
    p.strip_prefix("tasks/").and_then(|n| n.strip_suffix(".md")).is_some_and(|n| {
        !n.is_empty() && n.len() <= 64 && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') && !n.starts_with('-')
    })
}

/// A definition from its file. `repo_login`: the member whose own memory
/// holds it (None: the team's).
pub fn parse(path: &str, text: &str, repo_login: Option<&str>) -> Result<Def, String> {
    if !task_path(path) {
        return Err(format!("{path}: a task is tasks/<name>.md (letters, digits, - and _)"));
    }
    let name = &path["tasks/".len()..path.len() - 3];
    let t = text.trim_start_matches('\u{feff}');
    let rest = t.strip_prefix("---\n").or_else(|| t.strip_prefix("---\r\n")).ok_or_else(|| format!("{path}: starts with a header between two `---` lines (schedule, owner…)"))?;
    let end = rest.find("\n---").ok_or_else(|| format!("{path}: the header has no closing `---`"))?;
    let (head, body) = (&rest[..end], rest[end + 4..].trim_start_matches(['-']).trim());
    let (mut schedule, mut owner, mut title, mut enabled, mut max_turns) = (None, None, None, true, None);
    for line in head.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        let (k, v) = line.split_once(':').ok_or_else(|| format!("{path}: {line:?} is not `key: value`"))?;
        let v = v.trim();
        let v = v.strip_prefix('"').and_then(|x| x.strip_suffix('"')).or_else(|| v.strip_prefix('\'').and_then(|x| x.strip_suffix('\''))).unwrap_or(v).trim();
        match k.trim() {
            "schedule" => schedule = Some(Cron::parse(v)?),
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
            other => return Err(format!("{path}: unknown key {other:?} (schedule, owner, title, enabled, max_turns)")),
        }
    }
    let cron = schedule.ok_or_else(|| format!("{path}: no schedule (e.g. `schedule: 0 8 * * 1`, Mondays at 8:00)"))?;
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
        cron,
        owner,
        enabled,
        max_turns,
        body: body.to_string(),
    })
}

/// A write to tasks/: the file must be a definition that runs (memory.rs,
/// before each commit). `members`: the team's logins.
pub fn check_write(path: &str, text: &str, repo_login: Option<&str>, members: &[Member]) -> Result<(), String> {
    let d = parse(path, text, repo_login)?;
    if !members.iter().any(|m| m.login == d.owner) {
        return Err(format!("{path}: owner {:?} is not a member of the team", d.owner));
    }
    Ok(())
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

/// The definition with another `schedule` (checked first: one minute, at
/// most hourly).
pub fn set_schedule(text: &str, cron: &str) -> Result<String, String> {
    let cron = cron.trim();
    if cron.contains(['\n', '"']) {
        return Err("schedule : une seule ligne, sans guillemets".into());
    }
    Cron::parse(cron)?;
    let Some(rest) = text.strip_prefix("---\n") else { return Err("no header".into()) };
    let end = rest.find("\n---").ok_or("no header end")?;
    let (head, tail) = rest.split_at(end);
    let mut lines: Vec<String> = head.lines().map(str::to_string).collect();
    let line = format!("schedule: \"{cron}\"");
    match lines.iter().position(|l| l.trim_start().starts_with("schedule:")) {
        Some(i) => lines[i] = line,
        None => lines.insert(0, line),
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

/// One line per task for the prompt's index (memory.rs render).
pub fn index_line(path: &str, text: &str, repo_login: Option<&str>, whose: &str, now: DateTime<Utc>, tz: Tz) -> String {
    match parse(path, text, repo_login) {
        Ok(d) => {
            let state = if !d.enabled {
                "coupée".to_string()
            } else {
                d.cron.next_after(now, tz).map(|n| format!("prochaine : {}", when_fr(n, tz))).unwrap_or_else(|| "jamais".into())
            };
            let owner = if repo_login.is_none() { format!(", au nom de {}", d.owner) } else { String::new() };
            format!("- {path} ({whose}{owner}, `{}`, {state}) : {}", d.cron.src, d.title)
        }
        Err(e) => format!("- {path} ({whose}, NE TOURNE PAS : {e})"),
    }
}

// ------------------------------------------------------------- scheduler

/// The definitions now: the team's, then each member's.
async fn all_defs(app: &App) -> Vec<Result<Def, (String, Option<String>, String)>> {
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
    if !app.members.get().iter().any(|m| m.login == d.owner) {
        anyhow::bail!("{} n'est plus membre de l'équipe", d.owner);
    }
    let thread = Uuid::new_v4();
    let mut tx = app.db.pool().begin().await?;
    // One start of a task at a time (two clicks, the loop and a click).
    sqlx::query("select pg_advisory_xact_lock(hashtext($1))").bind(d.key()).execute(&mut *tx).await?;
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
    sqlx::query("insert into wgd_agent.threads (id, owner, title, kind, max_turns) values ($1, $2, $3, 'scheduled', $4)")
        .bind(thread)
        .bind(&d.owner)
        .bind(format!("⏰ {}", d.title))
        .bind(d.max_turns.map(|n| n as i32))
        .execute(&mut *tx)
        .await?;
    sqlx::query("update wgd_agent.schedule_runs set thread_id = $3 where task = $1 and due = $2").bind(d.key()).bind(due).bind(thread).execute(&mut *tx).await?;
    tx.commit().await?;
    let whose = match &d.repo_login {
        Some(_) => "ta mémoire".to_string(),
        None => "la mémoire de l'équipe".to_string(),
    };
    let how = if trigger == "manual" { "lancée à la main".to_string() } else { format!("planifiée `{}`", d.cron.src) };
    let text = format!(
        "Tâche planifiée « {} » ({whose} : {}, {how}). Personne ne suit cette conversation en direct : fais la tâche, puis termine par un court compte rendu (ce qui a été fait, ce qui attend une décision).\n\n{}",
        d.title, d.path, d.body
    );
    let message = oi_kit_provider_types::conversation::message::Message::user().with_text(text).with_id(Uuid::new_v4().to_string());
    let client = Uuid::parse_str(message.id.as_deref().unwrap_or_default()).unwrap_or_else(|_| Uuid::new_v4());
    app.db.add_user_message(thread, client, &message, &d.title).await?;
    let live = app.live(thread);
    if let Some(cancel) = live.start() {
        tokio::spawn(crate::run::run_task(app.clone(), thread, d.owner.clone(), live, cancel, trigger));
    }
    tracing::info!(task = d.key(), owner = d.owner, due, trigger, %thread, "scheduled task started");
    Ok(Some(thread))
}

/// The loop: every 20 s, the minutes since the last look (at most 5,
/// none twice); each hour, the departed members' threads.
pub fn spawn(app: Arc<App>) {
    if app.memory.is_none() {
        return;
    }
    tokio::spawn(async move {
        let tz = tz();
        let mut last: Option<NaiveDateTime> = None;
        let mut purged: Option<std::time::Instant> = None;
        let mut t = tokio::time::interval(std::time::Duration::from_secs(20));
        loop {
            t.tick().await;
            let now = Utc::now().with_timezone(&tz).naive_local();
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
                for d in defs.iter().flatten().filter(|d| d.enabled && d.cron.matches(m)) {
                    match start(&app, d, &m.format("%Y-%m-%dT%H:%M").to_string(), "schedule").await {
                        Err(e) if e.downcast_ref::<Busy>().is_some() => tracing::info!(task = d.key(), "skipped: its last run is still going"),
                        Err(e) => tracing::warn!(task = d.key(), "scheduled task not started: {e:#}"),
                        Ok(_) => {}
                    }
                }
                m += Duration::minutes(1);
            }
            if purged.is_none_or(|p| p.elapsed().as_secs() >= 3600) {
                purged = Some(std::time::Instant::now());
                if let Err(e) = departed(&app).await {
                    tracing::warn!("departed members: {e:#}");
                }
                if let Err(e) = crate::notify::purge(&app).await {
                    tracing::warn!("old notifications: {e:#}");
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
        .with_state(app)
}

fn err(code: StatusCode, msg: &str) -> Response {
    (code, Json(json!({ "error": msg }))).into_response()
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

async fn list(State(app): State<Arc<App>>, h: HeaderMap) -> Response {
    let m = match crate::api::who(&app, &h) {
        Ok(m) => m,
        Err(r) => return r,
    };
    let Some(mem) = app.memory.clone() else { return err(StatusCode::CONFLICT, "la mémoire n'est pas joignable") };
    let tz = tz();
    let now = Utc::now();
    let mut out = Vec::new();
    for (login, scope) in [(None, "team"), (Some(m.login.as_str()), "me")] {
        let files = match mem.task_files(login).await {
            Ok(f) => f,
            Err(e) => {
                tracing::warn!("schedules: {e}");
                return err(StatusCode::BAD_GATEWAY, "la mémoire ne répond pas (mcp-git) : réessayez dans un instant");
            }
        };
        for (path, text) in files {
            match parse(&path, &text, login) {
                Ok(d) => {
                    let see = may_run(&m, &d);
                    let mut last = if see { last_run(&app, &d.key()).await.unwrap_or(None) } else { None };
                    // The thread opens for its owner, and (read only) for an admin when it is the team's.
                    if let Some(l) = last.as_mut().filter(|l| l["owner"].as_str() != Some(&m.login) && !(scope == "team" && is_admin(&m))) {
                        l["thread"] = Value::Null;
                    }
                    out.push(json!({
                        "scope": scope, "path": d.path, "title": d.title, "schedule": d.cron.src, "schedule_text": d.cron.describe(), "owner": d.owner, "enabled": d.enabled,
                        "max_turns": d.max_turns, "next": if d.enabled { d.cron.next_after(now, tz) } else { None },
                        "next_text": if d.enabled { d.cron.next_after(now, tz).map(|n| when_fr(n, tz)) } else { None },
                        "owner_member": app.members.get().iter().any(|x| x.login == d.owner),
                        "last": last, "can_run": see, "can_toggle": if scope == "me" { true } else { is_admin(&m) },
                    }))
                }
                Err(e) => out.push(json!({ "scope": scope, "path": path, "error": e, "can_run": false, "can_toggle": false })),
            }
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
        Err(e) => err(StatusCode::UNPROCESSABLE_ENTITY, &e),
    }
}

/// A new schedule (the page): same rights as turning it off; checked, then
/// committed (the next run follows it, a run going on is not touched).
async fn reschedule(State(app): State<Arc<App>>, h: HeaderMap, Json(w): Json<Which>) -> Response {
    let m = match crate::api::who(&app, &h) {
        Ok(m) => m,
        Err(r) => return r,
    };
    let Some(cron) = w.schedule.as_deref().map(str::trim).filter(|s| !s.is_empty()) else { return err(StatusCode::BAD_REQUEST, "schedule : l'horaire (cron)") };
    if w.scope == "team" && !is_admin(&m) {
        return err(StatusCode::FORBIDDEN, "l'horaire d'une tâche de l'équipe se change par une admin (ou demandez à l'assistant : ce sera une proposition)");
    }
    let Some(mem) = app.memory.clone() else { return err(StatusCode::CONFLICT, "la mémoire n'est pas joignable") };
    let scope = if w.scope == "team" { Scope::Team } else { Scope::Me };
    match mem.set_task_schedule(scope, &m, &w.path, cron).await {
        Ok(msg) => Json(json!({ "ok": true, "message": msg })).into_response(),
        Err(e) => err(StatusCode::UNPROCESSABLE_ENTITY, &e),
    }
}

#[derive(Deserialize)]
struct Preview {
    schedule: String,
}

/// The next runs of a schedule, in the team's time, before saving it (or
/// why it would not run).
async fn preview(State(app): State<Arc<App>>, h: HeaderMap, axum::extract::Query(p): axum::extract::Query<Preview>) -> Response {
    if let Err(r) = crate::api::who(&app, &h) {
        return r;
    }
    let c = match Cron::parse(&p.schedule) {
        Ok(c) => c,
        Err(e) => return err(StatusCode::UNPROCESSABLE_ENTITY, &e),
    };
    let tz = tz();
    let mut next = Vec::new();
    let mut at = Utc::now();
    while next.len() < 3 {
        let Some(n) = c.next_after(at, tz) else { break };
        next.push(when_fr(n, tz));
        at = n;
    }
    Json(json!({ "tz": tz.name(), "next": next, "text": c.describe() })).into_response()
}

#[derive(Deserialize)]
struct TaskQuery {
    scope: String,
    path: String,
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
    let login = match q.scope.as_str() {
        "me" => Some(m.login.as_str()),
        "team" => None,
        _ => return err(StatusCode::NOT_FOUND, "mémoire inconnue (me ou team)"),
    };
    // Only a task's file (tasks/<name>.md): not a door to the rest of a memory.
    if !task_path(&q.path) || q.path.contains("..") {
        return err(StatusCode::NOT_FOUND, "tâche inconnue");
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
    let tz = tz();
    let mut next = Vec::new();
    let mut at = Utc::now();
    while d.enabled && next.len() < 5 {
        let Some(n) = d.cron.next_after(at, tz) else { break };
        next.push(json!({ "at": n, "text": when_fr(n, tz) }));
        at = n;
    }
    let see = may_run(&m, &d);
    let mut runs = Vec::new();
    if see {
        let rows = sqlx::query(
            "select s.created_at, s.trigger, s.thread_id, t.status, t.summary, t.owner,
                    (select coalesce(sum(r.cost), 0) from wgd_agent.runs r where r.thread_id = s.thread_id) as cost,
                    (select extract(epoch from max(coalesce(r.ended_at, now())) - min(r.started_at)) from wgd_agent.runs r where r.thread_id = s.thread_id)::float8 as seconds
             from wgd_agent.schedule_runs s left join wgd_agent.threads t on t.id = s.thread_id
             where s.task = $1 order by s.created_at desc limit 30",
        )
        .bind(d.key())
        .fetch_all(app.db.pool())
        .await
        .unwrap_or_default();
        let open = |owner: Option<&str>| owner == Some(m.login.as_str()) || (d.repo_login.is_none() && is_admin(&m));
        for r in rows {
            let owner: Option<String> = r.get("owner");
            runs.push(json!({
                "at": r.get::<DateTime<Utc>, _>("created_at"), "at_text": when_fr(r.get::<DateTime<Utc>, _>("created_at"), tz),
                "trigger": r.get::<String, _>("trigger"), "status": r.get::<Option<String>, _>("status"), "summary": r.get::<Option<String>, _>("summary"),
                "cost": r.get::<f64, _>("cost"), "seconds": r.get::<Option<f64>, _>("seconds"),
                "thread": if open(owner.as_deref()) { json!(r.get::<Option<Uuid>, _>("thread_id")) } else { Value::Null },
            }));
        }
    }
    // Who may change its instructions here: one's own; the team's, an admin
    // (on main) or a member (as a proposal).
    let edit = if q.scope == "me" { "direct" } else if is_admin(&m) { "direct" } else { "proposal" };
    Json(json!({
        "scope": q.scope, "path": d.path, "title": d.title, "schedule": d.cron.src, "schedule_text": d.cron.describe(), "owner": d.owner,
        "enabled": d.enabled, "max_turns": d.max_turns, "body": d.body.trim(), "commit": commit, "tz": tz.name(),
        "next": next, "runs": runs, "can_run": see, "can_toggle": q.scope == "me" || is_admin(&m), "edit": edit,
    }))
    .into_response()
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
        Err(e) => err(StatusCode::UNPROCESSABLE_ENTITY, &e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap()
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
        assert!(check_write("tasks/releve.md", team, None, &members).is_ok());
        assert!(check_write("tasks/releve.md", &team.replace("ana", "zoe"), None, &members).unwrap_err().contains("not a member"));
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
    fn task_paths_only() {
        assert!(task_path("tasks/releve.md"));
        for p in ["index.html", "assistant/context.md", "tasks/../index.md", "tasks/a/b.md", "tasks/.md", "tasks/x.txt"] {
            assert!(!task_path(p), "{p}");
        }
    }

    #[test]
    fn reschedule() {
        let t = "---\nschedule: 0 8 * * 1\nowner: lea\nenabled: false\n---\nCorps.\n";
        let n = set_schedule(t, " 30 9 * * fri ").unwrap();
        assert_eq!(n, "---\nschedule: \"30 9 * * fri\"\nowner: lea\nenabled: false\n---\nCorps.\n");
        let d = parse("tasks/x.md", &n, None).unwrap();
        assert_eq!((d.cron.src.as_str(), d.enabled, d.body.trim()), ("30 9 * * fri", false, "Corps."));
        assert!(set_schedule(t, "* * * * *").unwrap_err().contains("one minute only"));
        assert!(set_schedule(t, "0 8 * *").is_err());
        assert!(set_schedule(t, "0 8 * * 1\"\nowner: max").is_err());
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
    }
}
