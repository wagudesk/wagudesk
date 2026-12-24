//! The server ([deploy] in wagudesk.toml): SSH, rsync, the public edge.
//!
//! Layout on the server (`<dir>`):
//!   app/stack/           stack/ of this repo: compose files, bind-mounted
//!                        files (gateway, pki, backup scripts). The images
//!                        are built on the operator's machine and shipped
//!                        (cp/src/images.rs); `deploy --remote-build` adds
//!                        the build contexts (app/mcp, app/agent, app/ui).
//!   customers/<id>/      ws/ (workspace: git clone of ws-<id>, managed by
//!                        mcp-site: never rsynced over), gateway/, mcp/,
//!                        persona/, www/ (live/current, preview/<token>),
//!                        work/ (proposals), git/deploy_key (0600),
//!                        customer.env (0600), secrets.env (0600: LLM key)
//!   edge/Caddyfile       public edge (Let's Encrypt):
//!                        <id>.<domain> -> www/live/current (the site),
//!                        preview-<id>.<domain> -> www/preview/<token>,
//!                        chat-<id>.<domain> -> gateway (the chat: wgd-agent),
//!                        auth.<domain> -> wgd-auth (sign-in, [auth] mode = "sso")
//!   auth/                wgd-auth: auth.env (0600), users.json (cp/src/auth.rs)
//! Secrets travel over SSH stdin, never on a command line.

use anyhow::{bail, Context, Result};
use std::fs;
use std::os::unix::fs::PermissionsExt;

use crate::images;
use crate::util::{secret_get, secret_get_full, secret_put, run, Cmd, Phases};
use crate::{read_env_var, Ctx, MIN_PUBLIC_PASSWORD};

/// A script on the server: over SSH, or here when this machine is the
/// server ([server] local, wgd-cp).
pub(crate) fn ssh(ctx: &Ctx, script: &str) -> Cmd {
    if ctx.cfg.server.local {
        return Cmd::new("sh").args(["-c", script]);
    }
    Cmd::new("ssh").args(["-o", "BatchMode=yes", &ctx.cfg.deploy.ssh, script])
}

pub(crate) fn rsync(ctx: &Ctx, src: &str, dest_rel: &str, extra: &[&str]) -> Result<()> {
    if ctx.cfg.server.local {
        let dest = format!("{}/{dest_rel}", ctx.cfg.deploy.dir);
        return run(Cmd::new("rsync").args(["-a", "--delete"]).args(extra.iter().copied()).arg(src).arg(dest));
    }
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

/// Remove <dir>/<rel> on the server (absent: nothing).
pub(crate) fn remove(ctx: &Ctx, rel: &str) -> Result<()> {
    run(ssh(ctx, &format!("rm -f '{}/{rel}'", ctx.cfg.deploy.dir)))
}

/// mcp-git's repositories (git.json) to the server, mcp-git restarted (it
/// reads them at start).
pub(crate) fn push_git(ctx: &Ctx, id: &str) -> Result<()> {
    rsync(ctx, &format!("{}/", ctx.mcp_dir(id).display()), &format!("customers/{id}/mcp/"), &[])?;
    run(ssh(ctx, &compose_remote(ctx, id, "restart mcp-git")))?;
    println!("  {id}: mcp-git restarted (its repositories)");
    Ok(())
}

/// <dir>/<rel> on the server.
pub(crate) fn ensure_dir(ctx: &Ctx, rel: &str) -> Result<()> {
    run(ssh(ctx, &format!("mkdir -p '{}/{rel}'", ctx.cfg.deploy.dir)))
}

/// stack/ of this repo to <dir>/app/ (compose files, bind-mounted files);
/// with `contexts`, the images' build contexts too (`--remote-build`).
pub(crate) fn rsync_app(ctx: &Ctx, contexts: bool) -> Result<()> {
    rsync(ctx, &format!("{}/stack", ctx.root.display()), "app/", &["--exclude", "target/"])?;
    if !contexts {
        return Ok(());
    }
    rsync(ctx, &format!("{}/mcp", ctx.root.display()), "app/", &["--exclude", "target/"])?;
    // wgd-agent and its chat page (build/Dockerfile, shard agent).
    rsync(ctx, &format!("{}/agent", ctx.root.display()), "app/", &["--exclude", "target/"])?;
    rsync(ctx, &format!("{}/ui", ctx.root.display()), "app/", &["--exclude", "node_modules/", "--exclude", "build/", "--exclude", ".svelte-kit/"])
}

fn remote_cdir(ctx: &Ctx, id: &str) -> String {
    format!("{}/customers/{id}", ctx.cfg.deploy.dir)
}

pub(crate) fn compose_remote(ctx: &Ctx, id: &str, args: &str) -> String {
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
    if let Ok(k) = secret_get_full(&path) {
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
        secret_put(&path, &private)?;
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

/// `wgd deploy <id> --dry-run`: nothing remote (no SSH, no gopass, no
/// GitHub): the images built here, the stream that would be shipped made
/// and counted, the server's commands printed.
fn deploy_dry_run(ctx: &Ctx, id: &str) -> Result<()> {
    if let Err(e) = ctx.customer_file(id) {
        println!("  (no customer {id} here: {e:#}; images only)");
    }
    let mut t = Phases::new(4);
    t.next("platform", "the server's platform (dry run: not asked)");
    let target = images::offline_target(ctx)?;
    println!("  platform {}", target.platform);
    let refs = images::refs(ctx, &target.platform, images::CUSTOMER)?;
    t.next("build", "images: build here");
    images::build(ctx, &target.platform, &refs)?;
    t.next("ship", "images: ship (dry run: the stream is made, nothing sent)");
    images::ship(ctx, &target, &refs, true)?;
    t.next("plan", "on the server (not run)");
    println!("  customers/{id}/customer.env gets:");
    for (k, v) in images::env(&refs) {
        println!("    {k}={v}");
    }
    println!("  bash {}/app/stack/pg-rename.sh {id} {} (an older Postgres volume renamed)", ctx.cfg.deploy.dir, remote_cdir(ctx, id));
    println!("  {}", compose_remote(ctx, id, UP_SHIPPED));
    images::prune(ctx, &refs, true)?;
    t.finish();
    Ok(())
}

/// `up` on the server: the images are there (shipped), never built.
const UP_SHIPPED: &str = "up -d --no-build --quiet-pull --remove-orphans --scale edge=0";
/// `--remote-build`: the former way.
const UP_BUILD: &str = "up -d --build --quiet-pull --remove-orphans --scale edge=0";

/// `images`: on the server (wgd-cp), the images the operator's machine
/// built and shipped (`WGD_IMAGE_*=<reference>` …, cp/src/team.rs
/// forward_deploy); else this root's own tags, which must be there.
pub fn deploy(ctx: &Ctx, id: &str, remote_build: bool, dry_run: bool, images: Option<&str>) -> Result<()> {
    if dry_run {
        return deploy_dry_run(ctx, id);
    }
    if ctx.cfg.server.local && remote_build {
        bail!("on the server: no --remote-build (the images are built on the operator's machine)");
    }
    let cf = ctx.customer_file(id)?;
    let sso = ctx.sso(true);
    // A public stack with basic auth: refuse weak gateway passwords before
    // anything moves (sign-in by wgd-auth: no passwords).
    for u in cf.users.iter().filter(|_| !sso) {
        let login = u.login();
        if let Ok(pw) = secret_get(&ctx.secret(id, &format!("login/{login}"))) {
            if pw.len() < MIN_PUBLIC_PASSWORD {
                bail!("{login}: gateway password < {MIN_PUBLIC_PASSWORD} chars; run `wgd set-password {id} {login} --generate` first");
            }
        }
    }
    let d = &ctx.cfg.deploy.dir;
    let rc = remote_cdir(ctx, id);
    let mut t = Phases::new(9);
    t.next("server", &format!("directories on {}:{d}, its Docker", ctx.cfg.deploy.ssh));
    run(ssh(
        ctx,
        &format!(
            "mkdir -p '{d}/app' '{d}/edge' '{rc}/ws' '{rc}/www' '{rc}/work' '{rc}/git' '{rc}/repos' '{rc}/agent' && chmod 700 '{rc}/git' '{rc}/agent' \
             && docker compose version >/dev/null"
        ),
    ))
    .context("ssh/docker compose on the server")?;
    let target = images::server_target(ctx)?;
    println!("  platform {}{}", target.platform, if target.zstd { "" } else { " (no zstd on the server: gzip)" });
    // The image tags (customer.env), also for a build on the server.
    let refs = match images {
        Some(list) => images::refs_from_env(ctx, list, images::CUSTOMER)?,
        None => images::refs(ctx, &target.platform, images::CUSTOMER)?,
    };
    if ctx.cfg.server.local {
        t.next("build", "images: built on the operator's machine");
        t.next("ship", "images: shipped by the operator's machine, checked here");
        images::check_present(ctx, &refs)?;
    } else if remote_build {
        t.next("build", "images: built on the server (--remote-build)");
        t.next("ship", "images: nothing to ship (--remote-build)");
    } else {
        t.next("build", "images: build here");
        images::build(ctx, &target.platform, &refs)?;
        t.next("ship", "images: ship those the server lacks");
        images::ship(ctx, &target, &refs, false)?;
    }

    t.next("files", if remote_build { "app (stack/ and the build contexts) and customer files" } else { "app (stack/) and customer files" });
    ctx.write_git_config(id)?;
    // The gateway's users and sign-in for this mode (basic or wgd-auth),
    // rsynced below: its Caddyfile imports them.
    crate::render_gateway(ctx, id, &cf, true)?;
    // The agent's persona (AGENT.md), rsynced below.
    crate::persona(ctx, id, false)?;
    rsync_app(ctx, remote_build)?;
    rsync(ctx, &format!("{}/", ctx.gateway_dir(id).display()), &format!("customers/{id}/gateway/"), &[])?;
    rsync(ctx, &format!("{}/", ctx.mcp_dir(id).display()), &format!("customers/{id}/mcp/"), &[])?;
    rsync(ctx, &format!("{}/", ctx.persona_dir(id).display()), &format!("customers/{id}/persona/"), &["--delete"])?;

    t.next("env", "customer.env, secrets.env, deploy key (0600, over ssh stdin)");
    let portable = crate::portable_env(&fs::read_to_string(ctx.env_file(id))?);
    let mut env = ctx.env_with_dirs(&portable, &rc);
    // The team's own AI providers: an invalid [llm] deploys nothing.
    ctx.team_llm(id)?;
    // The LLM slot (wagudesk.toml [llm], or the team's providers); its key
    // in secrets.env, the team's providers' keys in llm-keys.env.
    for (k, v) in ctx.llm_env(id, true) {
        env.push_str(&format!("{k}={v}\n"));
    }
    // Code workspace settings (module on/off, mcp-git, the internal key).
    for (k, v) in ctx.vm_env(id)? {
        env.push_str(&format!("{k}={v}\n"));
    }
    // Dictation (module voice, off by default).
    for (k, v) in ctx.voice_env(id) {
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
    // Screenshots (wgd-shot on this network, [modules] shot); its key in secrets.env.
    for (k, v) in ctx.shot_env(id, true)? {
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
    // wgd-agent (the gateway's key; AGENT_DIR is the server's, from
    // env_with_dirs).
    for (k, v) in ctx.agent_env(id)?.into_iter().filter(|(k, _)| *k != "AGENT_DIR") {
        env.push_str(&format!("{k}={v}\n"));
    }
    // The chat's links to the team page and the superadmin page (wgd-auth).
    if sso {
        let supers: Vec<String> = ctx.cfg.auth.superadmins.iter().map(|e| e.trim().to_lowercase()).filter(|e| !e.is_empty() && !e.contains(',')).collect();
        env.push_str(&format!("AGENT_AUTH_URL={}\nAGENT_SUPERADMINS={}\n", ctx.auth_url(), supers.join(",")));
    }
    // The images to run (shipped, or built under these names on the server).
    for (k, v) in images::env(&refs) {
        env.push_str(&format!("{k}={v}\n"));
    }
    put_private(ctx, &format!("customers/{id}/customer.env"), &env)?;
    put_private(ctx, &format!("customers/{id}/secrets.env"), &secrets_env(ctx, id, &Secrets { doli_key, accounts, dns_token, llm_service_key })?)?;
    put_private(ctx, &format!("customers/{id}/llm-keys.env"), &ctx.team_llm_keys(id))?;
    put_private(ctx, &format!("customers/{id}/git/deploy_key"), &deploy_key(ctx, id)?)?;
    // wgd-agent's members (MCP bearers) and servers.
    ctx.push_agent_files(id)?;
    // The team's other repositories (customer.toml [[git.repos]]): a key each.
    for r in cf.git.repos.iter().filter(|r| r.owner.is_none()) {
        let repo = r.github.clone().unwrap_or_else(|| r.name.clone());
        let key = deploy_key_for(ctx, id, &ctx.secret(id, &format!("git/{}/deploy-key", r.name)), &repo)?;
        put_private(ctx, &format!("customers/{id}/git/{}.key", r.name), &key)?;
    }
    // Its own GitHub's repositories: the App's token (wgd-cp renews it).
    if cf.github.installation.is_some() {
        crate::gh_app::renew(ctx, id).context("the team's GitHub (the App's token)")?;
    }

    t.next("up", if remote_build { "stack up (build on the server)" } else { "stack up (no build)" });
    if ctx.llm_central() {
        // The team in wgd-llm's config, its preset (the agent's model) set
        // before the agent starts on it.
        crate::llm::central_push(ctx, Some(id)).context("wgd-llm not running? `wgd auth up --remote` first")?;
    }
    // A Postgres volume from before 2026-12-24: renamed before the agent
    // starts with the new URL (legacy.rs).
    crate::legacy::pg_rename_remote(ctx, id, &rc)?;
    // No local edge on the server (127.0.0.1:<port>): the public edge serves.
    run(ssh(ctx, &compose_remote(ctx, id, if remote_build { UP_BUILD } else { UP_SHIPPED })))?;
    // The gateway's Caddyfile is a single-file bind mount: rsync replaces the
    // file (a new inode), the running container keeps the old one. Restart
    // it when what it reads differs from the deployed file, else reload it
    // (users.caddy, rendered by this deploy, may have changed). A gateway
    // just recreated by `up` may not listen on its admin port yet: the
    // reload is tried again for a few seconds.
    let d = &ctx.cfg.deploy.dir;
    run(ssh(
        ctx,
        &format!(
            "if {} | cmp -s - '{d}/app/stack/gateway/Caddyfile'; then for i in 1 2 3 4 5 6 7 8 9 10; do {} >/dev/null 2>&1 && break; [ $i = 10 ] && {{ echo '  gateway: reload failed' >&2; exit 1; }}; sleep 1; done; else echo '  gateway: new Caddyfile, restart'; {}; fi",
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
    // wgd-shot's teams (and its join to this network, with the module).
    crate::shot::after_deploy(ctx, id)?;

    t.next("site", "workspace (git, GitHub) and live site");
    publish_main(ctx, id)?;

    t.next("edge", "public edge");
    push_edge(ctx)?;
    if ctx.cfg.otel.enabled {
        // This customer's gateway among the collector's scrape targets.
        crate::otel::push(ctx, false)?;
    }
    if ctx.cfg.backup.enabled {
        // This customer's public key among the backups' (and the timer).
        crate::backup::install(ctx)?;
    }
    t.next("prune", &format!("old images on the server (keep {} older tag(s) each)", ctx.cfg.deploy.keep_images));
    images::prune(ctx, &refs, false)?;
    t.finish();
    println!("deployed {id}: {} (site), {} (chat)", ctx.site_url(id), ctx.chat_url(id));
    println!("next (first deployment): wgd sync-users {id} --remote && wgd connect-mcp {id} --remote");
    Ok(())
}

/// The stack's secrets.env (0600 on the server).
pub(crate) struct Secrets {
    pub doli_key: Option<String>,
    pub accounts: String,
    pub dns_token: String,
    pub llm_service_key: String,
}

fn secrets_env(ctx: &Ctx, id: &str, s: &Secrets) -> Result<String> {
    let key = ctx.llm_key(id)?;
    Ok(format!(
        "LLM_API_KEY={key}\nDOLIBARR_API_KEY={}\nMAIL_ACCOUNTS={}\nDNS_TOKEN={}\nWGD_LLM_KEY={}\nTELEGRAM_BOT_TOKEN={}\nMQTT_PASSWORD={}\nSHOT_KEY={}\nVISION_API_KEY={}\n",
        s.doli_key.clone().unwrap_or_default(),
        s.accounts,
        s.dns_token,
        s.llm_service_key,
        // The agent's Telegram bot ([modules] telegram), read here: no field to pass.
        ctx.telegram_token(id),
        // The broker's password ([modules] mqtt), the same way.
        ctx.mqtt_password(id),
        // mcp-site's key for wgd-shot ([modules] shot; empty when off).
        ctx.shot_key(id)?,
        // mcp-site's image_read on the team's images provider (team_llm.rs).
        ctx.team_vision_key(id)
    ))
}

/// After the team's LLM key changed (BYOK on or off, cp/src/team.rs): its
/// secrets.env and LLM slot (customer.env) again, the services that use
/// them recreated, wgd-llm told.
pub fn push_llm(ctx: &Ctx, id: &str) -> Result<()> {
    if !ctx.cdir(id).join("deployed").exists() {
        bail!("{id} is not deployed");
    }
    ctx.team_llm(id)?;
    let (_, doli_key) = ctx.compta_env(id)?;
    let (_, accounts) = ctx.mail_env(id)?;
    let (_, dns_token) = ctx.dns_env(id)?;
    let (_, llm_service_key) = ctx.llm_mcp_env(id, true)?;
    let d = &ctx.cfg.deploy.dir;
    let env = crate::util::run_out(ssh(ctx, &format!("cat '{d}/customers/{id}/customer.env'")))?;
    let slot = ctx.llm_env(id, true);
    let mut out = String::new();
    for l in env.lines() {
        if !slot.iter().any(|(k, _)| l.starts_with(&format!("{k}="))) {
            out.push_str(l);
            out.push('\n');
        }
    }
    for (k, v) in &slot {
        out.push_str(&format!("{k}={v}\n"));
    }
    if ctx.llm_central() {
        // wgd-llm first: it stops managing a BYOK team's key (and its preset).
        crate::llm::central_push(ctx, None)?;
    }
    put_private(ctx, &format!("customers/{id}/customer.env"), &out)?;
    put_private(ctx, &format!("customers/{id}/secrets.env"), &secrets_env(ctx, id, &Secrets { doli_key, accounts, dns_token, llm_service_key })?)?;
    // The team's own providers' keys: the agent's env_file (team_llm.rs).
    put_private(ctx, &format!("customers/{id}/llm-keys.env"), &ctx.team_llm_keys(id))?;
    // Recreated only when their configuration changed.
    run(ssh(ctx, &compose_remote(ctx, id, "up -d --no-build --no-deps agent mcp-site mcp-llm")))?;
    println!("  {id}: LLM key and model applied (agent, mcp-site, mcp-llm)");
    Ok(())
}

/// The images a team runs (`WGD_IMAGE_*=<ref>` of its customer.env on the
/// server, comma-separated), else those of the team deployed last: what
/// wgd-cp deploys with when it acts alone (team create, settings).
pub fn images_in_use(ctx: &Ctx, id: &str) -> Result<String> {
    let d = &ctx.cfg.deploy.dir;
    let script = format!(
        "f='{d}/customers/{id}/customer.env'; \
         if ! grep -q '^WGD_IMAGE_' \"$f\" 2>/dev/null; then \
         f=$(ls -t '{d}'/customers/*/customer.env 2>/dev/null | while read -r x; do grep -q '^WGD_IMAGE_' \"$x\" && echo \"$x\" && break; done); fi; \
         [ -n \"$f\" ] && grep '^WGD_IMAGE_' \"$f\""
    );
    let out = crate::util::run_out(ssh(ctx, &script)).context("no team's images on the server: ship them from the operator's machine (wgd deploy of a team)")?;
    let list = out.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(",");
    images::refs_from_env(ctx, &list, images::CUSTOMER)?;
    Ok(list)
}

/// After a team secret changed (mail, DNS, accounting: cp/src/team.rs):
/// its secrets.env again, then only `service` recreated (compose recreates
/// it when its environment changed).
pub fn push_secrets(ctx: &Ctx, id: &str, service: &str) -> Result<()> {
    if !ctx.cdir(id).join("deployed").exists() {
        bail!("{id} is not deployed");
    }
    let (_, doli_key) = ctx.compta_env(id)?;
    let (_, accounts) = ctx.mail_env(id)?;
    let (_, dns_token) = ctx.dns_env(id)?;
    let (_, llm_service_key) = ctx.llm_mcp_env(id, true)?;
    put_private(ctx, &format!("customers/{id}/secrets.env"), &secrets_env(ctx, id, &Secrets { doli_key, accounts, dns_token, llm_service_key })?)?;
    run(ssh(ctx, &compose_remote(ctx, id, &format!("up -d --no-build --no-deps {service}"))))?;
    println!("  {id}: secrets.env rewritten, {service} recreated");
    Ok(())
}

/// On the server: mcp-git's repositories up to date with GitHub (pushes
/// publications not saved yet), then main built by mcp-site as the live
/// sites (every sites/<name>/; a removed one's releases dropped).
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
             \nchat-{id}.{dom} {{\n\treverse_proxy {gw}:80\n}}\n"
        ));
        // The team's other sites (cp/src/sites.rs): built by mcp-site into
        // www/live-<name>/; the DNS joker points <name>-<id> at the host.
        for site in crate::sites::list(ctx, &id).into_iter().filter(|s| s != "main") {
            s.push_str(&format!(
                "\n{site}-{id}.{dom} {{\n\theader Content-Security-Policy \"{SITE_CSP}\"\n\
                 \troot * {www}/live-{site}/current\n\tencode gzip\n\tfile_server\n}}\n"
            ));
        }
    }
    s.push_str(&crate::auth::edge_block(ctx));
    s.push_str(&crate::docs::edge_block(ctx));
    Ok(s)
}

pub(crate) fn push_edge(ctx: &Ctx) -> Result<()> {
    // With wgd-cp, the server knows every team (some are made there, from
    // the superadmin page, and never exist on this machine): the edge is
    // rendered there, by the server's own wgd, never from this machine's
    // list (2026-12-24: `wgd docs` from the laptop dropped the qa team's
    // hosts from the edge).
    if !ctx.cfg.server.local && ctx.cfg.deploy.cp {
        return run(ssh(ctx, "wgd edge"));
    }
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
/// pushed by hand) and rebuild the live sites.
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

/// The persona (AGENT.md) on the server; the agent re-reads it.
pub fn push_persona(ctx: &Ctx, id: &str) -> Result<()> {
    rsync(ctx, &format!("{}/", ctx.persona_dir(id).display()), &format!("customers/{id}/persona/"), &["--delete"])
}
