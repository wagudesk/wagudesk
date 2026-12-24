//! `wgd serve`: wgd-cp's API (docs/CONTROL-PLANE.md §3), for wgd-auth's
//! pages. HTTP on [server] listen, answering only [server] allow_from with
//! the key (X-Wgd-Cp-Key, secret <prefix>/auth/cp-key).
//!
//! wgd-auth says who acts (`by`, the signed-in email); wgd-cp checks the
//! right itself (team::may_manage: a superadmin or one of the team's
//! admins). An action is a task: the API answers at once with its number;
//! the task runs this same binary (`wgd member …`, `wgd byok …`, which
//! record the history), its output kept as the task's log. One task at a
//! time per team (409 otherwise).
//!
//!   GET  /health
//!   GET  /v1/ping                           wgd-auth reaches wgd-cp (address, key)
//!   GET  /v1/teams/<id>?by=<email>          members, BYOK, history, last task
//!   POST /v1/teams/<id>/members             {by, email, name, role}
//!   POST /v1/teams/<id>/members/remove      {by, email}
//!   POST /v1/teams/<id>/members/role        {by, email, role}
//!   POST /v1/teams/<id>/members/github      {by, email, github} ("": none)
//!   GET  /v1/teams/<id>/github/repos         the repositories its App sees
//!   POST /v1/teams/<id>/github/connect       {by, installation, code} (code: the user GitHub sent back)
//!   POST /v1/teams/<id>/github/add           {by, name, repo, description, writers, protected[]}
//!   POST /v1/teams/<id>/github/remove        {by, name}
//!   POST /v1/teams/<id>/github/disconnect    {by}
//!   POST /v1/teams/<id>/byok                {by, key}
//!   POST /v1/teams/<id>/byok/remove         {by}
//!   POST /v1/teams/<id>/secrets             {by, kind, account, value} (write only)
//!   POST /v1/teams/<id>/secrets/remove      {by, kind, account}
//!   GET  /v1/teams/<id>/ai/models?by=&provider=<id>   a provider's models (listed with its stored key)
//!   POST /v1/teams/<id>/ai/providers        {by, id, kind, url?, region?, api_version?, key ("": the kept one)} (write only)
//!   POST /v1/teams/<id>/ai/providers/remove {by, id}
//!   POST /v1/teams/<id>/ai/test             {by, provider, model?}
//!   POST /v1/teams/<id>/ai/usage            {by, chat, images, dictation, tasks[], fallback}
//!   POST /v1/teams/<id>/ai/wagudesk         {by} (back to wagudesk's credit)
//!   POST /v1/teams                          {by, id, name, domain, admin_email, admin_name} (superadmins)
//!   POST /v1/teams/<id>/settings            {by, name?, modules?: {code, mail, compta, dns}, monthly_usd? (null: default), byok?} (superadmins)
//!   GET  /v1/tasks/<n>?by=<email>
//!   GET/POST /v1/teams/<id>/config…           the rest of customer.toml (superadmins; serve_config.rs)

use anyhow::{Context, Result};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

use crate::gh_app::{self, Edit};
use crate::team::{self, Change};
use crate::team_llm;
use crate::Ctx;

#[path = "serve_config.rs"]
mod config;

const KEEP_TASKS: usize = 200;
const MAX_BODY: u64 = 16 << 10;

#[derive(Clone)]
struct Task {
    id: u64,
    team: String,
    action: String,
    by: String,
    state: &'static str,
    log: Vec<String>,
    error: String,
    started: u64,
    ended: u64,
}

impl Task {
    fn json(&self) -> Value {
        json!({ "id": self.id, "team": self.team, "action": self.action, "by": self.by, "state": self.state,
                "log": self.log, "error": self.error, "started": self.started, "ended": self.ended })
    }
}

#[derive(Default)]
struct State {
    next: u64,
    tasks: BTreeMap<u64, Task>,
    busy: HashSet<String>,
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// The API's key (wgd-auth has the same, `wgd auth up --remote`): made once.
pub fn cp_key(ctx: &Ctx) -> Result<String> {
    let path = format!("{}/auth/cp-key", ctx.cfg.gopass.prefix);
    match crate::util::secret_get(&path) {
        Ok(k) if k.len() >= 32 => Ok(k),
        _ => {
            let k = crate::util::random_hex(32);
            crate::util::secret_put(&path, &k)?;
            Ok(k)
        }
    }
}

fn eq_ct(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

struct Reply(u16, Value);

fn err(code: u16, msg: impl Into<String>) -> Reply {
    Reply(code, json!({ "error": msg.into() }))
}

pub fn serve(ctx: Ctx) -> Result<()> {
    let key = cp_key(&ctx)?;
    let listen = ctx.cfg.server.listen.clone();
    let from = ctx.cfg.server.allow_from.clone();
    let server = tiny_http::Server::http(&listen).map_err(|e| anyhow::anyhow!("listen {listen}: {e}"))?;
    eprintln!("wgd-cp: listening on {listen}, for {from} only");
    let ctx = Arc::new(ctx);
    // The teams' tokens for their own GitHub, now and every 50 minutes.
    crate::gh_app::renew_loop(ctx.clone());
    let st = Arc::new(Mutex::new(State::default()));
    let key = Arc::new(key);
    // One thread per request: a slow call to GitHub (a connection, the
    // repositories) does not hold the others up. What must not run twice at
    // once is guarded: a team's tasks (start), the creations (CREATE).
    for req in server.incoming_requests() {
        let (ctx, st, key, from) = (ctx.clone(), st.clone(), key.clone(), from.clone());
        std::thread::spawn(move || answer(&ctx, &st, &key, &from, req));
    }
    Ok(())
}

fn answer(ctx: &Arc<Ctx>, st: &Arc<Mutex<State>>, key: &str, from: &str, mut req: tiny_http::Request) {
    {
        let peer = req.remote_addr().map(|a| a.ip().to_string()).unwrap_or_default();
        let given = req.headers().iter().find(|h| h.field.equiv("X-Wgd-Cp-Key")).map(|h| h.value.as_str().to_string()).unwrap_or_default();
        let url = req.url().to_string();
        let method = req.method().as_str().to_string();
        let Reply(code, body) = if url == "/health" {
            Reply(200, json!({ "ok": true }))
        } else if peer != from {
            eprintln!("wgd-cp: refused {method} {url} from {peer}");
            err(403, "not from wgd-auth")
        } else if !eq_ct(given.as_bytes(), key.as_bytes()) {
            eprintln!("wgd-cp: bad key for {method} {url}");
            err(401, "bad key")
        } else {
            let mut raw = String::new();
            let read = req.as_reader().take(MAX_BODY).read_to_string(&mut raw);
            match read {
                Err(_) => err(400, "body"),
                Ok(_) => {
                    let body: Value = if raw.trim().is_empty() { Value::Null } else { serde_json::from_str(&raw).unwrap_or(Value::Null) };
                    route(ctx, st, &method, &url, &body)
                }
            }
        };
        let resp = tiny_http::Response::from_string(body.to_string())
            .with_status_code(code)
            .with_header("Content-Type: application/json".parse::<tiny_http::Header>().unwrap());
        let _ = req.respond(resp);
    }
}

fn query(url: &str, k: &str) -> String {
    let q = url.split_once('?').map(|(_, q)| q).unwrap_or("");
    q.split('&')
        .find_map(|kv| kv.strip_prefix(k)?.strip_prefix('='))
        .map(|v| {
            // %40 and + only: an email.
            v.replace("%40", "@").replace("%2B", "+").replace("%2b", "+")
        })
        .unwrap_or_default()
}

fn s<'a>(b: &'a Value, k: &str) -> &'a str {
    b.get(k).and_then(Value::as_str).unwrap_or("").trim()
}

fn route(ctx: &Arc<Ctx>, st: &Arc<Mutex<State>>, method: &str, url: &str, body: &Value) -> Reply {
    let path = url.split('?').next().unwrap_or("");
    let parts: Vec<&str> = path.trim_matches('/').split('/').collect();
    match (method, parts.as_slice()) {
        // wgd-auth reaches wgd-cp, from the right address, with the right key
        // (its /health/cp, checked by `wgd release`).
        ("GET", ["v1", "ping"]) => Reply(200, json!({ "ok": true })),
        ("GET", ["v1", "tasks", n]) => {
            let by = query(url, "by");
            let Ok(n) = n.parse::<u64>() else { return err(404, "no such task") };
            let t = st.lock().unwrap().tasks.get(&n).cloned();
            match t {
                Some(t) if team::may_manage(ctx, &t.team, &by) => Reply(200, t.json()),
                _ => err(404, "no such task"),
            }
        }
        ("POST", ["v1", "teams"]) => create_route(ctx, st, body),
        (_, ["v1", "teams", id, rest @ ..]) => {
            if crate::valid_id(id).is_err() || !ctx.ws(id).join("customer.toml").exists() {
                return err(404, "no such team");
            }
            let by = if method == "GET" { query(url, "by") } else { s(body, "by").to_lowercase() };
            if !team::may_manage(ctx, id, &by) {
                eprintln!("wgd-cp: {by:?} may not manage {id}");
                return err(403, "not an admin of this team");
            }
            team_route(ctx, st, method, url, id, rest, &by, body)
        }
        _ => err(404, "not found"),
    }
}

/// A new team (superadmins): checked here, then new-customer, the first
/// deploy, sign-ins and MCP bearers as one task.
fn create_route(ctx: &Arc<Ctx>, st: &Arc<Mutex<State>>, b: &Value) -> Reply {
    let by = s(b, "by").to_lowercase();
    if !team::is_superadmin(ctx, &by) {
        eprintln!("wgd-cp: {by:?} may not create a team");
        return err(403, "superadmins only");
    }
    let (id, name, domain) = (s(b, "id").to_lowercase(), s(b, "name"), s(b, "domain").trim_start_matches('@').to_lowercase());
    let (admin, admin_name) = (s(b, "admin_email").to_lowercase(), s(b, "admin_name"));
    if let Err(e) = crate::valid_new_id(ctx, &id) {
        return err(422, format!("{e:#}"));
    }
    if ctx.cdir(&id).exists() {
        return err(422, format!("team {id} already exists"));
    }
    if let Err(e) = team::valid_name(name) {
        return err(422, format!("{e:#}"));
    }
    if !team::valid_email(&format!("x@{domain}")) {
        return err(422, format!("invalid domain {domain:?}"));
    }
    // One creation at a time (each takes the first free network and port):
    // the check and the task's start under one lock (requests run in
    // threads).
    static CREATE: Mutex<()> = Mutex::new(());
    let _one = CREATE.lock().unwrap_or_else(|e| e.into_inner());
    if st.lock().unwrap().tasks.values().any(|t| t.action == "team.create" && t.state == "running") {
        return err(409, "another team is being created: wait for it to end");
    }
    let mut args = vec!["team".to_string(), id.clone(), "create".into(), format!("--name={name}"), format!("--domain={domain}")];
    if !admin.is_empty() {
        if let Err(e) = team::edit_members("[customer]\nid = \"x\"\nname = \"x\"\n", &Change::Add { email: &admin, name: admin_name, role: "admin", login: None, github: None }) {
            return err(422, format!("admin: {e:#}"));
        }
        args.extend([format!("--admin={admin}"), format!("--admin-name={admin_name}")]);
    }
    // The memory: "files" (default) or "cards" (the workspace starts so).
    if let Some(v) = b.get("memory") {
        match v.as_str().map(crate::MemoryMode::parse) {
            Some(Ok(m)) => args.push(format!("--memory={}", m.as_str())),
            _ => return err(422, "memory: \"files\" or \"cards\""),
        }
    }
    start(ctx, st, &id, "team.create", &by, args, None)
}

#[allow(clippy::too_many_arguments)]
fn team_route(ctx: &Arc<Ctx>, st: &Arc<Mutex<State>>, method: &str, url: &str, id: &str, rest: &[&str], by: &str, b: &Value) -> Reply {
    let text = || std::fs::read_to_string(ctx.ws(id).join("customer.toml")).unwrap_or_default();
    // Checked here first (a clear answer at once), again by the task.
    let check = |c: Change| team::edit_members(&text(), &c).map(|_| ()).map_err(|e| err(422, format!("{e:#}")));
    match (method, rest) {
        ("GET", []) => {
            let cf = match ctx.customer_file(id) {
                Ok(c) => c,
                Err(e) => return err(500, format!("{e:#}")),
            };
            let gh = crate::gh_sync::status(ctx, id);
            let members: Vec<Value> = cf
                .users
                .iter()
                .map(|u| {
                    let g = u.github.clone().unwrap_or_default();
                    json!({ "email": u.email.to_lowercase(), "name": u.name, "role": u.role, "login": u.login(),
                            "github": g, "github_state": if g.is_empty() { "" } else { gh.of(&g) } })
                })
                .collect();
            let last = st.lock().unwrap().tasks.values().rev().find(|t| t.team == id).map(Task::json);
            // Whether each is set, never its value.
            let secrets: Vec<Value> = team::slots(ctx, id).unwrap_or_default().iter().map(team::Slot::json).collect();
            Reply(
                200,
                json!({ "team": id, "name": cf.customer.name, "domains": cf.customer.sso_domain.list(), "members": members,
                        "byok": ctx.byok_key(id).is_some(), "byok_possible": ctx.cfg.llm.openrouter.is_some(),
                        // The team's own endpoint: where its requests go (never its key).
                        "endpoint": ctx.llm_endpoint(id).map(|e| json!({ "host": e.host(), "model": e.model, "vision": e.vision })),
                        "history": team::history(ctx, id, 30), "task": last, "secrets": secrets,
                        "modules": { "code": cf.modules.code, "runner": cf.modules.runner, "runner_chat": cf.modules.runner_chat, "mail": cf.modules.mail, "compta": cf.modules.compta, "dns": cf.modules.dns, "browser": cf.modules.browser, "procedures": cf.modules.procedures, "telegram": cf.modules.telegram, "voice": cf.modules.voice, "routines": cf.modules.routines, "api": cf.modules.api, "mqtt": cf.modules.mqtt, "trajectories": cf.modules.trajectories, "shot": cf.modules.shot },
                        "browser_sites": cf.browser.sites,
                        "memory": cf.agent.memory.as_str(),
                        "monthly_usd": cf.llm.monthly_usd, "superadmin": team::is_superadmin(ctx, by),
                        "sites": crate::sites::list(ctx, id).iter().map(|n| json!({ "name": n, "url": crate::sites::url(ctx, id, n) })).collect::<Vec<_>>(),
                        "sites_max": crate::sites::max(ctx, id), "sites_max_set": cf.sites.max,
                        "github": { "repo": format!("{}/{}", ctx.cfg.github.org, ctx.repo_name(id)), "error": gh.error },
                        "github_app": crate::gh_app::view(ctx, &cf),
                        // The team's own AI providers (never a key).
                        "ai": team_llm::view(ctx, id, &cf),
                        // The team pays its AI itself (what wgd-llm is told: no credit).
                        "own_llm": ctx.own_llm(id) }),
            )
        }
        // The team's own AI providers (cp/src/team_llm.rs): the models of a
        // provider, listed by the server with its stored key.
        ("GET", ["ai", "models"]) => match team_llm::models(ctx, id, &query(url, "provider")) {
            Ok(v) => Reply(200, v),
            Err(e) if format!("{e:#}").starts_with("ai list") => err(502, format!("{e:#}")),
            Err(e) => err(422, format!("{e:#}")),
        },
        ("POST", ["ai", "providers"]) => {
            let opt = |k: &str| Some(s(b, k).to_string()).filter(|v| !v.is_empty());
            let p = team_llm::TeamProvider { id: s(b, "id").to_lowercase(), kind: s(b, "kind").to_string(), url: opt("url"), region: opt("region"), api_version: opt("api_version") };
            let cf = match ctx.customer_file(id) {
                Ok(c) => c,
                Err(e) => return err(500, format!("{e:#}")),
            };
            if !cf.llm.byok {
                return err(422, "ai notallowed: the team's own AI providers are not allowed for this team");
            }
            if let Err(e) = team_llm::edit(&text(), &team_llm::Edit::Provider(&p)) {
                return err(422, format!("{e:#}"));
            }
            // Not trimmed inside: a key is one word; never logged.
            let key = s(b, "key").to_string();
            if key.len() > 4096 || key.contains(char::is_whitespace) {
                return err(422, "ai key: one line without spaces, 4096 characters at most");
            }
            // No key given: the kept one stays (same provider), else one is needed.
            let kept = cf.llm.providers.iter().any(|q| q.id == p.id) && crate::secrets::exists(&ctx.provider_key_path(id, &p.id));
            let needs = p.preset().map(|x| x.needs_key).unwrap_or(true);
            if key.is_empty() && !kept && needs {
                return err(422, "ai key: a key is required");
            }
            let mut args = vec!["ai".to_string(), id.into(), "provider-set".into(), p.id.clone(), format!("--kind={}", p.kind)];
            for (k, v) in [("url", &p.url), ("region", &p.region), ("api-version", &p.api_version)] {
                if let Some(v) = v {
                    args.push(format!("--{k}={v}"));
                }
            }
            if key.is_empty() {
                args.push("--keep-key".into());
            }
            start(ctx, st, id, "ai.provider.set", by, args, Some(key))
        }
        ("POST", ["ai", "providers", "remove"]) => {
            let pid = s(b, "id").to_string();
            if let Err(e) = team_llm::edit(&text(), &team_llm::Edit::Remove(&pid)) {
                return err(422, format!("{e:#}"));
            }
            start(ctx, st, id, "ai.provider.remove", by, vec!["ai".into(), id.into(), "provider-remove".into(), pid], None)
        }
        ("POST", ["ai", "test"]) => {
            let (pid, model) = (s(b, "provider").to_string(), s(b, "model").to_string());
            if !ctx.customer_file(id).is_ok_and(|cf| cf.llm.providers.iter().any(|p| p.id == pid)) {
                return err(422, format!("ai noprovider: no provider {pid:?}"));
            }
            let mut args = vec!["ai".to_string(), id.into(), "test".into(), pid];
            if !model.is_empty() {
                args.push(format!("--model={model}"));
            }
            start(ctx, st, id, "ai.test", by, args, None)
        }
        ("POST", ["ai", "usage"]) => {
            let tasks: Vec<String> = b.get("tasks").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect()).unwrap_or_default();
            let u = team_llm::Usage { chat: s(b, "chat").into(), images: s(b, "images").into(), dictation: s(b, "dictation").into(), tasks, fallback: s(b, "fallback").into() };
            if let Err(e) = team_llm::edit(&text(), &team_llm::Edit::Usage(&u)) {
                return err(422, format!("{e:#}"));
            }
            let args = vec!["ai".to_string(), id.into(), "usage".into(), format!("--chat={}", u.chat), format!("--images={}", u.images), format!("--dictation={}", u.dictation), format!("--tasks={}", u.tasks.join(",")), format!("--fallback={}", u.fallback)];
            start(ctx, st, id, "ai.usage", by, args, None)
        }
        ("POST", ["ai", "wagudesk"]) => {
            if let Err(e) = team_llm::edit(&text(), &team_llm::Edit::Wagudesk) {
                return err(422, format!("{e:#}"));
            }
            start(ctx, st, id, "ai.wagudesk", by, vec!["ai".into(), id.into(), "wagudesk".into()], None)
        }
        ("POST", ["members"]) => {
            let (email, name, role) = (s(b, "email").to_lowercase(), s(b, "name"), if s(b, "role").is_empty() { "member" } else { s(b, "role") });
            let github = s(b, "github").trim().to_string();
            if let Err(r) = check(Change::Add { email: &email, name, role, login: None, github: Some(github.as_str()) }) {
                return r;
            }
            if let Err(r) = github_exists(ctx, &github) {
                return r;
            }
            let mut args = vec!["member".into(), id.into(), "add".into(), email, format!("--name={name}"), format!("--role={role}")];
            if !github.is_empty() {
                args.extend(["--github".to_string(), github]);
            }
            start(ctx, st, id, "member.add", by, args, None)
        }
        ("POST", ["members", "github"]) => {
            let (email, github) = (s(b, "email").to_lowercase(), s(b, "github").trim().to_string());
            if let Err(r) = check(Change::Github { email: &email, github: &github }) {
                return r;
            }
            if let Err(r) = github_exists(ctx, &github) {
                return r;
            }
            let mut args = vec!["member".to_string(), id.into(), "github".into(), email];
            if !github.is_empty() {
                args.push(github);
            }
            start(ctx, st, id, "member.github", by, args, None)
        }
        ("POST", ["members", "remove"]) => {
            let email = s(b, "email").to_lowercase();
            if let Err(r) = check(Change::Remove { email: &email }) {
                return r;
            }
            start(ctx, st, id, "member.remove", by, vec!["member".into(), id.into(), "remove".into(), email], None)
        }
        ("POST", ["members", "role"]) => {
            let (email, role) = (s(b, "email").to_lowercase(), s(b, "role"));
            if let Err(r) = check(Change::Role { email: &email, role }) {
                return r;
            }
            start(ctx, st, id, "member.role", by, vec!["member".into(), id.into(), "role".into(), email, role.into()], None)
        }
        ("POST", ["byok"]) => {
            let key = s(b, "key");
            if !key.starts_with("sk-or-") || key.len() < 20 || key.contains(char::is_whitespace) {
                return err(422, "not an OpenRouter key (sk-or-…)");
            }
            start(ctx, st, id, "byok.set", by, vec!["byok".into(), id.into(), "set".into()], Some(key.to_string()))
        }
        // The team's own GitHub (cp/src/gh_app.rs).
        ("GET", ["github", "repos"]) => match gh_app::available(ctx, id) {
            Ok(v) => Reply(200, json!({ "repos": v })),
            Err(e) => err(502, format!("{e:#}")),
        },
        ("POST", ["github", "connect"]) => {
            let Some(n) = b.get("installation").and_then(|v| v.as_u64().or_else(|| v.as_str()?.parse().ok())) else {
                return err(422, "installation: a number");
            };
            let app = match gh_app::App::of(ctx) {
                Ok(a) => a,
                Err(e) => return err(422, format!("{e:#}")),
            };
            if ctx.customer_file(id).map(|cf| cf.github.installation == Some(n)).unwrap_or(false) {
                // Back from GitHub after a change of its repositories there.
                return Reply(200, json!({ "same": true }));
            }
            // An installation id proves nothing: the user who came back
            // from GitHub must see it.
            match app.user_sees(s(b, "code"), n) {
                Ok(true) => {}
                Ok(false) => return err(403, "this GitHub installation is not yours"),
                Err(e) => return err(502, format!("{e:#}")),
            }
            let account = match app.account(n) {
                Ok(a) => a,
                Err(e) => return err(502, format!("{e:#}")),
            };
            if let Err(e) = gh_app::edit(&text(), &Edit::Connect { installation: n, account: &account }) {
                return err(422, format!("{e:#}"));
            }
            start(ctx, st, id, "github.connect", by, vec!["github".into(), id.into(), "connect".into(), n.to_string()], None)
        }
        ("POST", ["github", "add"]) => {
            let name = s(b, "name");
            let repo = if s(b, "repo").is_empty() { name } else { s(b, "repo") };
            let writers = if s(b, "writers").is_empty() { "admin" } else { s(b, "writers") };
            let protected: Vec<String> = b.get("protected").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect()).unwrap_or_default();
            let description = s(b, "description");
            let available = match gh_app::available(ctx, id) {
                Ok(v) => v,
                Err(e) => return err(502, format!("{e:#}")),
            };
            let Some(found) = available.iter().find(|r| r["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(repo))) else {
                return err(422, format!("{repo}: the App does not see it (pick it in the App's settings on GitHub)"));
            };
            let repo = found["name"].as_str().unwrap_or(repo).to_string();
            let branch = found["default_branch"].as_str().unwrap_or("main").to_string();
            let edit = Edit::Add { name, repo: &repo, description, default_branch: &branch, writers, protected: &protected };
            if let Err(e) = gh_app::edit(&text(), &edit) {
                return err(422, format!("{e:#}"));
            }
            let mut args: Vec<String> = vec!["github".into(), id.into(), "add".into(), name.into()];
            args.extend([format!("--repo={repo}"), format!("--description={description}"), format!("--branch={branch}"), format!("--writers={writers}")]);
            if !protected.is_empty() {
                args.push(format!("--protected={}", protected.join(",")));
            }
            start(ctx, st, id, "github.add", by, args, None)
        }
        ("POST", ["github", "remove"]) => {
            let name = s(b, "name");
            if let Err(e) = gh_app::edit(&text(), &Edit::Remove { name }) {
                return err(422, format!("{e:#}"));
            }
            start(ctx, st, id, "github.remove", by, vec!["github".into(), id.into(), "remove".into(), name.into()], None)
        }
        ("POST", ["github", "disconnect"]) => {
            if let Err(e) = gh_app::edit(&text(), &Edit::Disconnect) {
                return err(422, format!("{e:#}"));
            }
            start(ctx, st, id, "github.disconnect", by, vec!["github".into(), id.into(), "disconnect".into()], None)
        }
        // The team's sites (cp/src/sites.rs): an admin adds or removes one.
        ("POST", ["sites"]) => {
            let (name, title) = (s(b, "name").trim().to_lowercase(), s(b, "title").trim().to_string());
            if let Err(e) = crate::sites::check_add(ctx, id, &name) {
                return err(422, format!("{e:#}"));
            }
            let mut args = vec!["site".to_string(), id.into(), "add".into(), name];
            if !title.is_empty() {
                args.push(format!("--title={title}"));
            }
            start(ctx, st, id, "site.add", by, args, None)
        }
        ("POST", ["sites", "remove"]) => {
            let name = s(b, "name").trim().to_string();
            if let Err(e) = crate::sites::check_remove(ctx, id, &name) {
                return err(422, format!("{e:#}"));
            }
            start(ctx, st, id, "site.remove", by, vec!["site".into(), id.into(), "remove".into(), name], None)
        }
        ("POST", ["byok", "remove"]) => {
            if ctx.byok_key(id).is_none() {
                return err(422, "no key of the team's own");
            }
            start(ctx, st, id, "byok.remove", by, vec!["byok".into(), id.into(), "remove".into()], None)
        }
        ("POST", ["settings"]) => {
            if !team::is_superadmin(ctx, by) {
                return err(403, "superadmins only");
            }
            let mut set = team::Settings::default();
            let mut args = vec!["team".to_string(), id.into(), "set".into()];
            if let Some(n) = b.get("name").and_then(Value::as_str) {
                set.name = Some(n.trim().to_string());
                args.extend([format!("--name={}", n.trim())]);
            }
            if let Some(m) = b.get("modules").and_then(Value::as_object) {
                for (k, v) in m {
                    let Some(on) = v.as_bool() else { return err(422, format!("module {k:?}: true or false")) };
                    set.modules.push((k.clone(), on));
                    args.extend(["--module".into(), format!("{k}={}", if on { "on" } else { "off" })]);
                }
            }
            match b.get("monthly_usd") {
                None => {}
                Some(Value::Null) => {
                    set.monthly_usd = Some(None);
                    args.extend(["--monthly-usd".into(), "default".into()]);
                }
                Some(Value::Number(n)) => {
                    let x = n.as_f64().unwrap_or(f64::NAN);
                    set.monthly_usd = Some(Some(x));
                    args.extend(["--monthly-usd".into(), x.to_string()]);
                }
                Some(_) => return err(422, "monthly: a number, or null for the default"),
            }
            match b.get("sites_max") {
                None => {}
                Some(Value::Null) => {
                    set.sites_max = Some(None);
                    args.extend(["--sites-max".into(), "default".into()]);
                }
                Some(v) => match v.as_u64().and_then(|n| u32::try_from(n).ok()) {
                    Some(n) => {
                        set.sites_max = Some(Some(n));
                        args.extend(["--sites-max".into(), n.to_string()]);
                    }
                    None => return err(422, "sites: a whole number, or null for the default"),
                },
            }
            // The memory: "cards" or "files" (customer.toml [agent] memory).
            if let Some(v) = b.get("memory") {
                match v.as_str().map(crate::MemoryMode::parse) {
                    Some(Ok(m)) => {
                        set.memory = Some(m);
                        args.extend(["--memory".into(), m.as_str().into()]);
                    }
                    _ => return err(422, "memory: \"files\" or \"cards\""),
                }
            }
            // « BYOK autorisé »: customer.toml [llm] byok (team_llm.rs).
            if let Some(v) = b.get("byok") {
                let Some(on) = v.as_bool() else { return err(422, "byok: true or false") };
                set.byok = Some(on);
                args.extend(["--byok".into(), if on { "on" } else { "off" }.into()]);
            }
            if let Err(e) = team::edit_settings(&text(), &set) {
                return err(422, format!("{e:#}"));
            }
            start(ctx, st, id, "team.settings", by, args, None)
        }
        ("POST", ["secrets"]) | ("POST", ["secrets", "remove"]) => {
            let set = rest.len() == 1;
            let (kind, account) = (s(b, "kind"), s(b, "account"));
            let slot = match team::slot(ctx, id, kind, account) {
                Ok(x) => x,
                Err(e) => return err(422, format!("{e:#}")),
            };
            let value = if set {
                // Not trimmed: a password may end with a space.
                let raw = b.get("value").and_then(Value::as_str).unwrap_or("");
                match team::valid_secret(raw) {
                    Ok(v) => Some(v.to_string()),
                    Err(e) => return err(422, format!("{e:#}")),
                }
            } else {
                if !slot.is_set() {
                    return err(422, "not set");
                }
                None
            };
            let mut args = vec!["team-secret".to_string(), id.into(), if set { "set" } else { "remove" }.into(), kind.into()];
            if !account.is_empty() {
                args.push(account.into());
            }
            start(ctx, st, id, if set { "secret.set" } else { "secret.remove" }, by, args, value)
        }
        (_, ["config", more @ ..]) => config::route(ctx, st, method, id, more, by, b),
        _ => ops::route(ctx, st, method, id, rest, by, b),
    }
}

// Operations, state, backups, delete (superadmins): cp/src/serve_ops.rs.
#[path = "serve_ops.rs"]
mod ops;

/// A task: this binary with `args` (and `--by`, `--remote`), `input` on
/// its stdin; its output lines kept.
#[allow(clippy::too_many_arguments)]
fn start(ctx: &Arc<Ctx>, st: &Arc<Mutex<State>>, id: &str, action: &str, by: &str, mut args: Vec<String>, input: Option<String>) -> Reply {
    let n = {
        let mut g = st.lock().unwrap();
        if g.busy.contains(id) {
            return err(409, "another change of this team is running: wait for it to end");
        }
        g.busy.insert(id.to_string());
        g.next += 1;
        let n = g.next;
        g.tasks.insert(n, Task { id: n, team: id.into(), action: action.into(), by: by.into(), state: "running", log: vec![], error: String::new(), started: now(), ended: 0 });
        while g.tasks.len() > KEEP_TASKS {
            let first = *g.tasks.keys().next().unwrap();
            g.tasks.remove(&first);
        }
        n
    };
    eprintln!("wgd-cp: task {n}: {action} on {id} by {by}");
    args.extend(["--by".to_string(), by.to_string(), "--remote".to_string()]);
    let (ctx, st, id) = (ctx.clone(), st.clone(), id.to_string());
    std::thread::spawn(move || {
        let r = run_task(&ctx, &st, n, &args, input.as_deref());
        let mut g = st.lock().unwrap();
        if let Some(t) = g.tasks.get_mut(&n) {
            t.ended = now();
            match r {
                Ok(()) => t.state = "done",
                Err(e) => {
                    t.state = "failed";
                    t.error = format!("{e:#}");
                }
            }
            eprintln!("wgd-cp: task {n}: {}{}", t.state, if t.error.is_empty() { String::new() } else { format!(" ({})", t.error) });
        }
        g.busy.remove(&id);
    });
    Reply(202, json!({ "task": n }))
}

fn run_task(ctx: &Ctx, st: &Arc<Mutex<State>>, n: u64, args: &[String], input: Option<&str>) -> Result<()> {
    let exe = std::env::current_exe().context("this binary")?;
    let mut child = Command::new(exe)
        .arg("--root")
        .arg(&ctx.root)
        .args(args)
        .stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("spawn wgd")?;
    if let Some(i) = input {
        child.stdin.take().unwrap().write_all(i.as_bytes())?;
    }
    let pump = |r: Box<dyn Read + Send>, st: Arc<Mutex<State>>, audit: bool| {
        std::thread::spawn(move || {
            for line in BufReader::new(r).lines().map_while(Result::ok) {
                // The children's audit lines go to journald as they are.
                if audit && line.starts_with("audit ") {
                    eprintln!("{line}");
                    continue;
                }
                if let Some(t) = st.lock().unwrap().tasks.get_mut(&n) {
                    t.log.push(line);
                }
            }
        })
    };
    let a = pump(Box::new(child.stdout.take().unwrap()), st.clone(), false);
    let b = pump(Box::new(child.stderr.take().unwrap()), st.clone(), true);
    let status = child.wait()?;
    let _ = (a.join(), b.join());
    if !status.success() {
        let last = st.lock().unwrap().tasks.get(&n).and_then(|t| t.log.iter().rev().find(|l| l.starts_with("Error")).cloned());
        anyhow::bail!("{}", last.unwrap_or_else(|| format!("exit {status}")).trim_start_matches("Error: "));
    }
    Ok(())
}

/// A GitHub account given on a page: it must exist ("" passes). GitHub not
/// answering: let it through (the task will say).
fn github_exists(ctx: &Ctx, login: &str) -> Result<(), Reply> {
    if login.is_empty() {
        return Ok(());
    }
    match ctx.gh().and_then(|gh| gh.user_exists(login)) {
        Ok(false) => Err(err(422, format!("GitHub account {login:?} not found"))),
        _ => Ok(()),
    }
}
