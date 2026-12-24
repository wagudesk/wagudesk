//! wgd-cp's API for a team's operations, state, backups and deletion
//! (superadmins only; docs/developers/superadmin-parity.md). A child of
//! cp/src/serve.rs (its tasks, its checks); each action is a task running
//! `wgd team <id> op|backup|restore|delete` (cp/src/team_ops.rs), the same
//! as the CLI; one task at a time per team (409 otherwise).
//!
//!   GET  /v1/teams/<id>/state?by=           containers, agent's health, last deploy, images, AI key (read only)
//!   GET  /v1/teams/<id>/backups?by=         its backups (name, time, size), newest first
//!   POST /v1/teams/<id>/ops/<name>          {by} name: deploy, sync-users, connect-mcp, persona, sites, pull
//!   POST /v1/teams/<id>/backups/run         {by}
//!   POST /v1/teams/<id>/backups/restore     {by, backup, confirm} (confirm: the team's id typed again)
//!   POST /v1/teams/<id>/delete              {by, confirm}

use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

use super::{err, s, start, Reply, State};
use crate::team_ops;
use crate::Ctx;

/// A backup's name as `backup list` prints it, "latest", or its start.
fn valid_backup(n: &str) -> bool {
    !n.is_empty() && n.len() <= 64 && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '.')
}

pub(super) fn route(ctx: &Arc<Ctx>, st: &Arc<Mutex<State>>, method: &str, id: &str, rest: &[&str], by: &str, b: &Value) -> Reply {
    let known = matches!((method, rest), ("GET", ["state"]) | ("GET", ["backups"]) | ("POST", ["ops", _]) | ("POST", ["backups", "run" | "restore"]) | ("POST", ["delete"]));
    if !known {
        return err(404, "not found");
    }
    if !crate::team::is_superadmin(ctx, by) {
        eprintln!("wgd-cp: {by:?} may not run {method} {}", rest.join("/"));
        return err(403, "superadmins only");
    }
    let confirm = || team_ops::confirmed(id, s(b, "confirm")).map_err(|e| err(422, format!("{e:#}")));
    match (method, rest) {
        ("GET", ["state"]) => Reply(200, team_ops::state(ctx, id)),
        ("GET", ["backups"]) => match crate::backup::entries(ctx, id) {
            Ok(v) => Reply(200, json!({ "backups": v })),
            Err(e) => err(502, format!("backups: {e:#}")),
        },
        ("POST", ["ops", name]) => {
            if !team_ops::OPS.contains(name) {
                return err(422, format!("operation {name:?}: one of {}", team_ops::OPS.join(", ")));
            }
            start(ctx, st, id, &format!("op.{name}"), by, vec!["team".into(), id.into(), "op".into(), (*name).into()], None)
        }
        ("POST", ["backups", "run"]) => start(ctx, st, id, "backup.run", by, vec!["team".into(), id.into(), "backup".into()], None),
        ("POST", ["backups", "restore"]) => {
            let which = s(b, "backup");
            if !valid_backup(which) {
                return err(422, "backup: \"latest\" or a name from the list");
            }
            if let Err(r) = confirm() {
                return r;
            }
            let args = vec!["team".into(), id.into(), "restore".into(), which.into(), format!("--confirm={id}")];
            start(ctx, st, id, "backup.restore", by, args, None)
        }
        _ => {
            if let Err(r) = confirm() {
                return r;
            }
            start(ctx, st, id, "team.delete", by, vec!["team".into(), id.into(), "delete".into(), format!("--confirm={id}")], None)
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn backup_names() {
        assert!(super::valid_backup("latest") && super::valid_backup("20261210T033000Z.tar.zst.age") && super::valid_backup("20261210"));
        assert!(!super::valid_backup("") && !super::valid_backup("../x") && !super::valid_backup("a b") && !super::valid_backup("-x"));
    }
}
