//! Sign-in: the central wgd-auth (stack/auth/), OpenID Connect with the
//! providers of wagudesk.toml [auth] (Infomaniak, Google), at
//! https://auth.<domain>.
//!
//! - Its own compose project `wagudesk-auth`, network 172.30.250.0/24 (the
//!   public edge reaches it at AUTH_IP), and joined to each customer's
//!   network at <net>.250: that customer's gateway asks it about every
//!   request (Caddy forward_auth, users.caddy) and sets X-Wgd-Customer.
//! - users.json: per customer, its chat's origin and its users (email ->
//!   login, role): those of customer.toml allowed by sso_domain and with an
//!   IronClaw account. Re-read by wgd-auth when it changes: removing a user
//!   from customer.toml then `wgd sync-users` signs them out.
//! - Secrets in gopass: `<prefix>/auth/key` (signing key, made once),
//!   `<prefix>/auth/<provider>` (fields `client_id`, `client_secret`; `wgd auth provider`).
//!
//! Deployed stacks use it when [auth] mode = "sso"; local stacks keep basic
//! auth unless WGD_AUTH=sso (tests), with a local wgd-auth whose providers
//! come from WGD_AUTH_PROVIDERS (base64 JSON, e.g. a fake provider).

use crate::remote;
use crate::util::{gopass_get, gopass_put, random_hex, run, run_out, Cmd};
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
    /// Password sign-in next to the providers (wgd-auth on, [auth] password).
    pub fn sso_password(&self, remote: bool) -> bool {
        self.sso(remote) && self.cfg.auth.password
    }
    /// For compose (gateway): AUTH_URL (empty: basic auth), CUSTOMER_ID,
    /// AUTH_GATEWAY_KEY (empty: no password sign-in next to the providers).
    pub fn auth_env(&self, id: &str, remote: bool) -> Result<Vec<(&'static str, String)>> {
        let url = if self.sso(remote) { format!("http://{}.{AUTH_HOST}:8000", self.net(id)?) } else { String::new() };
        let key = if self.sso_password(remote) { self.auth_gateway_key(id)? } else { String::new() };
        Ok(vec![("AUTH_URL", url), ("CUSTOMER_ID", id.to_string()), ("AUTH_GATEWAY_KEY", key)])
    }
    /// The gateway's proof to wgd-auth that a password sign-in comes from it
    /// (other containers share the customer's network): gopass
    /// <id>/auth-gateway-key, made once; wgd-auth only gets its SHA-256.
    pub fn auth_gateway_key(&self, id: &str) -> Result<String> {
        let path = self.secret(id, "auth-gateway-key");
        Ok(match gopass_get(&path) {
            Ok(k) if k.len() >= 32 => k,
            _ => {
                let k = random_hex(32);
                gopass_put(&path, &k)?;
                k
            }
        })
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
        let users: Vec<_> = cf
            .users
            .iter()
            .filter(|u| cf.customer.sso_domain.allows(&u.email))
            .filter(|u| gopass_get(&ctx.secret(&id, &format!("users/{}", u.email))).is_ok())
            .map(|u| json!({"email": u.email.to_lowercase(), "login": u.login(), "role": u.role, "name": u.name}))
            .collect();
        let mut c = json!({"name": cf.customer.name, "origin": origin, "users": users});
        if ctx.cfg.auth.password {
            use sha2::{Digest, Sha256};
            c["gateway_key_sha256"] = json!(hex::encode(Sha256::digest(ctx.auth_gateway_key(&id)?.as_bytes())));
        }
        customers.insert(id.clone(), c);
    }
    let supers: Vec<String> = ctx.cfg.auth.superadmins.iter().map(|e| e.trim().to_lowercase()).collect();
    Ok(serde_json::to_string_pretty(&json!({ "customers": customers, "superadmins": supers }))?)
}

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
    let Ok(full) = run_out(Cmd::new("gopass").args(["show", path]).null_stdin().quiet_stderr()) else { return (None, None) };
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
    gopass_put(&path, &format!("\nclient_id: {id}\nclient_secret: {secret}\n"))?;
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
        let kpath = format!("{}/auth/key", ctx.cfg.gopass.prefix);
        let key = match gopass_get(&kpath) {
            Ok(k) if k.len() >= 64 => k,
            _ => {
                let k = key()?;
                gopass_put(&kpath, &k)?;
                k
            }
        };
        let d = &ctx.cfg.deploy.dir;
        remote::ensure_dir(ctx, "auth")?;
        remote::rsync_app(ctx)?;
        remote::put_private(ctx, "auth/auth.env", &env_file(&ctx.auth_url(), &key, &providers(ctx)?, &ctx.cfg.auth.brand))?;
        remote::put_private(ctx, "auth/users.json", &render_users(ctx, true)?)?;
        run(remote::ssh(
            ctx,
            &format!("cd '{d}/app/stack/auth' && AUTH_ENV='{d}/auth/auth.env' AUTH_DIR='{d}/auth' docker compose up -d --build --quiet-pull"),
        ))?;
        for id in deployed(ctx)? {
            connect(ctx, &id, true)?;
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
         \treverse_proxy {AUTH_IP}:8000\n\
         }}\n",
        ctx.cfg.public.domain
    )
}
