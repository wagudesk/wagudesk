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

/// A script on the server: over SSH, or here in server mode (this machine
/// is the server).
fn ssh(ctx: &Ctx, script: &str) -> Cmd {
    if ctx.cfg.server.local {
        return Cmd::new("sh").args(["-c", script]);
    }
    Cmd::new("ssh").args(["-o", "BatchMode=yes", &ctx.cfg.deploy.ssh, script])
}

/// wgd-cp's root on the server. In server mode the release's checkout,
/// whose .data and wagudesk.toml are wgd-cp's own (links).
fn cp_root(ctx: &Ctx) -> String {
    if ctx.cfg.server.local {
        return ctx.root.display().to_string();
    }
    ctx.cfg.deploy.cp_root.trim_end_matches('/').to_string()
}

/// The teams deployed on the server (wgd-cp's .data/customers/<id>/deployed).
fn deployed(ctx: &Ctx) -> Result<Vec<String>> {
    let out = run_out(ssh(
        ctx,
        &format!("cd {}/.data/customers 2>/dev/null && for d in */; do [ -e \"$d/deployed\" ] && echo \"${{d%/}}\"; done; true", cp_root(ctx)),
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
    let root = cp_root(ctx);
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
    let path = format!("{}/.data/release-docs.stamp", cp_root(ctx));
    let same = !inp.eager && read_stamp(ctx, &path)? == st;
    if inp.dry_run {
        return Ok((if same { "unchanged: would skip" } else { "would build and publish" }.into(), crate::docs::url(ctx)));
    }
    if same {
        let code = wait_status(&crate::docs::url(ctx), 30, |c| c == 200).context("the documentation site")?;
        return Ok(("unchanged, skipped".into(), format!("{} {code}", crate::docs::url(ctx))));
    }
    // Server mode: the site is built with npm, which the server may not have.
    if ctx.cfg.server.local && run_out(Cmd::new("sh").args(["-c", "command -v npm"]).quiet_stderr()).is_err() {
        return Ok(("not built: no npm on the server (`wgd docs` from the operator's machine)".into(), String::new()));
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
    let ws = format!("{}/.data/customers/{id}/ws", cp_root(ctx));
    if !inp.dry_run {
        // Its workspace as on GitHub (a change pushed there is a change).
        if ctx.cfg.server.local {
            crate::util::run(Cmd::new("git").arg("-C").arg(&ws).args(["pull", "--ff-only", "--quiet"]).gh_auth(&ctx.gh()?))?;
        } else {
            crate::util::run(ssh(ctx, &format!("wgd pull {id}")))?;
        }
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
    } else if ctx.cfg.server.local {
        // Server mode: the images built in this Docker (once: a later team
        // finds them), then the deploy itself, here.
        let refs = crate::images::refs(ctx, &inp.platform, crate::images::CUSTOMER)?;
        crate::images::build(ctx, &inp.platform, &refs)?;
        let images: Vec<String> = crate::images::env(&refs).into_iter().map(|(k, v)| format!("{k}={v}")).collect();
        crate::remote::deploy(ctx, id, false, false, Some(&images.join(",")))?;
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
    if ctx.cfg.server.local {
        bail!("on the server, a release is the CI runner's: `wgd release --server --commit <sha> --run <id>` through {HELPER} (docs/developers/self-development.md); else from the operator's machine");
    }
    if !ctx.cfg.deploy.cp {
        bail!("wgd release runs on the operator's machine, with [deploy] cp = true");
    }
    steps(ctx, teams, dry_run, eager)
}

/// The steps, in order, stopping at the first failure, then the summary:
/// from the operator's machine, or in server mode (`ctx` the checkout).
fn steps(ctx: &Ctx, teams: &[String], dry_run: bool, eager: bool) -> Result<()> {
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
        if ctx.cfg.server.local {
            rep.step("wgd-cp", || server_cp(ctx, eager, &mut wgd))?;
        } else {
            rep.step("wgd-cp", || cp(ctx, dry_run, eager, &mut wgd))?;
        }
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

// ---------- server mode: the CI runner's release (docs/developers/self-development.md, Lot 4) ----------
//
// `.github/workflows/release.yml` runs on the self-hosted runner of the
// production server, under its own Unix user, which may run one command
// as wgd-cp's user (one sudoers line, `wgd server install release`):
//
//     sudo -n -u <wgd-cp's user> /usr/local/lib/wagudesk/wgd-release <commit> <run id>
//
// That helper (root-owned, it checks its two arguments) runs the wgd
// installed for wgd-cp, never one the runner built: `wgd release --server
// --commit <c> --run <id>`, which
//
// 1. refuses unless GitHub (the server's token, [github] token_gopass)
//    says the run is in progress, of .github/workflows/release.yml, on
//    main, dispatched by hand, named `release <commit>`: a job of any other
//    workflow (the CI of a branch) cannot release through it;
// 2. fetches the repository ([release] repo, default <org>/wagudesk) into
//    <wgd-cp's root>/.data/release/src, refuses a commit that is not on
//    origin/main, checks it out (its .data and wagudesk.toml: links to
//    wgd-cp's own, so the state and the config are the server's);
// 3. runs the steps from that checkout, as from the operator's machine:
//    wgd-cp (wgd built in this Docker, installed with `sudo -n install`
//    and wgd-cp restarted only when it differs, never during a task; its
//    stack/ copied; wagudesk.toml and the unit are the operator's, not
//    touched), wgd-auth, the docs (when npm is there), each deployed team,
//    each checked, stopping at the first failure, with the same summary.
//    The images are built in this Docker; nothing is shipped.
//
// The secrets are the server vault's ([server] vault, identity), read by
// wgd-cp's user as wgd-cp does: the runner's user never reads them.

/// The helper the runner's user may run (sudoers), as wgd-cp's user.
pub const HELPER: &str = "/usr/local/lib/wagudesk/wgd-release";
const WORKFLOW_PATH: &str = ".github/workflows/release.yml";

static SERVER: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// A server-mode release is running in this process (docs.rs allows its build).
pub fn server_mode() -> bool {
    SERVER.load(std::sync::atomic::Ordering::Relaxed)
}

/// `[release]` in wagudesk.toml (read here: nothing else needs it).
#[derive(serde::Deserialize, Default)]
struct ReleaseCfg {
    /// owner/name of wagudesk's repository (default <[github] org>/wagudesk).
    repo: Option<String>,
    /// The CI runner's Unix user (`wgd server install release`; default gh-runner, the user `wgd ci install` makes: cp/src/ci.rs).
    runner_user: Option<String>,
}

fn release_cfg(ctx: &Ctx) -> ReleaseCfg {
    #[derive(serde::Deserialize, Default)]
    struct F {
        #[serde(default)]
        release: Option<ReleaseCfg>,
    }
    std::fs::read_to_string(ctx.root.join("wagudesk.toml")).ok().and_then(|t| toml::from_str::<F>(&t).ok()).and_then(|f| f.release).unwrap_or_default()
}

fn gh_name(s: &str) -> bool {
    !s.is_empty() && s.len() <= 100 && s != "." && s != ".." && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
}

fn release_repo(ctx: &Ctx) -> Result<String> {
    let r = release_cfg(ctx).repo.unwrap_or_else(|| format!("{}/wagudesk", ctx.cfg.github.org));
    if !r.split_once('/').is_some_and(|(o, n)| gh_name(o) && gh_name(n)) {
        bail!("[release] repo: owner/name, not {r:?}");
    }
    Ok(r)
}

pub fn valid_commit(c: &str) -> bool {
    c.len() == 40 && c.chars().all(|x| x.is_ascii_digit() || ('a'..='f').contains(&x))
}

/// Where the binary wgd-cp runs is (WGD_SERVER_LIB: the tests' directory).
fn lib_dir() -> String {
    std::env::var("WGD_SERVER_LIB").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "/usr/local/lib/wagudesk".into())
}

/// Why this run may not release this commit (None: it may).
pub fn run_refusal(run: &serde_json::Value, commit: &str) -> Option<String> {
    let s = |k: &str| run.get(k).and_then(|v| v.as_str()).unwrap_or("");
    if s("path") != WORKFLOW_PATH {
        return Some(format!("the run is of {:?}, not {WORKFLOW_PATH}", s("path")));
    }
    if s("event") != "workflow_dispatch" {
        return Some(format!("the run was started by {:?}, not by hand (workflow_dispatch)", s("event")));
    }
    if s("head_branch") != "main" {
        return Some(format!("the run is on {:?}, not main", s("head_branch")));
    }
    if s("status") != "in_progress" {
        return Some(format!("the run is {:?}, not in progress", s("status")));
    }
    if s("display_title") != format!("release {commit}") {
        return Some(format!("the run is named {:?}, not \"release {commit}\"", s("display_title")));
    }
    None
}

/// The run is the release workflow's, in progress, for this commit.
fn verify_run(ctx: &Ctx, repo: &str, run: u64, commit: &str) -> Result<()> {
    let gh = ctx.gh().context("the server's GitHub token ([github] token_gopass)")?;
    let v = gh.expect("GET", &format!("/repos/{repo}/actions/runs/{run}"), None, &[200]).context("the workflow run on GitHub")?;
    if let Some(why) = run_refusal(&v, commit) {
        bail!("run {run}: {why}: refused (only the workflow « release » releases)");
    }
    Ok(())
}

/// The repository at `commit` (on origin/main) in <root>/.data/release/src,
/// with wgd-cp's .data and wagudesk.toml linked in.
fn checkout(ctx: &Ctx, repo: &str, commit: &str) -> Result<std::path::PathBuf> {
    let gh = ctx.gh()?;
    let root = std::fs::canonicalize(&ctx.root)?;
    let src = root.join(".data/release/src");
    let base = std::env::var("WGD_GITHUB_GIT").ok().filter(|u| !u.is_empty()).unwrap_or_else(|| "https://github.com".into());
    let url = format!("{base}/{repo}.git");
    let git = |args: &[&str]| Cmd::new("git").arg("-C").arg(&src).args(args.iter().copied()).gh_auth(&gh);
    if !src.join(".git").exists() {
        let _ = std::fs::remove_dir_all(&src);
        std::fs::create_dir_all(&src)?;
        crate::util::run(git(&["init", "-q"]))?;
        crate::util::run(git(&["remote", "add", "origin", &url]))?;
    } else {
        crate::util::run(git(&["remote", "set-url", "origin", &url]))?;
    }
    println!("{repo}: fetch main, {commit}");
    crate::util::run(git(&["fetch", "-q", "origin", "+refs/heads/main:refs/remotes/origin/main"])).context("git fetch")?;
    if crate::util::run(git(&["merge-base", "--is-ancestor", commit, "refs/remotes/origin/main"]).quiet_stderr()).is_err() {
        bail!("{commit}: not on main of {repo}: refused");
    }
    crate::util::run(git(&["checkout", "-q", "--force", "--detach", commit]))?;
    // Untracked files go (ignored ones stay: target/, node_modules: the caches).
    crate::util::run(git(&["clean", "-fdq"]))?;
    for (link, to) in [(".data", root.join(".data")), ("wagudesk.toml", root.join("wagudesk.toml"))] {
        let p = src.join(link);
        let _ = std::fs::remove_file(&p);
        std::os::unix::fs::symlink(&to, &p).with_context(|| format!("link {}", p.display()))?;
    }
    Ok(src)
}

/// One release at a time on this server (GitHub's concurrency group is the
/// first lock; this one holds even outside it).
struct Lock(std::path::PathBuf);

impl Lock {
    fn take(ctx: &Ctx) -> Result<Self> {
        let p = ctx.root.join(".data/release.lock");
        std::fs::create_dir_all(ctx.root.join(".data"))?;
        if let Ok(pid) = std::fs::read_to_string(&p) {
            let pid = pid.trim();
            if !pid.is_empty() && std::path::Path::new(&format!("/proc/{pid}")).exists() {
                bail!("a release is running on this server (process {pid}): one at a time");
            }
            let _ = std::fs::remove_file(&p);
        }
        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(&p).context("a release is starting on this server: one at a time")?;
        std::io::Write::write_all(&mut f, std::process::id().to_string().as_bytes())?;
        Ok(Lock(p))
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// wgd-cp is running a task (a `wgd` under it): not restarted now.
fn busy_here() -> Result<bool> {
    let out = run_out(Cmd::new("sh").args(["-c", "p=$(systemctl show -p MainPID --value wgd-cp 2>/dev/null); [ \"${p:-0}\" != 0 ] && pgrep -P \"$p\" || true"]))?;
    Ok(!out.trim().is_empty())
}

fn wait_health_here(ctx: &Ctx, secs: u64) -> Result<()> {
    wait_status(&format!("http://{}/health", ctx.cfg.server.listen), secs, |c| c == 200).context("wgd-cp's /health")?;
    Ok(())
}

/// Step 1 in server mode: wgd built in this Docker from the checkout,
/// installed and wgd-cp restarted when it differs; its stack/ copied.
fn server_cp(ctx: &Ctx, eager: bool, sha: &mut String) -> Result<(String, String)> {
    let bin = server::build_binary(ctx)?;
    *sha = server::sha256(&bin)?;
    let installed = format!("{}/wgd", lib_dir());
    let new_bin = eager || server::sha256(std::path::Path::new(&installed)).unwrap_or_default() != *sha;
    // wgd-cp's root (wagudesk.toml is a link to it): its stack/, what its deploys use.
    let cp_root = std::fs::canonicalize(ctx.root.join("wagudesk.toml"))?.parent().map(|p| p.to_path_buf()).context("wgd-cp's root")?;
    println!("stack/ to {}/stack", cp_root.display());
    crate::util::run(Cmd::new("rsync").args(["-a", "--delete", "--exclude", "target/"]).arg(ctx.root.join("stack")).arg(format!("{}/", cp_root.display())))?;
    if !new_bin {
        println!("wgd-cp: unchanged");
        wait_health_here(ctx, 5)?;
        return Ok(("unchanged (wagudesk.toml and unit: the operator's)".into(), "/health".into()));
    }
    if busy_here()? {
        bail!("wgd-cp is running a task (a deploy, a change from the pages): try again in a few minutes");
    }
    println!("wgd-cp: install {installed}, restart, wait for /health");
    crate::util::run(Cmd::new("sudo").args(["-n", "install", "-m", "755"]).arg(&bin).arg(&installed))?;
    crate::util::run(Cmd::new("sudo").args(["-n", "systemctl", "restart", "wgd-cp"]))?;
    wait_health_here(ctx, 30)?;
    Ok(("installed binary, restarted (wagudesk.toml and unit: the operator's)".into(), "/health".into()))
}

/// `wgd release --server --commit <sha> --run <id>`: on the server, as
/// wgd-cp's user, through the helper (see above).
pub fn release_server(ctx: &Ctx, commit: &str, run: u64, teams: &[String], eager: bool) -> Result<()> {
    if !ctx.cfg.server.local {
        bail!("--server: on the server itself (the CI runner's workflow « release »); from the operator's machine: wgd release");
    }
    if !valid_commit(commit) {
        bail!("--commit: the full SHA (40 hexadecimal characters, lowercase)");
    }
    let repo = release_repo(ctx)?;
    let _lock = Lock::take(ctx)?;
    println!("release of {repo} at {commit} (workflow run {run}), on this server");
    verify_run(ctx, &repo, run, commit)?;
    let src = checkout(ctx, &repo, commit)?;
    // The server's own wagudesk.toml (linked into the checkout): already the
    // rendered configuration, no deployment to merge here.
    let text = std::fs::read_to_string(src.join("wagudesk.toml"))?;
    let cfg: crate::Config = toml::from_str(&text).context("parse wagudesk.toml")?;
    let sctx = Ctx { root: src, cfg, toml: text, deployment: None };
    SERVER.store(true, std::sync::atomic::Ordering::Relaxed);
    steps(&sctx, teams, false, eager)
}

/// The helper: checks its arguments, runs the installed wgd's server-mode
/// release (never a binary the runner built).
pub fn helper_script() -> String {
    format!(
        "#!/bin/sh\n\
         # {HELPER}: written by `wgd server install release` (cp/src/release.rs).\n\
         # The CI runner's user runs it as wgd-cp's user (sudoers): the release of\n\
         # one commit of main by the workflow « release » in progress.\n\
         set -eu\n\
         [ $# -eq 2 ] || {{ echo 'usage: wgd-release <commit: 40 hex> <run id>' >&2; exit 2; }}\n\
         commit=\"$1\"\n\
         run=\"$2\"\n\
         case \"$commit\" in ''|*[!0-9a-f]*) echo 'commit: 40 hexadecimal characters' >&2; exit 2;; esac\n\
         [ \"${{#commit}}\" -eq 40 ] || {{ echo 'commit: 40 hexadecimal characters' >&2; exit 2; }}\n\
         case \"$run\" in ''|*[!0-9]*) echo 'run: the workflow run id (digits)' >&2; exit 2;; esac\n\
         exec /usr/local/bin/wgd release --server --commit \"$commit\" --run \"$run\"\n"
    )
}

/// The sudoers line: the runner's user runs the helper as wgd-cp's user, nothing else.
pub fn sudoers(runner: &str, cp_user: &str) -> String {
    format!("# Written by `wgd server install release` (cp/src/release.rs).\n{runner} ALL=({cp_user}) NOPASSWD: {HELPER}\n")
}

/// `wgd server install release` (operator, over SSH): the helper and the
/// sudoers line, checked by visudo before it is in place.
pub fn install_helper(ctx: &Ctx, cp_user: &str) -> Result<()> {
    let runner = release_cfg(ctx).runner_user.unwrap_or_else(|| "gh-runner".into());
    if runner.is_empty() || !runner.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)) {
        bail!("[release] runner_user: {runner:?}");
    }
    println!("to {}: {HELPER} (root, 755), /etc/sudoers.d/wgd-release ({runner} → {cp_user}, that command only)", ctx.cfg.deploy.ssh);
    crate::util::run(
        ssh(ctx, &format!("set -e; sudo -n install -d -m 755 /usr/local/lib/wagudesk; sudo -n tee {HELPER}.new >/dev/null; sudo -n chmod 755 {HELPER}.new; sudo -n chown root:root {HELPER}.new; sudo -n mv {HELPER}.new {HELPER}"))
            .stdin(&helper_script()),
    )?;
    crate::util::run(
        ssh(ctx, "set -e; t=$(mktemp); cat > \"$t\"; sudo -n visudo -cqf \"$t\"; sudo -n install -m 440 -o root -g root \"$t\" /etc/sudoers.d/wgd-release; rm -f \"$t\"")
            .stdin(&sudoers(&runner, cp_user)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn runs_checked() {
        let c = "0123456789abcdef0123456789abcdef01234567";
        let ok = json!({"path": ".github/workflows/release.yml", "event": "workflow_dispatch", "head_branch": "main", "status": "in_progress", "display_title": format!("release {c}")});
        assert_eq!(run_refusal(&ok, c), None);
        let mut ci = ok.clone();
        ci["path"] = json!(".github/workflows/ci.yml");
        assert!(run_refusal(&ci, c).is_some_and(|w| w.contains("ci.yml")));
        let mut done = ok.clone();
        done["status"] = json!("completed");
        assert!(run_refusal(&done, c).is_some());
        let mut branch = ok.clone();
        branch["head_branch"] = json!("wagu/x");
        assert!(run_refusal(&branch, c).is_some());
        assert!(run_refusal(&ok, &c.replace('0', "1")).is_some_and(|w| w.contains("named")));
        assert!(valid_commit(c) && !valid_commit("main") && !valid_commit(&c.to_uppercase()));
    }

    #[test]
    fn helper_and_sudoers() {
        let h = helper_script();
        assert!(h.starts_with("#!/bin/sh\n") && h.contains("exec /usr/local/bin/wgd release --server --commit \"$commit\" --run \"$run\""));
        assert!(h.contains("*[!0-9a-f]*") && h.contains("*[!0-9]*") && h.contains("[ $# -eq 2 ]"));
        assert_eq!(sudoers("wgd-runner", "deploy").lines().nth(1), Some("wgd-runner ALL=(deploy) NOPASSWD: /usr/local/lib/wagudesk/wgd-release"));
    }
}
