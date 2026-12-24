//! A team's operations, state, backups and deletion, for the superadmin
//! page (docs/developers/superadmin-parity.md: « Opérations »,
//! « Sauvegardes », « Zone dangereuse »). The same functions serve the CLI
//! (`wgd team <id> op|backup|restore|delete`) and wgd-cp's API
//! (cp/src/serve_ops.rs runs these commands as tasks).
//!
//! - `op`: what `wgd deploy|sync-users|connect-mcp|persona|site|pull` do,
//!   on the deployed stack (on the server, deploy takes the images the team
//!   runs: the server never builds).
//! - `state`: the team's containers, its agent's /health, the last deploy,
//!   its images, its AI key (read only: `wgd llm <id>` without making or
//!   changing anything).
//! - `backup`, `restore`: cp/src/backup.rs (`backup run <id>`, `backup
//!   restore <id> <backup> --apply`); restore asks for the team's id typed
//!   again; restore.sh stops the team's containers meanwhile.
//! - `delete` (docs/CONTROL-PLANE.md §12.1): the id typed again; a backup
//!   first (it failing stops everything); the stack stopped (volumes kept);
//!   out of the edge, wgd-auth and wgd-llm; its managed OpenRouter key
//!   disabled, its deploy keys removed from GitHub; its repository archived
//!   (never deleted); its state moved to `customers/.deleted/<id>-<date>/`
//!   (here and on the server), kept 30 days; the history follows it there.

use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::util::{run, run_out, secret_get, Cmd};
use crate::{remote, secrets, Ctx};

/// The page's operations (`wgd team <id> op <name>`).
pub const OPS: [&str; 6] = ["deploy", "sync-users", "connect-mcp", "persona", "sites", "pull"];

/// Days a deleted team's data is kept (the purge itself: docs/BACKGROUND.md).
pub const KEEP_DAYS: u64 = 30;

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// `wgd team <id> op <name> --remote`: one operation on the deployed stack.
pub fn op(ctx: &Ctx, id: &str, name: &str, remote_stack: bool) -> Result<()> {
    ctx.customer_file(id)?;
    if !OPS.contains(&name) {
        bail!("operation {name:?}: one of {}", OPS.join(", "));
    }
    if !remote_stack {
        bail!("{name}: on the deployed stack only (--remote); the local stack: wgd up {id}");
    }
    match name {
        "deploy" => {
            let images = if ctx.cfg.server.local { Some(remote::images_in_use(ctx, id)?) } else { None };
            remote::deploy(ctx, id, false, false, images.as_deref())
        }
        "sync-users" => crate::sync_users(ctx, id, true),
        "connect-mcp" => crate::connect_mcp(ctx, id, true),
        "persona" => crate::persona(ctx, id, true),
        "sites" => remote::push_site(ctx, id),
        _ => run(Cmd::new("git").arg("-C").arg(ctx.ws(id)).args(["pull", "--ff-only"]).gh_auth(&ctx.gh()?)),
    }
}

pub fn op_cmd(ctx: &Ctx, id: &str, name: &str, by: &str, remote_stack: bool) -> Result<()> {
    let r = op(ctx, id, name, remote_stack);
    crate::team::record(ctx, id, by, &format!("op.{name}"), "", r.as_ref().map(|_| ()).map_err(|e| format!("{e:#}")));
    r
}

/// `wgd team <id> backup`: a backup of this team now.
pub fn backup_cmd(ctx: &Ctx, id: &str, by: &str, remote_stack: bool) -> Result<()> {
    ctx.customer_file(id)?;
    let r = crate::backup::run_now(ctx, Some(id), remote_stack);
    crate::team::record(ctx, id, by, "backup.run", "", r.as_ref().map(|_| ()).map_err(|e| format!("{e:#}")));
    r
}

/// The team's id typed again, for what cannot be undone.
pub fn confirmed(id: &str, confirm: &str) -> Result<()> {
    if confirm.trim() != id {
        bail!("confirmation: type the team's id ({id}) to go on");
    }
    Ok(())
}

/// `wgd team <id> restore <backup> --confirm <id>`: put a backup back in
/// place (on the server with --remote), the team's containers stopped
/// meanwhile (stack/backup/restore.sh).
pub fn restore_cmd(ctx: &Ctx, id: &str, which: &str, confirm: &str, by: &str, remote_stack: bool) -> Result<()> {
    let r = (|| {
        confirmed(id, confirm)?;
        ctx.customer_file(id)?;
        crate::backup::restore(ctx, crate::backup::RestoreArgs { id, which, to: None, apply: true, remote: remote_stack, identity: None })
    })();
    crate::team::record(ctx, id, by, "backup.restore", which, r.as_ref().map(|_| ()).map_err(|e| format!("{e:#}")));
    r
}

// ---- state --------------------------------------------------------------

/// The team's state for the page: containers, agent, last deploy, images,
/// AI key. Read only; on the server (wgd-cp runs there) or the local stack.
pub fn state(ctx: &Ctx, id: &str) -> Value {
    let deployed = ctx.cdir(id).join("deployed");
    let at = fs::metadata(&deployed).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs());
    let format = "{{.Label \"com.docker.compose.service\"}}\t{{.State}}\t{{.Status}}\t{{.Image}}";
    let ps = format!("docker ps -a --filter label=com.docker.compose.project=wagudesk-{id} --format '{format}'");
    let containers: Vec<Value> = run_out(remote::ssh(ctx, &ps).quiet_stderr())
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let mut f = l.split('\t');
            let (service, state, status, image) = (f.next()?, f.next()?, f.next().unwrap_or(""), f.next().unwrap_or(""));
            (!service.is_empty()).then(|| json!({ "service": service, "state": state, "status": status, "image": image }))
        })
        .collect();
    let health = run_out(
        remote::ssh(ctx, &format!("docker exec wagudesk-{id}-agent-1 wget -qO- -T 3 http://127.0.0.1:3000/health")).quiet_stderr(),
    )
    .map(|_| "ready")
    .unwrap_or("down");
    // The images it runs: customer.env on the server (WGD_IMAGE_*).
    let env = format!("{}/customers/{id}/customer.env", ctx.cfg.deploy.dir);
    let images: serde_json::Map<String, Value> = run_out(remote::ssh(ctx, &format!("grep '^WGD_IMAGE_' '{env}'")).quiet_stderr())
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.trim_start_matches("WGD_IMAGE_").to_lowercase(), json!(v.trim())))
        .collect();
    json!({
        "team": id,
        "deployed": deployed.exists(), "deployed_at": at,
        "containers": containers, "health": if containers.is_empty() { "down" } else { health },
        "images": images, "ai": ai(ctx, id),
    })
}

/// OpenRouter's API (WGD_OPENROUTER_API: a stand-in, as cp/src/llm.rs).
fn openrouter(key: &str, method: &str, path: &str, body: Option<Value>) -> Result<Value> {
    let base = std::env::var("WGD_OPENROUTER_API").ok().filter(|u| !u.is_empty()).unwrap_or_else(|| "https://openrouter.ai/api/v1".into());
    let r = ureq::request(method, &format!("{base}{path}"))
        .timeout(std::time::Duration::from_secs(15))
        .set("Authorization", &format!("Bearer {key}"))
        .set("User-Agent", "wagudesk-wgd");
    let res = match body {
        Some(b) => r.send_json(b),
        None => r.call(),
    };
    match res {
        Ok(resp) => Ok(resp.into_json().unwrap_or(Value::Null)),
        Err(ureq::Error::Status(code, _)) => bail!("OpenRouter {method} {path}: {code}"),
        Err(e) => Err(e.into()),
    }
}

/// The team's AI key as `wgd llm <id>` reports it, read only (no key made,
/// no limit changed); never the key itself.
pub fn ai(ctx: &Ctx, id: &str) -> Value {
    let Some(or) = ctx.cfg.llm.openrouter.as_ref() else { return json!({ "kind": "shared", "model": ctx.cfg.llm.model }) };
    if let Some(e) = ctx.llm_endpoint(id) {
        return json!({ "kind": "endpoint", "host": e.host(), "model": e.model });
    }
    let pick = |d: &Value| {
        let f = |k: &str| d.get(k).and_then(Value::as_f64);
        json!({ "name": d.get("name").or(d.get("label")), "limit": f("limit"), "limit_reset": d.get("limit_reset"),
                "remaining": f("limit_remaining"), "used_month": f("usage_monthly"), "used_total": f("usage"),
                "disabled": d.get("disabled").and_then(Value::as_bool).unwrap_or(false) })
    };
    if let Some(k) = ctx.byok_key(id) {
        return match crate::llm::check_byok(&k) {
            Ok(d) => json!({ "kind": "byok", "key": pick(&d) }),
            Err(e) => json!({ "kind": "byok", "error": format!("{e:#}") }),
        };
    }
    let Ok(hash) = secret_get(&ctx.secret(id, "openrouter/hash")) else { return json!({ "kind": "managed", "key": null }) };
    let got = secret_get(&or.management_key_gopass).and_then(|mk| openrouter(&mk, "GET", &format!("/keys/{hash}"), None));
    match got {
        Ok(v) => json!({ "kind": "managed", "key": pick(v.get("data").unwrap_or(&Value::Null)), "central": ctx.llm_central() }),
        Err(e) => json!({ "kind": "managed", "error": format!("{e:#}") }),
    }
}

// ---- delete -------------------------------------------------------------

/// The UTC date (YYYY-MM-DD).
fn today() -> String {
    run_out(Cmd::new("date").args(["-u", "+%Y-%m-%d"])).map(|s| s.trim().to_string()).unwrap_or_else(|_| now().to_string())
}

/// `dir/<id>` moved to `dir/.deleted/<id>-<date>[-n]` (the script prints
/// where; none: nothing).
fn move_script(dir: &str, id: &str, date: &str) -> String {
    format!(
        "set -e; c='{dir}'; [ -d \"$c/{id}\" ] || exit 0; mkdir -p \"$c/.deleted\"; t=\"$c/.deleted/{id}-{date}\"; n=; i=1; \
         while [ -e \"$t$n\" ]; do i=$((i+1)); n=-$i; done; mv \"$c/{id}\" \"$t$n\"; echo \"$t$n\""
    )
}

fn same_dir(a: &Path, b: &str) -> bool {
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(x), Ok(y)) => x == y,
        _ => false,
    }
}

/// `wgd team <id> delete --confirm <id> [--remote]`: §12.1, in this order.
/// Returns where its state was moved.
pub fn delete(ctx: &Ctx, id: &str, confirm: &str, by: &str, remote_stack: bool) -> Result<PathBuf> {
    crate::valid_id(id)?;
    confirmed(id, confirm)?;
    let cf = ctx.customer_file(id)?;
    let date = today();
    let cdir = ctx.cdir(id);
    let deployed = cdir.join("deployed").exists();

    println!("1/6 backup of {id} first");
    crate::backup::run_now(ctx, Some(id), remote_stack).context("the backup before deleting failed: nothing deleted")?;

    println!("2/6 stack stopped (its volumes kept)");
    if remote_stack && deployed {
        run(remote::ssh(ctx, &remote::compose_remote(ctx, id, "down"))).context("stop the stack")?;
    } else if !remote_stack && ctx.env_file(id).exists() {
        run(ctx.compose(id, false)?.args(["down"])).context("stop the local stack")?;
    } else {
        println!("  not deployed: nothing to stop");
    }

    println!("3/6 out of the edge, the sign-in and wgd-llm");
    if deployed {
        fs::rename(cdir.join("deployed"), cdir.join("undeployed"))?;
    }
    if remote_stack {
        remote::push_edge(ctx)?;
        if ctx.sso(true) {
            crate::auth::push_users(ctx, true)?;
        }
        if ctx.llm_central() {
            crate::llm::central_push(ctx, None)?;
        }
    }

    println!("4/6 keys revoked");
    if let Some(or) = ctx.cfg.llm.openrouter.as_ref().filter(|_| !ctx.own_llm(id)) {
        if let Ok(hash) = secret_get(&ctx.secret(id, "openrouter/hash")) {
            let mk = secret_get(&or.management_key_gopass)?;
            openrouter(&mk, "PATCH", &format!("/keys/{hash}"), Some(json!({ "disabled": true }))).context("disable its OpenRouter key")?;
            println!("  OpenRouter key disabled (no more spending; deleted with the data)");
        }
    }
    let _ = secrets::remove(&ctx.secret(id, "llm-service-key"));
    let gh = ctx.gh()?;
    let title = format!("wagudesk mcp-git ({id})");
    let mut repos = vec![(ctx.repo_name(id), ctx.secret(id, "deploy-key"))];
    for r in cf.git.repos.iter().filter(|r| r.owner.is_none()) {
        repos.push((r.github.clone().unwrap_or_else(|| r.name.clone()), ctx.secret(id, &format!("git/{}/deploy-key", r.name))));
    }
    for (repo, secret) in &repos {
        let path = format!("/repos/{}/{repo}/keys", gh.org);
        match gh.expect("GET", &path, None, &[200]) {
            Ok(keys) => {
                for k in keys.as_array().into_iter().flatten().filter(|k| k["title"].as_str() == Some(title.as_str())) {
                    let n = k["id"].as_u64().unwrap_or(0);
                    gh.expect("DELETE", &format!("{path}/{n}"), None, &[204, 404]).with_context(|| format!("remove the deploy key of {repo}"))?;
                    println!("  deploy key of {}/{repo} removed", gh.org);
                }
            }
            Err(e) => println!("  {repo}: deploy keys not read ({e:#})"),
        }
        let _ = secrets::remove(secret);
    }

    println!("5/6 repository archived (never deleted)");
    let repo = ctx.repo_name(id);
    if gh.repo_exists(&repo)? {
        let v = gh.expect("GET", &format!("/repos/{}/{repo}", gh.org), None, &[200])?;
        if v["archived"].as_bool() == Some(true) {
            println!("  {}/{repo}: archived already", gh.org);
        } else {
            gh.expect("PATCH", &format!("/repos/{}/{repo}", gh.org), Some(json!({ "archived": true })), &[200]).context("archive the repository")?;
            println!("  {}/{repo} archived", gh.org);
        }
    } else {
        println!("  no {}/{repo} on GitHub", gh.org);
    }

    println!("6/6 data kept {KEEP_DAYS} days under customers/.deleted/");
    if remote_stack && !same_dir(&cdir, &format!("{}/customers/{id}", ctx.cfg.deploy.dir)) {
        let out = run_out(remote::ssh(ctx, &move_script(&format!("{}/customers", ctx.cfg.deploy.dir), id, &date))).context("move the server's files")?;
        if !out.trim().is_empty() {
            println!("  server: {}", out.trim());
        }
    }
    let to = run_out(Cmd::new("sh").args(["-c", &move_script(&ctx.customers().display().to_string(), id, &date)])).context("move the team's state")?;
    let to = PathBuf::from(to.trim());
    let at = now();
    let mark = json!({ "team": id, "name": cf.customer.name, "by": by, "at": at, "purge_after": at + KEEP_DAYS * 86400,
                       "repo": format!("{}/{repo}", gh.org), "volumes": format!("wagudesk-{id}_*") });
    fs::write(to.join("deleted.json"), serde_json::to_string_pretty(&mark)?)?;
    if !remote_stack {
        crate::auth::push_users(ctx, false)?;
    }
    println!("deleted {id}: state in {}; erase after {KEEP_DAYS} days (docker volumes wagudesk-{id}_* too)", to.display());
    Ok(to)
}

pub fn delete_cmd(ctx: &Ctx, id: &str, confirm: &str, by: &str, remote_stack: bool) -> Result<()> {
    let r = delete(ctx, id, confirm, by, remote_stack);
    match &r {
        // The team's folder moved: its history with it.
        Ok(to) => {
            crate::team::record(ctx, id, by, "team.delete", &format!("kept in {}", to.display()), Ok(()));
            let e = json!({ "at": now(), "by": by, "action": "team.delete", "detail": format!("kept {KEEP_DAYS} days"), "ok": true });
            if let Ok(mut w) = fs::OpenOptions::new().create(true).append(true).open(to.join("history.jsonl")) {
                let _ = writeln!(w, "{e}");
            }
        }
        Err(e) => crate::team::record(ctx, id, by, "team.delete", "", Err(format!("{e:#}"))),
    }
    r.map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn confirmation() {
        assert!(confirmed("acme", "acme").is_ok());
        assert!(confirmed("acme", " acme ").is_ok());
        assert!(confirmed("acme", "Acme").is_err());
        assert!(confirmed("acme", "").is_err());
    }

    #[test]
    fn moves_dated() {
        let t = std::env::temp_dir().join(format!("wgd-ops-{}", crate::util::random_hex(4)));
        fs::create_dir_all(t.join("acme/ws")).unwrap();
        let s = t.display().to_string();
        let out = |_: ()| run_out(Cmd::new("sh").args(["-c", &move_script(&s, "acme", "2026-12-24")])).unwrap();
        assert!(out(()).trim().ends_with("/.deleted/acme-2026-12-24"));
        fs::create_dir_all(t.join("acme")).unwrap();
        assert!(out(()).trim().ends_with("/.deleted/acme-2026-12-24-2"));
        assert_eq!(out(()).trim(), "", "nothing left to move");
        assert!(t.join(".deleted/acme-2026-12-24/ws").is_dir());
        let _ = fs::remove_dir_all(t);
    }
}
