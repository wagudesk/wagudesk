//! Members' GitHub accounts on the team's workspace repo: each member with
//! `github = "<login>"` in customer.toml is invited as a collaborator (write
//! access); when the member goes, or their account changes, the access goes
//! too. Only the accounts wgd invited are taken away (`managed` in
//! `.data/customers/<id>/github.json`): the org's owners and anything added
//! by hand stay. GitHub sends the invitation by email; the state shown on
//! the pages (member, invited) is GitHub's, read again every 5 minutes at
//! most.

use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::fs;

use crate::Ctx;

const FRESH: u64 = 300;

#[derive(Serialize, Deserialize, Default, Clone)]
pub struct State {
    /// The logins wgd itself invited (lowercase): the only ones it takes away.
    /// An account that already had access (an owner, added by hand) is never
    /// in it, even when a member's `github` names it.
    #[serde(default)]
    pub managed: Vec<String>,
    /// Collaborators now, and pending invitations (lowercase).
    #[serde(default)]
    pub members: Vec<String>,
    #[serde(default)]
    pub invited: Vec<String>,
    #[serde(default)]
    pub checked: u64,
    /// The last sync's failure (shown on the pages), empty when it worked.
    #[serde(default)]
    pub error: String,
}

impl State {
    /// "member", "invited", or "" (not on the repo, or unknown).
    pub fn of(&self, login: &str) -> &'static str {
        let l = login.to_lowercase();
        if self.members.contains(&l) {
            "member"
        } else if self.invited.contains(&l) {
            "invited"
        } else {
            ""
        }
    }
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn path(ctx: &Ctx, id: &str) -> std::path::PathBuf {
    ctx.cdir(id).join("github.json")
}

pub fn load(ctx: &Ctx, id: &str) -> State {
    fs::read_to_string(path(ctx, id)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

fn save(ctx: &Ctx, id: &str, st: &State) {
    if ctx.cdir(id).exists() {
        // Whole or not at all (two page views may save it at once).
        let tmp = ctx.cdir(id).join(format!(".github.json.{:?}", std::thread::current().id()).replace(['(', ')'], ""));
        if fs::write(&tmp, serde_json::to_string_pretty(st).unwrap_or_default()).is_ok() {
            let _ = fs::rename(&tmp, path(ctx, id));
        }
    }
}

/// A GitHub login: 1 to 39 letters, digits or inner hyphens.
pub fn valid_login(l: &str) -> bool {
    !l.is_empty() && l.len() <= 39 && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') && !l.starts_with('-') && !l.ends_with('-') && !l.contains("--")
}

/// The accounts customer.toml asks for.
fn wanted(ctx: &Ctx, id: &str) -> Result<Vec<String>> {
    let cf = ctx.customer_file(id)?;
    let mut v: Vec<String> = cf
        .users
        .iter()
        .filter_map(|u| u.github.as_deref())
        .map(|g| g.trim().to_lowercase())
        .filter(|g| valid_login(g))
        .collect();
    v.sort();
    v.dedup();
    Ok(v)
}

/// The repo as customer.toml wants it: invitations sent, access taken away.
pub fn sync(ctx: &Ctx, id: &str) -> Result<()> {
    let mut st = load(ctx, id);
    let r = sync_inner(ctx, id, &mut st);
    st.error = r.as_ref().err().map(|e| format!("{e:#}")).unwrap_or_default();
    save(ctx, id, &st);
    r
}

fn sync_inner(ctx: &Ctx, id: &str, st: &mut State) -> Result<()> {
    let want = wanted(ctx, id)?;
    if want.is_empty() && st.managed.is_empty() {
        return Ok(());
    }
    let gh = ctx.gh()?;
    let repo = ctx.repo_name(id);
    let collabs = gh.collaborators(&repo)?;
    let invs = gh.invitations(&repo)?;
    // st is saved even when a step fails (sync), so `managed` follows each step
    for w in &want {
        if !collabs.contains(w) && !invs.iter().any(|(_, l)| l == w) {
            if !gh.invite(&repo, w)? {
                continue; // already had access (an org owner): not ours to take away
            }
            if !st.managed.contains(w) {
                st.managed.push(w.clone());
            }
            println!("  GitHub: {w} invited to {}/{repo} (write)", gh.org);
        }
    }
    for m in st.managed.clone().iter().filter(|m| !want.contains(m)) {
        if collabs.contains(m) {
            gh.remove_collaborator(&repo, m)?;
        }
        for (n, _) in invs.iter().filter(|(_, l)| l == m) {
            gh.cancel_invitation(&repo, *n)?;
        }
        st.managed.retain(|x| x != m);
        println!("  GitHub: {m} no longer has access to {}/{repo}", gh.org);
    }
    st.managed.sort();
    refresh_inner(ctx, id, st)
}

fn refresh_inner(ctx: &Ctx, id: &str, st: &mut State) -> Result<()> {
    let gh = ctx.gh()?;
    let repo = ctx.repo_name(id);
    st.members = gh.collaborators(&repo)?;
    st.invited = gh.invitations(&repo)?.into_iter().map(|(_, l)| l).collect();
    st.checked = now();
    Ok(())
}

/// The state for the pages: GitHub's, read again when older than 5 min
/// (an invitation accepted since).
pub fn status(ctx: &Ctx, id: &str) -> State {
    let mut st = load(ctx, id);
    if !st.managed.is_empty() && now().saturating_sub(st.checked) > FRESH {
        match refresh_inner(ctx, id, &mut st) {
            Ok(()) => st.error.clear(),
            Err(e) => {
                st.checked = now();
                st.error = format!("{e:#}");
            }
        }
        save(ctx, id, &st);
    }
    st
}
