//! Background commands on the server machine (docs/BACKLOG.md 17): a
//! `vm_exec_background` that lands on the member's server machine (a task,
//! or a conversation she switched to it) goes on with her page closed.
//! Here: its record, its end, what the page shows.
//!
//! - `wgd_agent.vm_jobs`: one row per job (who, which conversation, the
//!   command, its timeout once shortened to the machine's age, RUNNER_MAX_S);
//!   its end from the runner's `job` event (state, exit code, the last
//!   64 KiB of its output); `lost` when the machine stopped first, or when
//!   nothing came long after its timeout (a runner restarted);
//! - its end told like a task's (notify.rs, kind `job`: the list, her
//!   devices), in the conversation that started it;
//! - kept KEEP_DAYS (the runner deletes the job folders in the machine
//!   after the same time; files the command wrote elsewhere stay until the
//!   machine is reset);
//! - the page (« Machine serveur »): `GET /api/v1/vm/jobs`, one with its
//!   output `GET /api/v1/vm/jobs/{id}`, its log as a file `…/log`, stop
//!   it `POST …/stop`. Her own jobs only.

use super::Workspace;
use crate::App;
use axum::{
    extract::{Path, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json, Router,
};
use chrono::{DateTime, Utc};
use serde_json::{json, Value};
use sqlx::Row;
use std::sync::Arc;
use std::time::Duration;
use uuid::Uuid;

/// Days the jobs (and their output) are kept; runner/runner.mjs JOBS_DAYS too.
pub const KEEP_DAYS: i32 = 14;
/// The output kept per job: its end.
const OUTPUT_MAX: usize = 64 * 1024;
/// A job still `running` this long after its timeout: lost (no runner told).
const LOST_AFTER_S: i32 = 180;

pub const SCHEMA: &str = r#"
create table if not exists wgd_agent.vm_jobs (
  id uuid primary key,
  login text not null,
  job text not null,
  thread_id uuid references wgd_agent.threads(id) on delete set null,
  description text not null,
  command text not null,
  timeout_s integer not null,
  state text not null default 'running',
  exit_code integer,
  seconds integer,
  output text,
  note text,
  started_at timestamptz not null default now(),
  ended_at timestamptz,
  unique (login, job)
);
create index if not exists vm_jobs_login on wgd_agent.vm_jobs (login, started_at desc);
"#;

/// A job started on `login`'s server machine.
pub async fn started(app: &App, login: &str, job: &str, thread: Option<Uuid>, description: &str, command: &str, timeout_s: u64) {
    let command: String = command.chars().take(4000).collect();
    let r = sqlx::query("insert into wgd_agent.vm_jobs (id, login, job, thread_id, description, command, timeout_s) values ($1, $2, $3, $4, $5, $6, $7) on conflict do nothing")
        .bind(Uuid::new_v4())
        .bind(login)
        .bind(job)
        .bind(thread)
        .bind(description)
        .bind(&command)
        .bind(timeout_s as i32)
        .execute(app.db.pool())
        .await;
    if let Err(e) = r {
        tracing::warn!(login, job, "vm job: {e:#}");
    }
}

/// The runner's reason for a stop, for a person.
fn why_fr(why: &str) -> String {
    if why.contains("the most") {
        "la machine serveur a atteint son âge maximal".into()
    } else if why == "asked" {
        "la machine serveur a été arrêtée (vm_stop)".into()
    } else if why == "reset" {
        "la machine serveur a été réinitialisée".into()
    } else if why.contains("runner stopping") {
        "le service des machines serveur a redémarré".into()
    } else if why.starts_with("idle") {
        "la machine serveur s'est arrêtée au repos".into()
    } else {
        "la machine serveur s'est arrêtée avant la fin".into()
    }
}

/// What a job came to, in a few words (the notification, the page).
pub fn summary(state: &str, exit: Option<i32>, seconds: Option<i32>, note: Option<&str>) -> String {
    let s = seconds.map_or(String::new(), |s| format!(" après {s} s"));
    match state {
        "done" => format!("Terminée (code 0){s}"),
        "failed" => format!("Échec (code {}){s}", exit.unwrap_or(-1)),
        "timeout" => format!("Délai dépassé : arrêtée{s}"),
        "stopped" => format!("Arrêtée à la demande{s}"),
        "lost" => format!("Perdue : {}", note.unwrap_or("la machine serveur s'est arrêtée avant la fin")),
        _ => "En cours".into(),
    }
}

/// The end of a job (a runner event, or found lost): recorded once, told.
async fn ended(app: &Arc<App>, login: &str, job: &str, state: &str, exit: Option<i32>, seconds: Option<i32>, output: Option<&str>, note: Option<&str>) {
    let output = output.map(|o| if o.len() > OUTPUT_MAX { o[o.ceil_char_boundary(o.len() - OUTPUT_MAX)..].to_string() } else { o.to_string() });
    let r = sqlx::query(
        "update wgd_agent.vm_jobs set state = $3, exit_code = $4, seconds = $5, output = $6, note = $7, ended_at = now()
         where login = $1 and job = $2 and state = 'running' returning id, thread_id, description",
    )
    .bind(login)
    .bind(job)
    .bind(state)
    .bind(exit)
    .bind(seconds)
    .bind(output)
    .bind(note)
    .fetch_optional(app.db.pool())
    .await;
    match r {
        Ok(Some(r)) => {
            let (id, thread, desc) = (r.get::<Uuid, _>("id"), r.get::<Option<Uuid>, _>("thread_id"), r.get::<String, _>("description"));
            tracing::info!(login, job, state, "vm job ended");
            if let Some(thread) = thread {
                let status = if state == "done" { "done" } else { "failed" };
                let title = format!("Commande de fond : {desc}");
                crate::notify::tell(app, login, thread, id, status, Some(&title), "job", Some(&summary(state, exit, seconds, note))).await;
            }
        }
        Ok(None) => {}
        Err(e) => tracing::warn!(login, job, "vm job end: {e:#}"),
    }
}

/// The runner's events, the jobs found lost (each minute), the old ones
/// deleted (each hour).
pub fn spawn(app: Arc<App>) {
    let Some(vm) = app.vm.clone().filter(|v| v.server_on()) else { return };
    let mut events = vm.runner.job_events();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(60));
        let mut purged: Option<std::time::Instant> = None;
        loop {
            tokio::select! {
                e = events.recv() => {
                    let Some(e) = e else { break };
                    let (Some(login), Some(job), Some(state)) = (e["login"].as_str(), e["id"].as_str(), e["state"].as_str()) else { continue };
                    if !["done", "failed", "timeout", "stopped", "lost"].contains(&state) {
                        continue;
                    }
                    let num = |k: &str| e[k].as_i64().map(|n| n as i32);
                    let note = (state == "lost").then(|| why_fr(e["text"].as_str().unwrap_or("")));
                    ended(&app, login, job, state, num("exit"), num("seconds"), e["output"].as_str(), note.as_deref()).await;
                }
                _ = tick.tick() => {
                    lost(&app).await;
                    if purged.is_none_or(|p| p.elapsed().as_secs() >= 3600) {
                        purged = Some(std::time::Instant::now());
                        match sqlx::query("delete from wgd_agent.vm_jobs where started_at < now() - make_interval(days => $1)").bind(KEEP_DAYS).execute(app.db.pool()).await {
                            Ok(r) if r.rows_affected() > 0 => tracing::info!(jobs = r.rows_affected(), "old server jobs deleted"),
                            Ok(_) => {}
                            Err(e) => tracing::warn!("old server jobs: {e:#}"),
                        }
                    }
                }
            }
        }
    });
}

/// Jobs `running` long after their timeout: nobody will tell their end.
async fn lost(app: &Arc<App>) {
    let rows = sqlx::query("select login, job from wgd_agent.vm_jobs where state = 'running' and started_at + make_interval(secs => timeout_s + $1) < now()")
        .bind(LOST_AFTER_S)
        .fetch_all(app.db.pool())
        .await;
    match rows {
        Ok(rows) => {
            for r in rows {
                let (login, job) = (r.get::<String, _>("login"), r.get::<String, _>("job"));
                ended(app, &login, &job, "lost", None, None, None, Some("la machine serveur ne l'a jamais dite finie (redémarrée ?)")).await;
            }
        }
        Err(e) => tracing::warn!("lost server jobs: {e:#}"),
    }
}

pub fn router(app: Arc<App>) -> Router {
    Router::new()
        .route("/api/v1/vm/jobs", axum::routing::get(list))
        .route("/api/v1/vm/jobs/{id}", axum::routing::get(one))
        .route("/api/v1/vm/jobs/{id}/log", axum::routing::get(log))
        .route("/api/v1/vm/jobs/{id}/stop", axum::routing::post(stop))
        .with_state(app)
}

fn internal(e: impl std::fmt::Display) -> Response {
    tracing::error!("vm jobs: {e}");
    (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": "erreur du serveur" }))).into_response()
}

fn not_found() -> Response {
    (StatusCode::NOT_FOUND, Json(json!({ "error": "commande inconnue" }))).into_response()
}

fn server(app: &App) -> Result<&Arc<Workspace>, Response> {
    app.vm.as_ref().filter(|v| v.server_on()).ok_or_else(|| (StatusCode::NOT_FOUND, Json(json!({ "error": "pas de machine serveur pour cette équipe" }))).into_response())
}

const COLS: &str = "j.id, j.job, j.thread_id, t.title, j.description, j.command, j.timeout_s, j.state, j.exit_code, j.seconds, j.note, j.started_at, j.ended_at";

fn row(r: &sqlx::postgres::PgRow) -> Value {
    let state: String = r.get("state");
    let (exit, seconds, note) = (r.get::<Option<i32>, _>("exit_code"), r.get::<Option<i32>, _>("seconds"), r.get::<Option<String>, _>("note"));
    let started: DateTime<Utc> = r.get("started_at");
    let timeout: i32 = r.get("timeout_s");
    json!({
        "id": r.get::<Uuid, _>("id"), "job": r.get::<String, _>("job"), "thread": r.get::<Option<Uuid>, _>("thread_id"),
        "thread_title": r.get::<Option<String>, _>("title"), "description": r.get::<String, _>("description"),
        "command": r.get::<String, _>("command"), "timeout_s": timeout, "state": &state, "exit": exit, "seconds": seconds,
        "summary": summary(&state, exit, seconds, note.as_deref()), "started": started,
        "deadline": started + chrono::Duration::seconds(timeout.into()), "ended": r.get::<Option<DateTime<Utc>>, _>("ended_at"),
        "keep_until": started + chrono::Duration::days(KEEP_DAYS.into()),
    })
}

/// GET /api/v1/vm/jobs: my latest server jobs, newest first.
async fn list(State(app): State<Arc<App>>, h: HeaderMap) -> Response {
    let m = match crate::api::who(&app, &h) {
        Ok(m) => m,
        Err(r) => return r,
    };
    if let Err(r) = server(&app) {
        return r;
    }
    let q = format!("select {COLS} from wgd_agent.vm_jobs j left join wgd_agent.threads t on t.id = j.thread_id where j.login = $1 order by j.started_at desc limit 30");
    match sqlx::query(&q).bind(&m.login).fetch_all(app.db.pool()).await {
        Ok(rows) => Json(json!({ "keep_days": KEEP_DAYS, "jobs": rows.iter().map(row).collect::<Vec<_>>() })).into_response(),
        Err(e) => internal(e),
    }
}

/// One of my jobs, with its output (kept, or live while it runs).
async fn fetch(app: &App, login: &str, id: Uuid) -> Result<(Value, String), Response> {
    let vm = server(app)?;
    let q = format!("select {COLS}, j.output from wgd_agent.vm_jobs j left join wgd_agent.threads t on t.id = j.thread_id where j.id = $1 and j.login = $2");
    let r = sqlx::query(&q).bind(id).bind(login).fetch_optional(app.db.pool()).await.map_err(internal)?.ok_or_else(not_found)?;
    let v = row(&r);
    let mut output = r.get::<Option<String>, _>("output").unwrap_or_default();
    // Running: its last lines from the machine (on: it runs there), not started for this.
    if v["state"] == "running" && vm.runner.status(login).is_some_and(|(s, _)| s == "ready") {
        if let Ok(out) = vm.runner.call(login, "exec", json!({ "command": format!("tail -c {OUTPUT_MAX} -- \"$(cat ~/.wgd/jobs/{}/out)\" 2>&1", v["job"].as_str().unwrap_or("x")), "timeoutMs": 20_000 }), Duration::from_secs(30)).await {
            let text = super::text(out);
            output = text.split_once('\n').map_or(String::new(), |(_, o)| o.to_string());
        }
    }
    Ok((v, output))
}

/// GET /api/v1/vm/jobs/{id}: one of my jobs, with its output.
async fn one(State(app): State<Arc<App>>, h: HeaderMap, Path(id): Path<Uuid>) -> Response {
    let m = match crate::api::who(&app, &h) {
        Ok(m) => m,
        Err(r) => return r,
    };
    match fetch(&app, &m.login, id).await {
        Ok((mut v, output)) => {
            v["output"] = output.into();
            Json(v).into_response()
        }
        Err(r) => r,
    }
}

/// GET /api/v1/vm/jobs/{id}/log: its output as a text file.
async fn log(State(app): State<Arc<App>>, h: HeaderMap, Path(id): Path<Uuid>) -> Response {
    let m = match crate::api::who(&app, &h) {
        Ok(m) => m,
        Err(r) => return r,
    };
    match fetch(&app, &m.login, id).await {
        Ok((v, output)) => {
            let name = format!("commande-{}.log", v["job"].as_str().unwrap_or("job"));
            ([(header::CONTENT_TYPE, "text/plain; charset=utf-8".to_string()), (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{name}\""))], output).into_response()
        }
        Err(r) => r,
    }
}

/// POST /api/v1/vm/jobs/{id}/stop: one of my running jobs stopped (the page asked first).
async fn stop(State(app): State<Arc<App>>, h: HeaderMap, Path(id): Path<Uuid>) -> Response {
    let m = match super::signed_in(&app, &h) {
        Ok(m) => m,
        Err(r) => return r,
    };
    let vm = match server(&app) {
        Ok(v) => v,
        Err(r) => return r,
    };
    let job: Option<String> = match sqlx::query_scalar("select job from wgd_agent.vm_jobs where id = $1 and login = $2 and state = 'running'").bind(id).bind(&m.login).fetch_optional(app.db.pool()).await {
        Ok(j) => j,
        Err(e) => return internal(e),
    };
    let Some(job) = job else { return (StatusCode::CONFLICT, Json(json!({ "error": "cette commande ne tourne plus" }))).into_response() };
    if !vm.runner.status(&m.login).is_some_and(|(s, _)| s == "ready") {
        return (StatusCode::CONFLICT, Json(json!({ "error": "la machine serveur est éteinte : la commande ne tourne plus" }))).into_response();
    }
    match vm.runner.call(&m.login, "job", json!({ "id": job, "stop": true, "lines": 1 }), Duration::from_secs(45)).await {
        Ok(_) => {
            tracing::info!(login = m.login, job, "server job stopped");
            Json(json!({ "ok": true })).into_response()
        }
        Err(e) => (StatusCode::BAD_GATEWAY, Json(json!({ "error": e }))).into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summaries() {
        assert_eq!(summary("done", Some(0), Some(12), None), "Terminée (code 0) après 12 s");
        assert_eq!(summary("failed", Some(2), Some(3), None), "Échec (code 2) après 3 s");
        assert!(summary("lost", None, None, Some("x")).ends_with(": x"));
        assert!(why_fr("on for 3600 s (the most)").contains("âge maximal"));
    }
}
