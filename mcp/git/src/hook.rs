//! `mcp-git hook pre-receive|post-receive`: run by git receive-pack for a
//! push from the code workspace (smart.rs sets MCP_GIT_* in its
//! environment). pre-receive applies the same rules as the tools; its
//! messages reach the pusher (`remote: …`). post-receive mirrors on GitHub.

use crate::repos::{Repos, Who, ZERO, post_check, push_secret};
use std::io::BufRead;

pub fn run(kind: &str) -> anyhow::Result<i32> {
    let rs = Repos::load()?;
    let name = std::env::var("MCP_GIT_REPO").unwrap_or_default();
    let repo = rs.get(&name)?;
    let who = Who {
        login: std::env::var("MCP_GIT_LOGIN").unwrap_or_default(),
        email: std::env::var("MCP_GIT_EMAIL").unwrap_or_default(),
        role: std::env::var("MCP_GIT_ROLE").unwrap_or_default(),
    };
    let mut updates = Vec::new();
    for line in std::io::stdin().lock().lines() {
        let line = line?;
        let f: Vec<&str> = line.split_whitespace().collect();
        if f.len() == 3 {
            updates.push((f[0].to_string(), f[1].to_string(), f[2].to_string()));
        }
    }
    match kind {
        "pre-receive" => {
            for (old, new, refname) in &updates {
                let Some(branch) = refname.strip_prefix("refs/heads/") else {
                    eprintln!("refused: {refname}: only branches can be pushed");
                    return Ok(1);
                };
                if new == ZERO {
                    eprintln!("refused: deleting {branch} (branches are deleted by the site editor or on GitHub)");
                    return Ok(1);
                }
                let rule = if old == ZERO { rs.may_create(&repo, &who, branch) } else { rs.may_write(&repo, &who, branch) };
                if let Err(e) = rule {
                    eprintln!("refused: {e:#}");
                    return Ok(1);
                }
                // A personal repository: no secret (as its tools, lib/secrets).
                if repo.cfg.owner.is_some() {
                    if let Some(why) = push_secret(&rs, &repo, old, new)? {
                        eprintln!("{why}");
                        return Ok(1);
                    }
                }
                if old != ZERO && repo.cfg.check.is_some() && !rs.is_ancestor(&repo, old, new) {
                    eprintln!("refused: {branch} was rewritten (force push): pull, then push your commits on top");
                    return Ok(1);
                }
                if let Some(url) = &repo.cfg.check {
                    // The pushed objects are quarantined: only this process
                    // (git's environment) sees them, so the archive is made here.
                    let base = if old == ZERO { repo.cfg.default_branch.clone() } else { old.clone() };
                    let changed = rs.changed(&repo, &base, new)?;
                    let tgz = rs.archive(&repo, new, repo.cfg.check_path.as_deref())?;
                    if let Err(e) = post_check(url, &repo.cfg.name, branch, &who.login, &changed, &tgz, &rs.known(&repo)) {
                        eprintln!("refused by the site's checks, nothing was saved:\n{e:#}");
                        return Ok(1);
                    }
                }
            }
            Ok(0)
        }
        "post-receive" => {
            for (_, new, refname) in &updates {
                if let (Some(branch), false) = (refname.strip_prefix("refs/heads/"), new == ZERO) {
                    eprintln!("{branch}: {}", rs.push_branch(&repo, branch));
                }
            }
            Ok(0)
        }
        other => anyhow::bail!("unknown hook {other}"),
    }
}
