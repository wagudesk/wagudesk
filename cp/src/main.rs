//! wgd — wagudesk control plane.
//!
//! One customer = one private workspace repo (`<org>/ws-<id>`, generated from
//! `<org>/workspace-template`) + one IronClaw stack (`wagudesk-<id>`).
//! Local state lives in `.data/customers/<id>/` (gitignored): the workspace
//! clone and `customer.env` (stack secrets, 0600). Long-lived secrets live in
//! gopass and reach child processes through the environment only.

mod gh;
mod ironclaw;
mod util;

use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand};
use serde::Deserialize;
use std::fs;
use std::path::{Path, PathBuf};
use util::{gopass_get, gopass_put, random_hex, run, run_out, Cmd};

#[derive(Parser)]
#[command(name = "wgd", about = "wagudesk control plane")]
struct Cli {
    /// Path of the wagudesk main repo (default: found from the cwd).
    #[arg(long, global = true)]
    root: Option<PathBuf>,
    #[command(subcommand)]
    cmd: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Push template/workspace to <org>/workspace-template (created if needed).
    PublishTemplate,
    /// Create a customer: workspace repo, age key, stack config.
    NewCustomer {
        id: String,
        /// Display name, e.g. "La Goutte d'Or".
        #[arg(long)]
        name: String,
        /// Email domain of the customer's users (SSO restriction).
        #[arg(long)]
        domain: String,
    },
    /// Start a customer's stack and wait for IronClaw.
    Up { id: String },
    /// Stop a customer's stack (volumes kept).
    Down { id: String },
    /// State of every customer's stack.
    Status,
    /// Create the users of the workspace's customer.toml in IronClaw and
    /// regenerate the gateway logins (basic auth -> the user's token).
    SyncUsers { id: String },
    /// Set a user's gateway password (read from stdin; stored in gopass).
    SetPassword { id: String, login: String },
    /// Pull the customer's workspace clone.
    Pull { id: String },
}

#[derive(Deserialize)]
pub struct Config {
    pub github: GithubCfg,
    pub llm: LlmCfg,
    pub stack: StackCfg,
    pub gopass: GopassCfg,
}
#[derive(Deserialize)]
pub struct GithubCfg {
    pub org: String,
    pub template_repo: String,
    pub repo_prefix: String,
    pub token_gopass: String,
}
#[derive(Deserialize)]
pub struct LlmCfg {
    pub base_url: String,
    pub model: String,
    pub api_key_gopass: String,
}
#[derive(Deserialize)]
pub struct StackCfg {
    pub base_port: u16,
}
#[derive(Deserialize)]
pub struct GopassCfg {
    pub prefix: String,
}

/// The workspace's customer.toml.
#[derive(Deserialize)]
struct CustomerFile {
    customer: CustomerInfo,
    #[serde(default)]
    users: Vec<UserEntry>,
}
#[derive(Deserialize)]
#[allow(dead_code)]
struct CustomerInfo {
    id: String,
    name: String,
    sso_domain: String,
}
#[derive(Deserialize)]
struct UserEntry {
    email: String,
    name: String,
    #[serde(default = "default_role")]
    role: String,
    /// Gateway login (default: the email's local part).
    login: Option<String>,
}
impl UserEntry {
    fn login(&self) -> String {
        self.login.clone().unwrap_or_else(|| self.email.split('@').next().unwrap_or_default().to_string())
    }
}
fn default_role() -> String {
    "member".into()
}

pub struct Ctx {
    root: PathBuf,
    cfg: Config,
}

impl Ctx {
    fn customers(&self) -> PathBuf {
        self.root.join(".data/customers")
    }
    fn cdir(&self, id: &str) -> PathBuf {
        self.customers().join(id)
    }
    fn ws(&self, id: &str) -> PathBuf {
        self.cdir(id).join("ws")
    }
    fn env_file(&self, id: &str) -> PathBuf {
        self.cdir(id).join("customer.env")
    }
    fn gateway_dir(&self, id: &str) -> PathBuf {
        self.cdir(id).join("gateway")
    }
    fn secret(&self, id: &str, rest: &str) -> String {
        format!("{}/{id}/{rest}", self.cfg.gopass.prefix)
    }
    fn repo_name(&self, id: &str) -> String {
        format!("{}{}", self.cfg.github.repo_prefix, id)
    }
    fn gh(&self) -> Result<gh::Github> {
        gh::Github::new(&self.cfg.github.org, gopass_get(&self.cfg.github.token_gopass)?)
    }
    fn project(id: &str) -> String {
        format!("wagudesk-{id}")
    }
    /// docker compose for a customer's stack; LLM key from gopass, via env.
    fn compose(&self, id: &str, with_llm_key: bool) -> Result<Cmd> {
        let env = self.env_file(id);
        if !env.exists() {
            bail!("unknown customer {id} (no {})", env.display());
        }
        let mut c = Cmd::new("docker")
            .args(["compose", "-p", &Self::project(id), "-f"])
            .arg(self.root.join("stack/compose.yml"))
            .arg("--env-file")
            .arg(&env);
        // Compose interpolates every service: commands that do not (re)create
        // IronClaw get a placeholder instead of the real key.
        let key = if with_llm_key { gopass_get(&self.cfg.llm.api_key_gopass)? } else { "unused".into() };
        c = c.env("LLM_API_KEY", key);
        Ok(c)
    }
    fn api(&self, id: &str) -> Result<ironclaw::Api> {
        let port = read_env_var(&self.env_file(id), "PORT")?;
        let token = read_env_var(&self.env_file(id), "IRONCLAW_WEBUI_TOKEN")?;
        ironclaw::Api::locate(&format!("{}-ironclaw-1", Self::project(id)), &port, token)
    }
}

fn find_root(arg: Option<PathBuf>) -> Result<PathBuf> {
    if let Some(r) = arg {
        return Ok(r);
    }
    let mut d = std::env::current_dir()?;
    loop {
        if d.join("wagudesk.toml").exists() {
            return Ok(d);
        }
        if !d.pop() {
            bail!("wagudesk.toml not found above the current directory (use --root)");
        }
    }
}

fn read_env_var(file: &Path, key: &str) -> Result<String> {
    let s = fs::read_to_string(file).with_context(|| format!("read {}", file.display()))?;
    s.lines()
        .find_map(|l| l.strip_prefix(&format!("{key}=")).map(str::to_string))
        .with_context(|| format!("{key} missing in {}", file.display()))
}

fn valid_id(id: &str) -> Result<()> {
    let ok = !id.is_empty()
        && id.len() <= 40
        && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && !id.starts_with('-');
    if !ok {
        bail!("customer id must be [a-z0-9-], 1-40 chars: {id:?}");
    }
    Ok(())
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let root = find_root(cli.root)?;
    let cfg: Config = toml::from_str(&fs::read_to_string(root.join("wagudesk.toml"))?)
        .context("parse wagudesk.toml")?;
    let ctx = Ctx { root, cfg };
    match cli.cmd {
        Command::PublishTemplate => publish_template(&ctx),
        Command::NewCustomer { id, name, domain } => new_customer(&ctx, &id, &name, &domain),
        Command::Up { id } => up(&ctx, &id),
        Command::Down { id } => run(ctx.compose(&id, false)?.args(["down"])),
        Command::Status => status(&ctx),
        Command::SyncUsers { id } => sync_users(&ctx, &id),
        Command::SetPassword { id, login } => set_password(&ctx, &id, &login),
        Command::Pull { id } => run(Cmd::new("git").arg("-C").arg(ctx.ws(&id)).args(["pull", "--ff-only"]).gh_auth(&ctx.gh()?)),
    }
}

fn publish_template(ctx: &Ctx) -> Result<()> {
    let gh = ctx.gh()?;
    let name = &ctx.cfg.github.template_repo;
    if !gh.repo_exists(name)? {
        gh.create_repo(name, "wagudesk customer workspace template", true)?;
        println!("created {}/{name} (private, template)", gh.org);
    }
    let dir = ctx.root.join(".data/template-sync");
    if dir.exists() {
        fs::remove_dir_all(&dir)?;
    }
    fs::create_dir_all(&dir)?;
    run(Cmd::new("git").args(["init", "-q", "-b", "main"]).arg(&dir))?;
    run(Cmd::new("cp").args(["-a"]).arg(ctx.root.join("template/workspace/.")).arg(&dir))?;
    let git = |args: &[&str]| Cmd::new("git").arg("-C").arg(&dir).args(args.iter().copied());
    run(git(&["add", "-A"]))?;
    let rev = run_out(Cmd::new("git").arg("-C").arg(&ctx.root).args(["rev-parse", "--short", "HEAD"]))?;
    run(git(&["commit", "-q", "-m", &format!("Template from wagudesk {}", rev.trim())]))?;
    // The template repo mirrors template/workspace: history is in the main repo.
    run(git(&["push", "-q", "-f", &gh.remote(name), "main"]).gh_auth(&gh))?;
    gh.set_template(name)?;
    println!("pushed template/workspace to {}/{name}", gh.org);
    Ok(())
}

fn new_customer(ctx: &Ctx, id: &str, name: &str, domain: &str) -> Result<()> {
    valid_id(id)?;
    let cdir = ctx.cdir(id);
    if ctx.env_file(id).exists() {
        bail!("customer {id} already exists ({})", cdir.display());
    }
    fs::create_dir_all(&cdir)?;
    let gh = ctx.gh()?;
    let repo = ctx.repo_name(id);

    // 1. Workspace repo from the template, cloned.
    if gh.repo_exists(&repo)? {
        bail!("{}/{repo} already exists on GitHub", gh.org);
    }
    gh.generate_from_template(&ctx.cfg.github.template_repo, &repo, &format!("wagudesk workspace: {name}"))?;
    gh.wait_for_commits(&repo)?;
    let ws = ctx.ws(id);
    run(Cmd::new("git").args(["clone", "-q", &gh.remote(&repo)]).arg(&ws).gh_auth(&gh))?;
    println!("created {}/{repo} (private), cloned in {}", gh.org, ws.display());

    // 2. The workspace's age key: private part to gopass only.
    let key = run_out(Cmd::new("age-keygen").quiet_stderr())?;
    let recipient = key
        .lines()
        .find_map(|l| l.strip_prefix("# public key: "))
        .context("age-keygen: no public key")?
        .to_string();
    let key_path = format!("{}/{id}/age", ctx.cfg.gopass.prefix);
    gopass_put(&key_path, &key)?;
    println!("age key in gopass {key_path} (recipient {recipient})");

    // 3. Placeholders.
    let vars = [
        ("{{WGD_CUSTOMER_ID}}", id),
        ("{{WGD_CUSTOMER_NAME}}", name),
        ("{{WGD_SSO_DOMAIN}}", domain),
        ("{{WGD_AGE_RECIPIENT}}", recipient.as_str()),
    ];
    util::render_tree(&ws, &vars)?;

    // 4. Encrypted secrets file from the example (no values yet).
    run(Cmd::new("sops")
        .args(["encrypt", "--filename-override", "secrets.sops.yaml", "--output", "secrets.sops.yaml", "secrets.example.yaml"])
        .cwd(&ws))?;
    let git = |args: &[&str]| Cmd::new("git").arg("-C").arg(&ws).args(args.iter().copied());
    run(git(&["add", "-A"]))?;
    run(git(&["commit", "-q", "-m", &format!("Customer {id}: {name}")]))?;
    run(git(&["push", "-q", "origin", "HEAD"]).gh_auth(&gh))?;

    // 5. Gateway (no users until sync-users) and stack config.
    let gw = ctx.gateway_dir(id);
    fs::create_dir_all(&gw)?;
    fs::copy(ctx.root.join("stack/gateway/default/users.caddy"), gw.join("users.caddy"))?;
    let n = fs::read_dir(ctx.customers())?.filter(|e| e.as_ref().map(|e| e.path().join("customer.env").exists()).unwrap_or(false)).count();
    let port = ctx.cfg.stack.base_port + 1 + n as u16;
    // Customer n: network 172.30.<n>.0/24, gateway at .10 (the edge's target).
    let net = 1 + n;
    if net > 254 {
        bail!("no network left for customer #{net}");
    }
    let env = format!(
        "CUSTOMER={id}\nPORT={port}\nPOSTGRES_PASSWORD={}\nIRONCLAW_MASTER_KEY={}\nIRONCLAW_WEBUI_TOKEN={}\nLLM_BASE_URL={}\nLLM_MODEL={}\nWORKSPACE_DIR={}\nGATEWAY_DIR={}\nSUBNET=172.30.{net}.0/24\nGATEWAY_IP=172.30.{net}.10\n",
        random_hex(24),
        random_hex(32),
        random_hex(32),
        ctx.cfg.llm.base_url,
        ctx.cfg.llm.model,
        ws.display(),
        gw.display(),
    );
    util::write_private(&ctx.env_file(id), &env)?;
    println!("stack config {} (port 127.0.0.1:{port})", ctx.env_file(id).display());
    println!("next: wgd up {id} && wgd sync-users {id}");
    Ok(())
}

fn up(ctx: &Ctx, id: &str) -> Result<()> {
    run(ctx.compose(id, true)?.args(["up", "-d", "--build", "--quiet-pull"]))?;
    let api = ctx.api(id)?;
    api.wait_ready(std::time::Duration::from_secs(300))?;
    println!("{id}: IronClaw ready at http://127.0.0.1:{}", read_env_var(&ctx.env_file(id), "PORT")?);
    Ok(())
}

fn status(ctx: &Ctx) -> Result<()> {
    let dir = ctx.customers();
    if !dir.exists() {
        println!("no customers");
        return Ok(());
    }
    let mut ids: Vec<String> = fs::read_dir(&dir)?
        .filter_map(|e| e.ok())
        .filter(|e| e.path().join("customer.env").exists())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    ids.sort();
    for id in ids {
        let port = read_env_var(&ctx.env_file(&id), "PORT").unwrap_or_default();
        let ps = run_out(ctx.compose(&id, false)?.args(["ps", "-a", "--format", "{{.Service}}={{.State}}"]))
            .unwrap_or_default();
        let svc = ps.split_whitespace().collect::<Vec<_>>().join(" ");
        let health = ctx.api(&id).map(|a| a.health()).unwrap_or_else(|e| format!("{e}"));
        println!("{id:<16} :{port:<5} {health:<12} {svc}");
    }
    Ok(())
}

fn sync_users(ctx: &Ctx, id: &str) -> Result<()> {
    let file = ctx.ws(id).join("customer.toml");
    let cf: CustomerFile = toml::from_str(&fs::read_to_string(&file)?).with_context(|| format!("parse {}", file.display()))?;
    if cf.customer.id != id {
        bail!("{} is for customer {:?}, not {id:?}", file.display(), cf.customer.id);
    }
    let api = ctx.api(id)?;
    let existing = api.list_users()?;
    for u in &cf.users {
        if !u.email.ends_with(&format!("@{}", cf.customer.sso_domain)) {
            println!("  skip {} (not @{})", u.email, cf.customer.sso_domain);
            continue;
        }
        match existing.iter().find(|e| e.email.as_deref() == Some(&u.email)) {
            Some(e) if e.role == u.role => println!("  ok      {} ({})", u.email, u.role),
            Some(e) => {
                api.set_role(&e.user_id, &u.role)?;
                println!("  role    {} {} -> {}", u.email, e.role, u.role);
            }
            None => {
                let (uid, token) = api.create_user(&u.email, &u.name, &u.role)?;
                let path = ctx.secret(id, &format!("users/{}", u.email));
                gopass_put(&path, &token)?;
                println!("  created {} ({}) {uid}, token in gopass {path}", u.email, u.role);
            }
        }
    }
    for e in &existing {
        if let Some(mail) = &e.email {
            if !cf.users.iter().any(|u| &u.email == mail) {
                println!("  extra   {mail} ({}) not in customer.toml (left as is)", e.role);
            }
        }
    }
    let n = render_gateway(ctx, id, &cf.users)?;
    run(ctx.compose(id, false)?.args(["exec", "-T", "gateway", "caddy", "reload", "--config", "/etc/caddy/Caddyfile"]))?;
    println!("  gateway: {n} login(s), reloaded");
    Ok(())
}

fn set_password(ctx: &Ctx, id: &str, login: &str) -> Result<()> {
    let mut pw = String::new();
    std::io::stdin().read_line(&mut pw)?;
    let pw = pw.trim_end_matches(['\n', '\r']);
    if pw.is_empty() {
        bail!("empty password (pass it on stdin)");
    }
    let path = ctx.secret(id, &format!("login/{login}"));
    gopass_put(&path, pw)?;
    println!("password for {login} in gopass {path}; run `wgd sync-users {id}` to apply");
    Ok(())
}

/// users.caddy for the gateway (stack/gateway/Caddyfile): basic auth
/// (bcrypt), login -> IronClaw token, login -> gateway key, key -> token.
/// Only users with both a password and a token in gopass get in. Gateway
/// keys (`wgk_…`, what the browser holds) are created once, kept in gopass.
fn render_gateway(ctx: &Ctx, id: &str, users: &[UserEntry]) -> Result<usize> {
    let (mut auth, mut tok, mut key, mut key_tok) = (String::new(), String::new(), String::new(), String::new());
    let mut n = 0;
    for u in users {
        let login = u.login();
        if !login.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_') {
            println!("  gateway: skip {login} (login must be [A-Za-z0-9._-])");
            continue;
        }
        let (Ok(pw), Ok(token)) = (
            gopass_get(&ctx.secret(id, &format!("login/{login}"))),
            gopass_get(&ctx.secret(id, &format!("users/{}", u.email))),
        ) else {
            println!("  gateway: skip {login} (no password or no token in gopass)");
            continue;
        };
        let key_path = ctx.secret(id, &format!("gwkey/{login}"));
        let gk = match gopass_get(&key_path) {
            Ok(k) if k.starts_with("wgk_") => k,
            _ => {
                let k = format!("wgk_{}", random_hex(32));
                gopass_put(&key_path, &k)?;
                k
            }
        };
        let hash = run_out(
            Cmd::new("docker").args(["run", "--rm", "-i", "caddy:2-alpine", "caddy", "hash-password"])
                .stdin(&format!("{pw}\n")).quiet_stderr(),
        )?;
        let hash = hash.trim();
        if !hash.starts_with("$2") {
            bail!("caddy hash-password: unexpected output");
        }
        auth.push_str(&format!("\t\t{login} {hash}\n"));
        tok.push_str(&format!("\t\t{login} \"{token}\"\n"));
        key.push_str(&format!("\t\t{login} \"{gk}\"\n"));
        key_tok.push_str(&format!("\t\t\"Bearer {gk}\" \"{token}\"\n"));
        n += 1;
    }
    let body = if n == 0 {
        fs::read_to_string(ctx.root.join("stack/gateway/default/users.caddy"))?
    } else {
        format!(
            "# Generated by `wgd sync-users {id}`: do not edit, do not commit.\n\
             (wgd_auth) {{\n\tbasic_auth bcrypt \"{id}\" {{\n{auth}\t}}\n}}\n\
             (wgd_maps) {{\n\
             \tmap {{http.auth.user.id}} {{wgd_token}} {{\n{tok}\t}}\n\
             \tmap {{http.auth.user.id}} {{wgd_key}} {{\n{key}\t}}\n\
             \tmap {{http.request.header.Authorization}} {{wgd_key_token}} {{\n{key_tok}\t}}\n\
             }}\n"
        )
    };
    let file = ctx.gateway_dir(id).join("users.caddy");
    util::write_private_replace(&file, &body)?;
    Ok(n)
}
