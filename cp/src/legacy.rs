//! What the previous agent (IronClaw, replaced by wgd-agent on 2026-12-10)
//! left in a team's data, and its removal:
//!
//! - the stack's Postgres role and database, named `ironclaw` until
//!   2026-12-24: renamed `wagudesk` by stack/pg-rename.sh, run by `wgd
//!   deploy` and `wgd up` before the stack starts (idempotent);
//! - `wgd cleanup-legacy <id> [--remote] [--apply]`: the secrets it used
//!   (`<prefix>/<id>/users/<email>`, its API tokens, and
//!   `<prefix>/<id>/gwkey/<login>`, the gateway keys) and its two keys in
//!   customer.env (`stack-env` in the secrets, the local file, the server's
//!   with --remote). Lists only unless --apply.
//!
//! The attach volume's older layout is moved by the agent itself
//! (agent/src/files.rs migrate_layout).

use crate::util::{run, run_out, secret_get_full, secret_put, Cmd};
use crate::Ctx;
use anyhow::{Context, Result};
use std::fs;

/// customer.env keys only the previous agent read (its secrets' master key,
/// its WebUI token, its container address): dropped from the portable part (`stack-env`, the
/// server's customer.env written by deploy).
pub const ENV_KEYS: [&str; 3] = ["IRONCLAW_MASTER_KEY", "IRONCLAW_WEBUI_TOKEN", "IRONCLAW_IP"];

/// Whether a customer.env line is one of ENV_KEYS.
pub fn is_legacy_line(line: &str) -> bool {
    ENV_KEYS.iter().any(|k| line.strip_prefix(k).is_some_and(|r| r.starts_with('=')))
}

/// `text` without the ENV_KEYS lines, and the keys removed.
fn strip_env(text: &str) -> (String, Vec<String>) {
    let mut gone = Vec::new();
    let mut out = String::new();
    for l in text.lines() {
        if is_legacy_line(l) {
            gone.push(l.split('=').next().unwrap_or_default().to_string());
        } else {
            out.push_str(l);
            out.push('\n');
        }
    }
    (out, gone)
}

/// The Postgres rename on this machine's stack (`wgd up`).
pub fn pg_rename_local(ctx: &Ctx, id: &str) -> Result<()> {
    run(Cmd::new("bash").arg(ctx.root.join("stack/pg-rename.sh")).arg(id).arg(ctx.cdir(id))).context("the Postgres rename (stack/pg-rename.sh)")
}

/// The Postgres rename on the server (`wgd deploy`, the app and
/// customer.env just synced; `rc` the team's directory there).
pub fn pg_rename_remote(ctx: &Ctx, id: &str, rc: &str) -> Result<()> {
    let d = &ctx.cfg.deploy.dir;
    run(crate::remote::ssh(ctx, &format!("bash '{d}/app/stack/pg-rename.sh' {id} '{rc}'"))).context("the Postgres rename (stack/pg-rename.sh)")
}

/// `wgd cleanup-legacy`: lists what is left, removes it with `apply`.
pub fn cleanup(ctx: &Ctx, id: &str, remote: bool, apply: bool) -> Result<()> {
    crate::valid_id(id)?;
    let verb = if apply { "removed" } else { "would remove" };
    let mut found = 0;
    // The secrets (gopass, or the server's vault).
    for dir in ["users", "gwkey"] {
        let prefix = ctx.secret(id, dir);
        let list = crate::secrets::list(&prefix).unwrap_or_default();
        for path in list.iter().filter(|p| p.starts_with(&format!("{prefix}/"))) {
            found += 1;
            if apply {
                crate::secrets::remove(path)?;
            }
            println!("{verb} secret {path}");
        }
    }
    // customer.env's keys: in `stack-env`, the local file, the server's.
    let stack = ctx.secret(id, "stack-env");
    if let Ok(text) = secret_get_full(&stack) {
        let (rest, gone) = strip_env(&text);
        if !gone.is_empty() {
            found += gone.len();
            if apply {
                secret_put(&stack, &rest)?;
            }
            println!("{verb} {} from secret {stack}", gone.join(", "));
        }
    }
    let local = ctx.env_file(id);
    if let Ok(text) = fs::read_to_string(&local) {
        let (rest, gone) = strip_env(&text);
        if !gone.is_empty() {
            found += gone.len();
            if apply {
                crate::util::write_private_replace(&local, &rest)?;
            }
            println!("{verb} {} from {}", gone.join(", "), local.display());
        }
    }
    if remote {
        let file = format!("{}/customers/{id}/customer.env", ctx.cfg.deploy.dir);
        let pattern = format!("^({})=", ENV_KEYS.join("|"));
        let out = run_out(crate::remote::ssh(ctx, &format!("grep -E '{pattern}' '{file}' | cut -d= -f1 || true")))?;
        let gone: Vec<&str> = out.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
        if !gone.is_empty() {
            found += gone.len();
            if apply {
                run(crate::remote::ssh(ctx, &format!("sed -i -E '/{pattern}/d' '{file}'")))?;
            }
            println!("{verb} {} from the server's {file}", gone.join(", "));
        }
    }
    match (found, apply) {
        (0, _) => println!("{id}: nothing left from the previous agent"),
        (n, false) => println!("{id}: {n} leftovers; run again with --apply to remove them"),
        (n, true) => println!("{id}: {n} leftovers removed"),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_keys_stripped() {
        let (rest, gone) = strip_env("CUSTOMER=a\nIRONCLAW_MASTER_KEY=x\nPORT=1\nIRONCLAW_WEBUI_TOKEN=y\nIRONCLAW_MASTER_KEYS=z\n");
        assert_eq!(rest, "CUSTOMER=a\nPORT=1\nIRONCLAW_MASTER_KEYS=z\n");
        assert_eq!(gone, ["IRONCLAW_MASTER_KEY", "IRONCLAW_WEBUI_TOKEN"]);
        assert!(!is_legacy_line("POSTGRES_PASSWORD=x"));
    }
}
