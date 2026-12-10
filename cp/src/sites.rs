//! A team's sites (docs/CONTROL-PLANE.md §12.2): each a folder
//! `sites/<name>/` of the workspace, built and served by mcp-site, visited
//! at `<id>.<domain>` (main) or `<name>-<id>.<domain>` (the others: the DNS
//! joker `*.<domain>` points them at the host, Caddy gets their certificate).
//!
//! `wgd site <id> add <name>`: the basic template (cp/site-basic, in this
//! binary) committed on main, pushed; then on the server mcp-git syncs,
//! mcp-site builds every site, the edge gets its block. `remove <name>`: the
//! folder removed by a commit (its history stays: nothing is lost), the
//! same steps; mcp-site drops its releases and its open proposals. main is
//! never removed. Up to `[sites] max` of customer.toml (default
//! DEFAULT_MAX, main included), set by a superadmin.

use crate::team;
use crate::util::{run, run_out, Cmd};
use crate::Ctx;
use anyhow::{bail, Context, Result};
use std::fs;
use std::path::Path;

/// Sites per team, main included, unless customer.toml [sites] max says otherwise.
pub const DEFAULT_MAX: u32 = 3;
/// The highest limit a superadmin may set.
pub const MAX_MAX: u32 = 20;
/// Names that would read as wagudesk's own hosts (`<name>-<id>.<domain>`).
const RESERVED: &[&str] = &["main", "chat", "preview", "auth", "www", "mcp", "api", "admin", "app", "mail", "static", "cp"];

/// The basic site a new one starts from ({{SITE_TITLE}} replaced).
const BASIC: &[(&str, &str)] = &[
    ("hugo.toml", include_str!("../site-basic/hugo.toml")),
    ("layouts/baseof.html", include_str!("../site-basic/layouts/baseof.html")),
    ("layouts/home.html", include_str!("../site-basic/layouts/home.html")),
    ("layouts/page.html", include_str!("../site-basic/layouts/page.html")),
    ("layouts/section.html", include_str!("../site-basic/layouts/section.html")),
    ("assets/css/main.css", include_str!("../site-basic/assets/css/main.css")),
    ("content/_index.md", include_str!("../site-basic/content/_index.md")),
    ("content/contact.md", include_str!("../site-basic/content/contact.md")),
];

/// A site's name: what mcp-site accepts (lowercase letters, digits, dashes).
pub fn valid_name(n: &str) -> Result<()> {
    let ok = !n.is_empty()
        && n.len() <= 30
        && !n.starts_with('-')
        && !n.ends_with('-')
        && n.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if !ok {
        bail!("site name: lowercase letters, digits and dashes, 1 to 30 (e.g. boutique)");
    }
    if RESERVED.contains(&n) {
        bail!("site name {n:?} is reserved");
    }
    Ok(())
}

/// The sites of a workspace folder: sites/<name>/hugo.toml, main first.
pub fn list_in(ws: &Path) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(ws.join("sites"))
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .filter(|e| e.path().join("hugo.toml").is_file())
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    v.sort_by_key(|n| (n != "main", n.clone()));
    v
}

pub fn list(ctx: &Ctx, id: &str) -> Vec<String> {
    list_in(&ctx.ws(id))
}

/// The team's limit (main included).
pub fn max(ctx: &Ctx, id: &str) -> u32 {
    ctx.customer_file(id).ok().and_then(|c| c.sites.max).unwrap_or(DEFAULT_MAX)
}

/// The site's address.
pub fn url(ctx: &Ctx, id: &str, site: &str) -> String {
    if site == "main" {
        ctx.site_url(id)
    } else {
        format!("https://{site}-{id}.{}/", ctx.cfg.public.domain)
    }
}

/// The teams (with a workspace here).
fn teams(ctx: &Ctx) -> Vec<String> {
    fs::read_dir(ctx.customers())
        .map(|rd| rd.filter_map(|e| e.ok()).filter(|e| e.path().join("ws").is_dir()).map(|e| e.file_name().to_string_lossy().into_owned()).collect())
        .unwrap_or_default()
}

/// Who already answers at `<label>.<domain>`: a team, or a site of a team.
pub fn host_taken(ctx: &Ctx, label: &str) -> Option<String> {
    for t in teams(ctx) {
        if t == label {
            return Some(format!("the team {t}"));
        }
        for s in list(ctx, &t).into_iter().filter(|s| s != "main") {
            if format!("{s}-{t}") == label {
                return Some(format!("the site {s} of the team {t}"));
            }
        }
    }
    None
}

/// Why a site cannot be added, checked before the task (the page) and in it.
pub fn check_add(ctx: &Ctx, id: &str, name: &str) -> Result<()> {
    valid_name(name)?;
    let have = list(ctx, id);
    if have.iter().any(|s| s == name) {
        bail!("the site {name} exists already");
    }
    let max = max(ctx, id);
    if have.len() as u32 >= max {
        bail!("{} site(s) already, the limit is {max} (a superadmin can raise it)", have.len());
    }
    if let Some(who) = host_taken(ctx, &format!("{name}-{id}")) {
        bail!("{name}-{id}.{} is already {who}: pick another name", ctx.cfg.public.domain);
    }
    Ok(())
}

pub fn check_remove(ctx: &Ctx, id: &str, name: &str) -> Result<()> {
    if name == "main" {
        bail!("the main site cannot be removed");
    }
    if !list(ctx, id).iter().any(|s| s == name) {
        bail!("no site {name}");
    }
    Ok(())
}

/// The basic site's files, with its title.
pub fn basic(title: &str) -> Vec<(&'static str, String)> {
    let t = title.replace('\\', "").replace('"', "'");
    BASIC.iter().map(|(p, c)| (*p, c.replace("{{SITE_TITLE}}", &t))).collect()
}

/// A change of sites/ committed on main (author: who acts) and pushed; a
/// push refused undoes it.
fn commit(ctx: &Ctx, id: &str, by: &str, subject: &str, change: impl FnOnce(&Path) -> Result<()>) -> Result<()> {
    let ws = ctx.ws(id);
    let git = || Cmd::new("git").arg("-C").arg(&ws);
    run(team::with_auth(ctx, id, git().args(["pull", "-q", "--ff-only"]))?).context("the workspace (git pull)")?;
    change(&ws)?;
    run(git().args(["add", "-A", "sites"]))?;
    if run_out(git().args(["status", "--porcelain", "--", "sites"]))?.trim().is_empty() {
        bail!("nothing changes");
    }
    let msg = format!("{subject}\n\nBy {by}, through wgd.");
    let author = format!("{by} <{}>", if by.contains('@') { by } else { "wgd@localhost" });
    run(git().args(["-c", "user.name=wgd", "-c", "user.email=wgd@localhost", "commit", "-q", "--author", &author, "-m", &msg]))?;
    if let Err(e) = run(team::with_auth(ctx, id, git().args(["push", "-q", "origin", "HEAD"]))?) {
        let _ = run(git().args(["reset", "-q", "--hard", "HEAD~1"]));
        return Err(e).context("push refused (the workspace moved?): nothing changed, try again");
    }
    println!("  workspace: {subject} (committed, pushed)");
    Ok(())
}

/// On the server: mcp-git syncs, mcp-site builds every site (and drops a
/// removed one), the edge serves them.
fn apply(ctx: &Ctx, id: &str, remote_stack: bool) -> Result<()> {
    if !remote_stack {
        println!("  local stack: `wgd up {id}`, then `docker exec … mcp-site build-live`, applies it");
        return Ok(());
    }
    crate::remote::push_site(ctx, id)?;
    crate::remote::push_edge(ctx)
}

pub fn add(ctx: &Ctx, id: &str, name: &str, title: Option<&str>, by: &str, remote_stack: bool) -> Result<()> {
    check_add(ctx, id, name)?;
    let title = title.map(str::trim).filter(|t| !t.is_empty()).map(str::to_string).unwrap_or_else(|| {
        let team = ctx.customer_file(id).map(|c| c.customer.name).unwrap_or_default();
        format!("{team} · {name}")
    });
    commit(ctx, id, by, &format!("site {name} added"), |ws| {
        let dir = ws.join("sites").join(name);
        for (p, c) in basic(&title) {
            let f = dir.join(p);
            fs::create_dir_all(f.parent().unwrap())?;
            fs::write(f, c)?;
        }
        Ok(())
    })?;
    apply(ctx, id, remote_stack)?;
    println!("site {name}: {}", url(ctx, id, name));
    Ok(())
}

pub fn remove(ctx: &Ctx, id: &str, name: &str, by: &str, remote_stack: bool) -> Result<()> {
    check_remove(ctx, id, name)?;
    commit(ctx, id, by, &format!("site {name} removed"), |ws| {
        fs::remove_dir_all(ws.join("sites").join(name)).context("its folder")?;
        Ok(())
    })?;
    apply(ctx, id, remote_stack)?;
    println!("site {name} removed (its sources stay in the workspace's history)");
    Ok(())
}

pub fn add_cmd(ctx: &Ctx, id: &str, name: &str, title: Option<&str>, by: &str, remote_stack: bool) -> Result<()> {
    let r = add(ctx, id, name, title, by, remote_stack);
    team::record(ctx, id, by, "site.add", name, r.as_ref().map(|_| ()).map_err(|e| format!("{e:#}")));
    r
}

pub fn remove_cmd(ctx: &Ctx, id: &str, name: &str, by: &str, remote_stack: bool) -> Result<()> {
    let r = remove(ctx, id, name, by, remote_stack);
    team::record(ctx, id, by, "site.remove", name, r.as_ref().map(|_| ()).map_err(|e| format!("{e:#}")));
    r
}

pub fn list_cmd(ctx: &Ctx, id: &str) -> Result<()> {
    let all = list(ctx, id);
    println!("{} site(s), limit {}:", all.len(), max(ctx, id));
    for s in all {
        println!("  {s}  {}", url(ctx, id, &s));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert!(valid_name("boutique").is_ok());
        assert!(valid_name("a-1").is_ok());
        for bad in ["", "Main", "main", "preview", "-a", "a-", "a_b", "a.b", &"x".repeat(31)] {
            assert!(valid_name(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn basic_site_has_its_title() {
        let f = basic("L'Atelier \"Boutique\"");
        let toml = &f.iter().find(|(p, _)| *p == "hugo.toml").unwrap().1;
        let t: toml::Table = toml.parse().expect("hugo.toml parses");
        assert_eq!(t["title"].as_str(), Some("L'Atelier 'Boutique'"));
        assert!(f.iter().all(|(_, c)| !c.contains("{{SITE_TITLE}}")));
    }

    #[test]
    fn list_main_first() {
        let d = std::env::temp_dir().join(format!("wgd-sites-{}", std::process::id()));
        for s in ["zeta", "main", "boutique", "nohugo"] {
            fs::create_dir_all(d.join("sites").join(s)).unwrap();
            if s != "nohugo" {
                fs::write(d.join("sites").join(s).join("hugo.toml"), "").unwrap();
            }
        }
        assert_eq!(list_in(&d), ["main", "boutique", "zeta"]);
        let _ = fs::remove_dir_all(&d);
    }
}
