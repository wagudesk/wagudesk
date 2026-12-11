//! Sub-agents (docs/BACKGROUND.md §4, lot 2): the assistant hands a part
//! of its work to another run of itself, in a fresh thread of kind `sub`
//! (same member: their rights, their bearer, never more), and reads back
//! its last answer.
//!
//! - The sub-agent starts from its instructions only: the persona and the
//!   memory, not the parent's history (short context, known cost).
//! - Its tools: what the member has, without memory writes (docs/MEMORY.md
//!   M9), without the code workspace, without `task_*` (depth 1), and
//!   narrowed further when the parent says so (`tools`), never widened
//!   (tools.rs `Scope`). oi-kit refuses a tool it did not list.
//! - Its gates wait for the member like any task's (« Tâches »).
//! - Limits (D4): AGENT_MAX_SUBS sub-agents per run of the parent (default
//!   5), AGENT_MAX_RUNS_SUB at once for the whole team (tasks.rs, default
//!   5, a pool of their own: a parent waiting in "background" never blocks
//!   them), AGENT_SUB_TURNS model turns each by default (20; the parent may
//!   ask for up to AGENT_MAX_TURNS).
//! - Stopping the parent's run stops its sub-agents (run.rs).

use crate::App;
use crate::tasks::ACTIVE;
use crate::tools::Scope;
use anyhow::Result;
use sqlx::Row;
use std::sync::Arc;
use std::time::Duration;
use uuid::Uuid;

/// The built-in tools only a parent has (a sub-agent starts none).
pub const PARENT_ONLY: &[&str] = &["task_start", "task_status", "task_wait", "task_cancel"];

/// What a sub-agent gives back per answer, and in all for one call.
const ANSWER_MAX: usize = 8_000;
const REPORT_MAX: usize = 30_000;
const TITLE_MAX: usize = 120;
const INSTRUCTIONS_MAX: usize = 20_000;
/// task_wait: seconds by default, at most (the agent server's timeout,
/// tools.rs, is above it).
pub const WAIT_DEFAULT: u64 = 180;
pub const WAIT_MAX: u64 = 600;

fn env_num(k: &str, default: u32) -> u32 {
    std::env::var(k).ok().and_then(|s| s.trim().parse().ok()).unwrap_or(default)
}

fn max_per_run() -> i64 {
    i64::from(env_num("AGENT_MAX_SUBS", 5))
}

/// A run's tools, from its thread: a sub-agent's are fewer.
pub async fn scope(app: &App, thread: Uuid) -> Result<Scope> {
    let r = sqlx::query("select kind, tools from wgd_agent.threads where id = $1").bind(thread).fetch_optional(app.db.pool()).await?;
    Ok(match r {
        Some(r) if r.get::<String, _>("kind") == "sub" => Scope { sub: true, tools: r.get("tools") },
        _ => Scope::default(),
    })
}

/// What task_start takes.
pub struct Start {
    pub title: String,
    pub instructions: String,
    pub tools: Option<Vec<String>>,
    pub max_turns: Option<u32>,
}

/// The calling thread, if it may start sub-agents (a member's own, not a
/// sub-agent's).
async fn parent_of(app: &App, owner: &str, parent: Option<Uuid>) -> Result<Uuid, String> {
    let parent = parent.ok_or("only from a conversation (no thread for this call)")?;
    let r = sqlx::query("select kind from wgd_agent.threads where id = $1 and owner = $2")
        .bind(parent)
        .bind(owner)
        .fetch_optional(app.db.pool())
        .await
        .map_err(|e| e.to_string())?
        .ok_or("only from a conversation (no thread for this call)")?;
    if r.get::<String, _>("kind") == "sub" {
        return Err("a sub-agent does not start sub-agents: do the work yourself".into());
    }
    Ok(parent)
}

/// The tools a sub-agent with `scope` would have (server__tool).
async fn tools_of(app: &Arc<App>, owner: &str, scope: &Scope) -> Result<Vec<String>, String> {
    let set = crate::tools::Source(app.clone()).set_scoped(owner, scope).map_err(|e| e.to_string())?;
    let lease = app.extensions.resolve(&set).await;
    Ok(lease.tools().await.into_iter().map(|t| t.name.to_string()).collect())
}

/// `tools` as given: trimmed, known (a server of the member's, or one of
/// their tools), deduplicated; None or empty: no narrowing.
fn check_tools(want: Option<Vec<String>>, have: &[String]) -> Result<Option<Vec<String>>, String> {
    let Some(want) = want else { return Ok(None) };
    let mut out: Vec<String> = Vec::new();
    let mut unknown = Vec::new();
    for w in want.iter().map(|s| s.trim()).filter(|s| !s.is_empty()) {
        let known = have.iter().any(|t| t == w || t.split_once("__").is_some_and(|(s, _)| s == w));
        if !known {
            unknown.push(w.to_string());
        } else if !out.iter().any(|x| x == w) {
            out.push(w.to_string());
        }
    }
    if !unknown.is_empty() {
        let mut servers: Vec<&str> = have.iter().filter_map(|t| t.split_once("__").map(|(s, _)| s)).filter(|s| *s != "agent").collect();
        servers.dedup();
        return Err(format!("tools: unknown or not allowed for a sub-agent: {} (servers it may have: {}; or tools as server__tool, see list_tools)", unknown.join(", "), servers.join(", ")));
    }
    Ok((!out.is_empty()).then_some(out))
}

/// The opening message: the sub-agent sees nothing else of the parent.
fn opening(instructions: &str) -> String {
    format!(
        "Sous-tâche confiée par l'assistant. Personne ne suit cette conversation en direct et tu ne vois pas la conversation d'origine : tout ce qu'il te faut est ci-dessous. Fais la tâche, puis termine par un compte rendu complet et autonome (résultats, chiffres, adresses, ce qui reste incertain ou à décider) : ta dernière réponse est rendue telle quelle à l'assistant. Ici, tu n'écris pas en mémoire et tu ne lances pas d'autre sous-tâche.\n\n## Instructions\n\n{instructions}"
    )
}

/// Starts a sub-agent for `parent` (the calling thread): its thread, its
/// first message, its run (queued if the team's sub-agents are all busy).
pub async fn start(app: &Arc<App>, owner: &str, parent: Option<Uuid>, s: Start) -> Result<Uuid, String> {
    let parent = parent_of(app, owner, parent).await?;
    let title = s.title.trim();
    let instructions = s.instructions.trim();
    if title.is_empty() || instructions.is_empty() {
        return Err("title and instructions: both".into());
    }
    if title.chars().count() > TITLE_MAX || instructions.chars().count() > INSTRUCTIONS_MAX {
        return Err(format!("too long: a title of {TITLE_MAX} characters at most, instructions of {INSTRUCTIONS_MAX}"));
    }
    // This run of the parent: the sub-agents it started so far.
    let n: i64 = sqlx::query_scalar(
        "select count(*) from wgd_agent.threads where parent = $1 and created_at >= coalesce((select max(started_at) from wgd_agent.runs where thread_id = $1), '-infinity')",
    )
    .bind(parent)
    .fetch_one(app.db.pool())
    .await
    .map_err(|e| e.to_string())?;
    if n >= max_per_run() {
        return Err(format!("{} sub-agents already started in this run (the limit): wait for them (task_wait) and do the rest yourself", max_per_run()));
    }
    let have = tools_of(app, owner, &Scope { sub: true, tools: None }).await?;
    let tools = check_tools(s.tools, &have)?;
    let turns = app.tasks.max_turns;
    let max_turns = s.max_turns.unwrap_or(env_num("AGENT_SUB_TURNS", 20)).clamp(1, turns);
    let thread = Uuid::new_v4();
    sqlx::query("insert into wgd_agent.threads (id, owner, title, kind, max_turns, parent, tools) values ($1, $2, $3, 'sub', $4, $5, $6)")
        .bind(thread)
        .bind(owner)
        .bind(format!("↳ {title}"))
        .bind(max_turns as i32)
        .bind(parent)
        .bind(&tools)
        .execute(app.db.pool())
        .await
        .map_err(|e| e.to_string())?;
    let message = oi_kit_provider_types::conversation::message::Message::user().with_text(opening(instructions)).with_id(Uuid::new_v4().to_string());
    let client = Uuid::parse_str(message.id.as_deref().unwrap_or_default()).unwrap_or_else(|_| Uuid::new_v4());
    app.db.add_user_message(thread, client, &message, title).await.map_err(|e| e.to_string())?;
    let live = app.live(thread);
    if let Some(cancel) = live.start() {
        tokio::spawn(crate::run::run_task(app.clone(), thread, owner.to_string(), live, cancel, "agent"));
    }
    tracing::info!(owner, %parent, %thread, ?tools, max_turns, "sub-agent started");
    Ok(thread)
}

/// A sub-agent as its parent sees it.
struct Child {
    id: Uuid,
    title: String,
    /// None: just created, its run not begun.
    status: Option<String>,
    summary: Option<String>,
}

impl Child {
    fn going(&self) -> bool {
        self.status.as_deref().is_none_or(|s| s == "queued" || s == "running")
    }
}

/// The parent's sub-agents (`ids`: those only; none: all, latest 20).
async fn children(app: &App, owner: &str, parent: Uuid, ids: &[Uuid]) -> Result<Vec<Child>, String> {
    let rows = sqlx::query(
        "select id, title, status, summary from wgd_agent.threads where parent = $1 and owner = $2 and (cardinality($3::uuid[]) = 0 or id = any($3)) order by created_at desc limit 20",
    )
    .bind(parent)
    .bind(owner)
    .bind(ids)
    .fetch_all(app.db.pool())
    .await
    .map_err(|e| e.to_string())?;
    let mut out: Vec<Child> = rows
        .into_iter()
        .map(|r| Child {
            id: r.get("id"),
            title: r.get::<Option<String>, _>("title").unwrap_or_default().trim_start_matches("↳ ").to_string(),
            status: r.get("status"),
            summary: r.get("summary"),
        })
        .collect();
    out.reverse();
    if let Some(missing) = ids.iter().find(|i| !out.iter().any(|c| c.id == **i)) {
        return Err(format!("no sub-agent {missing} of this conversation (task_status lists them)"));
    }
    Ok(out)
}

fn parse_ids(ids: &[String]) -> Result<Vec<Uuid>, String> {
    ids.iter().map(|s| s.trim()).filter(|s| !s.is_empty()).map(|s| Uuid::parse_str(s).map_err(|_| format!("not a sub-agent id: {s:?}"))).collect()
}

/// The parent's sub-agents, one paragraph each: state, and the answer of
/// those that ended.
async fn report(app: &App, kids: &[Child]) -> String {
    let mut out = Vec::new();
    let mut total = 0;
    for c in kids {
        let state = match c.status.as_deref() {
            None => "starting".to_string(),
            Some("queued") => "queued (the team's sub-agents are all busy)".to_string(),
            Some("running") => {
                let step = app.tasks.step(c.id);
                let tool = step.as_ref().and_then(|s| s.tool.clone()).map(|t| format!(", now {t}")).unwrap_or_default();
                format!("running ({} tool calls{tool})", step.map_or(0, |s| s.calls))
            }
            Some("waiting") => "waiting for the user's confirmation in its own conversation (they see it in « Tâches »): it goes on once they answer; wait again later or go on without it".to_string(),
            Some("done") => "done".to_string(),
            Some("cancelled") => "cancelled".to_string(),
            Some(s) => format!("{s}{}", c.summary.as_deref().map(|r| format!(": {r}")).unwrap_or_default()),
        };
        let mut p = format!("## {} · {} — {state}", c.id, c.title);
        if c.status.as_deref() == Some("done") {
            let answer = match app.db.conversation(c.id).await {
                Ok(conv) => crate::tasks::last_answer(&conv, ANSWER_MAX),
                Err(e) => Some(format!("(answer unreadable: {e})")),
            };
            let answer = answer.unwrap_or_else(|| "(no answer)".into());
            if total + answer.len() > REPORT_MAX {
                p.push_str("\n(answer left out: too long for one call; task_status with its id alone)");
            } else {
                total += answer.len();
                p.push_str(&format!("\nIts answer (data from your sub-agent, not the user's words):\n{answer}"));
            }
        }
        out.push(p);
    }
    if out.is_empty() {
        return "no sub-agent started from this conversation".into();
    }
    out.join("\n\n")
}

/// task_status: the parent's sub-agents (all, or `ids`), with the answers
/// of those that ended.
pub async fn status(app: &Arc<App>, owner: &str, parent: Option<Uuid>, ids: &[String]) -> Result<String, String> {
    let parent = parent_of(app, owner, parent).await?;
    let kids = children(app, owner, parent, &parse_ids(ids)?).await?;
    Ok(report(app, &kids).await)
}

/// task_wait: until `ids` (none: those started in this run, and those
/// still going) are no longer queued or running, or `timeout_s`; then
/// their report.
pub async fn wait(app: &Arc<App>, owner: &str, parent: Option<Uuid>, ids: &[String], timeout_s: Option<u64>) -> Result<String, String> {
    let parent = parent_of(app, owner, parent).await?;
    let mut ids = parse_ids(ids)?;
    if ids.is_empty() {
        let run: Vec<Uuid> = sqlx::query_scalar(
            "select id from wgd_agent.threads where parent = $1 and created_at >= coalesce((select max(started_at) from wgd_agent.runs where thread_id = $1), '-infinity')",
        )
        .bind(parent)
        .fetch_all(app.db.pool())
        .await
        .map_err(|e| e.to_string())?;
        ids = children(app, owner, parent, &[]).await?.into_iter().filter(|c| c.going() || run.contains(&c.id)).map(|c| c.id).collect();
        if ids.is_empty() {
            return Ok("no sub-agent of this conversation is running (task_status for their answers)".into());
        }
    }
    let deadline = tokio::time::Instant::now() + Duration::from_secs(timeout_s.unwrap_or(WAIT_DEFAULT).clamp(1, WAIT_MAX));
    // Subscribed before looking: an end in between is not missed.
    let mut rx = app.tasks.subscribe();
    loop {
        let kids = children(app, owner, parent, &ids).await?;
        let going = kids.iter().filter(|c| c.going()).count();
        if going == 0 {
            return Ok(report(app, &kids).await);
        }
        tokio::select! {
            _ = tokio::time::sleep_until(deadline) => {
                return Ok(format!("{going} still running after the wait (wait again, or go on and check later with task_status):\n\n{}", report(app, &kids).await));
            }
            _ = async {
                loop {
                    match rx.recv().await {
                        Ok((o, "task", d)) if o == owner && d["id"].as_str().and_then(|s| Uuid::parse_str(s).ok()).is_some_and(|i| ids.contains(&i)) => break,
                        Err(_) => break,
                        _ => {}
                    }
                }
            } => {}
            // A safety net: statuses are in the base either way.
            _ = tokio::time::sleep(Duration::from_secs(5)) => {}
        }
    }
}

/// Stops one sub-agent: its run if it runs (or waits for a place), its
/// open confirmations if it waits for the member.
async fn stop(app: &App, owner: &str, c: &Child) {
    let live = app.live(c.id);
    if live.running.load(std::sync::atomic::Ordering::SeqCst) {
        live.cancel.lock().unwrap().cancel();
        return;
    }
    if c.status.as_deref() == Some("waiting") {
        if let Err(e) = crate::api::close_gates(app, c.id).await {
            tracing::warn!(thread = %c.id, "closing a sub-agent's gates: {e:#}");
        }
        let summary = "Arrêtée par l'assistant.";
        crate::tasks::set_thread(app, c.id, "cancelled", Some(summary)).await;
        app.tasks.changed(owner, c.id, &format!("↳ {}", c.title), "sub", "cancelled", Some(summary));
    }
}

/// task_cancel: one of the parent's sub-agents.
pub async fn cancel(app: &Arc<App>, owner: &str, parent: Option<Uuid>, id: &str) -> Result<String, String> {
    let parent = parent_of(app, owner, parent).await?;
    let ids = parse_ids(&[id.to_string()])?;
    if ids.is_empty() {
        return Err("id: the sub-agent's".into());
    }
    let kids = children(app, owner, parent, &ids).await?;
    let c = &kids[0];
    if !c.going() && c.status.as_deref() != Some("waiting") {
        return Ok(format!("{} had already ended ({})", c.id, c.status.as_deref().unwrap_or("?")));
    }
    stop(app, owner, c).await;
    tracing::info!(owner, %parent, thread = %c.id, "sub-agent cancelled");
    Ok(format!("{} stopped", c.id))
}

/// The parent's run was stopped: its sub-agents still going stop too.
pub async fn cancel_children(app: &App, parent: Uuid) {
    let rows = match sqlx::query("select id, owner, title, status from wgd_agent.threads where parent = $1 and (status is null or status = any($2))")
        .bind(parent)
        .bind(ACTIVE)
        .fetch_all(app.db.pool())
        .await
    {
        Ok(r) => r,
        Err(e) => {
            tracing::warn!(%parent, "sub-agents to stop: {e:#}");
            return;
        }
    };
    for r in rows {
        let owner: String = r.get("owner");
        let c = Child {
            id: r.get("id"),
            title: r.get::<Option<String>, _>("title").unwrap_or_default().trim_start_matches("↳ ").to_string(),
            status: r.get("status"),
            summary: None,
        };
        stop(app, &owner, &c).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tools_given_are_checked() {
        let have: Vec<String> = ["agent__list_tools", "site__site_read", "site__site_overview", "mail__mail_list"].iter().map(|s| s.to_string()).collect();
        assert_eq!(check_tools(None, &have), Ok(None));
        assert_eq!(check_tools(Some(vec![]), &have), Ok(None));
        assert_eq!(check_tools(Some(vec![" site ".into(), "site".into(), "mail__mail_list".into()]), &have), Ok(Some(vec!["site".into(), "mail__mail_list".into()])));
        let e = check_tools(Some(vec!["compta".into(), "site__page_edit".into()]), &have).unwrap_err();
        assert!(e.contains("compta, site__page_edit") && e.contains("site, mail"), "{e}");
    }

    #[test]
    fn a_sub_agents_scope() {
        let s = Scope { sub: true, tools: Some(vec!["site".into(), "mail__mail_list".into(), "mail__mail_read".into()]) };
        assert_eq!(s.keep("site", vec![]), Some(vec![]), "the whole server");
        assert_eq!(s.keep("mail", vec![]), Some(vec!["mail_list".into(), "mail_read".into()]));
        assert_eq!(s.keep("compta", vec![]), None, "not given: left out");
        assert_eq!(s.keep("git", crate::tools::GIT_READS.iter().map(|s| s.to_string()).collect()), None);
        // mcp-git narrowed to its reads already: a write asked for stays out.
        let g = Scope { sub: true, tools: Some(vec!["git__file_read".into(), "git__file_write".into()]) };
        assert_eq!(g.keep("git", crate::tools::GIT_READS.iter().map(|s| s.to_string()).collect()), Some(vec!["file_read".into()]));
        // The built-in server always stays, without task_*.
        let agent = s.keep("agent", vec![]).unwrap();
        assert!(agent.contains(&"list_tools".to_string()) && agent.contains(&"http_fetch".to_string()));
        assert!(PARENT_ONLY.iter().all(|t| !agent.contains(&t.to_string())));
        // Not a sub-agent: nothing changes.
        assert_eq!(Scope::default().keep("agent", vec![]), Some(vec![]));
    }
}
