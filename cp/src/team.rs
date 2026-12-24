//! A team's self-service actions (docs/CONTROL-PLANE.md §5): members and
//! BYOK. The same functions serve the CLI (`wgd member`, `wgd byok`) and
//! wgd-cp's API (cp/src/serve.rs runs these commands as tasks).
//!
//! - Members live in customer.toml ([[users]]) in the team's workspace repo:
//!   changed by a commit (author: who acted), pushed, then applied
//!   (sync-users, connect-mcp). A push refused (the repo moved) undoes the
//!   commit: nothing applied.
//! - BYOK: the team's own OpenRouter key, checked with OpenRouter, kept as
//!   <id>/openrouter/byok, then secrets.env and the LLM slot again
//!   (remote::push_llm); wgd-llm stops managing its credit.
//! - Each action: one line in the team's history
//!   (.data/customers/<id>/history.jsonl, shown on the pages) and on stderr
//!   (journald) as `audit {…}`.
//!
//! Also the operator's side of wgd-cp: `wgd secrets …`, and the commands
//! of this machine that go through the server ([deploy] cp).

use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::fs;
use std::io::{Read, Write};

use crate::util::{run, run_out, Cmd};
use crate::{remote, secrets, Ctx};

pub const ROLES: [&str; 2] = ["admin", "member"];

/// Someone allowed to act for the team: a superadmin, or one of its admins.
pub fn may_manage(ctx: &Ctx, id: &str, email: &str) -> bool {
    let email = email.trim().to_lowercase();
    if email.is_empty() {
        return false;
    }
    if ctx.cfg.auth.superadmins.iter().any(|s| s.trim().eq_ignore_ascii_case(&email)) {
        return true;
    }
    ctx.customer_file(id)
        .map(|cf| cf.users.iter().any(|u| u.email.eq_ignore_ascii_case(&email) && u.role == "admin"))
        .unwrap_or(false)
}

pub fn valid_email(e: &str) -> bool {
    let Some((local, dom)) = e.split_once('@') else { return false };
    !local.is_empty()
        && dom.contains('.')
        && e.len() <= 254
        && e.chars().all(|c| c.is_ascii_alphanumeric() || "._%+-@".contains(c))
        && !dom.starts_with('.')
        && !dom.ends_with('.')
}

pub enum Change<'a> {
    Add { email: &'a str, name: &'a str, role: &'a str, login: Option<&'a str>, github: Option<&'a str> },
    Remove { email: &'a str },
    Role { email: &'a str, role: &'a str },
    /// Their GitHub account ("": none).
    Github { email: &'a str, github: &'a str },
}

impl Change<'_> {
    fn describe(&self) -> String {
        match self {
            Change::Add { email, role, .. } => format!("add {email} ({role})"),
            Change::Remove { email } => format!("remove {email}"),
            Change::Role { email, role } => format!("{email} becomes {role}"),
            Change::Github { email, github } if github.is_empty() => format!("{email}: no GitHub account"),
            Change::Github { email, github } => format!("{email}: GitHub {github}"),
        }
    }
    fn action(&self) -> &'static str {
        match self {
            Change::Add { .. } => "member.add",
            Change::Remove { .. } => "member.remove",
            Change::Role { .. } => "member.role",
            Change::Github { .. } => "member.github",
        }
    }
}

/// customer.toml with the change (formatting and comments kept), or why
/// not. Checks what wgd-cp also checks before it queues the task.
pub fn edit_members(text: &str, change: &Change) -> Result<String> {
    let mut doc: toml_edit::DocumentMut = text.parse().context("customer.toml")?;
    if doc.get("users").is_none() {
        doc["users"] = toml_edit::Item::ArrayOfTables(toml_edit::ArrayOfTables::new());
    }
    let users = doc["users"].as_array_of_tables_mut().context("customer.toml: users is not [[users]]")?;
    let s = |t: &toml_edit::Table, k: &str| t.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
    let find = |users: &toml_edit::ArrayOfTables, email: &str| users.iter().position(|t| s(t, "email").eq_ignore_ascii_case(email));
    let role_of = |t: &toml_edit::Table| {
        let r = s(t, "role");
        if r.is_empty() { "member".to_string() } else { r }
    };
    let admins = |users: &toml_edit::ArrayOfTables| users.iter().filter(|t| role_of(t) == "admin").count();
    match change {
        Change::Add { email, name, role, login, github } => {
            let email = email.trim().to_lowercase();
            if !valid_email(&email) {
                bail!("invalid email {email:?}");
            }
            if !ROLES.contains(role) {
                bail!("role: admin or member");
            }
            if find(users, &email).is_some() {
                bail!("{email} is already a member");
            }
            let name = name.trim();
            if name.is_empty() || name.len() > 80 || name.chars().any(|c| c.is_control()) {
                bail!("name: 1 to 80 characters");
            }
            let login = login.map(str::to_string).unwrap_or_else(|| email.split('@').next().unwrap_or_default().to_string());
            if login.is_empty() || !login.chars().all(|c| c.is_ascii_alphanumeric() || ".-_".contains(c)) {
                bail!("login {login:?}: [A-Za-z0-9._-] only");
            }
            let taken = users.iter().any(|t| {
                let l = s(t, "login");
                let l = if l.is_empty() { s(t, "email").split('@').next().unwrap_or_default().to_string() } else { l };
                l.eq_ignore_ascii_case(&login)
            });
            if taken {
                bail!("login {login:?} already taken in the team (give another one)");
            }
            let mut t = toml_edit::Table::new();
            t["email"] = toml_edit::value(email.clone());
            t["name"] = toml_edit::value(name);
            t["role"] = toml_edit::value(*role);
            if let Some(g) = github.map(str::trim).filter(|g| !g.is_empty()) {
                if !crate::gh_sync::valid_login(g) {
                    bail!("GitHub account {g:?}: letters, digits and hyphens, 39 at most");
                }
                t["github"] = toml_edit::value(g);
            }
            if login != email.split('@').next().unwrap_or_default() {
                t["login"] = toml_edit::value(login);
            }
            users.push(t);
        }
        Change::Remove { email } => {
            let i = find(users, email).with_context(|| format!("{email} is not a member"))?;
            if role_of(users.get(i).unwrap()) == "admin" && admins(users) <= 1 {
                bail!("{email} is the team's last admin: name another admin first");
            }
            users.remove(i);
        }
        Change::Role { email, role } => {
            if !ROLES.contains(role) {
                bail!("role: admin or member");
            }
            let i = find(users, email).with_context(|| format!("{email} is not a member"))?;
            let cur = role_of(users.get(i).unwrap());
            if cur == *role {
                bail!("{email} is already {role}");
            }
            if cur == "admin" && admins(users) <= 1 {
                bail!("{email} is the team's last admin: name another admin first");
            }
            users.get_mut(i).unwrap()["role"] = toml_edit::value(*role);
        }
        Change::Github { email, github } => {
            let i = find(users, email).with_context(|| format!("{email} is not a member"))?;
            let g = github.trim();
            let t = users.get_mut(i).unwrap();
            if g.is_empty() {
                if t.remove("github").is_none() {
                    bail!("{email} has no GitHub account");
                }
            } else {
                if !crate::gh_sync::valid_login(g) {
                    bail!("GitHub account {g:?}: letters, digits and hyphens, 39 at most");
                }
                if s(t, "github").eq_ignore_ascii_case(g) {
                    bail!("{email} is already GitHub {g}");
                }
                t["github"] = toml_edit::value(g);
            }
        }
    }
    Ok(doc.to_string())
}

pub(crate) fn git(ctx: &Ctx, id: &str) -> Cmd {
    Cmd::new("git").arg("-C").arg(ctx.ws(id))
}

/// GitHub's token for an https remote; none needed for another one (tests).
pub(crate) fn with_auth(ctx: &Ctx, id: &str, c: Cmd) -> Result<Cmd> {
    let url = run_out(git(ctx, id).args(["remote", "get-url", "origin"]))?;
    if url.trim().starts_with("https://github.com/") {
        return Ok(c.gh_auth(&ctx.gh()?));
    }
    Ok(c)
}

/// customer.toml changed by `edit` (the text as it is, after a pull),
/// committed (author: who acts), pushed. A push refused undoes the commit.
/// The text as it was is returned.
pub fn commit_customer(ctx: &Ctx, id: &str, by: &str, subject: &str, edit: impl FnOnce(&str) -> Result<String>) -> Result<String> {
    let file = ctx.ws(id).join("customer.toml");
    run(with_auth(ctx, id, git(ctx, id).args(["pull", "-q", "--ff-only"]))?).context("the workspace (git pull)")?;
    let text = fs::read_to_string(&file)?;
    let new = edit(&text)?;
    // Nothing to commit (a provider's key replaced, its settings the same).
    if new == text {
        return Ok(text);
    }
    fs::write(&file, &new)?;
    let msg = format!("{subject}\n\nBy {by}, through wgd.");
    let author = format!("{by} <{}>", if by.contains('@') { by } else { "wgd@localhost" });
    run(git(ctx, id).args(["add", "customer.toml"]))?;
    run(git(ctx, id).args(["-c", "user.name=wgd", "-c", "user.email=wgd@localhost", "commit", "-q", "--author", &author, "-m", &msg]))?;
    if let Err(e) = run(with_auth(ctx, id, git(ctx, id).args(["push", "-q", "origin", "HEAD"]))?) {
        let _ = run(git(ctx, id).args(["reset", "-q", "--hard", "HEAD~1"]));
        return Err(e).context("push refused (the workspace moved?): nothing changed, try again");
    }
    println!("  customer.toml: {subject} (committed, pushed)");
    Ok(text)
}

/// `wgd member <id> …`: customer.toml changed by a commit, pushed, applied.
pub fn member(ctx: &Ctx, id: &str, change: Change, by: &str, remote_stack: bool) -> Result<()> {
    let text = commit_customer(ctx, id, by, &format!("members: {}", change.describe()), |t| edit_members(t, &change))?;
    let mut gone = None;
    if let Change::Remove { email } = change {
        // Its MCP bearer and gateway password go with it.
        let login = text
            .parse::<toml_edit::DocumentMut>()
            .ok()
            .and_then(|d| {
                d["users"].as_array_of_tables()?.iter().find(|t| t.get("email").and_then(|v| v.as_str()).is_some_and(|e| e.eq_ignore_ascii_case(email))).map(|t| {
                    t.get("login").and_then(|v| v.as_str()).map(str::to_string).unwrap_or_else(|| email.split('@').next().unwrap_or_default().to_string())
                })
            });
        if let Some(l) = &login {
            secrets::remove(&ctx.secret(id, &format!("mcp/{l}")))?;
            secrets::remove(&ctx.secret(id, &format!("login/{l}")))?;
        }
        gone = login;
    }
    crate::sync_users(ctx, id, remote_stack)?;
    crate::connect_mcp(ctx, id, remote_stack)?;
    // Their access gone: their personal memory archived (docs/MEMORY.md M6).
    if let Some(l) = &gone {
        archive_personal(ctx, id, l, remote_stack)?;
    }
    // The team's repo follows (a GitHub failure does not undo the rest:
    // it is kept and shown on the pages).
    if let Err(e) = crate::gh_sync::sync(ctx, id) {
        println!("  GitHub: {e:#} (the repo's access not changed)");
    }
    Ok(())
}

/// The script that archives a member's personal repository (mcp-git's
/// `repos/users/<login>.git`, docs/MEMORY.md M6) under `repos`: moved to
/// `users/.departed/<login>-<date>.git` (UTC date of the archive, `-2`,
/// `-3`… if they leave twice the same day), its path printed; none: nothing.
/// mcp-git erases it 30 days after that date (MCP_GIT_DEPARTED_DAYS). It makes
/// an empty repository again if the same login comes back.
fn archive_script(repos: &str, login: &str) -> String {
    let (u, l) = (sh_quote(&format!("{repos}/users")), sh_quote(login));
    format!(
        "set -e; u={u}; l={l}; [ -d \"$u/$l.git\" ] || exit 0; mkdir -p \"$u/.departed\"; \
         d=\"$u/.departed/$l-$(date -u +%Y-%m-%d)\"; n=; i=1; \
         while [ -e \"$d$n.git\" ]; do i=$((i+1)); n=-$i; done; \
         mv \"$u/$l.git\" \"$d$n.git\"; echo \"users/.departed/${{d##*/}}$n.git\""
    )
}

/// A departed member's personal repository archived, on the server
/// (`remote_stack`) or here.
fn archive_personal(ctx: &Ctx, id: &str, login: &str, remote_stack: bool) -> Result<()> {
    // mcp-git's rule for a personal repository (mcp/git/src/repos.rs
    // valid_login): another login never had one.
    let ok = !login.is_empty() && login.len() <= 64 && !login.starts_with(['.', '-']) && login.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c));
    if !ok {
        return Ok(());
    }
    let cmd = if remote_stack {
        remote::ssh(ctx, &archive_script(&format!("{}/customers/{id}/repos", ctx.cfg.deploy.dir), login))
    } else {
        Cmd::new("sh").args(["-c", &archive_script(&ctx.cdir(id).join("repos").display().to_string(), login)])
    };
    let out = run_out(cmd).with_context(|| format!("archive the personal memory of {login}"))?;
    match out.trim() {
        "" => println!("  {login}: no personal memory to archive"),
        p => println!("  {login}: personal memory archived to repos/{p} (erased by mcp-git after 30 days)"),
    }
    Ok(())
}

/// `wgd byok <id> set` (the key on stdin) or `remove`.
pub fn byok(ctx: &Ctx, id: &str, set: bool, remote_stack: bool) -> Result<String> {
    if ctx.cfg.llm.openrouter.is_none() {
        bail!("wagudesk.toml: no [llm.openrouter]: no BYOK");
    }
    ctx.customer_file(id)?;
    let path = ctx.secret(id, "openrouter/byok");
    let before = ctx.byok_key(id);
    let detail = if set {
        let mut key = String::new();
        std::io::stdin().read_to_string(&mut key)?;
        let key = key.trim();
        let info = crate::llm::check_byok(key)?;
        secrets::put(&path, key)?;
        let label = info.get("label").and_then(Value::as_str).unwrap_or("");
        println!("  {id}: the team's OpenRouter key ({label}) checked and kept");
        format!("key {label}")
    } else {
        let endpoint = ctx.secret(id, "llm/endpoint");
        if ctx.byok_key(id).is_none() && ctx.llm_endpoint(id).is_none() {
            bail!("{id} has no key of its own");
        }
        if ctx.byok_key(id).is_some() {
            secrets::remove(&path)?;
        }
        if ctx.llm_endpoint(id).is_some() {
            secrets::remove(&endpoint)?;
        }
        println!("  {id}: back on wagudesk's key");
        String::new()
    };
    if remote_stack {
        if let Err(e) = remote::push_llm(ctx, id) {
            // Not applied: the key as it was (the stack still runs on it).
            let _ = match &before {
                Some(k) => secrets::put(&path, k),
                None => secrets::remove(&path),
            };
            return Err(e.context("not applied: the team's key is back as it was"));
        }
    } else {
        println!("  local stack: `wgd up {id}` applies it");
    }
    Ok(detail)
}

// ---- Teams, for the superadmins (create, settings) ------------------------

pub fn is_superadmin(ctx: &Ctx, email: &str) -> bool {
    let email = email.trim();
    !email.is_empty() && ctx.cfg.auth.superadmins.iter().any(|s| s.trim().eq_ignore_ascii_case(email))
}

/// The modules a superadmin turns on or off (customer.toml [modules]).
pub const MODULES: [&str; 15] = ["code", "runner", "runner_chat", "mail", "compta", "dns", "browser", "procedures", "telegram", "voice", "routines", "api", "mqtt", "trajectories", "shot"];
/// The highest monthly AI allowance (customer.toml [llm] monthly_usd).
pub const MAX_MONTHLY_USD: f64 = 1000.0;

/// A team's settings changed by a superadmin; None: unchanged.
#[derive(Default)]
pub struct Settings {
    pub name: Option<String>,
    pub modules: Vec<(String, bool)>,
    /// Some(None): back to wagudesk.toml's default.
    pub monthly_usd: Option<Option<f64>>,
    /// [sites] max; Some(None): back to the default (sites::DEFAULT_MAX).
    pub sites_max: Option<Option<u32>>,
    /// customer.toml [agent] memory (files: the line removed, the default).
    pub memory: Option<crate::MemoryMode>,
    /// customer.toml [llm] fallback: the team's fallback model (a short
    /// name of [[llm.openrouter.models]], docs/BACKLOG.md 14); Some(None):
    /// none (the default).
    pub llm_fallback: Option<Option<String>>,
    /// customer.toml [llm] byok: the team may use its own AI providers
    /// (team_llm.rs); off removes the line (the default).
    pub byok: Option<bool>,
}

impl Settings {
    pub fn describe(&self) -> String {
        let mut v = Vec::new();
        if let Some(n) = &self.name {
            v.push(format!("name {n:?}"));
        }
        for (m, on) in &self.modules {
            v.push(format!("{m} {}", if *on { "on" } else { "off" }));
        }
        match self.monthly_usd {
            Some(Some(x)) => v.push(format!("monthly {x} $")),
            Some(None) => v.push("monthly: default".into()),
            None => {}
        }
        match self.sites_max {
            Some(Some(n)) => v.push(format!("sites {n}")),
            Some(None) => v.push("sites: default".into()),
            None => {}
        }
        if let Some(m) = self.memory {
            v.push(format!("memory {}", m.as_str()));
        }
        match &self.llm_fallback {
            Some(Some(f)) => v.push(format!("fallback model {f}")),
            Some(None) => v.push("fallback model: none".into()),
            None => {}
        }
        if let Some(b) = self.byok {
            v.push(format!("own AI providers {}", if b { "allowed" } else { "not allowed" }));
        }
        v.join(", ")
    }
}

pub fn valid_name(n: &str) -> Result<&str> {
    let n = n.trim();
    if n.is_empty() || n.chars().count() > 80 || n.chars().any(|c| c.is_control()) {
        bail!("name: 1 to 80 characters");
    }
    Ok(n)
}

/// customer.toml with the settings (formatting and comments kept), or why not.
pub fn edit_settings(text: &str, s: &Settings) -> Result<String> {
    let mut doc: toml_edit::DocumentMut = text.parse().context("customer.toml")?;
    if let Some(n) = &s.name {
        doc["customer"]["name"] = toml_edit::value(valid_name(n)?);
    }
    for (m, on) in &s.modules {
        if !MODULES.contains(&m.as_str()) {
            bail!("module {m:?}: {}", MODULES.join(", "));
        }
        if doc.get("modules").is_none() {
            doc["modules"] = toml_edit::table();
        }
        doc["modules"][m.as_str()] = toml_edit::value(*on);
    }
    if !s.modules.is_empty() {
        let on = |m: &str| doc.get("modules").and_then(|t| t.get(m)).and_then(|v| v.as_bool()).unwrap_or(m == "code");
        if on("runner_chat") && !(on("runner") && on("code")) {
            bail!("module runner_chat: needs runner (and code) on");
        }
        // A reminder checked in accounting and sent by mail (agent/src/procedure.rs).
        if on("procedures") && !(on("mail") && on("compta")) {
            bail!("module procedures: needs mail and compta on");
        }
    }
    match s.monthly_usd {
        Some(Some(x)) => {
            if !(x > 0.0 && x <= MAX_MONTHLY_USD) || !x.is_finite() {
                bail!("monthly: more than 0, {MAX_MONTHLY_USD} $ at most");
            }
            if doc.get("llm").is_none() {
                doc["llm"] = toml_edit::table();
            }
            doc["llm"]["monthly_usd"] = toml_edit::value(x);
        }
        Some(None) => {
            if let Some(t) = doc.get_mut("llm").and_then(|l| l.as_table_like_mut()) {
                t.remove("monthly_usd");
            }
        }
        None => {}
    }
    match s.sites_max {
        Some(Some(n)) => {
            if !(1..=crate::sites::MAX_MAX).contains(&n) {
                bail!("sites: 1 to {}", crate::sites::MAX_MAX);
            }
            if doc.get("sites").is_none() {
                doc["sites"] = toml_edit::table();
            }
            doc["sites"]["max"] = toml_edit::value(n as i64);
        }
        Some(None) => {
            if let Some(t) = doc.get_mut("sites").and_then(|l| l.as_table_like_mut()) {
                t.remove("max");
            }
        }
        None => {}
    }
    // [agent] memory: "cards", or the line removed (files, the default).
    match s.memory {
        Some(crate::MemoryMode::Cards) => {
            if doc.get("agent").is_none() {
                doc["agent"] = toml_edit::table();
            }
            doc["agent"]["memory"] = toml_edit::value("cards");
        }
        Some(crate::MemoryMode::Files) => {
            if let Some(t) = doc.get_mut("agent").and_then(|l| l.as_table_like_mut()) {
                t.remove("memory");
            }
        }
        None => {}
    }
    // [llm] fallback: the model's short name, or the line removed (none).
    match &s.llm_fallback {
        Some(Some(f)) => {
            if f.is_empty() || f.len() > 64 || !f.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)) {
                bail!("fallback model: a short name of [[llm.openrouter.models]] (e.g. mistral)");
            }
            if doc.get("llm").is_none() {
                doc["llm"] = toml_edit::table();
            }
            doc["llm"]["fallback"] = toml_edit::value(f.as_str());
        }
        Some(None) => {
            if let Some(t) = doc.get_mut("llm").and_then(|l| l.as_table_like_mut()) {
                t.remove("fallback");
            }
        }
        None => {}
    }
    // [llm] byok: true, or the line removed (not allowed, the default; the
    // team's providers stay, unused).
    match s.byok {
        Some(true) => {
            if doc.get("llm").is_none() {
                doc["llm"] = toml_edit::table();
            }
            doc["llm"]["byok"] = toml_edit::value(true);
        }
        Some(false) => {
            if let Some(t) = doc.get_mut("llm").and_then(|l| l.as_table_like_mut()) {
                t.remove("byok");
            }
        }
        None => {}
    }
    let out = doc.to_string();
    if out == text {
        bail!("nothing changes");
    }
    Ok(out)
}

/// The images wgd deploys with on the server (it never builds them): the
/// team's own, else those of the team deployed last. None elsewhere (the
/// operator's machine builds them).
pub(crate) fn server_images(ctx: &Ctx, id: &str) -> Result<Option<String>> {
    if ctx.cfg.server.local {
        return remote::images_in_use(ctx, id).map(Some);
    }
    Ok(None)
}

/// `wgd team <id> set …`: customer.toml by a commit, then the stack
/// deployed again (the name for wgd-auth and the persona, the modules,
/// wgd-llm's allowance).
pub fn settings(ctx: &Ctx, id: &str, s: &Settings, by: &str, remote_stack: bool) -> Result<()> {
    if let Some(Some(f)) = &s.llm_fallback {
        let models = ctx.cfg.llm.openrouter.as_ref().map(|o| o.models.iter().map(|m| m.name.as_str()).collect::<Vec<_>>()).unwrap_or_default();
        if !models.contains(&f.as_str()) {
            bail!("fallback model {f:?}: not one of wagudesk.toml [[llm.openrouter.models]] ({})", models.join(", "));
        }
    }
    commit_customer(ctx, id, by, &format!("settings: {}", s.describe()), |t| edit_settings(t, s))?;
    println!("  customer.toml: {} (committed, pushed)", s.describe());
    if remote_stack {
        let images = server_images(ctx, id)?;
        remote::deploy(ctx, id, false, false, images.as_deref())?;
    } else {
        println!("  local stack: `wgd up {id}` applies it");
    }
    Ok(())
}

/// `wgd team <id> create …`: new-customer (its first admin in
/// customer.toml), then with --remote the first deploy, sign-ins and MCP
/// bearers, in one go.
pub fn create(ctx: &Ctx, id: &str, name: &str, domain: &str, admin: Option<(&str, &str)>, memory: crate::MemoryMode, by: &str, remote_stack: bool) -> Result<()> {
    crate::new_customer_with(ctx, id, name, domain, admin, memory, by)?;
    if !remote_stack {
        return Ok(());
    }
    let images = server_images(ctx, id)?;
    remote::deploy(ctx, id, false, false, images.as_deref())?;
    crate::sync_users(ctx, id, true)?;
    crate::connect_mcp(ctx, id, true)?;
    Ok(())
}

pub fn settings_cmd(ctx: &Ctx, id: &str, s: &Settings, by: &str, remote_stack: bool) -> Result<()> {
    let r = settings(ctx, id, s, by, remote_stack);
    record(ctx, id, by, "team.settings", &s.describe(), r.as_ref().map(|_| ()).map_err(|e| format!("{e:#}")));
    r
}

pub fn create_cmd(ctx: &Ctx, id: &str, name: &str, domain: &str, admin: Option<(&str, &str)>, memory: crate::MemoryMode, by: &str, remote_stack: bool) -> Result<()> {
    let r = create(ctx, id, name, domain, admin, memory, by, remote_stack);
    let cards = if memory == crate::MemoryMode::Cards { ", memory cards" } else { "" };
    let detail = format!("{name}{}{cards}", admin.map(|(e, _)| format!(", admin {e}")).unwrap_or_default());
    record(ctx, id, by, "team.create", &detail, r.as_ref().map(|_| ()).map_err(|e| format!("{e:#}")));
    r
}

// ---- The team's own secrets (write only) ---------------------------------

/// One of the team's secrets the stack uses: a mailbox's password
/// (customer.toml [[mail.accounts]]), the DNS provider's token ([dns]),
/// the Dolibarr API key ([compta]), the Telegram bot's token ([modules]
/// telegram: the agent, docs/BACKLOG.md 07). Kept where `wgd mail-password`,
/// `wgd dns-token` put them (the vault on the server); never shown again.
pub struct Slot {
    pub kind: &'static str,
    /// The mailbox's id ("" for the others).
    pub account: String,
    /// What it is for, shown on the pages (an address, a provider).
    pub label: String,
    /// The mailbox's owner (a login), "" when the team's.
    pub owner: String,
    path: String,
    service: &'static str,
}

impl Slot {
    /// Set or not, without decrypting it (the team page asks on each view;
    /// an empty value is never stored: valid_secret).
    pub fn is_set(&self) -> bool {
        secrets::exists(&self.path)
    }
    pub fn json(&self) -> Value {
        json!({ "kind": self.kind, "account": self.account, "label": self.label, "owner": self.owner, "set": self.is_set() })
    }
    fn describe(&self) -> String {
        if self.account.is_empty() { self.kind.to_string() } else { format!("{} {}", self.kind, self.account) }
    }
}

/// The team's secret slots, from customer.toml: every mailbox, DNS when
/// the module is on or zones are listed, accounting likewise.
pub fn slots(ctx: &Ctx, id: &str) -> Result<Vec<Slot>> {
    let cf = ctx.customer_file(id)?;
    let mut v: Vec<Slot> = cf
        .mail
        .accounts
        .iter()
        .map(|a| Slot {
            kind: "mail",
            account: a.id.clone(),
            label: a.email.clone(),
            owner: a.owner.clone().unwrap_or_default(),
            path: ctx.mail_password_path(id, &a.id),
            service: "mcp-mail",
        })
        .collect();
    if cf.modules.dns || !cf.dns.zones.is_empty() {
        v.push(Slot { kind: "dns", account: String::new(), label: cf.dns.provider.clone(), owner: String::new(), path: ctx.dns_token_path(id, &cf.dns.provider), service: "mcp-dns" });
    }
    if cf.modules.compta || !cf.compta.url.is_empty() {
        v.push(Slot { kind: "compta", account: String::new(), label: cf.compta.url.clone(), owner: String::new(), path: ctx.secret(id, "dolibarr-api-key"), service: "mcp-compta" });
    }
    if cf.modules.telegram {
        v.push(Slot { kind: "telegram", account: String::new(), label: "Bot Telegram".into(), owner: String::new(), path: ctx.secret(id, "telegram-bot-token"), service: "agent" });
    }
    if cf.modules.mqtt {
        let label = if cf.mqtt.url.is_empty() { "Broker MQTT".to_string() } else { cf.mqtt.url.clone() };
        v.push(Slot { kind: "mqtt", account: String::new(), label, owner: String::new(), path: ctx.secret(id, "mqtt-password"), service: "agent" });
    }
    Ok(v)
}

/// The slot `kind` (`account` for a mailbox), or why not.
pub fn slot(ctx: &Ctx, id: &str, kind: &str, account: &str) -> Result<Slot> {
    if !["mail", "dns", "compta", "telegram", "mqtt"].contains(&kind) {
        bail!("secret kind: mail, dns, compta, telegram or mqtt");
    }
    slots(ctx, id)?
        .into_iter()
        .find(|s| s.kind == kind && (kind != "mail" || s.account == account))
        .with_context(|| if kind == "mail" { format!("no such secret: no mailbox {account:?} in customer.toml") } else { format!("no such secret: {kind} is not set up for the team") })
}

/// A value given for a secret: one line, 1 to 4096 characters.
pub fn valid_secret(v: &str) -> Result<&str> {
    let v = v.trim_end_matches(['\n', '\r']);
    if v.trim().is_empty() {
        bail!("empty secret");
    }
    if v.len() > 4096 || v.contains(['\n', '\r', '\0']) {
        bail!("secret: one line, 4096 characters at most");
    }
    Ok(v)
}

/// `wgd secret <id> set <kind> [account]` (the value on stdin) or `remove`:
/// kept (or removed), then the service that uses it gets it (deployed
/// stack: secrets.env rewritten, that service recreated; the secret as it
/// was if that fails).
pub fn secret(ctx: &Ctx, id: &str, kind: &str, account: &str, set: bool, remote_stack: bool) -> Result<String> {
    let s = slot(ctx, id, kind, account)?;
    let before = secrets::get_full(&s.path).ok();
    if set {
        let mut v = String::new();
        std::io::stdin().read_to_string(&mut v)?;
        let v = valid_secret(&v)?;
        secrets::put(&s.path, v)?;
        println!("  {id}: {} kept (never shown again)", s.describe());
    } else {
        if before.is_none() {
            bail!("{} is not set", s.describe());
        }
        secrets::remove(&s.path)?;
        println!("  {id}: {} removed", s.describe());
    }
    if remote_stack {
        if let Err(e) = remote::push_secrets(ctx, id, s.service) {
            let _ = match &before {
                Some(v) => secrets::put(&s.path, v),
                None => secrets::remove(&s.path),
            };
            return Err(e.context("not applied: the secret is back as it was"));
        }
    } else {
        println!("  local stack: `wgd up {id}` applies it");
    }
    Ok(s.describe())
}

pub fn secret_cmd(ctx: &Ctx, id: &str, kind: &str, account: &str, set: bool, by: &str, remote_stack: bool) -> Result<()> {
    let action = if set { "secret.set" } else { "secret.remove" };
    let r = secret(ctx, id, kind, account, set, remote_stack);
    let detail = if account.is_empty() { kind.to_string() } else { format!("{kind} {account}") };
    record(ctx, id, by, action, &detail, r.as_ref().map(|_| ()).map_err(|e| format!("{e:#}")));
    r.map(|_| ())
}

/// One line of the team's history (and of the audit, on stderr).
pub fn record(ctx: &Ctx, id: &str, by: &str, action: &str, detail: &str, ok: Result<(), String>) {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let mut e = json!({ "at": now, "by": by, "action": action, "detail": detail, "ok": ok.is_ok() });
    if let Err(m) = &ok {
        e["error"] = json!(m);
    }
    eprintln!("audit {}", json!({ "team": id, "entry": e }));
    if !ctx.cdir(id).exists() {
        return;
    }
    let f = ctx.cdir(id).join("history.jsonl");
    if let Ok(mut w) = fs::OpenOptions::new().create(true).append(true).open(f) {
        let _ = writeln!(w, "{e}");
    }
}

/// The last `n` entries, newest first.
pub fn history(ctx: &Ctx, id: &str, n: usize) -> Vec<Value> {
    let text = fs::read_to_string(ctx.cdir(id).join("history.jsonl")).unwrap_or_default();
    let mut v: Vec<Value> = text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
    v.reverse();
    v.truncate(n);
    v
}

/// A member action from the CLI: done, then recorded either way.
pub fn member_cmd(ctx: &Ctx, id: &str, change: Change, by: &str, remote_stack: bool) -> Result<()> {
    let (action, detail) = (change.action(), change.describe());
    let r = member(ctx, id, change, by, remote_stack);
    record(ctx, id, by, action, &detail, r.as_ref().map(|_| ()).map_err(|e| format!("{e:#}")));
    r
}

/// `wgd byok <id> set-endpoint`: the team's own OpenAI-compatible
/// endpoint (stdin: key, url:, model:), checked (endpoint_check.rs: the
/// key, the model, tool calls, images), kept with what was found, applied.
pub fn endpoint(ctx: &Ctx, id: &str, remote_stack: bool) -> Result<String> {
    ctx.customer_file(id)?;
    let path = ctx.secret(id, "llm/endpoint");
    // Whole (several lines), to put it back as it was.
    let before = secrets::get_full(&path).ok();
    let mut text = String::new();
    std::io::stdin().read_to_string(&mut text)?;
    let e = crate::llm::Endpoint::parse(&text)?;
    let caps = crate::endpoint_check::check(&e)?;
    let vision = if caps.vision { "yes" } else { "no" };
    secrets::put(&path, &format!("{}\nurl: {}\nmodel: {}\nvision: {vision}", e.key, e.url, e.model))?;
    println!("  {id}: own endpoint {} ({}) checked and kept: tool calls yes, images {vision}", e.url, e.model);
    if !caps.vision {
        println!("  {id}: the model did not read the test image: image_read will say it cannot see images");
    }
    if remote_stack {
        if let Err(err) = remote::push_llm(ctx, id) {
            let _ = match &before {
                Some(k) => secrets::put(&path, k),
                None => secrets::remove(&path),
            };
            return Err(err.context("not applied: back as it was"));
        }
    } else {
        println!("  local stack: `wgd up {id}` applies it");
    }
    Ok(format!("endpoint {} {} (images {vision})", e.url, e.model))
}

pub fn endpoint_cmd(ctx: &Ctx, id: &str, by: &str, remote_stack: bool) -> Result<()> {
    let r = endpoint(ctx, id, remote_stack);
    let detail = r.as_ref().map(|d| d.clone()).unwrap_or_default();
    record(ctx, id, by, "byok.set", &detail, r.as_ref().map(|_| ()).map_err(|e| format!("{e:#}")));
    r.map(|_| ())
}

pub fn byok_cmd(ctx: &Ctx, id: &str, set: bool, by: &str, remote_stack: bool) -> Result<()> {
    let action = if set { "byok.set" } else { "byok.remove" };
    let r = byok(ctx, id, set, remote_stack);
    let detail = r.as_ref().map(|d| d.clone()).unwrap_or_default();
    record(ctx, id, by, action, &detail, r.as_ref().map(|_| ()).map_err(|e| format!("{e:#}")));
    r.map(|_| ())
}

// ---- The operator's machine and the server ------------------------------

fn sh_quote(s: &str) -> String {
    if !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_./=@:,+".contains(c)) {
        return s.to_string();
    }
    format!("'{}'", s.replace('\'', "'\\''"))
}

fn ssh_wgd(ctx: &Ctx, args: &[String]) -> Cmd {
    let line: Vec<String> = std::iter::once("wgd".to_string()).chain(args.iter().map(|a| sh_quote(a))).collect();
    Cmd::new("ssh").args(["-o", "BatchMode=yes", &ctx.cfg.deploy.ssh, &line.join(" ")])
}

/// This machine's command line without `--root <dir>` (the server has its own).
fn own_args() -> Vec<String> {
    let mut out = Vec::new();
    let mut skip = false;
    for a in std::env::args().skip(1) {
        if skip {
            skip = false;
            continue;
        }
        if a == "--root" {
            skip = true;
            continue;
        }
        if a.starts_with("--root=") {
            continue;
        }
        out.push(a);
    }
    out
}

/// [deploy] cp on the operator's machine: run this command on the server
/// (`ssh <ssh> wgd …`, stdin and output passed through).
pub fn forward(ctx: &Ctx) -> Result<()> {
    run(ssh_wgd(ctx, &own_args())).context("on the server (wgd-cp)")
}

/// `wgd deploy <id>` through wgd-cp: the images built here and shipped,
/// stack/ to wgd-cp's root, the workspace pulled there, then the deploy
/// there with these images.
pub fn forward_deploy(ctx: &Ctx, id: &str) -> Result<()> {
    let target = crate::images::server_target(ctx)?;
    let refs = crate::images::refs(ctx, &target.platform, crate::images::CUSTOMER)?;
    println!("images: build here");
    crate::images::build(ctx, &target.platform, &refs)?;
    println!("images: ship those the server lacks");
    crate::images::ship(ctx, &target, &refs, false)?;
    println!("stack/ to wgd-cp ({}:{})", ctx.cfg.deploy.ssh, ctx.cfg.deploy.cp_root);
    run(Cmd::new("rsync")
        .args(["-a", "--delete", "--exclude", "target/", "-e", "ssh -o BatchMode=yes"])
        .arg(format!("{}/stack", ctx.root.display()))
        .arg(format!("{}:{}/", ctx.cfg.deploy.ssh, ctx.cfg.deploy.cp_root)))?;
    let images: Vec<String> = crate::images::env(&refs).into_iter().map(|(k, v)| format!("{k}={v}")).collect();
    run(ssh_wgd(ctx, &["pull".into(), id.into()]))?;
    run(ssh_wgd(ctx, &["deploy".into(), id.into(), "--images".into(), images.join(",")]))
}

/// The secrets wgd uses outside <prefix>/ (wagudesk.toml).
fn config_secrets(ctx: &Ctx) -> Vec<String> {
    let mut v = vec![ctx.cfg.github.token_gopass.clone()];
    if let Some(a) = &ctx.cfg.github.app {
        v.extend([a.key_gopass.clone(), a.client_secret_gopass.clone()]);
    }
    if let Some(p) = &ctx.cfg.llm.api_key_gopass {
        v.push(p.clone());
    }
    if let Some(o) = &ctx.cfg.llm.openrouter {
        v.extend([o.management_key_gopass.clone(), o.stripe_key_gopass.clone(), o.stripe_webhook_gopass.clone()]);
    }
    let pre = format!("{}/", ctx.cfg.gopass.prefix);
    v.retain(|p| !p.is_empty() && !p.starts_with(&pre));
    v.sort();
    v.dedup();
    v
}

/// `wgd secrets migrate`: gopass's <prefix>/ (and the secrets of
/// wagudesk.toml outside it) into the server's vault, over ssh stdin; the
/// teams' state (.data/customers/) to wgd-cp's root.
pub fn migrate(ctx: &Ctx) -> Result<()> {
    if secrets::vault().is_some() {
        bail!("run it on the operator's machine (gopass), not on the server");
    }
    let mut b = secrets::dump(&ctx.cfg.gopass.prefix)?;
    for p in config_secrets(ctx) {
        match secrets::get_full(&p) {
            Ok(v) => {
                b.insert(p, v);
            }
            Err(_) => println!("  (none: {p})"),
        }
    }
    println!("{} secret(s) to the server's vault", b.len());
    run(ssh_wgd(ctx, &["secrets".into(), "import".into()]).stdin(&serde_json::to_string(&b)?))?;
    println!("teams' state to {}:{}/.data/customers/", ctx.cfg.deploy.ssh, ctx.cfg.deploy.cp_root);
    run(Cmd::new("ssh").args(["-o", "BatchMode=yes", &ctx.cfg.deploy.ssh, &format!("mkdir -p {}", sh_quote(&format!("{}/.data/customers", ctx.cfg.deploy.cp_root)))]))?;
    run(Cmd::new("rsync")
        .args(["-a", "--exclude", ".keygen/", "-e", "ssh -o BatchMode=yes"])
        .arg(format!("{}/.data/customers/", ctx.root.display()))
        .arg(format!("{}:{}/.data/customers/", ctx.cfg.deploy.ssh, ctx.cfg.deploy.cp_root)))?;
    Ok(())
}

/// `wgd secrets export`: the server's vault back into this machine's gopass
/// `git pull` of every team's workspace here (wgd-cp commits there).
pub fn pull_all(ctx: &Ctx) -> Result<()> {
    let gh = ctx.gh()?;
    for e in std::fs::read_dir(ctx.customers())?.flatten() {
        let ws = e.path().join("ws");
        if ws.join(".git").exists() {
            run(Cmd::new("git").arg("-C").arg(&ws).args(["pull", "-q", "--ff-only"]).gh_auth(&gh)).with_context(|| format!("git pull {}", ws.display()))?;
        }
    }
    Ok(())
}

/// (only what differs).
pub fn export(ctx: &Ctx) -> Result<()> {
    if secrets::vault().is_some() {
        bail!("run it on the operator's machine (gopass), not on the server");
    }
    let out = run_out(ssh_wgd(ctx, &["secrets".into(), "dump".into()]))?;
    let b: secrets::Bundle = serde_json::from_str(&out).context("the server's dump")?;
    let (w, same) = secrets::load(&b, true)?;
    println!("gopass: {w} secret(s) written, {same} unchanged");
    Ok(())
}

/// `wgd secrets import` (on the server): a bundle on stdin into the vault.
pub fn import() -> Result<()> {
    if secrets::vault().is_none() {
        bail!("no vault here ([server] vault)");
    }
    let mut s = String::new();
    std::io::stdin().read_to_string(&mut s)?;
    let b: secrets::Bundle = serde_json::from_str(&s).context("the bundle (JSON)")?;
    let (w, same) = secrets::load(&b, true)?;
    println!("vault: {w} secret(s) written, {same} unchanged");
    Ok(())
}

/// `wgd secrets dump` (on the server): every secret of the vault, as JSON.
pub fn dump() -> Result<()> {
    if secrets::vault().is_none() {
        bail!("no vault here ([server] vault)");
    }
    let b = secrets::dump("")?;
    let mut o = std::io::stdout().lock();
    o.write_all(serde_json::to_string(&b)?.as_bytes())?;
    o.write_all(b"\n")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const CT: &str = r#"# The team
[customer]
id = "acme"
name = "Acme"
sso_domain = "acme.test"

[[users]]
email = "ana@acme.test"
name = "Ana"
role = "admin"

[[users]]
email = "bob@acme.test"
name = "Bob" # Bob from sales

[modules]
site = true
"#;

    #[test]
    fn add_keeps_the_file() {
        let out = edit_members(CT, &Change::Add { email: "Cy@Acme.test", name: "Cy", role: "member", login: None, github: None }).unwrap();
        assert!(out.starts_with("# The team\n"));
        assert!(out.contains("name = \"Bob\" # Bob from sales"));
        assert!(out.contains("email = \"cy@acme.test\""));
        let cf: crate::CustomerFile = toml::from_str(&out).unwrap();
        assert_eq!(cf.users.len(), 3);
        assert!(toml::from_str::<toml::Value>(&out).unwrap()["modules"]["site"].as_bool().unwrap());
    }

    #[test]
    fn add_refuses() {
        let e = |c| edit_members(CT, &c).unwrap_err().to_string();
        // Any address: the domain list does not restrict the members added by hand.
        assert!(edit_members(CT, &Change::Add { email: "x@other.test", name: "X", role: "member", login: None, github: None }).unwrap().contains("x@other.test"));
        assert!(e(Change::Add { email: "bob@acme.test", name: "B", role: "member", login: None, github: None }).contains("already a member"));
        assert!(e(Change::Add { email: "zed@acme.test", name: "Z", role: "owner", login: None, github: None }).contains("role"));
        assert!(e(Change::Add { email: "zed@acme.test", name: "", role: "member", login: None, github: None }).contains("name"));
        assert!(e(Change::Add { email: "bob2@acme.test", name: "B", role: "member", login: Some("bob"), github: None }).contains("taken"));
        assert!(e(Change::Add { email: "a b@acme.test", name: "B", role: "member", login: None, github: None }).contains("invalid"));
    }


    #[test]
    fn github_account() {
        let out = edit_members(CT, &Change::Github { email: "bob@acme.test", github: "Bob-Dev" }).unwrap();
        let cf: crate::CustomerFile = toml::from_str(&out).unwrap();
        assert_eq!(cf.users.iter().find(|u| u.email == "bob@acme.test").unwrap().github.as_deref(), Some("Bob-Dev"));
        assert!(out.contains("name = \"Bob\" # Bob from sales"));
        let e = |t: &str, c| edit_members(t, &c).unwrap_err().to_string();
        assert!(e(&out, Change::Github { email: "bob@acme.test", github: "bob-dev" }).contains("already"));
        assert!(e(CT, Change::Github { email: "bob@acme.test", github: "-bad" }).contains("hyphens"));
        assert!(e(CT, Change::Github { email: "bob@acme.test", github: "" }).contains("no GitHub"));
        assert!(e(CT, Change::Github { email: "nobody@acme.test", github: "x" }).contains("not a member"));
        let gone = edit_members(&out, &Change::Github { email: "bob@acme.test", github: "" }).unwrap();
        assert!(!gone.contains("github"));
        let added = edit_members(CT, &Change::Add { email: "cy@acme.test", name: "Cy", role: "member", login: None, github: Some("cy-gh") }).unwrap();
        assert!(added.contains("github = \"cy-gh\""));
        assert!(e(CT, Change::Add { email: "cy@acme.test", name: "Cy", role: "member", login: None, github: Some("a b") }).contains("hyphens"));
    }
    #[test]
    fn last_admin_stays() {
        let e = |c| edit_members(CT, &c).unwrap_err().to_string();
        assert!(e(Change::Remove { email: "ana@acme.test" }).contains("last admin"));
        assert!(e(Change::Role { email: "ana@acme.test", role: "member" }).contains("last admin"));
        let two = edit_members(CT, &Change::Role { email: "BOB@acme.test", role: "admin" }).unwrap();
        let out = edit_members(&two, &Change::Remove { email: "ana@acme.test" }).unwrap();
        let cf: crate::CustomerFile = toml::from_str(&out).unwrap();
        assert_eq!(cf.users.len(), 1);
        assert_eq!(cf.users[0].role, "admin");
    }

    #[test]
    fn settings() {
        let s = Settings { name: Some("Acme SA".into()), modules: vec![("mail".into(), true), ("dns".into(), true)], monthly_usd: Some(Some(15.0)), sites_max: Some(Some(5)), memory: None, llm_fallback: None, byok: None };
        let out = edit_settings(CT, &s).unwrap();
        assert!(out.contains("name = \"Bob\" # Bob from sales") && out.starts_with("# The team\n"));
        let cf: crate::CustomerFile = toml::from_str(&out).unwrap();
        assert_eq!(cf.customer.name, "Acme SA");
        assert!(cf.modules.mail && cf.modules.dns && !cf.modules.compta);
        assert_eq!(cf.llm.monthly_usd, Some(15.0));
        assert_eq!(cf.sites.max, Some(5));
        let back = edit_settings(&out, &Settings { monthly_usd: Some(None), sites_max: Some(None), ..Default::default() }).unwrap();
        assert!(!back.contains("monthly_usd") && !back.contains("max ="));
        // [agent] memory: cards written, files = the line removed (the default).
        let cards = edit_settings(CT, &Settings { memory: Some(crate::MemoryMode::Cards), ..Default::default() }).unwrap();
        assert!(cards.contains("[agent]\nmemory = \"cards\""), "{cards}");
        let cf: crate::CustomerFile = toml::from_str(&cards).unwrap();
        assert_eq!(cf.agent.memory, crate::MemoryMode::Cards);
        let files = edit_settings(&cards, &Settings { memory: Some(crate::MemoryMode::Files), ..Default::default() }).unwrap();
        assert!(!files.contains("memory ="));
        assert_eq!(toml::from_str::<crate::CustomerFile>(&files).unwrap().agent.memory, crate::MemoryMode::Files);
        assert!(edit_settings(CT, &Settings { memory: Some(crate::MemoryMode::Files), ..Default::default() }).unwrap_err().to_string().contains("nothing changes"));
        // [llm] byok: true written, off = the line removed (not allowed, the default).
        let on = edit_settings(CT, &Settings { byok: Some(true), ..Default::default() }).unwrap();
        assert!(on.contains("byok = true") && toml::from_str::<crate::CustomerFile>(&on).unwrap().llm.byok, "{on}");
        let off = edit_settings(&on, &Settings { byok: Some(false), ..Default::default() }).unwrap();
        assert!(!off.contains("byok") && !toml::from_str::<crate::CustomerFile>(&off).unwrap().llm.byok);
        // A value that is neither, or an unknown key: customer.toml refused.
        assert!(toml::from_str::<crate::CustomerFile>(&format!("{CT}\n[agent]\nmemory = \"fiches\"\n")).is_err());
        assert!(toml::from_str::<crate::CustomerFile>(&format!("{CT}\n[agent]\nmemroy = \"cards\"\n")).is_err());
        assert!(crate::MemoryMode::parse("cards").is_ok() && crate::MemoryMode::parse("on").is_err());
        let e = |s: Settings| edit_settings(CT, &s).unwrap_err().to_string();
        assert!(e(Settings { modules: vec![("site".into(), true)], ..Default::default() }).contains("module"));
        // The server machine in conversations: only with the server machine.
        assert!(e(Settings { modules: vec![("runner_chat".into(), true)], ..Default::default() }).contains("runner_chat"));
        let both = edit_settings(CT, &Settings { modules: vec![("runner".into(), true), ("runner_chat".into(), true)], ..Default::default() }).unwrap();
        let cf = toml::from_str::<crate::CustomerFile>(&both).unwrap();
        assert!(cf.modules.runner && cf.modules.runner_chat);
        assert!(edit_settings(&both, &Settings { modules: vec![("runner".into(), false)], ..Default::default() }).unwrap_err().to_string().contains("runner_chat"));
        // Procedures (docs/BACKLOG.md 06): off by default, only with mail and compta.
        assert!(!toml::from_str::<crate::CustomerFile>(CT).unwrap().modules.procedures);
        assert!(e(Settings { modules: vec![("procedures".into(), true)], ..Default::default() }).contains("procedures"));
        let p = edit_settings(CT, &Settings { modules: vec![("mail".into(), true), ("compta".into(), true), ("procedures".into(), true)], ..Default::default() }).unwrap();
        assert!(toml::from_str::<crate::CustomerFile>(&p).unwrap().modules.procedures);
        assert!(edit_settings(&p, &Settings { modules: vec![("mail".into(), false)], ..Default::default() }).unwrap_err().to_string().contains("procedures"));
        // Dictation (backlog 20): off unless set.
        assert!(!toml::from_str::<crate::CustomerFile>(CT).unwrap().modules.voice);
        let voice = edit_settings(CT, &Settings { modules: vec![("voice".into(), true)], ..Default::default() }).unwrap();
        assert!(toml::from_str::<crate::CustomerFile>(&voice).unwrap().modules.voice);
        // Routines (docs/BACKLOG.md 18): off by default, turned on alone.
        assert!(!toml::from_str::<crate::CustomerFile>(CT).unwrap().modules.routines);
        let r = edit_settings(CT, &Settings { modules: vec![("routines".into(), true)], ..Default::default() }).unwrap();
        assert!(toml::from_str::<crate::CustomerFile>(&r).unwrap().modules.routines);
        // Trajectories (docs/BACKLOG.md 24): off by default, on by itself.
        assert!(!toml::from_str::<crate::CustomerFile>(CT).unwrap().modules.trajectories);
        let tr = edit_settings(CT, &Settings { modules: vec![("trajectories".into(), true)], ..Default::default() }).unwrap();
        assert!(toml::from_str::<crate::CustomerFile>(&tr).unwrap().modules.trajectories);
        assert!(e(Settings { monthly_usd: Some(Some(0.0)), ..Default::default() }).contains("monthly"));
        assert!(e(Settings { monthly_usd: Some(Some(f64::NAN)), ..Default::default() }).contains("monthly"));
        assert!(e(Settings { sites_max: Some(Some(0)), ..Default::default() }).contains("sites"));
        assert!(e(Settings { sites_max: Some(Some(21)), ..Default::default() }).contains("sites"));
        assert!(e(Settings { name: Some(" ".into()), ..Default::default() }).contains("name"));
        assert!(e(Settings { name: Some("Acme".into()), ..Default::default() }).contains("nothing changes"));
        // The fallback model (docs/BACKLOG.md 14): set, then removed.
        let fb = edit_settings(CT, &Settings { llm_fallback: Some(Some("mistral".into())), ..Default::default() }).unwrap();
        assert_eq!(toml::from_str::<crate::CustomerFile>(&fb).unwrap().llm.fallback.as_deref(), Some("mistral"));
        let none = edit_settings(&fb, &Settings { llm_fallback: Some(None), ..Default::default() }).unwrap();
        assert!(!none.contains("fallback") && toml::from_str::<crate::CustomerFile>(&none).unwrap().llm.fallback.is_none());
        assert!(e(Settings { llm_fallback: Some(Some("gpt 9".into())), ..Default::default() }).contains("fallback"));
    }

    #[test]
    fn secret_values() {
        assert_eq!(valid_secret("pw with space \n").unwrap(), "pw with space ");
        assert!(valid_secret(" \n").is_err());
        assert!(valid_secret("a\nb").is_err());
        assert!(valid_secret(&"x".repeat(4097)).is_err());
    }

    #[test]
    fn archive_personal_repo() {
        let t = std::env::temp_dir().join(format!("wgd-archive-{}", std::process::id()));
        let _ = fs::remove_dir_all(&t);
        fs::create_dir_all(t.join("repos/users/max.git/refs")).unwrap();
        fs::write(t.join("repos/users/max.git/HEAD"), "ref: refs/heads/main\n").unwrap();
        fs::create_dir_all(t.join("repos/users/ana.git")).unwrap();
        let repos = t.join("repos").display().to_string();
        let go = |l: &str| run_out(Cmd::new("sh").args(["-c", &archive_script(&repos, l)])).unwrap().trim().to_string();
        let first = go("max");
        let date = first.strip_prefix("users/.departed/max-").and_then(|r| r.strip_suffix(".git")).unwrap();
        assert!(date.len() == 10 && date.as_bytes()[4] == b'-' && date.as_bytes()[7] == b'-', "{first}");
        assert!(t.join("repos").join(&first).join("HEAD").exists() && !t.join("repos/users/max.git").exists());
        assert!(t.join("repos/users/ana.git").exists());
        // Back, then gone again the same day: a second archive beside the first.
        fs::create_dir_all(t.join("repos/users/max.git")).unwrap();
        assert_eq!(go("max"), format!("users/.departed/max-{date}-2.git"));
        assert!(t.join("repos").join(&first).exists());
        // No repository (never used the memory): nothing.
        assert_eq!(go("zoe"), "");
        let _ = fs::remove_dir_all(&t);
    }

    #[test]
    fn quoting() {
        assert_eq!(sh_quote("deploy"), "deploy");
        assert_eq!(sh_quote("it's"), "'it'\\''s'");
        assert_eq!(sh_quote("a b"), "'a b'");
        assert_eq!(sh_quote(""), "''");
    }
}
