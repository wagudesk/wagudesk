//! Sign-in: the central wgd-auth (stack/auth/), OpenID Connect with the
//! providers of wagudesk.toml [auth] (Infomaniak, Google), at
//! https://auth.<domain>.
//!
//! - Its own compose project `wagudesk-auth`, network 172.30.250.0/24 (the
//!   public edge reaches it at AUTH_IP), and joined to each customer's
//!   network at <net>.250: that customer's gateway asks it about every
//!   request (Caddy forward_auth, users.caddy) and sets X-Wgd-Customer.
//! - users.json: per customer, its chat's origin and its users (email ->
//!   login, role): all those of customer.toml. Re-read by wgd-auth when it changes: removing a user
//!   from customer.toml then `wgd sync-users` signs them out.
//! - Secrets in gopass: `<prefix>/auth/key` (signing key, made once),
//!   `<prefix>/auth/<provider>` (fields `client_id`, `client_secret`; `wgd auth provider`).
//!
//! Deployed stacks use it when [auth] mode = "sso"; local stacks keep basic
//! auth unless WGD_AUTH=sso (tests), with a local wgd-auth whose providers
//! come from WGD_AUTH_PROVIDERS (base64 JSON, e.g. a fake provider).

use crate::remote;
use crate::util::{secret_get, secret_put, random_hex, run, Cmd};
use crate::{read_env_var, Ctx};
use anyhow::{bail, Context, Result};
use base64::Engine;
use serde::Deserialize;
use serde_json::json;
use std::fs;

/// wagudesk.toml [auth].
#[derive(Deserialize, Default)]
pub struct AuthCfg {
    /// "sso" (wgd-auth) or "basic" (default: HTTP basic auth at each gateway).
    #[serde(default)]
    pub mode: String,
    /// Providers, in the sign-in page's order (the first is the main button).
    #[serde(default = "default_providers")]
    pub providers: Vec<String>,
    /// Also sign in with the team's login and password (basic auth at the
    /// gateway, `wgd set-password`), next to the providers. Default: on.
    #[serde(default = "yes")]
    pub password: bool,
    /// wagudesk's operators (emails): every team on the sign-in's home
    /// page, and the superadmin page to come. No access to a team's chat
    /// by this alone.
    #[serde(default)]
    pub superadmins: Vec<String>,
    /// Name on the sign-in pages.
    #[serde(default = "default_brand")]
    pub brand: String,
}
fn default_providers() -> Vec<String> {
    vec!["infomaniak".into(), "google".into()]
}
fn yes() -> bool {
    true
}
fn default_brand() -> String {
    "Wagu".into()
}

/// wgd-auth's address on its own network (the public edge's upstream).
pub const AUTH_IP: &str = "172.30.250.10";
/// Its address on each customer's network.
const AUTH_HOST: &str = "250";
const CONTAINER: &str = "wagudesk-auth-auth-1";

fn known(provider: &str) -> Option<(&'static str, &'static str)> {
    match provider {
        "infomaniak" => Some(("Infomaniak", "https://login.infomaniak.com")),
        "google" => Some(("Google", "https://accounts.google.com")),
        _ => None,
    }
}

impl Ctx {
    /// Sign-in by wgd-auth: deployed stacks with [auth] mode = "sso", local
    /// ones with WGD_AUTH=sso.
    pub fn sso(&self, remote: bool) -> bool {
        if remote {
            self.cfg.auth.mode == "sso"
        } else {
            std::env::var("WGD_AUTH").is_ok_and(|v| v == "sso")
        }
    }
    /// For compose (gateway): AUTH_URL (empty: basic auth), CUSTOMER_ID.
    pub fn auth_env(&self, id: &str, remote: bool) -> Result<Vec<(&'static str, String)>> {
        let url = if self.sso(remote) { format!("http://{}.{AUTH_HOST}:8000", self.net(id)?) } else { String::new() };
        Ok(vec![("AUTH_URL", url), ("CUSTOMER_ID", id.to_string())])
    }
    /// The customer's network prefix (172.30.<n>).
    fn net(&self, id: &str) -> Result<String> {
        let gw = read_env_var(&self.env_file(id), "GATEWAY_IP")?;
        Ok(gw.rsplit_once('.').map(|(n, _)| n.to_string()).context("GATEWAY_IP")?)
    }
    pub fn auth_url(&self) -> String {
        format!("https://auth.{}", self.cfg.public.domain)
    }
}

/// users.json for wgd-auth: deployed customers (remote) or every local one.
/// With [auth] password, each user's bcrypt hash of their team password
/// (gopass <id>/login/<login>; on a deployed stack only from
/// MIN_PUBLIC_PASSWORD chars): wgd-auth checks the sign-in form with it.
pub fn render_users(ctx: &Ctx, remote: bool) -> Result<String> {
    let mut customers = serde_json::Map::new();
    let mut ids: Vec<String> = fs::read_dir(ctx.customers())?
        .filter_map(|e| e.ok())
        .filter(|e| e.path().join("customer.env").exists() && (!remote || e.path().join("deployed").exists()))
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    ids.sort();
    for id in ids {
        let Ok(cf) = ctx.customer_file(&id) else { continue };
        let origin = if remote {
            ctx.chat_url(&id).trim_end_matches('/').to_string()
        } else {
            format!("http://127.0.0.1:{}", read_env_var(&ctx.env_file(&id), "PORT")?)
        };
        let mut users = vec![];
        for u in &cf.users {
            let login = u.login();
            let hash = match secret_get(&ctx.secret(&id, &format!("login/{login}"))) {
                Ok(pw) if ctx.cfg.auth.password && (!remote || pw.len() >= crate::MIN_PUBLIC_PASSWORD) => bcrypt::hash(pw, BCRYPT_COST)?,
                Ok(_) if ctx.cfg.auth.password => {
                    println!("  auth: no password sign-in for {id}/{login} (password < {} chars)", crate::MIN_PUBLIC_PASSWORD);
                    String::new()
                }
                _ => String::new(),
            };
            users.push(json!({"email": u.email.to_lowercase(), "login": login, "role": u.role, "name": u.name, "password_hash": hash}));
        }
        customers.insert(id.clone(), json!({"name": cf.customer.name, "origin": origin, "users": users}));
    }
    let supers: Vec<String> = ctx.cfg.auth.superadmins.iter().map(|e| e.trim().to_lowercase()).collect();
    Ok(serde_json::to_string_pretty(&json!({ "customers": customers, "superadmins": supers }))?)
}

/// As wgd-auth's dummy hash (same time for an unknown login).
const BCRYPT_COST: u32 = 11;

fn key() -> Result<String> {
    Ok(random_hex(32))
}

/// AUTH_PROVIDERS (base64 JSON) from gopass.
fn providers(ctx: &Ctx) -> Result<String> {
    let mut list = vec![];
    for p in &ctx.cfg.auth.providers {
        let Some((name, issuer)) = known(p) else { bail!("[auth] providers: unknown {p:?} (infomaniak, google)") };
        let path = format!("{}/auth/{p}", ctx.cfg.gopass.prefix);
        let (Some(id), Some(secret)) = client(&path) else {
            println!("  auth: skip {p} (no client_id/client_secret in gopass {path}: wgd auth provider {p})");
            continue;
        };
        list.push(json!({"id": p, "name": name, "issuer": issuer, "client_id": id, "client_secret": secret}));
    }
    if list.is_empty() {
        bail!("no sign-in provider configured (wgd auth provider infomaniak)");
    }
    Ok(base64::engine::general_purpose::STANDARD.encode(serde_json::to_vec(&list)?))
}

/// A provider's OAuth client: the fields `client_id` and `client_secret` of
/// the gopass entry <prefix>/auth/<provider>.
fn client(path: &str) -> (Option<String>, Option<String>) {
    let Ok(full) = crate::secrets::get_full(path) else { return (None, None) };
    let field = |k: &str| {
        full.lines()
            .find_map(|l| l.strip_prefix(k)?.strip_prefix(':').map(|v| v.trim().to_string()))
            .filter(|v| !v.is_empty())
    };
    (field("client_id"), field("client_secret"))
}

/// `wgd auth provider <name>`: the OAuth client (id, then secret: two lines on stdin).
pub fn set_provider(ctx: &Ctx, name: &str) -> Result<()> {
    if known(name).is_none() {
        bail!("unknown provider {name:?} (infomaniak, google)");
    }
    let mut lines = std::io::stdin().lines();
    let id = lines.next().transpose()?.unwrap_or_default().trim().to_string();
    let secret = lines.next().transpose()?.unwrap_or_default().trim().to_string();
    if id.is_empty() || secret.is_empty() {
        bail!("stdin: the client id, then the client secret (one per line)");
    }
    let path = format!("{}/auth/{name}", ctx.cfg.gopass.prefix);
    secret_put(&path, &format!("\nclient_id: {id}\nclient_secret: {secret}\n"))?;
    println!("{name}: client in gopass {path}; redirect URI to register: {}/callback/{name}", ctx.auth_url());
    println!("apply: wgd auth up --remote");
    Ok(())
}

fn env_file(public: &str, key: &str, providers: &str, brand: &str) -> String {
    format!("AUTH_PUBLIC_URL={public}\nAUTH_KEY={key}\nAUTH_PROVIDERS={providers}\nAUTH_BRAND={brand}\n")
}

/// Start or update wgd-auth (locally, or on the server), its users file,
/// and join it to the customers' networks.
pub fn up(ctx: &Ctx, remote_: bool) -> Result<()> {
    if remote_ {
        if !ctx.sso(true) {
            bail!("wagudesk.toml [auth] mode is not \"sso\"");
        }
        if ctx.cfg.deploy.cp {
            // wgd-cp holds the truth (members, keys changed from the pages):
            // its secrets and the teams' workspaces first, so that what is
            // rendered here (users, wgd-llm's teams) undoes nothing.
            println!("wgd-cp: the server's secrets and the workspaces first");
            crate::team::export(ctx)?;
            crate::team::pull_all(ctx)?;
        }
        let kpath = format!("{}/auth/key", ctx.cfg.gopass.prefix);
        let key = match secret_get(&kpath) {
            Ok(k) if k.len() >= 64 => k,
            _ => {
                let k = key()?;
                secret_put(&kpath, &k)?;
                k
            }
        };
        let d = &ctx.cfg.deploy.dir;
        remote::ensure_dir(ctx, "auth")?;
        remote::rsync_app(ctx, false)?;
        let mut auth_env = env_file(&ctx.auth_url(), &key, &providers(ctx)?, &ctx.cfg.auth.brand);
        if ctx.llm_central() {
            // The superadmin page reads and acts through wgd-llm's admin API.
            auth_env.push_str(&format!("LLM_URL=http://{}:8000\nLLM_ADMIN_KEY={}\n", crate::llm::LLM_IP, crate::llm::admin_key(ctx)?));
        }
        if ctx.cfg.deploy.cp {
            // The pages act through wgd-cp (members, BYOK): its key, made by
            // `wgd serve` in the server's vault, here after `wgd secrets export`.
            let kp = format!("{}/auth/cp-key", ctx.cfg.gopass.prefix);
            let k = secret_get(&kp).context("no wgd-cp key here: `wgd secrets export` first")?;
            auth_env.push_str(&format!("CP_URL=http://{}\nCP_KEY={k}\n", ctx.cfg.server.listen));
        }
        remote::put_private(ctx, "auth/auth.env", &auth_env)?;
        remote::put_private(ctx, "auth/users.json", &render_users(ctx, true)?)?;
        // wgd-llm beside it (the teams' OpenRouter keys), with models listed.
        let llm = ctx.llm_central();
        if llm {
            remote::ensure_dir(ctx, "auth/llm")?;
            remote::put_private(ctx, "auth/llm/llm.env", &crate::llm::central_env(ctx)?)?;
            remote::put_private(ctx, "auth/llm/config.json", &crate::llm::central_config(ctx, None)?)?;
        }
        // wgd-shot beside it (the page renderer), when a team has the module.
        let shot = ctx.shot_central();
        if shot {
            remote::ensure_dir(ctx, "auth/shot")?;
            remote::put_private(ctx, "auth/shot/config.json", &crate::shot::config(ctx, None)?)?;
        }
        // Its images built here and shipped (cp/src/images.rs): no build there.
        let names: Vec<&str> = crate::images::AUTH
            .iter()
            .chain(if llm { crate::images::LLM } else { &[] })
            .chain(if shot { crate::images::SHOT } else { &[] })
            .copied()
            .collect();
        let refs = crate::images::deliver(ctx, &names)?;
        let images: String = crate::images::env(&refs).iter().map(|(k, v)| format!("{k}='{v}' ")).collect();
        let profiles: Vec<&str> = [(llm, "llm"), (shot, "shot")].iter().filter(|(on, _)| *on).map(|(_, p)| *p).collect();
        run(remote::ssh(
            ctx,
            &format!(
                "cd '{d}/app/stack/auth' && AUTH_ENV='{d}/auth/auth.env' AUTH_DIR='{d}/auth' COMPOSE_PROFILES='{}' {} {} {images}\
                 LOG_DRIVER={} docker compose up -d --no-build --quiet-pull",
                profiles.join(","),
                if llm { format!("LLM_ENV='{d}/auth/llm/llm.env' LLM_DIR='{d}/auth/llm'") } else { String::new() },
                if shot { format!("SHOT_DIR='{d}/auth/shot'") } else { String::new() },
                if ctx.cfg.otel.enabled { "journald" } else { "json-file" }
            ),
        ))?;
        for id in deployed(ctx)? {
            connect(ctx, &id, true)?;
            if llm {
                crate::llm::central_connect(ctx, &id)?;
            }
            if shot && ctx.shot_on(&id) {
                crate::shot::connect(ctx, &id)?;
            }
        }
        remote::push_edge(ctx)?;
        println!("sign-in: {}", ctx.auth_url());
    } else {
        let dir = ctx.root.join(".data/auth");
        fs::create_dir_all(&dir)?;
        let providers = std::env::var("WGD_AUTH_PROVIDERS").or_else(|_| providers(ctx))?;
        let public = format!("http://{AUTH_IP}:8000");
        crate::util::write_private_replace(&dir.join("auth.env"), &env_file(&public, &key()?, &providers, &ctx.cfg.auth.brand))?;
        crate::util::write_private_replace(&dir.join("users.json"), &render_users(ctx, false)?)?;
        run(Cmd::new("docker")
            .args(["compose", "-f"])
            .arg(ctx.root.join("stack/auth/compose.yml"))
            .args(["up", "-d", "--build", "--quiet-pull", "--force-recreate"])
            .env("AUTH_ENV", dir.join("auth.env"))
            .env("AUTH_DIR", &dir))?;
        for e in fs::read_dir(ctx.customers())?.filter_map(|e| e.ok()) {
            let id = e.file_name().to_string_lossy().into_owned();
            if e.path().join("customer.env").exists() {
                // Only running local stacks have a network.
                let _ = connect(ctx, &id, false);
            }
        }
        println!("sign-in (local): {public}");
    }
    Ok(())
}

fn deployed(ctx: &Ctx) -> Result<Vec<String>> {
    Ok(fs::read_dir(ctx.customers())?
        .filter_map(|e| e.ok())
        .filter(|e| e.path().join("deployed").exists())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect())
}

/// wgd-auth joined to the customer's network at <net>.250 (once).
pub fn connect(ctx: &Ctx, id: &str, remote_: bool) -> Result<()> {
    let ip = format!("{}.{AUTH_HOST}", ctx.net(id)?);
    let script = format!(
        "docker inspect -f '{{{{json .NetworkSettings.Networks}}}}' {CONTAINER} | grep -q '\"wagudesk-{id}_default\"' \
         || docker network connect --ip {ip} wagudesk-{id}_default {CONTAINER}"
    );
    if remote_ {
        run(remote::ssh(ctx, &script))
    } else {
        run(Cmd::new("sh").args(["-c", &script]))
    }
    .with_context(|| format!("wgd-auth on {id}'s network"))
}

/// After the users changed (sync-users, deploy): wgd-auth's users file.
pub fn push_users(ctx: &Ctx, remote_: bool) -> Result<()> {
    if remote_ {
        remote::put_private(ctx, "auth/users.json", &render_users(ctx, true)?)
    } else {
        let dir = ctx.root.join(".data/auth");
        if !dir.exists() {
            return Ok(());
        }
        crate::util::write_private_replace(&dir.join("users.json"), &render_users(ctx, false)?)
    }
}

/// The public edge's block for the sign-in (only its public pages).
pub fn edge_block(ctx: &Ctx) -> String {
    if !ctx.sso(true) {
        return String::new();
    }
    format!(
        "\nauth.{} {{\n\
         \t# The gateways' endpoints are for them (customer networks) only.\n\
         \t@internal path /verify /__wgd/*\n\
         \trespond @internal 404\n\
         {}\
         \treverse_proxy {AUTH_IP}:8000\n\
         }}\n",
        ctx.cfg.public.domain,
        if ctx.llm_central() {
            // Stripe's events (signed) for wgd-llm: paid extra credit.
            format!("\t@stripe path /stripe/events\n\thandle @stripe {{\n\t\treverse_proxy {}:8000\n\t}}\n", crate::llm::LLM_IP)
        } else {
            String::new()
        }
    )
}
