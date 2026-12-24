//! wgd — wagudesk control plane.
//!
//! One customer = one private workspace repo (`<org>/ws-<id>`, generated from
//! `<org>/workspace-template`) + one stack (`wagudesk-<id>`: the team's agent,
//! wgd-agent, and its MCP servers).
//! Local state lives in `.data/customers/<id>/` (gitignored): the workspace
//! clone, `customer.env` (stack config, 0600), the gateway logins and the MCP
//! users. Long-lived secrets live in gopass (`<prefix>/<id>/…`), including
//! the portable part of `customer.env` (`stack-env`), so another machine can
//! `wgd restore` a customer. Secrets reach child processes through the
//! environment or stdin only.

mod agent;
mod auth;
mod backup;
mod ci;
mod config;
mod gh;
mod gh_app;
mod gh_sync;
mod images;
mod legacy;
mod llm;
mod dns;
mod docs;
mod endpoint_check;
mod mail;
mod otel;
mod providers;
mod remote;
mod secrets;
mod release;
mod server;
mod serve;
mod shards;
mod shot;
mod sites;
mod team;
mod team_llm;
mod team_ops;
mod team_config;
mod util;

use anyhow::{anyhow, bail, Context, Result};
use clap::{Parser, Subcommand};
use serde::Deserialize;
use std::fs;
use std::path::{Path, PathBuf};
use util::{secret_get, secret_put, random_hex, run, run_out, Cmd};

#[derive(Parser)]
#[command(name = "wgd", about = "wagudesk control plane")]
struct Cli {
    /// Path of the wagudesk main repo (default: found from the cwd).
    #[arg(long, global = true)]
    root: Option<PathBuf>,
    /// The deployment's directory (its wagudesk.toml, merged over the
    /// product's key by key; docs/operations/configuration.md). Default:
    /// WGD_DEPLOYMENT. Ignored on the server ([server] local).
    #[arg(long, global = true)]
    deployment: Option<PathBuf>,
    /// Images: the Rust binaries in debug (dev profile), faster to build;
    /// tags end in -debug (deploy, images, auth up).
    #[arg(long, global = true)]
    debug: bool,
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
        /// The assistant's memory: files (default) or cards (customer.toml
        /// [agent] memory; the workspace starts in that form).
        #[arg(long, default_value = "files", value_parser = parse_memory)]
        memory: MemoryMode,
    },
    /// Rebuild a customer's local state on this machine (workspace clone,
    /// customer.env from gopass `stack-env`).
    Restore { id: String },
    /// Save the portable part of customer.env to gopass (`stack-env`).
    BackupEnv { id: String },
    /// What the previous agent left for a team: its secrets (`users/<email>`,
    /// `gwkey/<login>`) and its customer.env keys (`stack-env`, the local
    /// file, the server's with --remote). Lists only, unless --apply.
    CleanupLegacy {
        id: String,
        /// Also the server's customer.env (over ssh).
        #[arg(long)]
        remote: bool,
        /// Remove what is listed.
        #[arg(long, conflicts_with = "dry_run")]
        apply: bool,
        /// List only (the default).
        #[arg(long)]
        dry_run: bool,
    },
    /// Start a customer's stack locally and wait for its agent.
    Up { id: String },
    /// Stop a customer's local stack (volumes kept).
    Down { id: String },
    /// State of every local customer stack.
    Status,
    /// Apply the users of customer.toml: the gateway's sign-in (and
    /// wgd-auth's), the agent's members.
    SyncUsers {
        id: String,
        /// Against the deployed stack (over SSH) instead of the local one.
        #[arg(long)]
        remote: bool,
    },
    /// Set a user's gateway password (stdin, or --generate); stored in gopass.
    SetPassword {
        id: String,
        login: String,
        /// Generate a strong random password (shown nowhere: gopass show).
        #[arg(long)]
        generate: bool,
    },
    /// Give each user a bearer for the team's MCP servers (the agent calls
    /// them with it): users.json for the servers, members.json for the agent.
    ConnectMcp {
        id: String,
        #[arg(long)]
        remote: bool,
    },
    /// Render the assistant's persona for the agent (AGENT.md: wagudesk's
    /// base with the team and its modules; the agent adds the name, the tone
    /// and the memory at each answer).
    Persona {
        id: String,
        #[arg(long)]
        remote: bool,
    },
    /// Deploy a customer's stack and site to the server ([deploy] in
    /// wagudesk.toml) and refresh the public edge (Caddy, Let's Encrypt).
    /// The images are built here and shipped (cp/src/images.rs).
    Deploy {
        id: String,
        /// Build the images on the server instead (rsync of the build
        /// contexts, `compose up --build` there): the former way.
        #[arg(long)]
        remote_build: bool,
        /// Touch nothing remote: build the images here, make the stream
        /// that would be shipped (its size), print the server's commands.
        #[arg(long)]
        dry_run: bool,
        /// On the server (wgd-cp): the images shipped by the operator's
        /// machine (`WGD_IMAGE_*=<reference>`, comma-separated).
        #[arg(long, hide = true)]
        images: Option<String>,
    },
    /// wagudesk's own images (stack/images.yml): built here, shipped to the
    /// server (cp/src/images.rs).
    Images {
        #[command(subcommand)]
        cmd: ImagesCommand,
    },
    /// Without a subcommand, on the server: update the workspace from
    /// GitHub and rebuild the live sites from its main branch. add, remove,
    /// list: the team's sites (cp/src/sites.rs; main at
    /// https://<id>.<domain>, the others at https://<name>-<id>.<domain>).
    Site {
        id: String,
        #[command(subcommand)]
        cmd: Option<SiteCommand>,
        /// Who acts (the commit's author, the team's history).
        #[arg(long, global = true)]
        by: Option<String>,
        /// Apply to the deployed stack (else the local one).
        #[arg(long, global = true)]
        remote: bool,
    },
    /// The customer's LLM key (OpenRouter: made if needed, monthly limit
    /// applied) and its usage.
    Llm { id: String },
    /// Create or update the OpenRouter preset of wagudesk.toml
    /// [llm.openrouter.preset].
    LlmPreset,
    /// A mailbox's password (customer.toml [[mail.accounts]] id), on stdin;
    /// stored in gopass <id>/mail/<account>. Gmail: an app password.
    MailPassword { id: String, account: String },
    /// The DNS provider's API token (customer.toml [dns] provider), on
    /// stdin; stored in gopass <id>/dns/<provider>.
    DnsToken { id: String },
    /// Pull the customer's workspace clone.
    Pull { id: String },
    /// Payments for extra AI credit: Stripe's event destination (API v2)
    /// to wgd-llm, its signing secret into gopass (cp/src/llm.rs).
    StripeSetup,
    /// The public edge (Caddyfile of every deployed team, auth, docs) written
    /// and reloaded; on the operator's machine with wgd-cp, done by the
    /// server's wgd (cp/src/remote.rs push_edge).
    #[command(hide = true)]
    Edge,
    /// The documentation site at docs.<domain>: built here from docs/ and
    /// docs-site/, shipped, added to the edge (cp/src/docs.rs; also a step
    /// of release).
    Docs {
        /// Build only.
        #[arg(long)]
        dry_run: bool,
    },
    /// Telemetry: wagudesk's part of the server's OpenTelemetry collector
    /// (cp/src/otel.rs; also run by deploy).
    Otel {
        /// Only validate it against the running collector's config.
        #[arg(long)]
        check: bool,
    },
    /// Backups: every team's data, encrypted for its own key, to S3
    /// (cp/src/backup.rs).
    Backup {
        #[command(subcommand)]
        cmd: BackupCommand,
    },
    /// The sign-in service (wgd-auth, cp/src/auth.rs).
    Auth {
        #[command(subcommand)]
        cmd: AuthCommand,
    },
    /// A team's members (customer.toml [[users]], by a commit), applied
    /// (sync-users, connect-mcp) (cp/src/team.rs).
    Member {
        id: String,
        #[command(subcommand)]
        cmd: MemberCommand,
        /// Who acts (the commit's author, the team's history).
        #[arg(long, global = true)]
        by: Option<String>,
        /// Apply to the deployed stack (else the local one).
        #[arg(long, global = true)]
        remote: bool,
    },
    /// The team's own GitHub (wagudesk's App on their org): connect, its
    /// repositories for the assistant (cp/src/gh_app.rs).
    Github {
        id: String,
        #[command(subcommand)]
        cmd: GithubCommand,
        /// Who acts (the commit's author, the team's history).
        #[arg(long, global = true)]
        by: Option<String>,
        /// Apply to the deployed stack (else the local one).
        #[arg(long, global = true)]
        remote: bool,
    },
    /// The team's own OpenRouter key (BYOK): `set` (on stdin, checked with
    /// OpenRouter) or `remove` (back on wagudesk's key, its credit).
    Byok {
        id: String,
        #[command(subcommand)]
        cmd: ByokCommand,
        #[arg(long, global = true)]
        by: Option<String>,
        #[arg(long, global = true)]
        remote: bool,
    },
    /// The team's own AI providers (cp/src/team_llm.rs,
    /// docs/developers/llm-providers.md), with customer.toml [llm] byok.
    Ai {
        id: String,
        #[command(subcommand)]
        cmd: AiCommand,
        /// Who acts (the commit's author, the team's history).
        #[arg(long, global = true)]
        by: Option<String>,
        /// Apply to the deployed stack (else the local one).
        #[arg(long, global = true)]
        remote: bool,
    },
    /// A team for the superadmins (cp/src/team.rs): `create` (new-customer
    /// with its first admin, then with --remote deploy, sign-ins, MCP) or
    /// `set` (name, modules, monthly allowance: a commit, then deployed again).
    Team {
        id: String,
        #[command(subcommand)]
        cmd: TeamCommand,
        #[arg(long, global = true)]
        by: Option<String>,
        #[arg(long, global = true)]
        remote: bool,
    },
    /// `wgd team-secret`: one of the team's own secrets, write only (cp/src/team.rs): `set
    /// <kind> [account]` (the value on stdin) or `remove <kind> [account]`;
    /// kind: mail (a [[mail.accounts]] id), dns, compta, telegram (the bot's token), mqtt (the broker's password). The service that
    /// uses it is recreated (--remote).
    #[command(name = "team-secret")]
    Secret {
        id: String,
        #[command(subcommand)]
        cmd: SecretCommand,
        #[arg(long, global = true)]
        by: Option<String>,
        #[arg(long, global = true)]
        remote: bool,
    },
    /// The rest of a team's customer.toml (cp/src/team_config.rs): <section>
    /// is agent, signin, mail, compta, dns, browser, mqtt, repos (its JSON on
    /// stdin: a commit, then deployed again or sync-users) or password
    /// ({login, password} on stdin: the vault, then sync-users).
    #[command(name = "team-config")]
    TeamConfig {
        id: String,
        section: String,
        #[arg(long, global = true)]
        by: Option<String>,
        #[arg(long, global = true)]
        remote: bool,
    },
    /// Secrets between this machine's gopass and the server's vault
    /// (cp/src/secrets.rs).
    Secrets {
        #[command(subcommand)]
        cmd: SecretsCommand,
    },
    /// The configuration as wgd resolves it (product + deployment).
    #[command(hide = true)]
    Config {
        #[command(subcommand)]
        cmd: ConfigCommand,
    },
    /// On the server: wgd-cp's API for wgd-auth's pages (cp/src/serve.rs).
    Serve,
    /// Everything changed here, on the server, in order: wgd-cp (when its
    /// binary, config or unit changed: installed, restarted), wgd-auth (auth
    /// up), then the deployed teams one at a time, each checked; stops at
    /// the first failure, then a summary (cp/src/release.rs).
    Release {
        /// Only these teams (comma-separated; deployed already).
        #[arg(long, value_delimiter = ',')]
        teams: Vec<String>,
        /// Change nothing on the server: build wgd here, compare, print the plan.
        #[arg(long)]
        dry_run: bool,
        /// On the server itself: the CI runner's release of one commit of
        /// main, through /usr/local/lib/wagudesk/wgd-release (cp/src/release.rs).
        #[arg(long, requires_all = ["commit", "run"], conflicts_with = "dry_run")]
        server: bool,
        /// --server: the commit (full SHA, on main).
        #[arg(long, requires = "server")]
        commit: Option<String>,
        /// --server: the workflow run releasing it (checked on GitHub).
        #[arg(long, requires = "server")]
        run: Option<u64>,
    },
    /// `release`, everything taken whether it changed or not: wgd-cp's
    /// binary, config and unit installed again and wgd-cp restarted, then
    /// wgd-auth and the teams as `release` does.
    EagerRelease {
        /// Only these teams (comma-separated; deployed already).
        #[arg(long, value_delimiter = ',')]
        teams: Vec<String>,
        /// Change nothing on the server: build wgd here, print the plan.
        #[arg(long)]
        dry_run: bool,
    },
    /// wgd-cp on the server, one step at a time from here: binary, config,
    /// service (cp/src/server.rs, docs/CONTROL-PLANE.md §10).
    Server {
        #[command(subcommand)]
        cmd: ServerCommand,
    },
    /// The CI runner on the server: GitHub Actions' runner for
    /// <[github] org>/wagudesk, capped (cp/src/ci.rs,
    /// docs/developers/self-development.md).
    Ci {
        #[command(subcommand)]
        cmd: CiCommand,
    },
}

#[derive(Subcommand)]
enum CiCommand {
    /// Install (or update) the runner, register it, start its unit.
    Install,
    /// The unit's state and the runner's registration (here and on GitHub).
    Status,
    /// Deregister the runner, remove its unit, folder and user.
    Remove,
}

#[derive(Subcommand)]
enum MemberCommand {
    Add {
        email: String,
        #[arg(long)]
        name: String,
        /// admin or member.
        #[arg(long, default_value = "member")]
        role: String,
        /// Gateway login (default: the email's local part).
        #[arg(long)]
        login: Option<String>,
        /// Their GitHub account: invited to the team's repo.
        #[arg(long)]
        github: Option<String>,
    },
    Remove { email: String },
    Role { email: String, role: String },
    /// Their GitHub account (invited to the team's repo, with write
    /// access); none: no access any more.
    Github { email: String, login: Option<String> },
}

#[derive(Subcommand)]
enum GithubCommand {
    /// wagudesk's App installed on their org or account (the installation's
    /// id; the team page checks it is theirs).
    Connect { installation: u64 },
    /// Their repositories out, the App removed from their org.
    Disconnect,
    /// The repositories the App sees (* added).
    Repos,
    /// One of them for the assistant (mcp-git).
    Add {
        /// Its name for the assistant.
        name: String,
        /// Its name on GitHub (default: the same).
        #[arg(long)]
        repo: Option<String>,
        #[arg(long, default_value = "")]
        description: String,
        /// Default: GitHub's.
        #[arg(long)]
        branch: Option<String>,
        /// admin or all.
        #[arg(long, default_value = "admin")]
        writers: String,
        /// Branches nobody changes from the assistant (comma-separated).
        #[arg(long, value_delimiter = ',')]
        protected: Vec<String>,
    },
    Remove { name: String },
    /// Renew the token mcp-git uses (wgd serve does it every 50 min).
    Token,
}

#[derive(Subcommand)]
enum ByokCommand {
    Set,
    /// The team's own OpenAI-compatible endpoint, on stdin: the API key on
    /// the first line, then `url: https://…/v1/` and `model: <name>` (plain
    /// http to a private address only: a local model). Checked first: the
    /// key, the model, tool calls (refused without), images.
    SetEndpoint,
    Remove,
}

#[derive(Subcommand)]
enum AiCommand {
    /// Add or replace a provider, its key on stdin (checked: the models
    /// listed with it). Empty stdin with --keep-key: the kept key stays.
    ProviderSet {
        pid: String,
        /// openrouter, openai, anthropic, gemini, mistral, infomaniak, groq,
        /// mammouth, azure, bedrock or openai-compatible.
        #[arg(long)]
        kind: String,
        #[arg(long)]
        url: Option<String>,
        #[arg(long)]
        region: Option<String>,
        #[arg(long)]
        api_version: Option<String>,
        #[arg(long)]
        keep_key: bool,
    },
    /// Remove a provider (refused while a usage points to it) and its key.
    ProviderRemove { pid: String },
    /// The provider's models (JSON), listed with its key.
    Models { pid: String },
    /// Check the provider and, with --model, a tool call, an image, audio.
    Test {
        pid: String,
        #[arg(long)]
        model: Option<String>,
    },
    /// Which provider and model for each usage (`<provider>:<model>`),
    /// checked, then in use: wagudesk's credit off.
    Usage {
        #[arg(long)]
        chat: String,
        #[arg(long, default_value = "")]
        images: String,
        #[arg(long, default_value = "")]
        dictation: String,
        #[arg(long, value_delimiter = ',')]
        tasks: Vec<String>,
        #[arg(long, default_value = "")]
        fallback: String,
    },
    /// Back to wagudesk's models and credit (the providers kept, unused).
    Wagudesk,
}

#[derive(Subcommand)]
enum SiteCommand {
    /// A new site from the basic template (up to the team's limit).
    Add {
        name: String,
        /// Its title (default: "<team> · <name>").
        #[arg(long)]
        title: Option<String>,
    },
    /// Remove a site (not main): its folder goes by a commit, its history stays.
    Remove { name: String },
    List,
}

#[derive(Subcommand)]
enum TeamCommand {
    Create {
        #[arg(long)]
        name: String,
        /// The team's usual email domain (information only).
        #[arg(long)]
        domain: String,
        /// Its first admin's email (with --admin-name).
        #[arg(long, requires = "admin_name")]
        admin: Option<String>,
        #[arg(long)]
        admin_name: Option<String>,
        /// The assistant's memory: files (default) or cards.
        #[arg(long, default_value = "files", value_parser = parse_memory)]
        memory: MemoryMode,
    },
    Set {
        #[arg(long)]
        name: Option<String>,
        /// <module>=on|off (code, runner, runner_chat, mail, compta, dns, browser, procedures, telegram, voice, routines, api, mqtt, trajectories, shot); repeat.
        #[arg(long = "module")]
        modules: Vec<String>,
        /// The monthly AI allowance in $, or "default" (wagudesk.toml's).
        #[arg(long)]
        monthly_usd: Option<String>,
        /// How many sites the team may have (main included), or "default".
        #[arg(long)]
        sites_max: Option<String>,
        /// The assistant's memory: cards or files (customer.toml [agent]
        /// memory; docs/PROJECT.md, « Memory as cards »).
        #[arg(long, value_parser = parse_memory)]
        memory: Option<MemoryMode>,
        /// The team's fallback model when its model fails for a passing
        /// reason (a short name of [[llm.openrouter.models]]), or "none"
        /// (customer.toml [llm] fallback; docs/BACKLOG.md 14).
        #[arg(long)]
        llm_fallback: Option<String>,
        /// on|off: the team may use its own AI providers (customer.toml
        /// [llm] byok; off: back on wagudesk's credit at once).
        #[arg(long)]
        byok: Option<String>,
    },
    /// On the deployed stack (--remote), what the superadmin page's
    /// « Opérations » run (cp/src/team_ops.rs): deploy, sync-users,
    /// connect-mcp, persona, sites (rebuild the live sites), pull.
    Op { name: String },
    /// Back this team up now (`backup run <id>`).
    Backup,
    /// Put a backup back in place (`backup restore <id> <backup> --apply`),
    /// the team's containers stopped meanwhile.
    Restore {
        /// "latest", a name from `wgd backup list`, or its start.
        backup: String,
        /// The team's id typed again.
        #[arg(long)]
        confirm: String,
    },
    /// Delete the team (docs/CONTROL-PLANE.md §12.1): a backup first, its
    /// stack stopped, out of the edge and the sign-in, its keys revoked, its
    /// repository archived (never deleted), its data kept 30 days.
    Delete {
        /// The team's id typed again.
        #[arg(long)]
        confirm: String,
    },
}

/// `--module mail=on`, `--monthly-usd 15|default`.
fn team_settings(name: Option<String>, modules: &[String], monthly: Option<&str>) -> Result<team::Settings> {
    let mut s = team::Settings { name, ..Default::default() };
    for m in modules {
        let (k, v) = m.split_once('=').with_context(|| format!("--module {m:?}: <module>=on|off"))?;
        let on = match v {
            "on" | "true" => true,
            "off" | "false" => false,
            _ => bail!("--module {m:?}: <module>=on|off"),
        };
        s.modules.push((k.to_string(), on));
    }
    s.monthly_usd = match monthly {
        None => None,
        Some("default") => Some(None),
        Some(x) => Some(Some(x.trim().replace(',', ".").parse::<f64>().with_context(|| format!("--monthly-usd {x:?}: a number or \"default\""))?)),
    };
    Ok(s)
}

#[derive(Subcommand)]
enum SecretCommand {
    Set { kind: String, account: Option<String> },
    Remove { kind: String, account: Option<String> },
}

#[derive(Subcommand)]
enum ServerCommand {
    /// One step: show (what config and service would write), binary (wgd
    /// built here, installed there), config (the
    /// server's wagudesk.toml and stack/), service (the systemd unit wgd-cp),
    /// release (the CI runner's release helper and its sudoers line).
    Install { step: String },
}

#[derive(Subcommand)]
enum SecretsCommand {
    /// On the server: the vault ([server] vault), its recipients (the
    /// server's key, made into --identity if needed, and the operator's).
    Init {
        /// The operator's age public key (age1…).
        #[arg(long)]
        operator: String,
        /// The server's age identity, made if missing (default: [server] identity).
        #[arg(long)]
        identity: Option<PathBuf>,
    },
    /// gopass's secrets into the server's vault (over ssh stdin), the
    /// teams' state to wgd-cp's root.
    Migrate,
    /// The server's vault back into this machine's gopass.
    Export,
    /// On the server: a bundle (JSON, stdin) into the vault.
    #[command(hide = true)]
    Import,
    /// wgd's own secrets ([github] token_gopass, …) moved under [gopass]
    /// prefix to their default paths: copied, checked, the deployment's
    /// wagudesk.toml rewritten; the old entries kept (`gopass rm` printed).
    MigratePaths {
        /// Print what it would do, change nothing.
        #[arg(long)]
        dry_run: bool,
    },
    /// On the server: the vault as a bundle (JSON, stdout).
    #[command(hide = true)]
    Dump,
}

#[derive(Subcommand)]
enum ConfigCommand {
    /// The merged configuration (keys sorted, secret paths resolved; no secret in it).
    Show,
}

#[derive(Subcommand)]
enum BackupCommand {
    /// On the server: the daily timer, the S3 keys, each deployed team's
    /// public key, the tools image (also run by deploy when [backup] enabled).
    Install,
    /// Back up now: every team, or <id>.
    Run {
        id: Option<String>,
        /// On the server (else the local stacks).
        #[arg(long)]
        remote: bool,
    },
    /// A team's backups in the bucket.
    List { id: String },
    /// The server's backup timer and its last runs.
    Status,
    /// Download and decrypt a backup here (the team's key from gopass), then
    /// extract it (--to) and/or put it in place (--apply: stops the team's
    /// containers, database, attach volume, files; the current files are kept
    /// in customers/<id>/.pre-restore-<time>/).
    Restore {
        id: String,
        /// "latest", a name from `wgd backup list`, or its start (e.g. 20261210).
        backup: String,
        /// Extract to this (new or empty) directory.
        #[arg(long)]
        to: Option<PathBuf>,
        /// Put it in place, replacing the team's current data.
        #[arg(long)]
        apply: bool,
        /// With --apply: on the server (else the local stack).
        #[arg(long)]
        remote: bool,
        /// An age identity file instead of the team's key from gopass (e.g.
        /// the operator's recovery key of [backup] recipients).
        #[arg(long)]
        identity: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
enum ImagesCommand {
    /// Write build/Dockerfile, its .dockerignore and stack/images.yml from
    /// stack/shards.toml (which binary in which image: cp/src/shards.rs).
    Gen {
        /// Write nothing: fail when they are not up to date.
        #[arg(long)]
        check: bool,
    },
    /// Build every image here with its tag (prints WGD_IMAGE_*=<reference>).
    Build {
        /// e.g. linux/arm64 (default: [deploy] platform, else this machine's).
        #[arg(long)]
        platform: Option<String>,
    },
    /// Build every image here and send the server the ones it lacks.
    Ship {
        /// Nothing remote: what would be sent (the stream is made and counted).
        #[arg(long)]
        dry_run: bool,
    },
    /// Old wagudesk tags off the server ([deploy] keep_images).
    Prune {
        /// Print the server's script instead.
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(Subcommand)]
enum AuthCommand {
    /// A provider's OAuth client (infomaniak, google): on stdin, the client id,
    /// then the client secret (one per line); stored in gopass <prefix>/auth/<provider>
    /// (fields client_id, client_secret).
    Provider { name: String },
    /// Start or update wgd-auth, its users, and join it to the customers' networks.
    Up {
        /// On the server (else a local one, for tests).
        #[arg(long)]
        remote: bool,
    },
}

#[derive(Deserialize)]
pub struct Config {
    pub github: GithubCfg,
    pub llm: LlmCfg,
    pub stack: StackCfg,
    pub gopass: GopassCfg,
    /// The deployment's (none in the product's file).
    #[serde(default)]
    pub public: PublicCfg,
    #[serde(default)]
    pub deploy: DeployCfg,
    #[serde(default)]
    pub auth: auth::AuthCfg,
    #[serde(default)]
    pub otel: otel::OtelCfg,
    #[serde(default)]
    pub backup: backup::BackupCfg,
    #[serde(default)]
    pub docs: docs::DocsCfg,
    #[serde(default)]
    pub server: ServerCfg,
}

/// wgd on the server itself (wgd-cp, docs/CONTROL-PLANE.md): only in the
/// server's wagudesk.toml.
#[derive(Deserialize)]
pub struct ServerCfg {
    /// This machine is the server ([deploy] dir is here): what wgd does over
    /// SSH elsewhere runs here (sh, a local rsync); no image is built here.
    #[serde(default)]
    pub local: bool,
    /// The secrets vault (age files) instead of gopass (cp/src/secrets.rs).
    #[serde(default)]
    pub vault: String,
    /// The server's age key for the vault (a 0400 file of the user that
    /// runs wgd there: the service and the commands over SSH).
    #[serde(default)]
    pub identity: String,
    /// `wgd serve`: where its API listens (the host's address on
    /// wagudesk-auth), and the only address it answers (wgd-auth's).
    #[serde(default = "default_cp_listen")]
    pub listen: String,
    #[serde(default = "default_cp_from")]
    pub allow_from: String,
}
impl Default for ServerCfg {
    /// No [server] section: the same defaults as its fields'.
    fn default() -> Self {
        ServerCfg { local: false, vault: String::new(), identity: String::new(), listen: default_cp_listen(), allow_from: default_cp_from() }
    }
}

fn default_cp_listen() -> String {
    "172.30.250.1:8100".into()
}
fn default_cp_from() -> String {
    auth::AUTH_IP.into()
}
#[derive(Deserialize)]
pub struct GithubCfg {
    /// The deployment's: required for anything on GitHub (Ctx::gh).
    #[serde(default)]
    pub org: String,
    pub template_repo: String,
    pub repo_prefix: String,
    /// Default (empty): <prefix>/github/token (config::fill_defaults).
    #[serde(default)]
    pub token_gopass: String,
    /// Where the assistant's improvement notes go ("owner/repo"): the chat
    /// offers a prefilled new-issue link there (tools.json `issues_repo`).
    #[serde(default)]
    pub issues_repo: Option<String>,
    /// wagudesk's GitHub App: a team connects its own GitHub with it
    /// (cp/src/gh_app.rs).
    #[serde(default)]
    pub app: Option<GithubAppCfg>,
}
/// wagudesk.toml [github.app]: the App (Contents: write, Metadata: read;
/// "Request user authorization (OAuth) during installation" on, its
/// callback https://auth.<domain>/github/callback).
#[derive(Deserialize, Clone)]
pub struct GithubAppCfg {
    pub id: u64,
    /// Its name in its URLs: github.com/apps/<slug>.
    pub slug: String,
    pub client_id: String,
    /// Secret paths (gopass, the vault): its private key (PEM), its client secret.
    pub key_gopass: String,
    pub client_secret_gopass: String,
}
pub use llm::LlmCfg;
#[derive(Deserialize)]
pub struct StackCfg {
    pub base_port: u16,
}
#[derive(Deserialize)]
pub struct GopassCfg {
    pub prefix: String,
}
#[derive(Deserialize, Default)]
pub struct PublicCfg {
    /// Customer <id> is served at <id>.<domain>, its chat at chat-<id>.<domain>.
    #[serde(default)]
    pub domain: String,
}
fn default_caddy_bin() -> String {
    "caddy".into()
}

#[derive(Deserialize)]
pub struct DeployCfg {
    /// SSH destination (a Host of ~/.ssh/config): the deployment's; empty,
    /// no server (commands that need one refuse, see needs_server).
    #[serde(default)]
    pub ssh: String,
    /// Base directory on the server.
    #[serde(default = "default_dir")]
    pub dir: String,
    /// Let's Encrypt account email (optional).
    #[serde(default)]
    pub acme_email: String,
    /// An existing Caddy on the server (its Caddyfile) that imports
    /// <dir>/edge/Caddyfile: used instead of the wagudesk-edge container.
    #[serde(default)]
    pub host_caddy: String,
    /// The host Caddy's binary (non-interactive SSH has a short PATH).
    #[serde(default = "default_caddy_bin")]
    pub caddy_bin: String,
    /// The server's platform for the images built here (e.g. linux/amd64);
    /// empty: what the server's Docker says (checked against it when set).
    #[serde(default)]
    pub platform: String,
    /// Older tags of each wagudesk image kept on the server (besides the
    /// deployed ones and those in use).
    #[serde(default = "default_keep_images")]
    pub keep_images: usize,
    /// wgd-cp runs on the server (`wgd serve`): this machine's commands
    /// that change the server go through it (`ssh <ssh> wgd …`), and the
    /// pages (wgd-auth) act through its API.
    #[serde(default)]
    pub cp: bool,
    /// wgd-cp's root on the server (its wagudesk.toml, stack/, .data/).
    #[serde(default = "default_cp_root")]
    pub cp_root: String,
}
impl Default for DeployCfg {
    /// No [deploy] section: the same defaults as its fields'.
    fn default() -> Self {
        toml::from_str("").expect("defaults")
    }
}
fn default_dir() -> String {
    "/opt/wagudesk".into()
}
fn default_cp_root() -> String {
    "/opt/wagudesk/cp".into()
}
fn default_keep_images() -> usize {
    2
}

/// The workspace's customer.toml.
#[derive(Deserialize)]
pub struct CustomerFile {
    pub customer: CustomerInfo,
    #[serde(default)]
    pub users: Vec<UserEntry>,
    #[serde(default)]
    pub modules: Modules,
    #[serde(default)]
    pub compta: ComptaSettings,
    #[serde(default)]
    pub mail: mail::MailSettings,
    #[serde(default)]
    pub dns: dns::DnsSettings,
    #[serde(default)]
    pub git: GitSettings,
    /// [github]: the team's own GitHub (the App's installation).
    #[serde(default)]
    pub github: TeamGithub,
    #[serde(default)]
    pub llm: llm::CustomerLlm,
    /// [sites] max: how many sites (main included); cp/src/sites.rs.
    #[serde(default)]
    pub sites: SitesSettings,
    /// [agent]: the team's assistant (wgd-agent).
    #[serde(default)]
    pub agent: AgentSettings,
    /// [browser] sites: the interactive browser's (with [modules] browser).
    #[serde(default)]
    pub browser: BrowserSettings,
    /// [mqtt]: the team's broker (with [modules] mqtt).
    #[serde(default)]
    pub mqtt: MqttSettings,
}
/// customer.toml [agent] (only what wgd passes on to wgd-agent).
#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct AgentSettings {
    /// How the assistant keeps its memory: "files" (default: context.md,
    /// notes/) or "cards" (docs/MEMORY.md §12: AGENT_MEMORY_CARDS=cards).
    #[serde(default)]
    pub memory: MemoryMode,
    /// The catalogue of skills (docs/BACKLOG.md 15: AGENT_SKILLS): "off"
    /// (default), "catalog" (wagudesk's verified skills) or "import" (and
    /// a member may import a third-party SKILL.md, reviewed first).
    #[serde(default)]
    pub skills: SkillsMode,
    /// The team's assistant works on wagudesk itself (docs/developers/
    /// self-development.md): the merge from the chat (AGENT_DEVELOP=on),
    /// and the agent's GitHub token asks for Contents and Actions write
    /// (gh_app.rs DEVELOP_PERMISSIONS). Off by default; set by the operator
    /// only (no switch on the team page).
    #[serde(default)]
    pub develop: bool,
}
/// customer.toml [agent] skills.
#[derive(Deserialize, Default, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum SkillsMode {
    #[default]
    Off,
    Catalog,
    Import,
}
impl SkillsMode {
    /// AGENT_SKILLS for wgd-agent (agent/src/skill_catalog.rs `mode`).
    pub fn env(self) -> &'static str {
        match self {
            SkillsMode::Off => "",
            SkillsMode::Catalog => "catalog",
            SkillsMode::Import => "import",
        }
    }
}
/// customer.toml [agent] memory.
#[derive(Deserialize, Default, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum MemoryMode {
    #[default]
    Files,
    Cards,
}
impl MemoryMode {
    pub fn parse(s: &str) -> Result<Self> {
        match s.trim() {
            "files" => Ok(MemoryMode::Files),
            "cards" => Ok(MemoryMode::Cards),
            x => bail!("memory {x:?}: files or cards"),
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            MemoryMode::Files => "files",
            MemoryMode::Cards => "cards",
        }
    }
}
#[derive(Deserialize, Default)]
pub struct SitesSettings {
    pub max: Option<u32>,
}
/// customer.toml [git]: the team's code repositories besides the workspace
/// (mcp-git), each a repository of the GitHub org with its own deploy key
/// (gopass <id>/git/<name>/deploy-key, made and registered by `wgd deploy`).
/// customer.toml [github]: wagudesk's GitHub App installed on the team's
/// own org or account (cp/src/gh_app.rs).
#[derive(Deserialize, Default)]
pub struct TeamGithub {
    #[serde(default)]
    pub installation: Option<u64>,
    /// The org or account it is installed on.
    #[serde(default)]
    pub account: String,
}
#[derive(Deserialize, Default)]
pub struct GitSettings {
    #[serde(default)]
    pub repos: Vec<GitRepo>,
}
#[derive(Deserialize, serde::Serialize, Clone)]
pub struct GitRepo {
    /// Its name for the assistant (letters, digits, - _).
    pub name: String,
    /// The repository in the org (default: the same name).
    #[serde(default)]
    pub github: Option<String>,
    /// On the team's own GitHub ([github] account): the App's token, no
    /// deploy key. None: a repository of wagudesk's org.
    #[serde(default)]
    pub owner: Option<String>,
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_main")]
    pub default_branch: String,
    /// Branches nobody changes from the assistant (besides the default one).
    #[serde(default)]
    pub protected: Vec<String>,
    /// "admin" (default) or "all".
    #[serde(default = "default_admin")]
    pub writers: String,
    #[serde(default = "default_true")]
    pub create_branches: bool,
}
fn default_main() -> String {
    "main".into()
}
fn default_admin() -> String {
    "admin".into()
}
fn default_true() -> bool {
    true
}
/// customer.toml [compta]: the customer's Dolibarr (its API key: gopass
/// <id>/dolibarr-api-key).
#[derive(Deserialize, Default)]
pub struct ComptaSettings {
    /// The Dolibarr site, e.g. "https://compta.example.com".
    #[serde(default)]
    pub url: String,
}
fn yes() -> bool {
    true
}
impl Default for Modules {
    fn default() -> Self {
        Modules { code: true, runner: false, runner_chat: false, compta: false, mail: false, dns: false, browser: false, procedures: false, telegram: false, voice: false, routines: false, api: false, mqtt: false, trajectories: false, shot: false }
    }
}
/// customer.toml [modules] (only those wgd acts on).
#[derive(Deserialize)]
pub struct Modules {
    /// Code workspace: a VM in the users' chat page (the agent, agent/src/vm).
    /// On unless `code = false`.
    #[serde(default = "yes")]
    pub code: bool,
    /// The code workspace on the server too, for scheduled and background
    /// tasks (vm-runner, docs/BACKGROUND.md §6): the server's CPU and
    /// memory. Off unless `runner = true` (and `code` on).
    #[serde(default)]
    pub runner: bool,
    /// The server machine in conversations too, as each member or
    /// conversation chooses (docs/BACKGROUND.md §6b): the server's CPU and
    /// memory for interactive work. Off unless `runner_chat = true` (with
    /// `runner` and `code`).
    #[serde(default)]
    pub runner_chat: bool,
    /// Accounting: the customer's Dolibarr through mcp-compta.
    #[serde(default)]
    pub compta: bool,
    /// Mail: the team's mailboxes through mcp-mail (customer.toml [[mail.accounts]]).
    #[serde(default)]
    pub mail: bool,
    /// DNS: the team's zones through mcp-dns (customer.toml [dns]).
    #[serde(default)]
    pub dns: bool,
    /// Personal API tokens: each member drives her own conversations from a
    /// terminal or a script (agent/src/tokens.rs, docs/BACKLOG.md 19). Off
    /// unless `api = true`.
    #[serde(default)]
    pub api: bool,
    /// Routines (agent/src/routine.rs, docs/BACKLOG.md 18): sequences of
    /// read calls run by the agent without the model between the steps.
    /// Off unless `routines = true`.
    #[serde(default)]
    pub routines: bool,
    /// Dictation in the chat page (docs/BACKLOG.md 20): voice notes
    /// transcribed by an audio model on the team's AI credit. Off unless
    /// `voice = true`.
    #[serde(default)]
    pub voice: bool,
    /// Telegram: the team's bot, to talk to the assistant and get the
    /// notifications there (agent/src/telegram.rs, docs/BACKLOG.md 07). Off
    /// unless `telegram = true`; its token: `wgd team-secret <id> set telegram`.
    #[serde(default)]
    pub telegram: bool,
    /// Procedures in several steps (agent/src/procedure.rs, docs/BACKLOG.md
    /// 06): an overdue invoice's reminder checked, prepared, sent after the
    /// person's yes. Off unless `procedures = true` (with `mail` and `compta`).
    #[serde(default)]
    pub procedures: bool,
    /// The interactive browser (agent/src/browser.rs, docs/BACKLOG.md 12):
    /// the assistant reads the portals of [browser] sites, a person signs
    /// in there. Off unless `browser = true` (and sites listed).
    #[serde(default)]
    pub browser: bool,
    /// Screenshots of the team's live pages (mcp-site page_screenshot,
    /// issue #3) by the server's renderer wgd-shot (cp/src/shot.rs). Off
    /// unless `shot = true`.
    #[serde(default)]
    pub shot: bool,
    /// The export of conversations as trajectories for the evaluation of
    /// models (agent/src/trajectory.rs, docs/BACKLOG.md 24): reviewed,
    /// masked, downloaded by the person, journaled. Off unless
    /// `trajectories = true`.
    #[serde(default)]
    pub trajectories: bool,
    /// Devices (agent/src/mqtt.rs, docs/BACKLOG.md 23): the team's MQTT
    /// broker, read only, the topics of [mqtt] topics; a message there
    /// becomes a notification or a task. Off unless `mqtt = true` (and
    /// [mqtt] url and topics); its password: `wgd team-secret <id> set mqtt`.
    #[serde(default)]
    pub mqtt: bool,
}
/// customer.toml [mqtt]: the team's broker ("mqtts://broker.example.ch:8883"),
/// its user, the topics the agent subscribes to (MQTT filters, listed by
/// hand). The password is a team secret, never here.
#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct MqttSettings {
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub topics: Vec<String>,
}
/// customer.toml [browser]: the sites the interactive browser may open,
/// "portail.example.ch" (that host) or "*.example.ch" (its subdomains).
#[derive(Deserialize, Default)]
pub struct BrowserSettings {
    #[serde(default)]
    pub sites: Vec<String>,
}
#[derive(Deserialize)]
#[allow(dead_code)]
pub struct CustomerInfo {
    pub id: String,
    pub name: String,
    /// The team's usual email domain(s): "wagu.lu" or ["wagu.lu", "sotil.io"].
    /// Information only (the pages' placeholder): every member listed in
    /// [[users]] signs in, whatever their address.
    #[serde(default)]
    pub sso_domain: Domains,
}
#[derive(Deserialize)]
#[serde(untagged)]
pub enum Domains {
    One(String),
    Many(Vec<String>),
}
impl Default for Domains {
    fn default() -> Self {
        Domains::Many(vec![])
    }
}
impl Domains {
    pub fn list(&self) -> String {
        match self {
            Domains::One(d) => format!("@{d}"),
            Domains::Many(v) => v.iter().map(|d| format!("@{d}")).collect::<Vec<_>>().join(", "),
        }
    }
}
#[derive(Deserialize)]
pub struct UserEntry {
    pub email: String,
    pub name: String,
    #[serde(default = "default_role")]
    pub role: String,
    /// Gateway login (default: the email's local part).
    pub login: Option<String>,
    /// Their GitHub account: a collaborator of the team's repo (gh_sync).
    #[serde(default)]
    pub github: Option<String>,
}
impl UserEntry {
    pub fn login(&self) -> String {
        self.login.clone().unwrap_or_else(|| self.email.split('@').next().unwrap_or_default().to_string())
    }
}
fn default_role() -> String {
    "member".into()
}

/// Minimum gateway password length for a deployed (public) stack.
pub const MIN_PUBLIC_PASSWORD: usize = 16;

pub struct Ctx {
    root: PathBuf,
    cfg: Config,
    /// The merged wagudesk.toml (product + deployment), comments kept.
    toml: String,
    /// The deployment's directory, when one was merged.
    deployment: Option<PathBuf>,
}

impl Ctx {
    fn customers(&self) -> PathBuf {
        self.root.join(".data/customers")
    }
    /// The teams with a workspace here (customer.toml), sorted.
    fn team_ids(&self) -> Vec<String> {
        let mut v: Vec<String> = fs::read_dir(self.customers())
            .map(|d| d.flatten().filter(|e| e.path().join("ws/customer.toml").exists()).map(|e| e.file_name().to_string_lossy().into_owned()).collect())
            .unwrap_or_default();
        v.sort();
        v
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
    fn mcp_dir(&self, id: &str) -> PathBuf {
        self.cdir(id).join("mcp")
    }
    fn persona_dir(&self, id: &str) -> PathBuf {
        self.cdir(id).join("persona")
    }
    fn secret(&self, id: &str, rest: &str) -> String {
        format!("{}/{id}/{rest}", self.cfg.gopass.prefix)
    }
    fn repo_name(&self, id: &str) -> String {
        format!("{}{}", self.cfg.github.repo_prefix, id)
    }
    fn gh(&self) -> Result<gh::Github> {
        if self.cfg.github.org.is_empty() {
            bail!("[github] org is not set: the deployment's wagudesk.toml sets it (--deployment <dir> or WGD_DEPLOYMENT)");
        }
        gh::Github::new(&self.cfg.github.org, secret_get(&self.cfg.github.token_gopass)?)
    }
    fn project(id: &str) -> String {
        format!("wagudesk-{id}")
    }
    fn site_url(&self, id: &str) -> String {
        format!("https://{id}.{}/", self.cfg.public.domain)
    }
    fn chat_url(&self, id: &str) -> String {
        format!("https://chat-{id}.{}/", self.cfg.public.domain)
    }
    /// docker compose for a customer's local stack; LLM key from gopass, via env.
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
        // the agent get a placeholder instead of the real key.
        let key = if with_llm_key { self.llm_key(id)? } else { "unused".into() };
        c = c.env("LLM_API_KEY", key);
        // The LLM slot of wagudesk.toml (the shell env wins over --env-file).
        for (k, v) in self.llm_env(id, false) {
            c = c.env(k, v);
        }
        // The team's own providers' keys (team_llm.rs): the agent's
        // env_file, written when it is (re)created; /dev/null before.
        let keys = std::path::PathBuf::from(team_llm::keys_file(self, id, false));
        if with_llm_key {
            util::write_private_replace(&keys, &self.team_llm_keys(id))?;
            c = c.env("VISION_API_KEY", self.team_vision_key(id));
        }
        if !keys.exists() {
            c = c.env("LLM_KEYS_ENV", "/dev/null");
        }
        // mcp-llm (usage only locally: no wgd-llm).
        let (llm_mcp, llm_key) = self.llm_mcp_env(id, false)?;
        for (k, v) in llm_mcp {
            c = c.env(k, v);
        }
        c = c.env("WGD_LLM_KEY", llm_key);
        // Site editor dirs (mcp-site), also for customer.env files written
        // before they existed.
        let d = self.cdir(id);
        for (k, sub) in [("WWW_DIR", "www"), ("WORK_DIR", "work"), ("GIT_KEY_DIR", "git"), ("REPOS_DIR", "repos")] {
            c = c.env(k, d.join(sub));
        }
        for (k, v) in self.vm_env(id)? {
            c = c.env(k, v);
        }
        for (k, v) in self.voice_env(id) {
            c = c.env(k, v);
        }
        let (compta, key) = self.compta_env(id)?;
        for (k, v) in compta {
            c = c.env(k, v);
        }
        c = c.env("DOLIBARR_API_KEY", key.unwrap_or_default());
        let (mail, accounts) = self.mail_env(id)?;
        for (k, v) in mail {
            c = c.env(k, v);
        }
        c = c.env("MAIL_ACCOUNTS", accounts);
        let (dns, token) = self.dns_env(id)?;
        for (k, v) in dns {
            c = c.env(k, v);
        }
        c = c.env("DNS_TOKEN", token);
        c = c.env("TELEGRAM_BOT_TOKEN", self.telegram_token(id));
        c = c.env("MQTT_PASSWORD", self.mqtt_password(id));
        for (k, v) in self.auth_env(id, false)? {
            c = c.env(k, v);
        }
        // wgd-agent: the gateway's key, its files.
        for (k, v) in self.agent_env(id)? {
            c = c.env(k, v);
        }
        Ok(c)
    }
    /// The code workspace's settings for compose (the agent: agent/src/vm):
    /// VM=on|off from customer.toml [modules] code, GIT_IP (mcp-git, .15 of
    /// the customer's network), INTERNAL_KEY (between the stack's servers:
    /// mcp-git's tokens, mcp-llm's credit; gopass <id>/internal-key, made once);
    /// with [modules] runner (and code): RUNNER_KEY (the vm-runner's and the
    /// agent's only, apart from INTERNAL_KEY: gopass <id>/runner-key, made
    /// once) and COMPOSE_PROFILES=runner (the vm-runner service); else empty;
    /// VM_SERVER_CHAT=on with [modules] runner_chat too (conversations may
    /// use the server machine).
    fn vm_env(&self, id: &str) -> Result<Vec<(&'static str, String)>> {
        let cf = self.customer_file(id).ok();
        let on = cf.as_ref().map(|cf| cf.modules.code).unwrap_or(true);
        let runner = on && cf.as_ref().is_some_and(|cf| cf.modules.runner);
        let chat = runner && cf.as_ref().is_some_and(|cf| cf.modules.runner_chat);
        let gw = read_env_var(&self.env_file(id), "GATEWAY_IP")?;
        let (net, _) = gw.rsplit_once('.').ok_or_else(|| anyhow!("GATEWAY_IP {gw:?}"))?;
        let made_once = |name: &str| -> Result<String> {
            let path = self.secret(id, name);
            match secret_get(&path) {
                Ok(k) if k.len() >= 32 => Ok(k),
                _ => {
                    let k = random_hex(32);
                    secret_put(&path, &k)?;
                    Ok(k)
                }
            }
        };
        let internal = made_once("internal-key")?;
        let runner_key = if runner { made_once("runner-key")? } else { String::new() };
        Ok(vec![
            ("VM", if on { "on" } else { "off" }.into()),
            // mcp-git (the code repositories): .15.
            ("GIT_IP", format!("{net}.15")),
            ("INTERNAL_KEY", internal),
            ("RUNNER_KEY", runner_key),
            ("COMPOSE_PROFILES", if runner { "runner" } else { "" }.into()),
            // Conversations may use the server machine (docs/BACKGROUND.md §6b).
            ("VM_SERVER_CHAT", if chat { "on" } else { "off" }.into()),
        ])
    }
    /// Dictation (the agent: agent/src/voice.rs): VOICE=on|off from
    /// customer.toml [modules] voice (off by default: it costs credit);
    /// VOICE_MODEL: a team's own endpoint's model (`wgd byok set-endpoint`),
    /// else empty (the agent's default, on OpenRouter).
    fn voice_env(&self, id: &str) -> Vec<(&'static str, String)> {
        let on = self.customer_file(id).ok().is_some_and(|cf| cf.modules.voice);
        // The team's own providers: the dictation usage (team_llm.rs).
        let own = || self.team_voice_model(id).or_else(|| self.llm_endpoint(id).map(|e| e.model));
        let model = if on { own().unwrap_or_default() } else { String::new() };
        vec![("VOICE", if on { "on" } else { "off" }.into()), ("VOICE_MODEL", model)]
    }
    /// Accounting (mcp-compta): COMPTA_IP (.14 of the customer's network) and,
    /// when the module is on, COMPTA_URL (customer.toml [compta] url); the
    /// secret apart: DOLIBARR_API_KEY (gopass <id>/dolibarr-api-key, if there).
    fn compta_env(&self, id: &str) -> Result<(Vec<(&'static str, String)>, Option<String>)> {
        let cf = self.customer_file(id).ok();
        let on = cf.as_ref().is_some_and(|cf| cf.modules.compta);
        let gw = read_env_var(&self.env_file(id), "GATEWAY_IP")?;
        let (net, _) = gw.rsplit_once('.').ok_or_else(|| anyhow!("GATEWAY_IP {gw:?}"))?;
        let url = if on { cf.map(|cf| cf.compta.url).unwrap_or_default() } else { String::new() };
        let key = if on { secret_get(&self.secret(id, "dolibarr-api-key")).ok() } else { None };
        Ok((vec![("COMPTA_IP", format!("{net}.14")), ("COMPTA_URL", url)], key))
    }
    /// mcp-git's repositories (MCP_DIR/git.json): the workspace (the site;
    /// proposals = branches wagu/*, checked by mcp-site), then customer.toml
    /// [[git.repos]], and each member's personal repository (`user-<login>`,
    /// the memory, made by mcp-git on first use). Paths are the container's.
    fn git_config(&self, id: &str) -> Result<String> {
        let cf = self.customer_file(id)?;
        let gh_org = &self.cfg.github.org;
        let mut repos = vec![serde_json::json!({
            "name": "workspace",
            "url": format!("git@github.com:{gh_org}/{}.git", self.repo_name(id)),
            "key": "/etc/wgd-git/deploy_key",
            "default_branch": "main",
            "branches": "wagu/*",
            "writers": "all",
            "check": "http://mcp-site:8000/internal/check",
            "check_path": "sites",
            // The team's memory (docs/MEMORY.md): a push to main on GitHub
            // touching it becomes a proposal (no branch protection on a
            // free org's private repos).
            "guarded": ["assistant/", "skills/", "tasks/", "scripts/"],
            "seed": "/seed/workspace",
            "description": "Les sites web (Hugo, un dossier sites/<nom>/ chacun, sites/main/ le premier) et les réglages de l'équipe. Une proposition du site = la branche wagu/<id de la proposition> ; main = le site en ligne (publié par proposal_publish).",
        })];
        for r in &cf.git.repos {
            if r.name == "workspace" || r.name.is_empty() || !r.name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
                bail!("customer.toml [[git.repos]]: invalid name {:?}", r.name);
            }
            let gh_name = r.github.as_deref().unwrap_or(&r.name);
            // On the team's own GitHub: HTTPS and the App's token
            // (cp/src/gh_app.rs); else the org's, SSH and a deploy key.
            let (url, key, token) = match &r.owner {
                Some(o) => (format!("https://github.com/{o}/{gh_name}.git"), None, Some(format!("/etc/wgd-git/{}", gh_app::TOKEN_FILE))),
                None => (format!("git@github.com:{gh_org}/{gh_name}.git"), Some(format!("/etc/wgd-git/{}.key", r.name)), None),
            };
            repos.push(serde_json::json!({
                "name": r.name,
                "url": url,
                "key": key,
                "token_file": token,
                "default_branch": r.default_branch,
                "protected": r.protected,
                "writers": r.writers,
                "create_branches": r.create_branches,
                "description": r.description,
            }));
        }
        Ok(serde_json::to_string_pretty(&serde_json::json!({ "repos": repos, "personal": true }))? + "\n")
    }
    fn write_git_config(&self, id: &str) -> Result<()> {
        fs::create_dir_all(self.mcp_dir(id))?;
        fs::write(self.mcp_dir(id).join("git.json"), self.git_config(id)?)?;
        Ok(())
    }
    fn customer_file(&self, id: &str) -> Result<CustomerFile> {
        let file = self.ws(id).join("customer.toml");
        let cf: CustomerFile =
            toml::from_str(&fs::read_to_string(&file)?).with_context(|| format!("parse {}", file.display()))?;
        if cf.customer.id != id {
            bail!("{} is for customer {:?}, not {id:?}", file.display(), cf.customer.id);
        }
        Ok(cf)
    }
    /// customer.env = the portable part (gopass `stack-env`) + this machine's paths.
    /// Paths of `dir` = the customer's state directory on that machine.
    fn env_with_dirs(&self, portable: &str, dir: &str) -> String {
        let mut s = portable.trim_end().to_string();
        s.push_str(&format!(
            "\nWORKSPACE_DIR={dir}/ws\nGATEWAY_DIR={dir}/gateway\nMCP_DIR={dir}/mcp\nPERSONA_DIR={dir}/persona\n\
             WWW_DIR={dir}/www\nWORK_DIR={dir}/work\nGIT_KEY_DIR={dir}/git\nREPOS_DIR={dir}/repos\nAGENT_DIR={dir}/agent\n"
        ));
        s
    }
}

/// customer.env lines that are paths on the machine (env_with_dirs).
const LOCAL_DIRS: [&str; 9] =
    ["WORKSPACE_DIR=", "GATEWAY_DIR=", "MCP_DIR=", "PERSONA_DIR=", "WWW_DIR=", "WORK_DIR=", "GIT_KEY_DIR=", "REPOS_DIR=", "AGENT_DIR="];

/// Lines of customer.env that do not depend on the machine.
fn portable_env(full: &str) -> String {
    full.lines()
        .filter(|l| !LOCAL_DIRS.iter().any(|k| l.starts_with(k)))
        // The previous agent's keys (legacy.rs): not carried any more.
        .filter(|l| !legacy::is_legacy_line(l))
        // The LLM slot comes from wagudesk.toml (Ctx::llm_env).
        .filter(|l| !["LLM_PROVIDER=", "LLM_BASE_URL=", "LLM_MODEL=", "VISION_MODEL=", "LLM_OWN="].iter().any(|k| l.starts_with(k)))
        .map(|l| format!("{l}\n"))
        .collect()
}

fn find_root(arg: Option<PathBuf>) -> Result<PathBuf> {
    if let Some(r) = arg {
        return Ok(r);
    }
    let mut d = std::env::current_dir()?;
    loop {
        // The product (its stack/ too): not a deployment's repository.
        if d.join("wagudesk.toml").exists() && d.join("stack").is_dir() {
            return Ok(d);
        }
        if !d.pop() {
            bail!("the wagudesk repository (wagudesk.toml, stack/) not found above the current directory (use --root)");
        }
    }
}

pub fn read_env_var(file: &Path, key: &str) -> Result<String> {
    let s = fs::read_to_string(file).with_context(|| format!("read {}", file.display()))?;
    s.lines()
        .find_map(|l| l.strip_prefix(&format!("{key}=")).map(str::to_string))
        .with_context(|| format!("{key} missing in {}", file.display()))
}

/// The network number (172.30.<n>.0/24, port base+n) of a new team: the
/// first one no team has (a team gone leaves a hole: never the number of a
/// team still there), 1 to 249 (172.30.250.0/24 is wgd-auth's bridge).
fn free_net(ctx: &Ctx) -> Result<usize> {
    let mut used = std::collections::BTreeSet::new();
    for e in fs::read_dir(ctx.customers())?.flatten() {
        let env = e.path().join("customer.env");
        if !env.exists() {
            continue;
        }
        let subnet = read_env_var(&env, "SUBNET")?;
        let n = subnet
            .strip_prefix("172.30.")
            .and_then(|r| r.split('.').next())
            .and_then(|n| n.parse::<usize>().ok())
            .with_context(|| format!("{}: SUBNET {subnet:?}", env.display()))?;
        used.insert(n);
    }
    free_net_in(&used)
}

fn free_net_in(used: &std::collections::BTreeSet<usize>) -> Result<usize> {
    (1..=249).find(|n| !used.contains(n)).context("no network left (172.30.1-249 all taken)")
}

fn valid_id(id: &str) -> Result<()> {
    let ok = !id.is_empty()
        && id.len() <= 40
        && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && !id.starts_with('-')
        // auth.<domain> is the sign-in.
        && id != "auth";
    if !ok {
        bail!("customer id must be [a-z0-9-], 1-40 chars, not \"auth\": {id:?}");
    }
    Ok(())
}

/// A new team's id: valid, and its hosts not already a site of another
/// team (`<site>-<team>.<domain>`).
pub(crate) fn valid_new_id(ctx: &Ctx, id: &str) -> Result<()> {
    valid_id(id)?;
    if let Some(who) = sites::host_taken(ctx, id).filter(|w| w.starts_with("the site")) {
        bail!("{id}.{} is already {who}: pick another id", ctx.cfg.public.domain);
    }
    Ok(())
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let root = find_root(cli.root)?;
    images::set_debug(cli.debug);
    let deployment = cli.deployment.clone().or_else(|| std::env::var_os("WGD_DEPLOYMENT").map(PathBuf::from));
    let config::Loaded { cfg, text, deployment } = config::load(&root, deployment)?;
    secrets::init(Some(cfg.server.vault.as_str()), Some(cfg.server.identity.as_str()));
    let ctx = Ctx { root, cfg, toml: text, deployment };
    if !ctx.cfg.server.local && ctx.cfg.deploy.ssh.is_empty() && needs_server(&cli.cmd) {
        bail!(
            "no deployment: this command works on a server, and no [deploy] ssh is set. Give the deployment's directory \
             (its wagudesk.toml): --deployment <dir> or WGD_DEPLOYMENT=<dir> (docs/operations/configuration.md)"
        );
    }
    // [deploy] cp, on the operator's machine: what changes the server goes
    // through wgd-cp.
    if ctx.cfg.deploy.cp && !ctx.cfg.server.local {
        let through = match &cli.cmd {
            Command::SyncUsers { remote, .. } | Command::ConnectMcp { remote, .. } | Command::Persona { remote, .. } => *remote,
            Command::Member { remote, .. } | Command::Byok { remote, .. } | Command::Github { remote, .. } | Command::Secret { remote, .. } | Command::Team { remote, .. } | Command::TeamConfig { remote, .. } => *remote,
            // new-customer too: the server numbers the teams (network, port),
            // a team made here could take the number of one made there.
            Command::Site { cmd: Some(SiteCommand::List), .. } => false,
            Command::Site { cmd: Some(_), remote, .. } => *remote,
            // The providers' keys and checks are the server's (its vault).
            Command::Ai { .. } => true,
            Command::SetPassword { .. } | Command::MailPassword { .. } | Command::DnsToken { .. } | Command::Llm { .. } | Command::Site { .. } | Command::NewCustomer { .. } => true,
            Command::Deploy { id, remote_build, dry_run, .. } if !dry_run => {
                if *remote_build {
                    bail!("[deploy] cp: no --remote-build (the server never builds)");
                }
                return team::forward_deploy(&ctx, id);
            }
            _ => false,
        };
        if through {
            return team::forward(&ctx);
        }
    }
    let operator = || "operator".to_string();
    match cli.cmd {
        Command::PublishTemplate => publish_template(&ctx),
        Command::NewCustomer { id, name, domain, memory } => new_customer(&ctx, &id, &name, &domain, memory),
        Command::CleanupLegacy { id, remote, apply, dry_run: _ } => legacy::cleanup(&ctx, &id, remote, apply),
        Command::Restore { id } => restore(&ctx, &id),
        Command::BackupEnv { id } => backup_env(&ctx, &id),
        Command::Up { id } => up(&ctx, &id),
        Command::Down { id } => run(ctx.compose(&id, false)?.args(["down"])),
        Command::Status => status(&ctx),
        Command::SyncUsers { id, remote } => sync_users(&ctx, &id, remote),
        Command::SetPassword { id, login, generate } => set_password(&ctx, &id, &login, generate),
        Command::ConnectMcp { id, remote } => connect_mcp(&ctx, &id, remote),
        Command::Deploy { id, remote_build, dry_run, images } => remote::deploy(&ctx, &id, remote_build, dry_run, images.as_deref()),
        Command::Images { cmd } => match cmd {
            ImagesCommand::Gen { check } => shards::gen(&ctx.root, check),
            ImagesCommand::Build { platform } => images::cmd_build(&ctx, platform),
            ImagesCommand::Ship { dry_run } => images::cmd_ship(&ctx, dry_run),
            ImagesCommand::Prune { dry_run } => images::cmd_prune(&ctx, dry_run),
        },
        Command::Persona { id, remote } => persona(&ctx, &id, remote),
        Command::Site { id, cmd: None, .. } => remote::push_site(&ctx, &id),
        Command::Site { id, cmd: Some(cmd), by, remote } => {
            let by = by.unwrap_or_else(operator);
            match cmd {
                SiteCommand::Add { name, title } => sites::add_cmd(&ctx, &id, &name, title.as_deref(), &by, remote),
                SiteCommand::Remove { name } => sites::remove_cmd(&ctx, &id, &name, &by, remote),
                SiteCommand::List => sites::list_cmd(&ctx, &id),
            }
        }
        Command::Llm { id } => llm::llm(&ctx, &id),
        Command::LlmPreset => llm::llm_preset(&ctx),
        Command::MailPassword { id, account } => mail::set_password(&ctx, &id, &account),
        Command::DnsToken { id } => dns::set_token(&ctx, &id),
        Command::Auth { cmd: AuthCommand::Provider { name } } => auth::set_provider(&ctx, &name),
        Command::Auth { cmd: AuthCommand::Up { remote } } => auth::up(&ctx, remote),
        Command::Otel { check } => otel::push(&ctx, check),
        Command::StripeSetup => llm::stripe_setup(&ctx),
        Command::Edge => remote::push_edge(&ctx),
        Command::Docs { dry_run } => docs::publish(&ctx, dry_run).map(|s| println!("docs: {s}")),
        Command::Backup { cmd } => match cmd {
            BackupCommand::Install => backup::install(&ctx),
            BackupCommand::Run { id, remote } => backup::run_now(&ctx, id.as_deref(), remote),
            BackupCommand::List { id } => backup::list(&ctx, &id),
            BackupCommand::Status => backup::status(&ctx),
            BackupCommand::Restore { id, backup: which, to, apply, remote, identity } => backup::restore(
                &ctx,
                backup::RestoreArgs { id: &id, which: &which, to: to.as_deref(), apply, remote, identity: identity.as_deref() },
            ),
        },
        Command::Member { id, cmd, by, remote } => {
            let by = by.unwrap_or_else(operator);
            let change = match &cmd {
                MemberCommand::Add { email, name, role, login, github } => team::Change::Add { email, name, role, login: login.as_deref(), github: github.as_deref() },
                MemberCommand::Remove { email } => team::Change::Remove { email },
                MemberCommand::Role { email, role } => team::Change::Role { email, role },
                MemberCommand::Github { email, login } => team::Change::Github { email, github: login.as_deref().unwrap_or("") },
            };
            team::member_cmd(&ctx, &id, change, &by, remote)
        }
        Command::Github { id, cmd, by, remote } => {
            let by = by.unwrap_or_else(operator);
            let account;
            let change = match &cmd {
                GithubCommand::Repos => return gh_app::repos_cmd(&ctx, &id),
                GithubCommand::Token => {
                    let on = gh_app::renew(&ctx, &id)?;
                    println!("  {id}: {}", if on { "GitHub token renewed" } else { "no repository on its own GitHub: no token" });
                    let pr = gh_app::pr_state(&ctx, &id);
                    println!(
                        "  {id}: pull requests (the agent's token): {}",
                        match pr.as_str() {
                            "on" => "renewed".to_string(),
                            "off" | "" => "none".to_string(),
                            m => format!("none, {m} (add them to the App, accept them on the installation)"),
                        }
                    );
                    return Ok(());
                }
                GithubCommand::Connect { installation } => {
                    account = gh_app::App::of(&ctx)?.account(*installation)?;
                    gh_app::Edit::Connect { installation: *installation, account: &account }
                }
                GithubCommand::Disconnect => gh_app::Edit::Disconnect,
                GithubCommand::Add { name, repo, description, branch, writers, protected } => {
                    let repo = repo.as_deref().unwrap_or(name);
                    account = match branch {
                        Some(b) => b.clone(),
                        None => gh_app::available(&ctx, &id)?
                            .iter()
                            .find(|r| r["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(repo)))
                            .and_then(|r| r["default_branch"].as_str().map(str::to_string))
                            .unwrap_or_else(|| "main".into()),
                    };
                    gh_app::Edit::Add { name, repo, description, default_branch: &account, writers, protected }
                }
                GithubCommand::Remove { name } => gh_app::Edit::Remove { name },
            };
            gh_app::change_cmd(&ctx, &id, change, &by, remote)
        }
        Command::Byok { id, cmd: ByokCommand::SetEndpoint, by, remote } => team::endpoint_cmd(&ctx, &id, &by.unwrap_or_else(operator), remote),
        Command::Byok { id, cmd, by, remote } => team::byok_cmd(&ctx, &id, matches!(cmd, ByokCommand::Set), &by.unwrap_or_else(operator), remote),
        Command::Ai { id, cmd, by, remote } => {
            let by = by.unwrap_or_else(operator);
            let opt = |o: Option<String>| o.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
            match cmd {
                AiCommand::ProviderSet { pid, kind, url, region, api_version, keep_key } => {
                    let p = team_llm::TeamProvider { id: pid, kind, url: opt(url), region: opt(region), api_version: opt(api_version) };
                    team_llm::cmd(&ctx, &id, "ai.provider.set", &by, team_llm::provider_set(&ctx, &id, &p, keep_key, &by, remote))
                }
                AiCommand::ProviderRemove { pid } => team_llm::cmd(&ctx, &id, "ai.provider.remove", &by, team_llm::provider_remove(&ctx, &id, &pid, &by)),
                AiCommand::Models { pid } => {
                    println!("{}", serde_json::to_string_pretty(&team_llm::models(&ctx, &id, &pid)?)?);
                    Ok(())
                }
                AiCommand::Test { pid, model } => team_llm::cmd(&ctx, &id, "ai.test", &by, team_llm::test(&ctx, &id, &pid, model.as_deref())),
                AiCommand::Usage { chat, images, dictation, tasks, fallback } => {
                    let u = team_llm::Usage { chat: chat.trim().into(), images: images.trim().into(), dictation: dictation.trim().into(), tasks: tasks.iter().map(|t| t.trim().to_string()).filter(|t| !t.is_empty()).collect(), fallback: fallback.trim().into() };
                    team_llm::cmd(&ctx, &id, "ai.usage", &by, team_llm::usage(&ctx, &id, &u, &by, remote))
                }
                AiCommand::Wagudesk => team_llm::cmd(&ctx, &id, "ai.wagudesk", &by, team_llm::wagudesk(&ctx, &id, &by, remote)),
            }
        }
        Command::Team { id, cmd, by, remote } => {
            let by = by.unwrap_or_else(operator);
            match cmd {
                TeamCommand::Create { name, domain, admin, admin_name, memory } => {
                    let admin = admin.as_deref().zip(admin_name.as_deref());
                    team::create_cmd(&ctx, &id, &name, &domain, admin, memory, &by, remote)
                }
                TeamCommand::Set { name, modules, monthly_usd, sites_max, memory, llm_fallback, byok } => {
                    let mut s = team_settings(name, &modules, monthly_usd.as_deref())?;
                    s.memory = memory;
                    s.byok = match byok.as_deref() {
                        None => None,
                        Some("on" | "true") => Some(true),
                        Some("off" | "false") => Some(false),
                        Some(x) => bail!("--byok {x:?}: on or off"),
                    };
                    s.llm_fallback = llm_fallback.map(|f| Some(f.trim().to_string()).filter(|f| f != "none" && !f.is_empty()));
                    s.sites_max = match sites_max.as_deref() {
                        None => None,
                        Some("default") => Some(None),
                        Some(x) => Some(Some(x.trim().parse::<u32>().with_context(|| format!("--sites-max {x:?}: a number or \"default\""))?)),
                    };
                    team::settings_cmd(&ctx, &id, &s, &by, remote)
                }
                TeamCommand::Op { name } => team_ops::op_cmd(&ctx, &id, &name, &by, remote),
                TeamCommand::Backup => team_ops::backup_cmd(&ctx, &id, &by, remote),
                TeamCommand::Restore { backup: which, confirm } => team_ops::restore_cmd(&ctx, &id, &which, &confirm, &by, remote),
                TeamCommand::Delete { confirm } => team_ops::delete_cmd(&ctx, &id, &confirm, &by, remote),
            }
        }
        Command::Secret { id, cmd, by, remote } => {
            let (set, kind, account) = match cmd {
                SecretCommand::Set { kind, account } => (true, kind, account),
                SecretCommand::Remove { kind, account } => (false, kind, account),
            };
            team::secret_cmd(&ctx, &id, &kind, account.as_deref().unwrap_or(""), set, &by.unwrap_or_else(operator), remote)
        }
        Command::TeamConfig { id, section, by, remote } => team_config::cmd(&ctx, &id, &section, &by.unwrap_or_else(operator), remote),
        Command::Secrets { cmd } => match cmd {
            SecretsCommand::Init { operator, identity } => {
                let v = secrets::vault().context("wagudesk.toml: no [server] vault")?;
                let identity = identity.or_else(|| secrets::configured_identity().map(Path::to_path_buf)).context("--identity, or [server] identity in wagudesk.toml")?;
                secrets::init_vault(v, &identity, &operator)
            }
            SecretsCommand::Migrate => team::migrate(&ctx),
            SecretsCommand::MigratePaths { dry_run } => secrets::migrate_paths(&ctx, dry_run),
            SecretsCommand::Export => team::export(&ctx),
            SecretsCommand::Import => team::import(),
            SecretsCommand::Dump => team::dump(),
        },
        Command::Config { cmd: ConfigCommand::Show } => {
            match &ctx.deployment {
                Some(d) => println!("# product {}/wagudesk.toml + deployment {}/wagudesk.toml", ctx.root.display(), d.display()),
                None => println!("# product {}/wagudesk.toml (no deployment)", ctx.root.display()),
            }
            print!("{}", config::show(&ctx.toml, &ctx.cfg)?);
            Ok(())
        }
        Command::Serve => serve::serve(ctx),
        Command::Server { cmd: ServerCommand::Install { step } } => server::install(&ctx, &step),
        Command::Release { teams, server: true, commit: Some(c), run: Some(r), .. } => release::release_server(&ctx, &c, r, &teams, false),
        Command::Release { teams, dry_run, .. } => release::release(&ctx, &teams, dry_run, false),
        Command::Ci { cmd } => match cmd {
            CiCommand::Install => ci::install(&ctx),
            CiCommand::Status => ci::status(&ctx),
            CiCommand::Remove => ci::remove(&ctx),
        },
        Command::EagerRelease { teams, dry_run } => release::release(&ctx, &teams, dry_run, true),
        Command::Pull { id } => run(Cmd::new("git").arg("-C").arg(ctx.ws(&id)).args(["pull", "--ff-only"]).gh_auth(&ctx.gh()?)),
    }
}

/// The commands that act on the server (ssh, rsync, the server's wgd):
/// they need a deployment ([deploy] ssh) on the operator's machine.
fn needs_server(cmd: &Command) -> bool {
    match cmd {
        Command::SyncUsers { remote, .. } | Command::ConnectMcp { remote, .. } | Command::Persona { remote, .. } => *remote,
        Command::Member { remote, .. } | Command::Byok { remote, .. } | Command::Github { remote, .. } | Command::Secret { remote, .. } | Command::Team { remote, .. } | Command::TeamConfig { remote, .. } | Command::Ai { remote, .. } => *remote,
        Command::Site { cmd: None, .. } => true,
        Command::Site { cmd: Some(SiteCommand::List), .. } => false,
        Command::Site { remote, .. } => *remote,
        Command::Deploy { .. } | Command::Edge | Command::Otel { .. } | Command::Ci { .. } | Command::Release { .. } | Command::EagerRelease { .. } => true,
        Command::Images { cmd: ImagesCommand::Ship { dry_run } } => !dry_run,
        Command::Images { cmd: ImagesCommand::Prune { .. } } => true,
        Command::Docs { dry_run } => !dry_run,
        Command::Auth { cmd: AuthCommand::Up { remote } } => *remote,
        Command::Backup { cmd } => match cmd {
            BackupCommand::Run { remote, .. } | BackupCommand::Restore { remote, .. } => *remote,
            BackupCommand::Install | BackupCommand::List { .. } | BackupCommand::Status => true,
        },
        Command::Server { cmd: ServerCommand::Install { step } } => step != "show",
        Command::Secrets { cmd: SecretsCommand::Migrate | SecretsCommand::Export } => true,
        _ => false,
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

fn new_customer(ctx: &Ctx, id: &str, name: &str, domain: &str, memory: MemoryMode) -> Result<()> {
    new_customer_with(ctx, id, name, domain, None, memory, "operator")
}

/// clap's `--memory files|cards`.
pub fn parse_memory(s: &str) -> Result<MemoryMode> {
    MemoryMode::parse(s)
}

/// A new workspace's memory in one form (docs/MEMORY.md §12.5): the
/// template holds both, `assistant/context.md` + `assistant/notes/` (files)
/// and `assistant/fiches/` (cards); the other one goes. Cards: customer.toml
/// [agent] memory = "cards" too. A template published before it had
/// fiches/ (`wgd publish-template` not run since): the files form stays,
/// the admin passes it in cards from the « Mémoire » page.
fn memory_form(ws: &Path, memory: MemoryMode) -> Result<()> {
    let a = ws.join("assistant");
    let cards = memory == MemoryMode::Cards && a.join("fiches/README.md").exists();
    if memory == MemoryMode::Cards && !cards {
        println!("the template has no assistant/fiches/ (run `wgd publish-template`): the memory starts in files");
    }
    let gone: &[&str] = if cards { &["context.md", "notes"] } else { &["fiches"] };
    for g in gone {
        let p = a.join(g);
        if p.is_dir() {
            fs::remove_dir_all(&p)?;
        } else if p.exists() {
            fs::remove_file(&p)?;
        }
    }
    if memory == MemoryMode::Cards {
        let file = ws.join("customer.toml");
        let text = team::edit_settings(&fs::read_to_string(&file)?, &team::Settings { memory: Some(MemoryMode::Cards), ..Default::default() })?;
        fs::write(&file, text)?;
        println!("memory: cards");
    }
    Ok(())
}

/// new-customer, and its first admin (email, name) in customer.toml.
pub fn new_customer_with(ctx: &Ctx, id: &str, name: &str, domain: &str, admin: Option<(&str, &str)>, memory: MemoryMode, by: &str) -> Result<()> {
    valid_new_id(ctx, id)?;
    // Its number first: nothing is made when there is none (or a team's
    // customer.env cannot be read).
    let net = free_net(ctx)?;
    if let Some((email, aname)) = admin {
        // Checked before anything is made.
        team::edit_members("[customer]\nid = \"x\"\nname = \"x\"\n", &team::Change::Add { email, name: aname, role: "admin", login: None, github: None })?;
    }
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

    // 2. The workspace's age key: private part to gopass (the vault on the
    //    server) only.
    let (key, recipient) = secrets::keygen();
    let key_path = ctx.secret(id, "age");
    secret_put(&key_path, &key)?;
    println!("age key in {key_path} (recipient {recipient})");

    // 3. Placeholders.
    let vars = [
        ("{{WGD_CUSTOMER_ID}}", id),
        ("{{WGD_CUSTOMER_NAME}}", name),
        ("{{WGD_SSO_DOMAIN}}", domain),
        ("{{WGD_AGE_RECIPIENT}}", recipient.as_str()),
    ];
    util::render_tree(&ws, &vars)?;
    if let Some((email, aname)) = admin {
        let file = ws.join("customer.toml");
        let text = team::edit_members(&fs::read_to_string(&file)?, &team::Change::Add { email, name: aname, role: "admin", login: None, github: None })?;
        fs::write(&file, text)?;
        println!("first admin: {email}");
    }
    memory_form(&ws, memory)?;

    // 4. Encrypted secrets file from the example (no values yet). Nothing
    //    reads it (the stack's secrets are in gopass or the vault): without
    //    sops (the server), left out.
    if run_out(Cmd::new("sh").args(["-c", "command -v sops"]).quiet_stderr()).is_ok() {
        run(Cmd::new("sops")
            .args(["encrypt", "--filename-override", "secrets.sops.yaml", "--output", "secrets.sops.yaml", "secrets.example.yaml"])
            .cwd(&ws))?;
    } else {
        println!("no sops here: secrets.sops.yaml left out (nothing reads it)");
    }
    let git = |args: &[&str]| Cmd::new("git").arg("-C").arg(&ws).args(args.iter().copied());
    let author = format!("{by} <{}>", if by.contains('@') { by } else { "wgd@localhost" });
    run(git(&["add", "-A"]))?;
    run(git(&["-c", "user.name=wgd", "-c", "user.email=wgd@localhost", "commit", "-q", "--author", &author, "-m", &format!("Customer {id}: {name}")]))?;
    run(git(&["push", "-q", "origin", "HEAD"]).gh_auth(&gh))?;

    // 5. Stack config: customer n gets port base+n and network 172.30.<n>.0/24
    //    (gateway .10, mcp-site .11). Portable part to gopass.
    let port = ctx.cfg.stack.base_port + net as u16;
    let portable = format!(
        "CUSTOMER={id}\nPORT={port}\nPOSTGRES_PASSWORD={}\n\
         SUBNET=172.30.{net}.0/24\nGATEWAY_IP=172.30.{net}.10\n\
         MCP_IP=172.30.{net}.11\nPUBLIC_DOMAIN={}\n",
        random_hex(24),
        ctx.cfg.public.domain,
    );
    secret_put(&ctx.secret(id, "stack-env"), &portable)?;
    init_local_dirs(ctx, id)?;
    let env = ctx.env_with_dirs(&portable, &ctx.cdir(id).display().to_string());
    util::write_private(&ctx.env_file(id), &env)?;
    println!("stack config {} (port 127.0.0.1:{port}), portable part in gopass {}", ctx.env_file(id).display(), ctx.secret(id, "stack-env"));
    println!("next: wgd up {id} && wgd sync-users {id}");
    Ok(())
}

/// Gateway (no users until sync-users) and MCP users (none until connect-mcp).
fn init_local_dirs(ctx: &Ctx, id: &str) -> Result<()> {
    let gw = ctx.gateway_dir(id);
    fs::create_dir_all(&gw)?;
    if !gw.join("users.caddy").exists() {
        fs::copy(ctx.root.join("stack/gateway/default/users.caddy"), gw.join("users.caddy"))?;
    }
    for sub in ["www", "work", "git", "repos"] {
        fs::create_dir_all(ctx.cdir(id).join(sub))?;
    }
    fs::create_dir_all(ctx.persona_dir(id))?;
    let mcp = ctx.mcp_dir(id);
    fs::create_dir_all(&mcp)?;
    if !mcp.join("users.json").exists() {
        fs::write(mcp.join("users.json"), "[]\n")?;
    }
    Ok(())
}

fn restore(ctx: &Ctx, id: &str) -> Result<()> {
    valid_id(id)?;
    if ctx.env_file(id).exists() {
        bail!("customer {id} already exists here ({})", ctx.env_file(id).display());
    }
    let portable = util::secret_get_full(&ctx.secret(id, "stack-env")).context("no stack-env in gopass (wgd backup-env on the original machine)")?;
    fs::create_dir_all(ctx.cdir(id))?;
    let ws = ctx.ws(id);
    if !ws.exists() {
        let gh = ctx.gh()?;
        run(Cmd::new("git").args(["clone", "-q", &gh.remote(&ctx.repo_name(id))]).arg(&ws).gh_auth(&gh))?;
    }
    init_local_dirs(ctx, id)?;
    let env = ctx.env_with_dirs(&portable, &ctx.cdir(id).display().to_string());
    util::write_private(&ctx.env_file(id), &env)?;
    println!("restored {id} in {}; logins: wgd sync-users {id} [--remote]; MCP: wgd connect-mcp {id} [--remote]", ctx.cdir(id).display());
    Ok(())
}

fn backup_env(ctx: &Ctx, id: &str) -> Result<()> {
    let full = fs::read_to_string(ctx.env_file(id))?;
    let path = ctx.secret(id, "stack-env");
    secret_put(&path, &portable_env(&full))?;
    println!("portable customer.env of {id} saved to gopass {path}");
    Ok(())
}

fn up(ctx: &Ctx, id: &str) -> Result<()> {
    init_local_dirs(ctx, id)?;
    ctx.write_git_config(id)?;
    // wgd-agent's members (with their MCP bearers), MCP servers, persona.
    ctx.write_agent_files(id)?;
    persona(ctx, id, false)?;
    // The gateway's users and sign-in for this mode (basic or wgd-auth),
    // before it starts: its Caddyfile imports them.
    if let Ok(cf) = ctx.customer_file(id) {
        render_gateway(ctx, id, &cf, false)?;
    }
    // A Postgres volume from before 2026-12-24: renamed first (legacy.rs).
    legacy::pg_rename_local(ctx, id)?;
    run(ctx.compose(id, true)?.args(["up", "-d", "--build", "--quiet-pull", "--remove-orphans"]))?;
    if ctx.sso(false) {
        // The local wgd-auth (`wgd auth up`) on this network, and its users.
        auth::connect(ctx, id, false).context("no local wgd-auth? `wgd auth up` first")?;
        auth::push_users(ctx, false)?;
    }
    let t0 = std::time::Instant::now();
    while agent_health(ctx, id) != "ready" {
        if t0.elapsed() > std::time::Duration::from_secs(300) {
            bail!("{id}: the agent is not ready after 5 min (docker compose logs agent)");
        }
        std::thread::sleep(std::time::Duration::from_secs(2));
    }
    println!("{id}: ready at http://127.0.0.1:{}", read_env_var(&ctx.env_file(id), "PORT")?);
    Ok(())
}

/// The local agent's /health, from inside its container (not published).
fn agent_health(ctx: &Ctx, id: &str) -> String {
    let Ok(c) = ctx.compose(id, false) else { return "no stack".into() };
    match run_out(c.args(["exec", "-T", "agent", "wget", "-qO-", "-T", "3", "http://127.0.0.1:3000/health"]).quiet_stderr()) {
        Ok(_) => "ready".into(),
        Err(_) => "down".into(),
    }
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
        let health = agent_health(ctx, &id);
        let deployed = if ctx.cdir(&id).join("deployed").exists() { " (deployed)" } else { "" };
        println!("{id:<16} :{port:<5} {health:<12} {svc}{deployed}");
    }
    Ok(())
}

fn sync_users(ctx: &Ctx, id: &str, remote_stack: bool) -> Result<()> {
    let cf = ctx.customer_file(id)?;
    for u in &cf.users {
        println!("  ok      {} ({})", u.email, u.role);
    }
    let n = render_gateway(ctx, id, &cf, remote_stack)?;
    if ctx.sso(remote_stack) {
        auth::push_users(ctx, remote_stack)?;
    }
    if remote_stack {
        remote::push_gateway(ctx, id)?;
    } else {
        run(ctx.compose(id, false)?.args(["exec", "-T", "gateway", "caddy", "reload", "--config", "/etc/caddy/Caddyfile"]))?;
    }
    println!("  gateway: {n} login(s), reloaded");
    // The agent's members (it re-reads members.json when it changes).
    ctx.write_agent_files(id)?;
    if remote_stack {
        ctx.push_agent_files(id)?;
    }
    Ok(())
}

fn set_password(ctx: &Ctx, id: &str, login: &str, generate: bool) -> Result<()> {
    let pw = if generate {
        // 24 chars from 18 random bytes, URL-safe alphabet.
        util::random_password(24)
    } else {
        let mut pw = String::new();
        std::io::stdin().read_line(&mut pw)?;
        pw.trim_end_matches(['\n', '\r']).to_string()
    };
    if pw.is_empty() {
        bail!("empty password (pass it on stdin, or --generate)");
    }
    let path = ctx.secret(id, &format!("login/{login}"));
    secret_put(&path, &pw)?;
    if pw.len() < MIN_PUBLIC_PASSWORD {
        println!("warning: shorter than {MIN_PUBLIC_PASSWORD} chars: refused for a deployed stack");
    }
    println!("password for {login} in gopass {path} (gopass show -c {path}); apply: wgd sync-users {id} [--remote]");
    Ok(())
}

/// users.caddy for the gateway (stack/gateway/Caddyfile): the sign-in
/// (wgd_auth) and {wgd_user} (the signed-in login, wgd_maps), for the users
/// of customer.toml whose email the team's domain allows.
/// - Sign-in by wgd-auth (Ctx::sso): Caddy forward_auth to it, which sets
///   X-Wgd-User (wgd-auth checks the email against the team; with [auth]
///   password, also the team's own passwords: auth::render_users).
/// - Basic auth: bcrypt; only users with a password in gopass; for a
///   deployed stack, only passwords of at least MIN_PUBLIC_PASSWORD chars.
fn render_gateway(ctx: &Ctx, id: &str, cf: &CustomerFile, public: bool) -> Result<usize> {
    let sso = ctx.sso(public);
    let mut auth = String::new();
    let mut n = 0;
    for u in &cf.users {
        let login = u.login();
        if !login.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_') {
            println!("  gateway: skip {login} (login must be [A-Za-z0-9._-])");
            continue;
        }
        // Basic auth: the passwords are the sign-in (wgd-auth checks its own).
        if !sso {
            let Ok(pw) = secret_get(&ctx.secret(id, &format!("login/{login}"))) else {
                println!("  gateway: skip {login} (no password in gopass)");
                continue;
            };
            if public && pw.len() < MIN_PUBLIC_PASSWORD {
                println!("  gateway: skip {login} (password < {MIN_PUBLIC_PASSWORD} chars on a public stack: wgd set-password {id} {login} --generate)");
                continue;
            }
            let hash = run_out(
                Cmd::new("docker").args(["run", "--rm", "-i", "caddy:2-alpine", "caddy", "hash-password"])
                    .stdin(&format!("{pw}\n")).quiet_stderr(),
            )?;
            let hash = hash.trim();
            if !hash.starts_with("$2") {
                bail!("caddy hash-password: unexpected output");
            }
            auth.push_str(&format!("\t\t{login} {hash}\n"));
        }
        n += 1;
    }
    let (wgd_auth, user_src) = if sso {
        (
            "(wgd_auth) {\n\
             \tforward_auth {$WGD_AUTH_URL:http://127.0.0.1:9} {\n\
             \t\turi /verify\n\
             \t\theader_up X-Wgd-Customer \"{$WGD_CUSTOMER}\"\n\
             \t\tcopy_headers X-Wgd-User\n\
             \t}\n}\n"
                .to_string(),
            "{http.request.header.X-Wgd-User}",
        )
    } else {
        (format!("(wgd_auth) {{\n\tbasic_auth bcrypt \"{id}\" {{\n{auth}\t}}\n}}\n"), "{http.auth.user.id}")
    };
    let body = if n == 0 {
        fs::read_to_string(ctx.root.join("stack/gateway/default/users.caddy"))?
    } else {
        format!(
            "# Generated by `wgd sync-users {id}`: do not edit, do not commit.\n\
             {wgd_auth}\
             (wgd_maps) {{\n\
             \tmap {user_src} {{wgd_user}} {{\n\t\t~^([A-Za-z0-9._-]+)$ \"${{1}}\"\n\t}}\n\
             }}\n"
        )
    };
    fs::create_dir_all(ctx.gateway_dir(id))?;
    let file = ctx.gateway_dir(id).join("users.caddy");
    util::write_private_replace(&file, &body)?;
    Ok(n)
}

/// One bearer per user for the team's MCP servers (gopass `mcp/<login>`):
/// the servers only get their SHA-256 (mcp/users.json, with login and role:
/// who is calling), the agent the bearers themselves (members.json), to
/// call them as that user (inside the stack only).
fn connect_mcp(ctx: &Ctx, id: &str, remote_stack: bool) -> Result<()> {
    use sha2::{Digest, Sha256};
    let cf = ctx.customer_file(id)?;
    let mut records = Vec::new();
    for u in &cf.users {
        let login = u.login();
        let path = ctx.secret(id, &format!("mcp/{login}"));
        let bearer = match secret_get(&path) {
            Ok(b) if b.starts_with("wmcp_") => b,
            _ => {
                let b = format!("wmcp_{}", random_hex(32));
                secret_put(&path, &b)?;
                println!("  {login}: new bearer in gopass {path}");
                b
            }
        };
        let sha = hex::encode(Sha256::digest(bearer.as_bytes()));
        records.push(serde_json::json!({"sha256": sha, "login": login, "email": u.email, "role": u.role}));
    }
    init_local_dirs(ctx, id)?;
    fs::write(ctx.mcp_dir(id).join("users.json"), serde_json::to_string_pretty(&records)? + "\n")?;
    if remote_stack {
        remote::push_mcp_users(ctx, id)?;
    }
    println!("  MCP servers: {} user(s) in {}", records.len(), ctx.mcp_dir(id).join("users.json").display());
    // wgd-agent: the same bearers (members.json).
    ctx.write_agent_files(id)?;
    if remote_stack {
        ctx.push_agent_files(id)?;
    }
    Ok(())
}

/// AGENT.md, the agent's persona: wagudesk's (stack/persona/base.md) with
/// the customer's name, the team and what the assistant can do (the modules
/// that are on, those off said so), the improvement notes
/// (persona/improvements.md, between markers), then its invariant sections
/// (persona/invariants.md). The agent fills the rest at each answer from
/// the workspace's main and the member's own repository
/// (agent/src/memory.rs): the assistant's name and brand tone ({{NOM}},
/// {{TON_MARQUE}}), the memory ({{MEMOIRE}}), whether the improvement notes
/// stay (assistant.toml `improvements`). It
/// re-reads the file when it changes: writing it is enough.
fn persona(ctx: &Ctx, id: &str, remote_stack: bool) -> Result<()> {
    let cf = ctx.customer_file(id)?;
    let team = if cf.users.is_empty() {
        "l'équipe".to_string()
    } else {
        cf.users
            .iter()
            .map(|u| if u.role == "admin" { format!("{} (admin)", u.name) } else { u.name.clone() })
            .collect::<Vec<_>>()
            .join(", ")
    };
    let dir = ctx.root.join("stack/persona");
    // What the assistant can do today: kept in step with the MCP tools (and
    // those of the modules that are on: code workspace, accounting…).
    let mut caps = fs::read_to_string(dir.join("capabilities.md"))?.trim().to_string();
    for (on, file) in [(cf.modules.code, "capabilities-code.md"), (cf.modules.compta, "capabilities-compta.md"), (cf.modules.mail, "capabilities-mail.md"), (cf.modules.dns, "capabilities-dns.md"), (ctx.cfg.llm.openrouter.is_some(), "capabilities-llm.md")] {
        if on {
            caps.push_str("\n\n");
            caps.push_str(fs::read_to_string(dir.join(file))?.trim());
        }
    }
    // The modules that are off: said plainly, so it neither promises them
    // nor pretends they do not exist.
    let off: Vec<&str> = [(cf.modules.mail, "lire ou envoyer des mails"), (cf.modules.compta, "la compta"), (cf.modules.dns, "le nom de domaine (DNS)")]
        .into_iter()
        .filter_map(|(on, what)| (!on).then_some(what))
        .collect();
    if !off.is_empty() {
        caps.push_str(&format!("\n\nPas activé pour l'équipe (dis-le simplement ; c'est l'opérateur wagudesk qui l'active) : {}.", off.join(", ")));
    }
    let template = fs::read_to_string(dir.join("base.md"))?
        .replace("{{CLIENT}}", &cf.customer.name)
        .replace("{{EQUIPE}}", &team)
        .replace("{{CAPACITES}}", &caps);
    // The improvement notes, between markers: the agent drops them when
    // the team's assistant.toml says `improvements = false` (memory.rs).
    let improvements = fs::read_to_string(dir.join("improvements.md"))?;
    let invariants = fs::read_to_string(dir.join("invariants.md"))?;
    let agent = format!(
        "{}\n\n{{{{MEMOIRE}}}}\n\n<!-- ameliorations -->\n{}\n<!-- /ameliorations -->\n\n{}\n",
        template.trim_end(),
        improvements.trim(),
        invariants.trim()
    );
    fs::create_dir_all(ctx.persona_dir(id))?;
    let file = ctx.persona_dir(id).join("AGENT.md");
    fs::write(&file, &agent)?;
    // The persona's former file name: gone.
    let _ = fs::remove_file(ctx.persona_dir(id).join("SYSTEM.md"));
    println!("persona {} ({} bytes), team {team}; name, tone and memory read live", file.display(), agent.len());
    if remote_stack {
        remote::push_persona(ctx, id)?;
        println!("on the server (applies from the next answer)");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn free_networks() {
        let set = |v: &[usize]| v.iter().copied().collect::<std::collections::BTreeSet<_>>();
        assert_eq!(free_net_in(&set(&[])).unwrap(), 1);
        assert_eq!(free_net_in(&set(&[1, 2, 3])).unwrap(), 4);
        // A team gone (2): the hole, never the number of a team still there.
        assert_eq!(free_net_in(&set(&[1, 3])).unwrap(), 2);
        // 250 is wgd-auth's bridge: never given.
        assert!(free_net_in(&(1..=249).collect()).is_err());
    }

    /// The template's memory in both forms; a new workspace keeps one.
    #[test]
    fn memory_forms() {
        let tpl = Path::new(env!("CARGO_MANIFEST_DIR")).join("../template/workspace");
        let ws = std::env::temp_dir().join(format!("wgd-memory-form-{}", std::process::id()));
        let copy = |dst: &Path| {
            let _ = fs::remove_dir_all(dst);
            fs::create_dir_all(dst.join("assistant/notes")).unwrap();
            fs::create_dir_all(dst.join("assistant/fiches")).unwrap();
            for f in ["customer.toml", "assistant/assistant.toml", "assistant/context.md", "assistant/notes/README.md", "assistant/fiches/README.md", "assistant/fiches/l-equipe.md"] {
                fs::copy(tpl.join(f), dst.join(f)).unwrap_or_else(|e| panic!("template/workspace/{f}: {e}"));
            }
        };
        let parsed = |dst: &Path| toml::from_str::<CustomerFile>(&fs::read_to_string(dst.join("customer.toml")).unwrap()).unwrap();
        // Files (the default): fiches/ goes, customer.toml as it was.
        copy(&ws);
        let before = fs::read_to_string(ws.join("customer.toml")).unwrap();
        memory_form(&ws, MemoryMode::Files).unwrap();
        assert!(ws.join("assistant/context.md").exists() && ws.join("assistant/notes/README.md").exists() && !ws.join("assistant/fiches").exists());
        assert_eq!(fs::read_to_string(ws.join("customer.toml")).unwrap(), before);
        assert_eq!(parsed(&ws).agent.memory, MemoryMode::Files);
        // Cards: context.md and notes/ go, fiches/ stays, [agent] memory = "cards".
        copy(&ws);
        memory_form(&ws, MemoryMode::Cards).unwrap();
        assert!(!ws.join("assistant/context.md").exists() && !ws.join("assistant/notes").exists());
        assert!(ws.join("assistant/fiches/README.md").exists() && ws.join("assistant/fiches/l-equipe.md").exists() && ws.join("assistant/assistant.toml").exists());
        assert_eq!(parsed(&ws).agent.memory, MemoryMode::Cards);
        // A template without fiches/ (not published again): files kept, the flag set.
        copy(&ws);
        fs::remove_dir_all(ws.join("assistant/fiches")).unwrap();
        memory_form(&ws, MemoryMode::Cards).unwrap();
        assert!(ws.join("assistant/context.md").exists() && parsed(&ws).agent.memory == MemoryMode::Cards);
        let _ = fs::remove_dir_all(&ws);
    }
}
