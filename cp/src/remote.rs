//! The server ([deploy] in wagudesk.toml): SSH, rsync, the public edge.
//!
//! Layout on the server (`<dir>`):
//!   app/                 stack/ and mcp/ of this repo (build contexts)
//!   customers/<id>/      ws/ (workspace: git clone of ws-<id>, managed by
//!                        mcp-site: never rsynced over), gateway/, mcp/,
//!                        persona/, www/ (live/current, preview/<token>),
//!                        work/ (proposals), git/deploy_key (0600),
//!                        customer.env (0600), secrets.env (0600: LLM key)
//!   edge/Caddyfile       public edge (Let's Encrypt):
//!                        <id>.<domain> -> www/live/current (the site),
//!                        preview-<id>.<domain> -> www/preview/<token>,
//!                        chat-<id>.<domain> -> gateway (WebUI),
//!                        mcp-<id>.<domain> -> mcp-site,
//!                        auth.<domain> -> wgd-auth (sign-in, [auth] mode = "sso")
//!   auth/                wgd-auth: auth.env (0600), users.json (cp/src/auth.rs)
//! Secrets travel over SSH stdin, never on a command line.

use anyhow::{bail, Context, Result};
use std::fs;
use std::net::TcpListener;
use std::os::unix::fs::PermissionsExt;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use crate::util::{gopass_get, gopass_get_full, gopass_put, run, Cmd};
use crate::{read_env_var, Ctx, MIN_PUBLIC_PASSWORD};

pub(crate) fn ssh(ctx: &Ctx, script: &str) -> Cmd {
    Cmd::new("ssh").args(["-o", "BatchMode=yes", &ctx.cfg.deploy.ssh, script])
}

fn rsync(ctx: &Ctx, src: &str, dest_rel: &str, extra: &[&str]) -> Result<()> {
    let dest = format!("{}:{}/{dest_rel}", ctx.cfg.deploy.ssh, ctx.cfg.deploy.dir);
    run(Cmd::new("rsync")
        .args(["-a", "--delete", "-e", "ssh -o BatchMode=yes"])
        .args(extra.iter().copied())
        .arg(src)
        .arg(dest))
}

/// Write a 0600 file on the server from stdin.
pub(crate) fn put_private(ctx: &Ctx, rel: &str, content: &str) -> Result<()> {
    let path = format!("{}/{rel}", ctx.cfg.deploy.dir);
    run(ssh(ctx, &format!("umask 077 && cat > '{path}.tmp' && mv '{path}.tmp' '{path}'")).stdin(content))
}

/// <dir>/<rel> on the server.
pub(crate) fn ensure_dir(ctx: &Ctx, rel: &str) -> Result<()> {
    run(ssh(ctx, &format!("mkdir -p '{}/{rel}'", ctx.cfg.deploy.dir)))
}

/// stack/ and mcp/ of this repo to <dir>/app/ (build contexts).
pub(crate) fn rsync_app(ctx: &Ctx) -> Result<()> {
    rsync(ctx, &format!("{}/stack", ctx.root.display()), "app/", &["--exclude", "target/"])?;
    rsync(ctx, &format!("{}/mcp", ctx.root.display()), "app/", &["--exclude", "target/"])?;
    // wgd-agent and its chat page (built on the server: agent/Dockerfile).
    rsync(ctx, &format!("{}/agent", ctx.root.display()), "app/", &["--exclude", "target/"])?;
    rsync(ctx, &format!("{}/ui", ctx.root.display()), "app/", &["--exclude", "node_modules/", "--exclude", "build/", "--exclude", ".svelte-kit/"])
}

fn remote_cdir(ctx: &Ctx, id: &str) -> String {
    format!("{}/customers/{id}", ctx.cfg.deploy.dir)
}

fn compose_remote(ctx: &Ctx, id: &str, args: &str) -> String {
    let d = &ctx.cfg.deploy.dir;
    format!(
        "cd '{d}/app' && docker compose -p wagudesk-{id} -f stack/compose.yml \
         --env-file '{d}/customers/{id}/customer.env' --env-file '{d}/customers/{id}/secrets.env' {args}"
    )
}

/// The customer's deploy key (write access to ws-<id> only): from gopass,
/// or generated and registered on GitHub the first time.
fn deploy_key(ctx: &Ctx, id: &str) -> Result<String> {
    deploy_key_for(ctx, id, &ctx.secret(id, "deploy-key"), &ctx.repo_name(id))
}

/// A deploy key with write access to one repository of the org (gopass
/// `path`), made and registered the first time.
fn deploy_key_for(ctx: &Ctx, id: &str, path: &str, repo: &str) -> Result<String> {
    let path = path.to_string();
    if let Ok(k) = gopass_get_full(&path) {
        if k.contains("PRIVATE KEY") {
            return Ok(format!("{}\n", k.trim_end()));
        }
    }
    println!("  new deploy key for {}/{repo} (write)", ctx.cfg.github.org);
    // ssh-keygen writes files: a private 0700 directory, removed right after.
    let tmp = ctx.cdir(id).join(".keygen");
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp)?;
    fs::set_permissions(&tmp, fs::Permissions::from_mode(0o700))?;
    let result = (|| -> Result<String> {
        let f = tmp.join("k");
        run(Cmd::new("ssh-keygen")
            .args(["-q", "-t", "ed25519", "-N", "", "-C", &format!("wagudesk mcp-git {id}"), "-f"])
            .arg(&f))?;
        let private = fs::read_to_string(&f)?;
        let public = fs::read_to_string(tmp.join("k.pub"))?;
        ctx.gh()?
            .add_deploy_key(repo, &format!("wagudesk mcp-git ({id})"), &public)
            .context("register the deploy key on GitHub (the token needs Administration: write on the repo)")?;
        gopass_put(&path, &private)?;
        Ok(private)
    })();
    let _ = fs::remove_dir_all(&tmp);
    result
}

/// Customer sites and previews: scripts, styles and fonts from the site itself
/// only (no CDN, no Google Fonts: visitors' IPs stay with the site, GDPR);
/// images may come from https (the sites use photos hosted elsewhere).
/// Inline styles are allowed (theme colour variables), inline scripts not.
const SITE_CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; \
    font-src 'self'; img-src 'self' data: https:; media-src 'self'; connect-src 'self'; frame-src 'none'; \
    object-src 'none'; base-uri 'self'; form-action 'self'; frame-ancestors 'self'";

fn mcp_exec(id: &str, args: &str) -> String {
    format!("docker exec wagudesk-{id}-mcp-site-1 mcp-site {args}")
}

fn git_exec(id: &str, args: &str) -> String {
    format!("docker exec wagudesk-{id}-mcp-git-1 mcp-git {args}")
}

pub fn deploy(ctx: &Ctx, id: &str) -> Result<()> {
    let cf = ctx.customer_file(id)?;
    let sso = ctx.sso(true);
    // A public stack with basic auth: refuse weak gateway passwords before
    // anything moves (sign-in by wgd-auth: no passwords).
    for u in cf.users.iter().filter(|_| !sso) {
        let login = u.login();
        if let Ok(pw) = gopass_get(&ctx.secret(id, &format!("login/{login}"))) {
            if pw.len() < MIN_PUBLIC_PASSWORD {
                bail!("{login}: gateway password < {MIN_PUBLIC_PASSWORD} chars; run `wgd set-password {id} {login} --generate` first");
            }
        }
    }
    let d = &ctx.cfg.deploy.dir;
    let rc = remote_cdir(ctx, id);
    println!("[1/6] directories on {}:{d}", ctx.cfg.deploy.ssh);
    run(ssh(
        ctx,
        &format!(
            "mkdir -p '{d}/app' '{d}/edge' '{rc}/ws' '{rc}/www' '{rc}/work' '{rc}/git' '{rc}/repos' '{rc}/agent' && chmod 700 '{rc}/git' '{rc}/agent' \
             && docker compose version >/dev/null"
        ),
    ))
    .context("ssh/docker compose on the server")?;

    ctx.write_git_config(id)?;
    // The gateway's users and sign-in for this mode (basic or wgd-auth),
    // rsynced below: its Caddyfile imports them.
    crate::render_gateway(ctx, id, &cf.users, true)?;
    println!("[2/6] app (stack/, mcp/) and customer files");
    rsync_app(ctx)?;
    rsync(ctx, &format!("{}/", ctx.gateway_dir(id).display()), &format!("customers/{id}/gateway/"), &[])?;
    rsync(ctx, &format!("{}/", ctx.mcp_dir(id).display()), &format!("customers/{id}/mcp/"), &[])?;
    rsync(ctx, &format!("{}/", ctx.persona_dir(id).display()), &format!("customers/{id}/persona/"), &[])?;

    println!("[3/6] customer.env, secrets.env, deploy key (0600, over ssh stdin)");
    let portable = crate::portable_env(&fs::read_to_string(ctx.env_file(id))?);
    let mut env = ctx.env_with_dirs(&portable, &rc);
    // The LLM slot (wagudesk.toml [llm]); its key in secrets.env.
    for (k, v) in ctx.llm_env(id, true) {
        env.push_str(&format!("{k}={v}\n"));
    }
    // Code workspace settings (module on/off, mcp-vm's address, bridge key).
    for (k, v) in ctx.vm_env(id)? {
        env.push_str(&format!("{k}={v}\n"));
    }
    // Accounting (mcp-compta's address, the Dolibarr URL); its key in secrets.env.
    let (compta, doli_key) = ctx.compta_env(id)?;
    for (k, v) in compta {
        env.push_str(&format!("{k}={v}\n"));
    }
    // Mail (mcp-mail's address); its mailboxes and passwords in secrets.env.
    let (mail, accounts) = ctx.mail_env(id)?;
    for (k, v) in mail {
        env.push_str(&format!("{k}={v}\n"));
    }
    // mcp-llm's address and wgd-llm's URL on this network; its key in secrets.env.
    let (llm_mcp, llm_service_key) = ctx.llm_mcp_env(id, true)?;
    for (k, v) in llm_mcp {
        env.push_str(&format!("{k}={v}\n"));
    }
    // DNS (mcp-dns's address, zones, protected names); its token in secrets.env.
    let (dns, dns_token) = ctx.dns_env(id)?;
    for (k, v) in dns {
        env.push_str(&format!("{k}={v}\n"));
    }
    // Logs to journald when the server's collector reads them ([otel]).
    if ctx.cfg.otel.enabled {
        env.push_str("LOG_DRIVER=journald\n");
    }
    // Sign-in (wgd-auth's address on this network, or basic auth).
    for (k, v) in ctx.auth_env(id, true)? {
        env.push_str(&format!("{k}={v}\n"));
    }
    // wgd-agent at /v2/ (module on/off, the gateway's key; AGENT_DIR is
    // the server's, from env_with_dirs).
    for (k, v) in ctx.agent_env(id)?.into_iter().filter(|(k, _)| *k != "AGENT_DIR") {
        env.push_str(&format!("{k}={v}\n"));
    }
    put_private(ctx, &format!("customers/{id}/customer.env"), &env)?;
    let key = ctx.llm_key(id)?;
    put_private(
        ctx,
        &format!("customers/{id}/secrets.env"),
        &format!("LLM_API_KEY={key}\nDOLIBARR_API_KEY={}\nMAIL_ACCOUNTS={accounts}\nDNS_TOKEN={dns_token}\nWGD_LLM_KEY={llm_service_key}\n", doli_key.unwrap_or_default()),
    )?;
    put_private(ctx, &format!("customers/{id}/git/deploy_key"), &deploy_key(ctx, id)?)?;
    // wgd-agent's members (MCP bearers) and servers.
    ctx.push_agent_files(id)?;
    // The team's other repositories (customer.toml [[git.repos]]): a key each.
    for r in &cf.git.repos {
        let repo = r.github.clone().unwrap_or_else(|| r.name.clone());
        let key = deploy_key_for(ctx, id, &ctx.secret(id, &format!("git/{}/deploy-key", r.name)), &repo)?;
        put_private(ctx, &format!("customers/{id}/git/{}.key", r.name), &key)?;
    }

    println!("[4/6] stack up (build on the server)");
    if ctx.llm_central() {
        // The team in wgd-llm's config, its preset (IronClaw's model) set
        // before IronClaw starts on it.
        crate::llm::central_push(ctx, Some(id)).context("wgd-llm not running? `wgd auth up --remote` first")?;
    }
    // No local edge on the server (127.0.0.1:<port>): the public edge serves.
    run(ssh(ctx, &compose_remote(ctx, id, "up -d --build --quiet-pull --scale edge=0")))?;
    // The gateway's Caddyfile is a single-file bind mount: rsync replaces the
    // file (a new inode), the running container keeps the old one. Restart
    // it when what it reads differs from the deployed file, else reload it
    // (users.caddy, rendered by this deploy, may have changed).
    let d = &ctx.cfg.deploy.dir;
    run(ssh(
        ctx,
        &format!(
            "if {} | cmp -s - '{d}/app/stack/gateway/Caddyfile'; then {} >/dev/null; else echo '  gateway: new Caddyfile, restart'; {}; fi",
            compose_remote(ctx, id, "exec -T gateway cat /etc/caddy/Caddyfile"),
            compose_remote(ctx, id, "exec -T gateway caddy reload --config /etc/caddy/Caddyfile"),
            compose_remote(ctx, id, "restart gateway")
        ),
    ))?;
    fs::write(ctx.cdir(id).join("deployed"), "")?;
    if sso {
        // This customer in wgd-auth's users, wgd-auth on its network.
        crate::auth::push_users(ctx, true)?;
        crate::auth::connect(ctx, id, true).context("wgd-auth not running? `wgd auth up --remote` first")?;
    }
    if ctx.llm_central() {
        crate::llm::central_connect(ctx, id)?;
    }

    println!("[5/6] workspace (git, GitHub) and live site");
    publish_main(ctx, id)?;

    println!("[6/6] public edge");
    push_edge(ctx)?;
    if ctx.cfg.otel.enabled {
        // This customer's gateway among the collector's scrape targets.
        crate::otel::push(ctx, false)?;
    }
    if ctx.cfg.backup.enabled {
        // This customer's public key among the backups' (and the timer).
        crate::backup::install(ctx)?;
    }
    println!(
        "deployed {id}: {} (site), {} (WebUI), {} (MCP)",
        ctx.site_url(id),
        ctx.chat_url(id),
        ctx.mcp_endpoint(id)
    );
    println!("next (first deployment): wgd sync-users {id} --remote && wgd connect-mcp {id} --remote");
    Ok(())
}

/// On the server: mcp-git's repositories up to date with GitHub (pushes
/// publications not saved yet), then main built by mcp-site as the live site.
fn publish_main(ctx: &Ctx, id: &str) -> Result<()> {
    run(ssh(ctx, &format!("{} && {}", git_exec(id, "sync"), mcp_exec(id, "build-live"))))
}

/// Caddyfile for every deployed customer (marker .data/customers/<id>/deployed).
fn render_edge(ctx: &Ctx) -> Result<String> {
    let dom = &ctx.cfg.public.domain;
    let mut s = String::from("# Generated by `wgd deploy`: public edge of the wagudesk server.\n");
    // Imported by a host Caddy: no global options block (only allowed at
    // the top of its own Caddyfile).
    if ctx.cfg.deploy.host_caddy.is_empty() {
        s.push_str("{\n");
        if !ctx.cfg.deploy.acme_email.is_empty() {
            s.push_str(&format!("\temail {}\n", ctx.cfg.deploy.acme_email));
        }
        s.push_str("}\n");
    }
    let mut ids: Vec<String> = fs::read_dir(ctx.customers())?
        .filter_map(|e| e.ok())
        .filter(|e| e.path().join("deployed").exists())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    ids.sort();
    for id in ids {
        let env = ctx.env_file(&id);
        let gw = read_env_var(&env, "GATEWAY_IP")?;
        let mcp = read_env_var(&env, "MCP_IP")?;
        // mcp-vm .13, mcp-compta .14, mcp-git .15, mcp-mail .16, mcp-dns .17, mcp-llm .18 of the customer's network (Ctx::vm_env, Ctx::compta_env).
        let net = gw.rsplit_once('.').map(|(n, _)| n).unwrap_or_default();
        let (vm, compta, git, mail, dns) = (format!("{net}.13"), format!("{net}.14"), format!("{net}.15"), format!("{net}.16"), format!("{net}.17"));
        let llm = format!("{net}.18");
        let www = format!("{}/www", remote_cdir(ctx, &id));
        // Previews: /<token>/ (the link mcp-site gives) stores the token in a
        // cookie and redirects to /, and /<token>/<page> (a link to one page
        // of the preview) to /<page> (never to //host: the page path must
        // not start with / or \); then the build of that token is served
        // at the root, with the same links as the live site. Only 32 hex
        // digits are accepted (no path tricks); unknown token: 404.
        // Both carry SITE_CSP: what the assistant builds stays self-hosted.
        s.push_str(&format!(
            "\n{id}.{dom} {{\n\theader Content-Security-Policy \"{SITE_CSP}\"\n\
             \troot * {www}/live/current\n\tencode gzip\n\tfile_server\n}}\n\
             \npreview-{id}.{dom} {{\n\
             \theader Content-Security-Policy \"{SITE_CSP}\"\n\
             \theader X-Robots-Tag \"noindex, nofollow\"\n\
             \t@enter path_regexp tok ^/([0-9a-f]{{32}})/?$\n\
             \thandle @enter {{\n\
             \t\theader Set-Cookie \"wgd_preview={{re.tok.1}}; Path=/; Secure; HttpOnly; SameSite=Lax\"\n\
             \t\tredir * / 302\n\
             \t}}\n\
             \t@deep path_regexp deep ^/([0-9a-f]{{32}})(/[^/\\\\][^?#]*)$\n\
             \thandle @deep {{\n\
             \t\theader Set-Cookie \"wgd_preview={{re.deep.1}}; Path=/; Secure; HttpOnly; SameSite=Lax\"\n\
             \t\tredir * {{re.deep.2}} 302\n\
             \t}}\n\
             \t@token header_regexp tok Cookie wgd_preview=([0-9a-f]{{32}})\n\
             \thandle @token {{\n\
             \t\theader Cache-Control \"no-store\"\n\
             \t\troot * {www}/preview/{{re.tok.1}}\n\
             \t\tencode gzip\n\
             \t\tfile_server\n\
             \t}}\n\
             \thandle {{\n\
             \t\trespond \"Aperçu introuvable : ouvrez le lien d'aperçu donné par l'assistant.\" 404\n\
             \t}}\n\
             }}\n\
             \nchat-{id}.{dom} {{\n\treverse_proxy {gw}:80\n}}\n\
             \nmcp-{id}.{dom} {{\n\
             \t# Code workspace: only mcp-vm's MCP endpoint is public (its page,\n\
             \t# network and bridge go through the gateway, signed in).\n\
             \thandle_path /vm/* {{\n\
             \t\thandle /mcp {{\n\t\t\treverse_proxy {vm}:8000\n\t\t}}\n\
             \t\thandle {{\n\t\t\trespond 404\n\t\t}}\n\
             \t}}\n\
             \t# Between the stack's servers only (internal key): never from outside.\n\
             \thandle /internal/* {{\n\t\trespond 404\n\t}}\n\
             \t# Accounting: mcp-compta's MCP endpoint (a bearer per user, as /mcp).\n\
             \thandle_path /compta/* {{\n\
             \t\thandle /mcp {{\n\t\t\treverse_proxy {compta}:8000\n\t\t}}\n\
             \t\thandle {{\n\t\t\trespond 404\n\t\t}}\n\
             \t}}\n\
             \t# Mail: mcp-mail's MCP endpoint (a bearer per user, as /mcp).\n\
             \thandle_path /mail/* {{\n\
             \t\thandle /mcp {{\n\t\t\treverse_proxy {mail}:8000\n\t\t}}\n\
             \t\thandle {{\n\t\t\trespond 404\n\t\t}}\n\
             \t}}\n\
             \t# LLM: mcp-llm's MCP endpoint (a bearer per user, as /mcp).\n\
             \thandle_path /llm/* {{\n\
             \t\thandle /mcp {{\n\t\t\treverse_proxy {llm}:8000\n\t\t}}\n\
             \t\thandle {{\n\t\t\trespond 404\n\t\t}}\n\
             \t}}\n\
             \t# DNS: mcp-dns's MCP endpoint (a bearer per user, as /mcp).\n\
             \thandle_path /dns/* {{\n\
             \t\thandle /mcp {{\n\t\t\treverse_proxy {dns}:8000\n\t\t}}\n\
             \t\thandle {{\n\t\t\trespond 404\n\t\t}}\n\
             \t}}\n\
             \t# The code repositories: mcp-git's MCP endpoint (its git over HTTP\n\
             \t# is for the code workspace, inside the stack).\n\
             \thandle_path /git/* {{\n\
             \t\thandle /mcp {{\n\t\t\treverse_proxy {git}:8000\n\t\t}}\n\
             \t\thandle {{\n\t\t\trespond 404\n\t\t}}\n\
             \t}}\n\
             \thandle {{\n\t\treverse_proxy {mcp}:8000\n\t}}\n\
             }}\n"
        ));
    }
    s.push_str(&crate::auth::edge_block(ctx));
    Ok(s)
}

pub(crate) fn push_edge(ctx: &Ctx) -> Result<()> {
    let d = &ctx.cfg.deploy.dir;
    put_private(ctx, "edge/Caddyfile", &render_edge(ctx)?)?;
    let host = &ctx.cfg.deploy.host_caddy;
    if !host.is_empty() {
        // The host Caddy serves other sites: validate first; a failed
        // reload keeps its running config anyway.
        let bin = &ctx.cfg.deploy.caddy_bin;
        return run(ssh(
            ctx,
            &format!(
                "set -e; chmod 644 '{d}/edge/Caddyfile'; \
                 grep -qF 'import {d}/edge/Caddyfile' '{host}' \
                 || {{ echo '{host} does not import {d}/edge/Caddyfile' >&2; exit 1; }}; \
                 out=$('{bin}' validate --config '{host}' --adapter caddyfile 2>&1) \
                 || {{ echo \"$out\" >&2; exit 1; }}; \
                 '{bin}' reload --config '{host}' --adapter caddyfile"
            ),
        ))
        .context("host Caddy edge");
    }
    run(ssh(
        ctx,
        &format!(
            "chmod 644 '{d}/edge/Caddyfile' && cd '{d}/app' && EDGE_DIR='{d}/edge' CUSTOMERS_DIR='{d}/customers' docker compose -f stack/edge-prod/compose.yml up -d --quiet-pull \
             && docker exec wagudesk-edge-caddy-1 caddy reload --config /etc/caddy/Caddyfile"
        ),
    ))
}

/// `wgd site <id>`: pull the workspace from GitHub on the server (changes
/// pushed by hand) and rebuild the live site.
pub fn push_site(ctx: &Ctx, id: &str) -> Result<()> {
    if !ctx.cdir(id).join("deployed").exists() {
        bail!("{id} is not deployed; run `wgd deploy {id}` first");
    }
    publish_main(ctx, id)?;
    println!("site published: {}", ctx.site_url(id));
    Ok(())
}


pub fn push_gateway(ctx: &Ctx, id: &str) -> Result<()> {
    rsync(ctx, &format!("{}/", ctx.gateway_dir(id).display()), &format!("customers/{id}/gateway/"), &[])?;
    run(ssh(ctx, &format!("docker exec wagudesk-{id}-gateway-1 caddy reload --config /etc/caddy/Caddyfile")))
}

/// mcp-site reads users.json on every request: no restart.
pub fn push_mcp_users(ctx: &Ctx, id: &str) -> Result<()> {
    rsync(ctx, &format!("{}/", ctx.mcp_dir(id).display()), &format!("customers/{id}/mcp/"), &[])
}

/// `ssh -N -L 127.0.0.1:<free port>:<ip>:<port>`, closed on drop.
pub struct Tunnel {
    child: Child,
    port: u16,
}

impl Tunnel {
    pub fn open(host: &str, ip: &str, port: u16) -> Result<Self> {
        let local = TcpListener::bind("127.0.0.1:0")?.local_addr()?.port();
        let child = Command::new("ssh")
            .args(["-N", "-o", "BatchMode=yes", "-o", "ExitOnForwardFailure=yes", "-L"])
            .arg(format!("127.0.0.1:{local}:{ip}:{port}"))
            .arg(host)
            .stdin(Stdio::null())
            .spawn()
            .context("ssh tunnel")?;
        let mut t = Tunnel { child, port: local };
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(20) {
            if std::net::TcpStream::connect(("127.0.0.1", local)).is_ok() {
                return Ok(t);
            }
            if let Some(st) = t.child.try_wait()? {
                bail!("ssh tunnel to {host} exited: {st}");
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        let _ = t.child.kill();
        bail!("ssh tunnel to {host} not ready after 20 s")
    }
    pub fn base(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }
}

impl Drop for Tunnel {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub fn push_persona(ctx: &Ctx, id: &str, install: &str) -> Result<()> {
    rsync(ctx, &format!("{}/", ctx.persona_dir(id).display()), &format!("customers/{id}/persona/"), &[])?;
    let quoted = install.replace('\'', "'\\''");
    run(ssh(ctx, &format!("docker exec wagudesk-{id}-ironclaw-1 sh -c '{quoted}'")))
}
