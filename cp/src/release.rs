//! `wgd release`: what changed here, on the server, in one command and in
//! order, stopping at the first failure (docs/CONTROL-PLANE.md §10):
//!
//! 1. wgd-cp: wgd built here for the server; installed when it differs from
//!    the server's (sha256), with the server's wagudesk.toml and the unit
//!    when they differ, and stack/; restarted then (never while it runs a
//!    task) and its /health awaited.
//! 2. wgd-auth: `auth up`, then its sign-in page answers and it reaches
//!    wgd-cp (its /health/cp: address, allow_from, key).
//! 3. The deployed teams (the server's list, or `--teams`), one at a time:
//!    `deploy <id>` (the images built and shipped once: a later team finds
//!    them there), then its containers run, its agent says "ready", its site
//!    and its chat answer (no 5xx).
//! 4. A summary: each step, what it changed, what was checked, its time.
//!
//! What did not change since the last release is skipped (its checks still
//! run): wgd-cp when its binary, config and unit are the server's; wgd-auth
//! and each team when their stamp (on the server, written once the step
//! passed) is the same: the images, stack/, wagudesk.toml, the wgd the
//! server runs (it renders the stacks) and, for a team, its workspace's
//! commit (pulled first) or, for wgd-auth, the deployed teams.
//!
//! `wgd eager-release`: everything again, changed or not.
//!
//! `--dry-run` changes nothing on the server: it builds wgd here, compares,
//! and prints what would be done.

use anyhow::{Context, Result, bail};
use std::time::{Duration, Instant};

use crate::Ctx;
use crate::server;
use crate::util::{run_out, Cmd};

struct Step {
    name: String,
    done: String,
    checked: String,
    secs: f64,
    ok: bool,
}

#[derive(Default)]
struct Report(Vec<Step>);

impl Report {
    /// Run one step, timed; its Ok is (what it did, what was checked).
    fn step(&mut self, name: &str, f: impl FnOnce() -> Result<(String, String)>) -> Result<()> {
        println!("\n== {name}");
        let t = Instant::now();
        let r = f();
        let secs = t.elapsed().as_secs_f64();
        match r {
            Ok((done, checked)) => {
                self.0.push(Step { name: name.into(), done, checked, secs, ok: true });
                Ok(())
            }
            Err(e) => {
                self.0.push(Step { name: name.into(), done: format!("FAILED: {e:#}"), checked: String::new(), secs, ok: false });
                Err(e)
            }
        }
    }

    fn print(&self, total: f64) {
        println!("\n== release");
        let w = self.0.iter().map(|s| s.name.len()).max().unwrap_or(0);
        for s in &self.0 {
            let mark = if s.ok { "ok  " } else { "FAIL" };
            println!("{mark} {:<w$}  {:>6}  {}", s.name, dur(s.secs), s.done.lines().next().unwrap_or(""));
            if !s.checked.is_empty() {
                println!("     {:<w$}          checked: {}", "", s.checked);
            }
        }
        println!("     {:<w$}  {:>6}", "total", dur(total));
    }
}

fn dur(s: f64) -> String {
    if s < 60.0 { format!("{s:.0}s") } else { format!("{}m{:02}s", (s / 60.0) as u64, (s as u64) % 60) }
}

fn ssh(ctx: &Ctx, script: &str) -> Cmd {
    Cmd::new("ssh").args(["-o", "BatchMode=yes", &ctx.cfg.deploy.ssh, script])
}

/// The teams deployed on the server (wgd-cp's .data/customers/<id>/deployed).
fn deployed(ctx: &Ctx) -> Result<Vec<String>> {
    let out = run_out(ssh(
        ctx,
        &format!("cd {}/.data/customers 2>/dev/null && for d in */; do [ -e \"$d/deployed\" ] && echo \"${{d%/}}\"; done; true", ctx.cfg.deploy.cp_root),
    ))?;
    let mut v: Vec<String> = out.lines().map(|l| l.trim().to_string()).filter(|l| crate::valid_id(l).is_ok()).collect();
    v.sort();
    Ok(v)
}

/// An HTTP GET's status (redirects not followed), 0 when nothing answers.
fn status(url: &str) -> u16 {
    let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(10)).redirects(0).build();
    match agent.get(url).call() {
        Ok(r) => r.status(),
        Err(ureq::Error::Status(c, _)) => c,
        Err(_) => 0,
    }
}

/// `url` answers with one of `want` within `secs` (a container starting).
pub(crate) fn wait_status(url: &str, secs: u64, want: impl Fn(u16) -> bool) -> Result<u16> {
    let end = Instant::now() + Duration::from_secs(secs);
    loop {
        let c = status(url);
        if want(c) {
            return Ok(c);
        }
        if Instant::now() >= end {
            bail!("{url}: {} after {secs} s", if c == 0 { "no answer".to_string() } else { c.to_string() });
        }
        std::thread::sleep(Duration::from_secs(2));
    }
}

/// The team's containers run (none restarting or stopped; pki, one-shot,
/// exits 0) and its agent logged "wgd_agent: ready" since its container
/// last started (recreated by the deploy, or untouched when its image and
/// its files did not change), within `secs`.
fn wait_team(ctx: &Ctx, id: &str, secs: u32) -> Result<usize> {
    let out = run_out(ssh(
        ctx,
        &format!(
            "a=wagudesk-{id}-agent-1; ready() {{ s=$(docker inspect -f '{{{{.State.StartedAt}}}}' $a 2>/dev/null) && \
               docker logs --since \"$s\" $a 2>&1 | sed 's/\\x1b\\[[0-9;]*m//g' | grep -q 'wgd_agent: ready '; }}; \
             i=0; while [ $i -lt {secs} ]; do \
               bad=$(docker ps -a --filter label=com.docker.compose.project=wagudesk-{id} --format '{{{{.Names}}}} {{{{.State}}}} {{{{.Status}}}}' | grep -v ' running ' | grep -v ' Exited (0)' || true); \
               n=$(docker ps --filter label=com.docker.compose.project=wagudesk-{id} -q | wc -l); \
               if [ -z \"$bad\" ] && [ \"$n\" -gt 0 ] && ready; then echo \"ok $n\"; exit 0; fi; \
               i=$((i+2)); sleep 2; done; \
             echo \"not ready after {secs} s ($n containers running)\"; \
             [ -n \"$bad\" ] && echo \"not running: $bad\"; \
             ready || {{ echo \"the agent has not logged 'ready' since it started; its last lines:\"; docker logs --tail 5 $a 2>&1 | sed 's/\\x1b\\[[0-9;]*m//g'; }}; true"
        ),
    ))?;
    match out.trim().strip_prefix("ok ") {
        Some(n) => Ok(n.trim().parse().unwrap_or(0)),
        None => bail!("{}", out.trim()),
    }
}

/// Step 1: wgd-cp as built here.
fn cp(ctx: &Ctx, dry_run: bool, eager: bool, sha: &mut String) -> Result<(String, String)> {
    let bin = server::build_binary(ctx)?;
    *sha = server::sha256(&bin)?;
    let new_bin = *sha != server::installed_sha(ctx)?;
    let toml = server::server_toml(ctx)?;
    let new_toml = toml != server::installed_toml(ctx)?;
    let (unit_there, unit) = server::units(ctx)?;
    let new_unit = unit != unit_there;
    // eager: all of it again, changed or not.
    let (new_bin, new_toml, new_unit) = (new_bin || eager, new_toml || eager, new_unit || eager);
    let changed: Vec<&str> = [(new_bin, "binary"), (new_toml, "wagudesk.toml"), (new_unit, "unit")]
        .iter()
        .filter(|(c, _)| *c)
        .map(|(_, n)| *n)
        .collect();
    if dry_run {
        let what = if changed.is_empty() { "unchanged".to_string() } else { format!("would install {} and restart", changed.join(", ")) };
        println!("wgd-cp: {what}");
        return Ok((what, String::new()));
    }
    if !changed.is_empty() && server::busy(ctx)? {
        bail!("wgd-cp is running a task (a deploy, a change from the pages): try again in a few minutes");
    }
    if new_bin {
        server::install_binary(ctx, &bin)?;
    }
    if new_toml {
        server::write_toml(ctx, &toml)?;
    }
    if new_unit {
        server::write_unit(ctx, &unit)?;
    }
    server::push_stack(ctx)?;
    if changed.is_empty() {
        println!("wgd-cp: unchanged");
        server::wait_health(ctx, 5)?;
        return Ok(("unchanged".into(), "/health".into()));
    }
    server::restart(ctx)?;
    Ok((format!("installed {}, restarted", changed.join(", ")), "/health".into()))
}

/// What a step is deployed from, here: a step whose stamp (on the server,
/// written once it passed) is the same is skipped by `release` (its checks
/// still run); `eager-release` does it anyway.
struct Inputs {
    /// The server's platform (the images' tags).
    platform: String,
    /// stack/ and wagudesk.toml, committed and not.
    sources: String,
    /// The wgd the server runs once step 1 passed (it renders the stacks).
    wgd: String,
    eager: bool,
    dry_run: bool,
}

fn stamp(parts: &[&str]) -> String {
    use sha2::Digest;
    let mut h = sha2::Sha256::new();
    for p in parts {
        h.update(p.as_bytes());
        h.update(b"\0");
    }
    hex::encode(h.finalize())
}

fn stamp_path(ctx: &Ctx, what: Option<&str>) -> String {
    let root = ctx.cfg.deploy.cp_root.trim_end_matches('/');
    match what {
        Some(id) => format!("{root}/.data/customers/{id}/release.stamp"),
        None => format!("{root}/.data/release-auth.stamp"),
    }
}

fn read_stamp(ctx: &Ctx, path: &str) -> Result<String> {
    Ok(run_out(ssh(ctx, &format!("cat '{path}' 2>/dev/null || true")))?.trim().to_string())
}

fn write_stamp(ctx: &Ctx, path: &str, v: &str) -> Result<()> {
    crate::util::run(ssh(ctx, &format!("printf '%s\\n' '{v}' > '{path}.tmp' && mv '{path}.tmp' '{path}'")))
}

fn refs_text(refs: &[crate::images::Ref]) -> String {
    refs.iter().map(|r| r.reference.as_str()).collect::<Vec<_>>().join(" ")
}

/// Step 2b ([docs] enabled): the documentation site, built and shipped
/// unless docs/ and docs-site/ are as at the last release (cp/src/docs.rs).
fn docs(ctx: &Ctx, inp: &Inputs) -> Result<(String, String)> {
    let st = crate::images::sources_hash(ctx, &["docs", "docs-site"])?;
    let path = format!("{}/.data/release-docs.stamp", ctx.cfg.deploy.cp_root.trim_end_matches('/'));
    let same = !inp.eager && read_stamp(ctx, &path)? == st;
    if inp.dry_run {
        return Ok((if same { "unchanged: would skip" } else { "would build and publish" }.into(), crate::docs::url(ctx)));
    }
    if same {
        let code = wait_status(&crate::docs::url(ctx), 30, |c| c == 200).context("the documentation site")?;
        return Ok(("unchanged, skipped".into(), format!("{} {code}", crate::docs::url(ctx))));
    }
    let done = crate::docs::publish(ctx, false)?;
    write_stamp(ctx, &path, &st)?;
    Ok(("published".into(), done))
}

/// Step 2: wgd-auth up (unless as at the last release), and answering.
fn auth(ctx: &Ctx, inp: &Inputs, teams: &[String]) -> Result<(String, String)> {
    let base = ctx.auth_url();
    let mut names: Vec<&str> = crate::images::AUTH.to_vec();
    if ctx.llm_central() {
        names.extend(crate::images::LLM);
    }
    let refs = crate::images::refs(ctx, &inp.platform, &names)?;
    // The teams: wgd-auth joins their networks.
    let st = stamp(&[&refs_text(&refs), &inp.sources, &inp.wgd, &teams.join(",")]);
    let path = stamp_path(ctx, None);
    let same = !inp.eager && read_stamp(ctx, &path)? == st;
    if inp.dry_run {
        let what = if same { "unchanged: would skip auth up" } else { "would run auth up" };
        println!("{what}; then check {base}/login and {base}/health/cp");
        return Ok((what.into(), String::new()));
    }
    if same {
        println!("wgd-auth: as at the last release ({}): auth up skipped, checked", refs_text(&refs));
    } else {
        crate::auth::up(ctx, true)?;
    }
    wait_status(&format!("{base}/login"), 90, |c| c == 200).context("wgd-auth's sign-in page")?;
    // Before this release's wgd-auth, /health/cp did not exist: 404 is a
    // failure here too (the new image is what should be running).
    wait_status(&format!("{base}/health/cp"), 30, |c| c == 200).context("wgd-auth reaching wgd-cp (/health/cp)")?;
    if !same {
        write_stamp(ctx, &path, &st)?;
    }
    Ok((if same { "unchanged, skipped" } else { "auth up" }.into(), "/login 200, /health/cp 200".into()))
}

/// Step 3, for one team: deployed (unless as at the last release), checked.
fn team(ctx: &Ctx, id: &str, inp: &Inputs, refs: &str) -> Result<(String, String)> {
    let ws = format!("{}/.data/customers/{id}/ws", ctx.cfg.deploy.cp_root.trim_end_matches('/'));
    if !inp.dry_run {
        // Its workspace as on GitHub (a change pushed there is a change).
        crate::util::run(ssh(ctx, &format!("wgd pull {id}")))?;
    }
    let head = run_out(ssh(ctx, &format!("git -C '{ws}' rev-parse HEAD 2>/dev/null || true")))?.trim().to_string();
    let st = stamp(&[refs, &inp.sources, &inp.wgd, &head]);
    let path = stamp_path(ctx, Some(id));
    let same = !inp.eager && read_stamp(ctx, &path)? == st;
    if inp.dry_run {
        let what = if same { "unchanged: would skip" } else { "would deploy" };
        println!("{id}: {what} (workspace {}, not pulled); then check its containers, its agent, {} and {}", &head[..head.len().min(7)], ctx.site_url(id), ctx.chat_url(id));
        return Ok((what.into(), String::new()));
    }
    if same {
        println!("{id}: as at the last release (workspace {}): deploy skipped, checked", &head[..head.len().min(7)]);
    } else {
        crate::team::forward_deploy(ctx, id)?;
    }
    let n = wait_team(ctx, id, if same { 20 } else { 180 })?;
    let site = wait_status(&ctx.site_url(id), 60, |c| (1..500).contains(&c)).context("the site")?;
    let chat = wait_status(&ctx.chat_url(id), 60, |c| (1..500).contains(&c)).context("the chat")?;
    if !same {
        write_stamp(ctx, &path, &st)?;
    }
    Ok((if same { "unchanged, skipped" } else { "deployed" }.into(), format!("{n} containers running, agent ready, site {site}, chat {chat}")))
}

pub fn release(ctx: &Ctx, teams: &[String], dry_run: bool, eager: bool) -> Result<()> {
    if ctx.cfg.server.local || !ctx.cfg.deploy.cp {
        bail!("wgd release runs on the operator's machine, with [deploy] cp = true");
    }
    let t0 = Instant::now();
    let there = deployed(ctx)?;
    let ids: Vec<String> = if teams.is_empty() {
        there.clone()
    } else {
        for t in teams {
            if !there.contains(t) {
                bail!("{t}: not deployed on the server (deployed: {}); a first deploy is `wgd deploy {t}`", there.join(", "));
            }
        }
        teams.to_vec()
    };
    println!("{}release{}: wgd-cp, wgd-auth, then {}", if eager { "eager " } else { "" }, if dry_run { " (dry run: nothing changes on the server)" } else { "" }, if ids.is_empty() { "no team".into() } else { ids.join(", ") });
    let mut rep = Report::default();
    let r = (|| -> Result<()> {
        let mut wgd = String::new();
        rep.step("wgd-cp", || cp(ctx, dry_run, eager, &mut wgd))?;
        // The merged configuration (product + deployment).
        let toml = ctx.toml.as_bytes().to_vec();
        let inp = Inputs {
            platform: crate::images::server_target(ctx)?.platform,
            sources: stamp(&[&crate::images::sources_hash(ctx, &["stack"])?, &String::from_utf8_lossy(&toml)]),
            wgd,
            eager,
            dry_run,
        };
        rep.step("wgd-auth", || auth(ctx, &inp, &there))?;
        if ctx.cfg.docs.enabled {
            rep.step("docs", || docs(ctx, &inp))?;
        }
        let refs = refs_text(&crate::images::refs(ctx, &inp.platform, crate::images::CUSTOMER)?);
        for id in &ids {
            rep.step(id, || team(ctx, id, &inp, &refs))?;
        }
        Ok(())
    })();
    rep.print(t0.elapsed().as_secs_f64());
    if r.is_err() {
        let left: Vec<&str> = std::iter::once("wgd-cp")
            .chain(std::iter::once("wgd-auth"))
            .chain(ctx.cfg.docs.enabled.then_some("docs"))
            .chain(ids.iter().map(|s| s.as_str()))
            .filter(|n| !rep.0.iter().any(|s| s.name == *n))
            .collect();
        if !left.is_empty() {
            println!("not done: {}", left.join(", "));
        }
    }
    r
}
