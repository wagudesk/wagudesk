//! The CI runner on the server (docs/developers/self-development.md, Lot 2):
//! `wgd ci install | status | remove`, by the operator, once.
//!
//! The official GitHub Actions runner (linux-x64, version and SHA-256 pinned
//! below) under its own Unix user `gh-runner` (groups docker and nix-users
//! when they exist), in /opt/gh-runner, registered to `<[github] org>/wagudesk`
//! with the label `wagudesk` (GitHub adds `self-hosted`, `Linux`, `X64`), run
//! by the systemd unit `gh-runner` with caps that keep production first
//! (CPUQuota=200%, MemoryMax=2G, MemorySwapMax=2G, CPUWeight=20,
//! IOWeight=20, Nice=10). One runner: one job at a time.
//!
//! The registration and removal tokens come from the GitHub API with the
//! operator's token ([github] token_gopass: Administration: write on the
//! repository); they reach the server over SSH stdin and config.sh through
//! its environment (ACTIONS_RUNNER_INPUT_TOKEN), never a command line or a
//! log. Over SSH from the operator's machine, or here when this machine is
//! the server ([server] local).
//!
//! Test hooks (tests/cp.mjs): WGD_CI_PREFIX (a directory standing for `/`
//! for the runner's folder and unit file), WGD_CI_RUNNER_URL with
//! WGD_CI_RUNNER_SHA256 (another tarball; both or neither).

use anyhow::{bail, Context, Result};
use serde_json::Value;

use crate::remote::ssh;
use crate::util::{run, run_out};
use crate::Ctx;

pub const RUNNER_VERSION: &str = "2.339.1";
pub const RUNNER_SHA256: &str = "54f810059f43463d2caf9d57fec2fc04fab8f57fd207c6d77be57ff7f07ba11f";
/// The repository the runner serves, in [github] org.
pub const REPO: &str = "wagudesk";
const USER: &str = "gh-runner";
const UNIT: &str = "gh-runner";
/// The runner's name on GitHub.
pub const NAME: &str = "wagudesk-server";
/// Added to GitHub's default labels (self-hosted, Linux, X64).
pub const LABEL: &str = "wagudesk";

fn prefix() -> String {
    std::env::var("WGD_CI_PREFIX").unwrap_or_default().trim_end_matches('/').to_string()
}
fn dir() -> String {
    format!("{}/opt/gh-runner", prefix())
}
fn unit_path() -> String {
    format!("{}/etc/systemd/system/{UNIT}.service", prefix())
}

/// The tarball's URL and SHA-256: the pinned release, or the test's.
fn tarball() -> Result<(String, String)> {
    let url = std::env::var("WGD_CI_RUNNER_URL").unwrap_or_default();
    let sha = std::env::var("WGD_CI_RUNNER_SHA256").unwrap_or_default();
    match (url.is_empty(), sha.is_empty()) {
        (true, true) => Ok((
            format!("https://github.com/actions/runner/releases/download/v{RUNNER_VERSION}/actions-runner-linux-x64-{RUNNER_VERSION}.tar.gz"),
            RUNNER_SHA256.to_string(),
        )),
        (false, false) => Ok((url, sha)),
        _ => bail!("WGD_CI_RUNNER_URL and WGD_CI_RUNNER_SHA256 go together"),
    }
}

/// Single-quoted for sh.
fn q(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

fn repo_url(ctx: &Ctx) -> String {
    format!("{}/{}/{REPO}", crate::gh::web(), ctx.cfg.github.org)
}

/// The systemd unit.
pub fn unit(ctx: &Ctx) -> String {
    let d = dir();
    format!(
        "[Unit]
Description=GitHub Actions runner for {org}/{REPO} (wgd ci, cp/src/ci.rs)
After=network-online.target docker.service
Wants=network-online.target

[Service]
User={USER}
WorkingDirectory={d}
ExecStart={d}/run.sh
Environment=PATH=/nix/var/nix/profiles/default/bin:/usr/local/bin:/usr/bin:/bin
Restart=always
RestartSec=10
KillMode=process
KillSignal=SIGTERM
TimeoutStopSec=5min
# Production first: 2 CPUs, 2 GiB, low CPU and I/O weight.
CPUQuota=200%
MemoryMax=2G
MemorySwapMax=2G
CPUWeight=20
IOWeight=20
Nice=10

[Install]
WantedBy=multi-user.target
",
        org = ctx.cfg.github.org
    )
}

/// The install script (the token on its stdin's first line).
fn install_script(ctx: &Ctx) -> Result<String> {
    let (url, sha) = tarball()?;
    let d = dir();
    let u = unit_path();
    Ok(format!(
        r#"set -eu
IFS= read -r T
D={d}; U={u}
[ "$(uname -m)" = x86_64 ] || {{ echo "the runner is installed for linux-x64 only (here: $(uname -m))" >&2; exit 1; }}
if ! id -u {USER} >/dev/null 2>&1; then sudo -n useradd --system --create-home --home-dir /var/lib/{USER} --shell /bin/bash {USER}; echo "user {USER}: created"; fi
for g in docker nix-users; do if getent group $g >/dev/null; then sudo -n usermod -aG $g {USER}; fi; done
sudo -n mkdir -p "$D"; sudo -n chown {USER}: "$D"; sudo -n chmod 750 "$D"
if [ "$(sudo -n cat "$D/.wgd-version" 2>/dev/null || true)" != {ver} ]; then
  t=$(mktemp -d); chmod 755 "$t"
  curl -fsSL -o "$t/runner.tgz" {url}
  echo {sha}"  $t/runner.tgz" | sha256sum -c --quiet - || {{ rm -rf "$t"; echo "runner tarball: checksum mismatch (expected {sha})" >&2; exit 1; }}
  chmod 644 "$t/runner.tgz"
  sudo -n -u {USER} tar -xzf "$t/runner.tgz" -C "$D"
  rm -rf "$t"
  echo {ver} | sudo -n -u {USER} tee "$D/.wgd-version" >/dev/null
  echo "runner {ver}: installed in $D"
else
  echo "runner {ver}: already in $D"
fi
if sudo -n test -f "$D/.runner"; then
  echo "registration: already done (wgd ci remove first to register again)"
else
  printf '%s\n' "$T" | sudo -n -u {USER} sh -c 'IFS= read -r t; export ACTIONS_RUNNER_INPUT_TOKEN="$t"; cd "$1" && exec ./config.sh --unattended --url "$2" --name "$3" --labels "$4" --work _work --replace' sh "$D" {repo} {name} {label} >/dev/null
  echo "registration: {name} on {repo}"
fi
unset T
sudo -n mkdir -p "$(dirname "$U")"
sudo -n tee "$U" >/dev/null <<'WGD_UNIT'
{unit}WGD_UNIT
sudo -n systemctl daemon-reload
sudo -n systemctl enable --quiet {UNIT}
sudo -n systemctl restart {UNIT}
echo "systemd unit {UNIT}: $(systemctl is-active {UNIT} || true)"
"#,
        d = q(&d),
        u = q(&u),
        ver = q(RUNNER_VERSION),
        url = q(&url),
        sha = q(&sha),
        repo = q(&repo_url(ctx)),
        name = q(NAME),
        label = q(LABEL),
        unit = unit(ctx),
    ))
}

pub fn install(ctx: &Ctx) -> Result<()> {
    let gh = ctx.gh()?;
    println!("CI runner {RUNNER_VERSION} for {}/{REPO} on {}", gh.org, where_(ctx));
    let script = install_script(ctx)?;
    let token = gh.runner_token(REPO, "registration-token")?;
    run(ssh(ctx, &script).stdin(&format!("{token}\n")))
}

fn where_(ctx: &Ctx) -> String {
    if ctx.cfg.server.local {
        "this machine".into()
    } else {
        ctx.cfg.deploy.ssh.clone()
    }
}

pub fn status(ctx: &Ctx) -> Result<()> {
    let d = q(&dir());
    let out = run_out(ssh(
        ctx,
        &format!(
            "echo \"unit: $(systemctl is-active {UNIT} 2>/dev/null || true)\"; \
             systemctl show -p SubState,NRestarts,MemoryCurrent,MemoryMax,CPUQuotaPerSecUSec {UNIT} 2>/dev/null || true; \
             echo \"version: $(sudo -n cat {d}/.wgd-version 2>/dev/null || echo none)\"; \
             echo \"local: $(sudo -n cat {d}/.runner 2>/dev/null | tr -d '\\n' || true)\""
        ),
    ))?;
    println!("CI runner on {}", where_(ctx));
    for line in out.lines() {
        if let Some(j) = line.strip_prefix("local: ") {
            // .runner (not .credentials): the runner's own record of its registration.
            let v: Value = serde_json::from_str(j.trim_start_matches('\u{feff}')).unwrap_or(Value::Null);
            match (v.get("agentName").and_then(Value::as_str), v.get("gitHubUrl").and_then(Value::as_str)) {
                (Some(n), Some(u)) => println!("  configured: {n} for {u}"),
                _ => println!("  configured: no"),
            }
        } else if !line.trim().is_empty() {
            println!("  {line}");
        }
    }
    let gh = ctx.gh()?;
    let runners = gh.runners(REPO)?;
    println!("GitHub, {}/{REPO}: {} runner(s)", gh.org, runners.len());
    for r in &runners {
        let labels: Vec<&str> = r.get("labels").and_then(Value::as_array).into_iter().flatten().filter_map(|l| l.get("name")?.as_str()).collect();
        println!(
            "  {}{}: {}{} [{}]",
            r.get("name").and_then(Value::as_str).unwrap_or("?"),
            if r.get("name").and_then(Value::as_str) == Some(NAME) { " (this one)" } else { "" },
            r.get("status").and_then(Value::as_str).unwrap_or("?"),
            if r.get("busy").and_then(Value::as_bool) == Some(true) { ", busy" } else { "" },
            labels.join(",")
        );
    }
    if !runners.iter().any(|r| r.get("name").and_then(Value::as_str) == Some(NAME)) {
        println!("  {NAME}: not registered");
    }
    Ok(())
}

pub fn remove(ctx: &Ctx) -> Result<()> {
    let gh = ctx.gh()?;
    let token = gh.runner_token(REPO, "remove-token")?;
    let d = q(&dir());
    let u = q(&unit_path());
    println!("CI runner on {}: deregister, remove", where_(ctx));
    run(ssh(
        ctx,
        &format!(
            r#"set -u
IFS= read -r T
D={d}; U={u}
sudo -n systemctl disable --now --quiet {UNIT} 2>/dev/null || true
if sudo -n test -f "$D/.runner"; then
  printf '%s\n' "$T" | sudo -n -u {USER} sh -c 'IFS= read -r t; export ACTIONS_RUNNER_INPUT_TOKEN="$t"; cd "$1" && exec ./config.sh remove' sh "$D" >/dev/null \
    && echo "deregistered" || echo "config.sh remove failed: removed through the API next"
fi
unset T
sudo -n rm -f "$U"; sudo -n systemctl daemon-reload || true
sudo -n rm -rf "$D"
if id -u {USER} >/dev/null 2>&1; then sudo -n userdel -r {USER} 2>/dev/null || sudo -n userdel {USER}; echo "user {USER}: removed"; fi
echo "unit, {dir}: removed"
"#,
            dir = dir(),
        ),
    )
    .stdin(&format!("{token}\n")))?;
    // Still listed (no local config, config.sh failed): removed on GitHub.
    for r in gh.runners(REPO)? {
        if r.get("name").and_then(Value::as_str) == Some(NAME) {
            let id = r.get("id").and_then(Value::as_u64).context("runner without id")?;
            gh.delete_runner(REPO, id)?;
            println!("{NAME}: removed from {}/{REPO} through the API", gh.org);
        }
    }
    Ok(())
}
