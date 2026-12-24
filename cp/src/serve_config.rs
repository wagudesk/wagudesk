//! wgd-cp's routes for the sections of customer.toml only `wgd` changed
//! before (cp/src/team_config.rs; docs/developers/superadmin-parity.md),
//! for the superadmins only. A child of serve.rs (its tasks, its replies).
//!
//!   GET  /v1/teams/<id>/config?by=<email>     every section's values (never a secret)
//!   POST /v1/teams/<id>/config/settings       {by, memory?, llm_fallback? (null: none)}: `wgd team set`
//!   POST /v1/teams/<id>/config/password       {by, login, password} or {by, login, generate: true}:
//!                                             202 {task, password (generated: shown once)}
//!   POST /v1/teams/<id>/config/<section>      {by, …}: `wgd team-config <id> <section>`
//!        agent {skills} · signin {domains[]} · mail {op, account | id} · compta {url}
//!        dns {provider, zones[], protected[]} · browser {sites[]} · mqtt {url, username, topics[]}
//!        repos {op, repo | name}
//!
//! Checked here first (a clear answer at once), again by the task.

use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

use super::{err, s, start, Reply, State};
use crate::team_config::{self, SECTIONS};
use crate::{team, Ctx};

pub(super) fn route(ctx: &Arc<Ctx>, st: &Arc<Mutex<State>>, method: &str, id: &str, rest: &[&str], by: &str, b: &Value) -> Reply {
    if !team::is_superadmin(ctx, by) {
        eprintln!("wgd-cp: {by:?} may not change {id}'s configuration");
        return err(403, "superadmins only");
    }
    let text = || std::fs::read_to_string(ctx.ws(id).join("customer.toml")).unwrap_or_default();
    match (method, rest) {
        ("GET", []) => match team_config::view(ctx, id) {
            Ok(v) => Reply(200, v),
            Err(e) => err(500, format!("{e:#}")),
        },
        ("POST", ["settings"]) => settings(ctx, st, id, by, b, &text()),
        ("POST", ["password"]) => {
            let login = s(b, "login").to_string();
            let generated = b.get("generate").and_then(Value::as_bool) == Some(true);
            // Not trimmed: a password may end with a space.
            let pw = if generated { crate::util::random_password(24) } else { b.get("password").and_then(Value::as_str).unwrap_or("").to_string() };
            if let Err(e) = team_config::member_login(ctx, id, &login).and_then(|_| team_config::valid_password(&pw)) {
                return err(422, format!("{e:#}"));
            }
            let input = json!({ "login": login, "password": pw, "generated": generated }).to_string();
            let mut r = start(ctx, st, id, "config.password", by, vec!["team-config".into(), id.into(), "password".into()], Some(input));
            // Shown once, to the superadmin who asked (never logged).
            if generated && r.0 == 202 {
                r.1["password"] = json!(pw);
            }
            r
        }
        ("POST", [section]) if SECTIONS.contains(section) => {
            let mut body = b.clone();
            if let Some(o) = body.as_object_mut() {
                o.remove("by");
            } else {
                body = json!({});
            }
            if let Err(e) = team_config::edit(id, &text(), section, &body) {
                return err(422, format!("{e:#}"));
            }
            // A repository of wagudesk's org: it must be there (the deploy
            // registers its key). GitHub not answering: the task will say.
            if *section == "repos" && s(&body, "op") == "add" {
                let r = body.get("repo").cloned().unwrap_or_default();
                let gh_name = if s(&r, "github").is_empty() { s(&r, "name") } else { s(&r, "github") };
                if let Ok(false) = ctx.gh().and_then(|gh| gh.repo_exists(gh_name)) {
                    return err(422, format!("{}/{gh_name}: no such repository", ctx.cfg.github.org));
                }
            }
            start(ctx, st, id, &team_config::action(section), by, vec!["team-config".into(), id.into(), section.to_string()], Some(body.to_string()))
        }
        _ => err(404, "not found"),
    }
}

/// The memory and the fallback model: `wgd team <id> set` as the CLI.
fn settings(ctx: &Arc<Ctx>, st: &Arc<Mutex<State>>, id: &str, by: &str, b: &Value, text: &str) -> Reply {
    let mut set = team::Settings::default();
    let mut args = vec!["team".to_string(), id.into(), "set".into()];
    if let Some(v) = b.get("memory") {
        match v.as_str().map(crate::MemoryMode::parse) {
            Some(Ok(m)) => {
                set.memory = Some(m);
                args.extend(["--memory".into(), m.as_str().into()]);
            }
            _ => return err(422, "memory: \"files\" or \"cards\""),
        }
    }
    match b.get("llm_fallback") {
        None => {}
        Some(Value::Null) => {
            set.llm_fallback = Some(None);
            args.extend(["--llm-fallback".into(), "none".into()]);
        }
        Some(Value::String(f)) if f.trim().is_empty() => {
            set.llm_fallback = Some(None);
            args.extend(["--llm-fallback".into(), "none".into()]);
        }
        Some(Value::String(f)) => {
            let f = f.trim();
            let models: Vec<&str> = ctx.cfg.llm.openrouter.as_ref().map(|o| o.models.iter().map(|m| m.name.as_str()).collect()).unwrap_or_default();
            if !models.contains(&f) {
                return err(422, format!("fallback model {f:?}: not one of wagudesk.toml [[llm.openrouter.models]] ({})", models.join(", ")));
            }
            set.llm_fallback = Some(Some(f.to_string()));
            args.extend(["--llm-fallback".into(), f.into()]);
        }
        Some(_) => return err(422, "fallback model: a name, or null for none"),
    }
    if let Err(e) = team::edit_settings(text, &set) {
        return err(422, format!("{e:#}"));
    }
    start(ctx, st, id, "team.settings", by, args, None)
}
