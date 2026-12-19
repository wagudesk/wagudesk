//! wgd-shot (stack/shot, issue #3): the server's page renderer, one for all
//! the teams, beside wgd-auth (stack/auth/compose.yml, profile `shot`). Only
//! for the teams with customer.toml [modules] shot = true (off by default):
//! their mcp-site gets SHOT_URL (wgd-shot on the team's network, <net>.252)
//! and SHOT_KEY (gopass <id>/shot-key, made once; in secrets.env), and
//! wgd-shot's config lists the team's key (SHA-256) with its sites' names
//! (<id>.<domain>, <site>-<id>.<domain>): the only pages it renders for it.
//!
//! On the server: `wgd auth up --remote` starts it when a deployed team has
//! the module (docs/deploy.md); a team's deploy rewrites its config and
//! joins it to the team's network when it runs. Locally: off.

use crate::remote;
use crate::util::{secret_get, secret_put};
use crate::Ctx;
use anyhow::{Context, Result};
use serde_json::json;

/// wgd-shot on each customer's network: <net>.252 (wgd-auth .250, wgd-llm .251).
const HOST: &str = "252";
pub const CONTAINER: &str = "wagudesk-auth-shot-1";

impl Ctx {
    /// customer.toml [modules] shot.
    pub fn shot_on(&self, id: &str) -> bool {
        self.customer_file(id).is_ok_and(|cf| cf.modules.shot)
    }
    /// The team's key for wgd-shot, when the module is on (else empty).
    pub fn shot_key(&self, id: &str) -> Result<String> {
        if !self.shot_on(id) {
            return Ok(String::new());
        }
        let path = self.secret(id, "shot-key");
        match secret_get(&path) {
            Ok(k) if k.trim().len() >= 32 => Ok(k.trim().to_string()),
            _ => {
                let k = crate::util::random_hex(32);
                secret_put(&path, &k)?;
                Ok(k)
            }
        }
    }
    /// mcp-site's SHOT_URL: wgd-shot on the team's network (on the server,
    /// module on), else empty (the tool is not offered).
    pub fn shot_env(&self, id: &str, remote: bool) -> Result<Vec<(&'static str, String)>> {
        let url = if remote && self.shot_on(id) { format!("http://{}.{HOST}:8000", net(self, id)?) } else { String::new() };
        Ok(vec![("SHOT_URL", url)])
    }
    /// Any deployed team with the module: wgd-shot runs on the server.
    pub fn shot_central(&self) -> bool {
        deployed(self).iter().any(|id| self.shot_on(id))
    }
}

fn net(ctx: &Ctx, id: &str) -> Result<String> {
    let gw = crate::read_env_var(&ctx.env_file(id), "GATEWAY_IP")?;
    Ok(gw.rsplit_once('.').map(|(n, _)| n.to_string()).context("GATEWAY_IP")?)
}

fn deployed(ctx: &Ctx) -> Vec<String> {
    let mut ids: Vec<String> = std::fs::read_dir(ctx.customers())
        .map(|rd| rd.filter_map(|e| e.ok()).filter(|e| e.path().join("deployed").exists()).map(|e| e.file_name().to_string_lossy().into_owned()).collect())
        .unwrap_or_default();
    ids.sort();
    ids
}

/// The names of a team's sites, as the public edge serves them.
pub fn hosts(ctx: &Ctx, id: &str) -> Vec<String> {
    let d = &ctx.cfg.public.domain;
    let mut v = vec![format!("{id}.{d}")];
    for s in crate::sites::list(ctx, id).into_iter().filter(|s| s != "main") {
        v.push(format!("{s}-{id}.{d}"));
    }
    v
}

/// wgd-shot's config: each deployed team with the module (and `also`).
pub fn config(ctx: &Ctx, also: Option<&str>) -> Result<String> {
    use sha2::{Digest, Sha256};
    let mut ids = deployed(ctx);
    if let Some(a) = also.filter(|a| !ids.iter().any(|i| i == a)) {
        ids.push(a.to_string());
    }
    let mut teams = serde_json::Map::new();
    for id in ids.iter().filter(|id| ctx.shot_on(id)) {
        let key = ctx.shot_key(id)?;
        teams.insert(id.clone(), json!({ "key_sha256": hex::encode(Sha256::digest(key.as_bytes())), "hosts": hosts(ctx, id) }));
    }
    Ok(serde_json::to_string_pretty(&json!({ "teams": teams }))?)
}

/// After a team's deploy: wgd-shot's config rewritten (it re-reads it on
/// each request) and, with the module on, wgd-shot on the team's network.
/// wgd-shot not running (not installed yet): said, not an error.
pub fn after_deploy(ctx: &Ctx, id: &str) -> Result<()> {
    let running = crate::util::run_out(remote::ssh(ctx, &format!("docker inspect -f '{{{{.State.Running}}}}' {CONTAINER} 2>/dev/null || true")))
        .unwrap_or_default()
        .trim()
        == "true";
    if !running {
        if ctx.shot_on(id) {
            println!("  shot: wgd-shot is not running on the server: `wgd auth up --remote` (docs/deploy.md); until then page_screenshot fails");
        }
        return Ok(());
    }
    remote::put_private(ctx, "auth/shot/config.json", &config(ctx, Some(id))?)?;
    if ctx.shot_on(id) {
        connect(ctx, id)?;
    }
    Ok(())
}

/// wgd-shot joined to the customer's network at <net>.252 (once).
pub fn connect(ctx: &Ctx, id: &str) -> Result<()> {
    let ip = format!("{}.{HOST}", net(ctx, id)?);
    crate::util::run(remote::ssh(
        ctx,
        &format!(
            "docker inspect -f '{{{{json .NetworkSettings.Networks}}}}' {CONTAINER} | grep -q '\"wagudesk-{id}_default\"' \
             || docker network connect --ip {ip} wagudesk-{id}_default {CONTAINER}"
        ),
    ))
    .with_context(|| format!("wgd-shot on {id}'s network"))
}
