//! wgd-cp on the server (docs/CONTROL-PLANE.md §10), one step at a time
//! from the operator's machine (`wgd server install <step>`):
//!
//! - `binary`: wgd built here for the server's platform (cp/Dockerfile,
//!   static musl), installed as /usr/local/lib/wagudesk/wgd with a wrapper
//!   /usr/local/bin/wgd that gives it its root (`--root <cp_root>`: the
//!   commands over SSH start in the home directory); /etc/wagudesk for the
//!   vault's key, owned by the SSH user.
//! - `config`: the server's wagudesk.toml (this one, `[deploy] cp` dropped,
//!   `[server] local, vault, identity` set) and `stack/`, into `cp_root`.
//! - `service`: `wgd serve` as the systemd unit wgd-cp, run by the SSH user
//!   (the same user as the commands over SSH: the files under /opt/wagudesk
//!   keep one owner).
//!
//! Between them, by hand: `ssh <server> wgd secrets init --operator age1…`
//! (the server's key into /etc/wagudesk/vault-key) and `wgd secrets migrate`.

use anyhow::{Context, Result, bail};

use crate::Ctx;
use crate::util::{run, run_out, Cmd};

const LIB: &str = "/usr/local/lib/wagudesk";
const ETC: &str = "/etc/wagudesk";
const UNIT: &str = "wgd-cp";

fn ssh(ctx: &Ctx, script: &str) -> Cmd {
    Cmd::new("ssh").args(["-o", "BatchMode=yes", &ctx.cfg.deploy.ssh, script])
}

/// The user the commands over SSH run as.
fn ssh_user(ctx: &Ctx) -> Result<String> {
    let u = run_out(ssh(ctx, "id -un"))?.trim().to_string();
    if u.is_empty() || !u.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)) {
        bail!("server user: {u:?}");
    }
    Ok(u)
}

/// The server's wagudesk.toml: this machine's, for the server.
pub fn server_toml(ctx: &Ctx) -> Result<String> {
    let text = std::fs::read_to_string(ctx.root.join("wagudesk.toml"))?;
    let mut doc: toml_edit::DocumentMut = text.parse().context("wagudesk.toml")?;
    if let Some(d) = doc.get_mut("deploy").and_then(|d| d.as_table_like_mut()) {
        d.remove("cp");
    }
    let cp_root = ctx.cfg.deploy.cp_root.trim_end_matches('/');
    let mut s = toml_edit::Table::new();
    s.decor_mut().set_prefix("\n# Written by `wgd server install config` (cp/src/server.rs): this is the server.\n");
    s["local"] = toml_edit::value(true);
    s["vault"] = toml_edit::value(format!("{cp_root}/vault"));
    s["identity"] = toml_edit::value(format!("{ETC}/vault-key"));
    s["listen"] = toml_edit::value(ctx.cfg.server.listen.clone());
    s["allow_from"] = toml_edit::value(ctx.cfg.server.allow_from.clone());
    doc["server"] = toml_edit::Item::Table(s);
    Ok(doc.to_string())
}

pub fn unit(user: &str) -> String {
    format!(
        "[Unit]
Description=wgd-cp: wagudesk's control plane API for wgd-auth's pages (cp/src/serve.rs)
After=docker.service network-online.target
Wants=network-online.target docker.service

[Service]
User={user}
ExecStart=/usr/local/bin/wgd serve
Restart=on-failure
RestartSec=5
NoNewPrivileges=yes
PrivateTmp=yes
ProtectSystem=full
ProtectKernelTunables=yes
ProtectKernelModules=yes
ProtectControlGroups=yes
RestrictSUIDSGID=yes
LockPersonality=yes

[Install]
WantedBy=multi-user.target
"
    )
}

fn binary(ctx: &Ctx) -> Result<()> {
    let target = crate::images::server_target(ctx)?;
    let out = ctx.root.join(".data/wgd-server");
    let _ = std::fs::remove_dir_all(&out);
    println!("wgd for {}: build (cp/Dockerfile)", target.platform);
    run(Cmd::new("docker")
        .args(["build", "--platform", &target.platform, "--output"])
        .arg(format!("type=local,dest={}", out.display()))
        .arg(ctx.root.join("cp")))?;
    let bin = out.join("wgd");
    if !bin.exists() {
        bail!("no binary in {}", out.display());
    }
    let user = ssh_user(ctx)?;
    let cp_root = &ctx.cfg.deploy.cp_root;
    println!("to {}: {LIB}/wgd, /usr/local/bin/wgd (--root {cp_root}), {ETC}", ctx.cfg.deploy.ssh);
    run(Cmd::new("scp").args(["-q", "-o", "BatchMode=yes"]).arg(&bin).arg(format!("{}:/tmp/wgd.new", ctx.cfg.deploy.ssh)))?;
    run(ssh(
        ctx,
        &format!(
            "set -e; sudo -n install -d -m 755 {LIB}; sudo -n install -m 755 /tmp/wgd.new {LIB}/wgd; rm -f /tmp/wgd.new; \
             printf '#!/bin/sh\\nexec {LIB}/wgd --root {cp_root} \"$@\"\\n' | sudo -n tee /usr/local/bin/wgd >/dev/null; sudo -n chmod 755 /usr/local/bin/wgd; \
             sudo -n install -d -m 700 -o {user} -g {user} {ETC}; sudo -n install -d -m 755 -o {user} -g {user} {cp_root}; \
             wgd --help | head -1"
        ),
    ))?;
    if ctx.cfg.server.listen.is_empty() {
        bail!("[server] listen is empty");
    }
    Ok(())
}

fn config(ctx: &Ctx) -> Result<()> {
    let cp_root = &ctx.cfg.deploy.cp_root;
    let toml = server_toml(ctx)?;
    println!("{}:{cp_root}/wagudesk.toml ([server] local, vault {cp_root}/vault, identity {ETC}/vault-key)", ctx.cfg.deploy.ssh);
    run(ssh(ctx, &format!("set -e; mkdir -p {cp_root}; umask 077; cat > {cp_root}/wagudesk.toml.tmp && mv {cp_root}/wagudesk.toml.tmp {cp_root}/wagudesk.toml")).stdin(&toml))?;
    println!("stack/ to {cp_root}/stack");
    run(Cmd::new("rsync")
        .args(["-a", "--delete", "--exclude", "target/", "-e", "ssh -o BatchMode=yes"])
        .arg(format!("{}/stack", ctx.root.display()))
        .arg(format!("{}:{cp_root}/", ctx.cfg.deploy.ssh)))?;
    Ok(())
}

fn service(ctx: &Ctx) -> Result<()> {
    let user = ssh_user(ctx)?;
    println!("systemd unit {UNIT} (User={user}): enable, start");
    run(ssh(
        ctx,
        &format!(
            "set -e; sudo -n tee /etc/systemd/system/{UNIT}.service >/dev/null; sudo -n systemctl daemon-reload; \
             sudo -n systemctl enable --quiet {UNIT}; sudo -n systemctl restart {UNIT}; sleep 2; \
             systemctl is-active {UNIT}; curl -s -m 3 http://{}/health || true; echo",
            ctx.cfg.server.listen
        ),
    )
    .stdin(&unit(&user)))
}

pub fn install(ctx: &Ctx, step: &str) -> Result<()> {
    if ctx.cfg.server.local {
        bail!("run it on the operator's machine");
    }
    match step {
        "binary" => binary(ctx),
        "config" => config(ctx),
        "service" => service(ctx),
        "show" => {
            print!("# {}/wagudesk.toml\n{}\n# /etc/systemd/system/{UNIT}.service (User: the SSH user)\n{}", ctx.cfg.deploy.cp_root, server_toml(ctx)?, unit("<ssh user>"));
            Ok(())
        }
        _ => bail!("step: show, binary, config or service"),
    }
}
