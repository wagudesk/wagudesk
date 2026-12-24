//! A team's own GitHub (docs/CONTROL-PLANE.md §5): wagudesk's GitHub App
//! (wagudesk.toml [github.app]) installed on the team's org or account, its
//! repositories in mcp-git next to the workspace.
//!
//! - Connect: the team's admin installs the App from the team page and
//!   picks the repositories it may see. GitHub sends them back to wgd-auth
//!   (/github/callback) with the installation and a user code; wgd-cp takes
//!   the installation only if that user can see it (the code exchanged for
//!   a user token, GET /user/installations): an installation id alone
//!   proves nothing. customer.toml gets `[github] installation, account`.
//! - Repositories: added by the team's admins as `[[git.repos]]` with
//!   `owner = <account>`. mcp-git reaches them over HTTPS with one token
//!   (customers/<id>/git/github.token): an installation token limited to
//!   these repositories, Contents: write, valid 1 h, renewed every 50 min
//!   by `wgd serve` in place. No deploy key, no admin right on their side.
//! - Draft pull requests (agent/src/github.rs, docs/BACKLOG.md 13): a
//!   second installation token, for the agent (customers/<id>/agent/
//!   github.token, AGENT_DIR, 0600 like members.json), limited to the same
//!   repositories with PR_PERMISSIONS only (no Contents: the agent never
//!   pushes), renewed with the first one. Written only when the
//!   installation has been granted all of PR_PERMISSIONS (GET
//!   /app/installations/<n> `permissions`): otherwise the file is removed,
//!   which turns the feature off in the agent (no tools, no page), wgd-cp
//!   says which permissions are missing (stderr, `wgd github <id> token`,
//!   the team page's `pr` field) rather than handing out a token that
//!   would only get 403s. Teams without the App (deploy keys): no file.
//!   A team that develops (customer.toml `[agent] develop = true`,
//!   docs/developers/self-development.md): DEVELOP_PERMISSIONS on top
//!   (Contents: write for the merge from the chat, Actions: write for the
//!   release workflow), required and reported missing the same way.
//! - Disconnect: their repositories out of customer.toml, the tokens gone,
//!   the installation deleted. Their repositories are never touched.
//!
//! Every change: a commit in customer.toml (author: who acts), then
//! git.json, the tokens and mcp-git restarted; a line in the team's history.

use anyhow::{bail, Context, Result};
use base64::Engine;
use rsa::pkcs1v15::SigningKey;
use rsa::signature::{SignatureEncoding, Signer};
use serde_json::{json, Value};

use crate::gh::Github;
use crate::{remote, secrets, team, Ctx, GithubAppCfg};

/// Where mcp-git finds the token (GIT_KEY_DIR, mounted at /etc/wgd-git).
pub const TOKEN_FILE: &str = "github.token";
/// Where the agent finds its token (AGENT_DIR, mounted at /etc/wgd-agent;
/// AGENT_GITHUB_TOKEN_FILE in stack/compose.yml).
pub const AGENT_TOKEN_FILE: &str = "github.token";
/// What the agent's token needs (draft pull requests and their commit
/// statuses). The App must have them, and each installation must have
/// accepted them.
pub const PR_PERMISSIONS: &[(&str, &str)] = &[("pull_requests", "write"), ("statuses", "read"), ("metadata", "read")];
/// Asked for too when the installation has it: the check runs (GitHub
/// Actions) beside the statuses. Without it, the statuses only.
pub const PR_OPTIONAL: &[(&str, &str)] = &[("checks", "read")];
/// Needed on top for a team that develops (customer.toml `[agent] develop
/// = true`, docs/developers/self-development.md): the merge from the chat
/// (Contents: write; the agent still never pushes) and the release
/// workflow started from the chat (Actions: write). Never asked for
/// another team.
pub const DEVELOP_PERMISSIONS: &[(&str, &str)] = &[("contents", "write"), ("actions", "write")];

/// What the agent's token needs: PR_PERMISSIONS, and DEVELOP_PERMISSIONS
/// for a team that develops.
pub fn agent_permissions(develop: bool) -> impl Iterator<Item = &'static (&'static str, &'static str)> {
    PR_PERMISSIONS.iter().chain(DEVELOP_PERMISSIONS.iter().filter(move |_| develop))
}

/// Those the agent's token needs (`agent_permissions`) the installation
/// was not granted (`granted`: its `permissions`, e.g. {"contents":
/// "write", "metadata": "read"}), as "pull_requests: write".
pub fn missing_pr_permissions(granted: &Value, develop: bool) -> Vec<String> {
    let rank = |l: &str| match l {
        "read" => 1,
        "write" => 2,
        "admin" => 3,
        _ => 0,
    };
    agent_permissions(develop)
        .filter(|(name, need)| rank(granted.get(*name).and_then(Value::as_str).unwrap_or("")) < rank(need))
        .map(|(name, need)| format!("{name}: {need}"))
        .collect()
}
/// The permissions the agent's token asks for: `agent_permissions` (with
/// DEVELOP_PERMISSIONS for a team that develops) and those of PR_OPTIONAL
/// the installation has (`granted`).
pub fn pr_token_permissions(granted: &Value, develop: bool) -> serde_json::Map<String, Value> {
    let has = |name: &str| granted.get(name).and_then(Value::as_str).is_some_and(|l| matches!(l, "read" | "write" | "admin"));
    agent_permissions(develop).chain(PR_OPTIONAL.iter().filter(|(k, _)| has(k))).map(|(k, v)| (k.to_string(), json!(v))).collect()
}

/// How often `wgd serve` renews the tokens (they last an hour).
pub const RENEW_SECS: u64 = 50 * 60;

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn b64url(data: &[u8]) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(data)
}

pub struct App {
    cfg: GithubAppCfg,
    key: rsa::RsaPrivateKey,
}

impl App {
    pub fn of(ctx: &Ctx) -> Result<App> {
        let cfg = ctx.cfg.github.app.clone().context("wagudesk.toml: no [github.app]")?;
        let pem = secrets::get_full(&cfg.key_gopass).with_context(|| format!("the App's key ({})", cfg.key_gopass))?;
        let key = {
            use rsa::pkcs1::DecodeRsaPrivateKey;
            use rsa::pkcs8::DecodePrivateKey;
            rsa::RsaPrivateKey::from_pkcs1_pem(pem.trim()).or_else(|_| rsa::RsaPrivateKey::from_pkcs8_pem(pem.trim())).context("the App's key: not an RSA key (PEM)")?
        };
        Ok(App { cfg, key })
    }


    /// The App itself (RS256, 9 minutes).
    fn jwt(&self) -> Result<String> {
        let t = now();
        let head = b64url(json!({ "alg": "RS256", "typ": "JWT" }).to_string().as_bytes());
        let body = b64url(json!({ "iat": t.saturating_sub(60), "exp": t + 540, "iss": self.cfg.client_id }).to_string().as_bytes());
        let input = format!("{head}.{body}");
        let sig = SigningKey::<sha2::Sha256>::new(self.key.clone()).try_sign(input.as_bytes()).context("sign the App's JWT")?;
        Ok(format!("{input}.{}", b64url(&sig.to_bytes())))
    }

    fn as_app(&self) -> Result<Github> {
        Github::new("", self.jwt()?)
    }

    /// The org or account an installation is on.
    pub fn account(&self, installation: u64) -> Result<String> {
        let v = self.as_app()?.expect("GET", &format!("/app/installations/{installation}"), None, &[200])?;
        v.pointer("/account/login").and_then(Value::as_str).map(str::to_string).context("GitHub: an installation without account")
    }

    /// The permissions the installation was granted (accepted by its org).
    pub fn granted(&self, installation: u64) -> Result<Value> {
        let v = self.as_app()?.expect("GET", &format!("/app/installations/{installation}"), None, &[200])?;
        Ok(v.get("permissions").cloned().unwrap_or_else(|| json!({})))
    }

    /// The agent's token: `repos` only, `pr_token_permissions`, 1 h.
    pub fn pr_token(&self, installation: u64, repos: &[String], granted: &Value, develop: bool) -> Result<String> {
        let body = json!({ "repositories": repos, "permissions": pr_token_permissions(granted, develop) });
        let v = self.as_app()?.expect("POST", &format!("/app/installations/{installation}/access_tokens"), Some(body), &[201])?;
        v.get("token").and_then(Value::as_str).map(str::to_string).context("GitHub: no token")
    }

    /// An installation token: `repos` only (none: all those it sees,
    /// metadata only), 1 h.
    pub fn token(&self, installation: u64, repos: &[String]) -> Result<String> {
        let body = if repos.is_empty() {
            json!({ "permissions": { "metadata": "read" } })
        } else {
            json!({ "repositories": repos, "permissions": { "contents": "write", "metadata": "read" } })
        };
        let v = self.as_app()?.expect("POST", &format!("/app/installations/{installation}/access_tokens"), Some(body), &[201])?;
        v.get("token").and_then(Value::as_str).map(str::to_string).context("GitHub: no token")
    }

    /// The repositories the installation sees: name, description, default
    /// branch, private.
    pub fn repos(&self, installation: u64) -> Result<Vec<Value>> {
        let gh = Github::new("", self.token(installation, &[])?)?;
        let v = gh.expect("GET", "/installation/repositories?per_page=100", None, &[200])?;
        Ok(v.get("repositories")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .map(|r| {
                        json!({ "name": r["name"], "full_name": r["full_name"], "description": r["description"].as_str().unwrap_or(""),
                                "default_branch": r["default_branch"].as_str().unwrap_or("main"), "private": r["private"].as_bool().unwrap_or(true) })
                    })
                    .collect()
            })
            .unwrap_or_default())
    }

    /// The installation gone from their org (a 404: already gone).
    pub fn uninstall(&self, installation: u64) -> Result<()> {
        self.as_app()?.expect("DELETE", &format!("/app/installations/{installation}"), None, &[204, 404])?;
        Ok(())
    }

    /// Does the user who came back from GitHub with `code` see this
    /// installation? (They installed it, or are an admin of its org.)
    pub fn user_sees(&self, code: &str, installation: u64) -> Result<bool> {
        let secret = secrets::get(&self.cfg.client_secret_gopass).context("the App's client secret")?;
        let resp = ureq::post(&format!("{}/login/oauth/access_token", crate::gh::web()))
            .timeout(std::time::Duration::from_secs(20))
            .set("Accept", "application/json")
            .set("User-Agent", "wagudesk-wgd")
            .send_json(json!({ "client_id": self.cfg.client_id, "client_secret": secret, "code": code }))?;
        let v: Value = resp.into_json()?;
        let Some(user) = v.get("access_token").and_then(Value::as_str) else {
            bail!("GitHub: the code was refused ({})", v.get("error").and_then(Value::as_str).unwrap_or("?"));
        };
        let gh = Github::new("", user.to_string())?;
        let v = gh.expect("GET", "/user/installations?per_page=100", None, &[200])?;
        Ok(v.get("installations").and_then(Value::as_array).is_some_and(|a| a.iter().any(|i| i["id"].as_u64() == Some(installation))))
    }
}

/// A change of the team's own GitHub in customer.toml.
pub enum Edit<'a> {
    Connect { installation: u64, account: &'a str },
    Disconnect,
    Add { name: &'a str, repo: &'a str, description: &'a str, default_branch: &'a str, writers: &'a str, protected: &'a [String] },
    Remove { name: &'a str },
}

impl Edit<'_> {
    pub fn describe(&self) -> String {
        match self {
            Edit::Connect { account, .. } => format!("GitHub {account} connected"),
            Edit::Disconnect => "GitHub disconnected".into(),
            Edit::Add { name, repo, .. } => format!("repository {name} ({repo}) added"),
            Edit::Remove { name } => format!("repository {name} removed"),
        }
    }
    pub fn action(&self) -> &'static str {
        match self {
            Edit::Connect { .. } => "github.connect",
            Edit::Disconnect => "github.disconnect",
            Edit::Add { .. } => "github.add",
            Edit::Remove { .. } => "github.remove",
        }
    }
}

/// A repository's name for the assistant: letters, digits, - and _.
pub fn valid_name(n: &str) -> bool {
    !n.is_empty() && n.len() <= 40 && n != "workspace" && !n.starts_with("user-") && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// A repository's name on GitHub.
pub fn valid_repo(r: &str) -> bool {
    !r.is_empty() && r.len() <= 100 && r != "." && r != ".." && r.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
}

pub(crate) fn valid_branch(b: &str) -> bool {
    !b.is_empty() && b.len() <= 100 && !b.contains("..") && !b.starts_with(['-', '/']) && !b.ends_with('/') && b.chars().all(|c| c.is_ascii_alphanumeric() || "-_./*".contains(c))
}

/// customer.toml with the change (formatting and comments kept), or why not.
pub fn edit(text: &str, change: &Edit) -> Result<String> {
    let mut doc: toml_edit::DocumentMut = text.parse().context("customer.toml")?;
    let s = |t: &toml_edit::Table, k: &str| t.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
    let account = doc.get("github").and_then(|g| g.get("account")).and_then(|v| v.as_str()).unwrap_or("").to_string();
    let connected = doc.get("github").and_then(|g| g.get("installation")).and_then(|v| v.as_integer()).is_some();
    let repos = |doc: &toml_edit::DocumentMut| -> Vec<toml_edit::Table> {
        doc.get("git").and_then(|g| g.get("repos")).and_then(|r| r.as_array_of_tables()).map(|a| a.iter().cloned().collect()).unwrap_or_default()
    };
    match change {
        Edit::Connect { installation, account: acc } => {
            if connected {
                bail!("GitHub {account} is already connected: disconnect it first");
            }
            if !valid_repo(acc) {
                bail!("GitHub account {acc:?}");
            }
            let mut t = toml_edit::Table::new();
            t.decor_mut().set_prefix("\n# The team's own GitHub: wagudesk's App installed there (wgd github, the team page).\n");
            t["installation"] = toml_edit::value(*installation as i64);
            t["account"] = toml_edit::value(*acc);
            doc["github"] = toml_edit::Item::Table(t);
        }
        Edit::Disconnect => {
            if !connected {
                bail!("no GitHub connected");
            }
            doc.remove("github");
            if let Some(a) = doc.get_mut("git").and_then(|g| g.get_mut("repos")).and_then(|r| r.as_array_of_tables_mut()) {
                a.retain(|t| t.get("owner").and_then(|v| v.as_str()).is_none());
            }
        }
        Edit::Add { name, repo, description, default_branch, writers, protected } => {
            if !connected {
                bail!("no GitHub connected");
            }
            if !valid_name(name) {
                bail!("name {name:?}: letters, digits, - and _ (40 at most; not workspace, not user-…)");
            }
            if !valid_repo(repo) {
                bail!("repository {repo:?}");
            }
            if !["admin", "all"].contains(writers) {
                bail!("writers: admin or all");
            }
            if let Some(b) = std::iter::once(*default_branch).chain(protected.iter().map(String::as_str)).find(|b| !valid_branch(b)) {
                bail!("branch {b:?}");
            }
            let all = repos(&doc);
            if all.iter().any(|t| s(t, "name") == *name) {
                bail!("a repository is already named {name}");
            }
            if all.iter().any(|t| s(t, "owner") == account && s(t, "github").eq_ignore_ascii_case(repo)) {
                bail!("{account}/{repo} is already there");
            }
            let mut t = toml_edit::Table::new();
            t["name"] = toml_edit::value(*name);
            t["owner"] = toml_edit::value(account.as_str());
            t["github"] = toml_edit::value(*repo);
            if !description.is_empty() {
                t["description"] = toml_edit::value(description.chars().take(300).collect::<String>());
            }
            t["default_branch"] = toml_edit::value(*default_branch);
            t["writers"] = toml_edit::value(*writers);
            if !protected.is_empty() {
                t["protected"] = toml_edit::value(protected.iter().map(String::as_str).collect::<toml_edit::Array>());
            }
            if doc.get("git").is_none() {
                doc["git"] = toml_edit::Item::Table(toml_edit::Table::new());
            }
            let git = doc["git"].as_table_mut().context("customer.toml: git is not a table")?;
            git.set_implicit(true);
            if git.get("repos").is_none() {
                git["repos"] = toml_edit::Item::ArrayOfTables(toml_edit::ArrayOfTables::new());
            }
            git["repos"].as_array_of_tables_mut().context("customer.toml: git.repos is not [[git.repos]]")?.push(t);
        }
        Edit::Remove { name } => {
            let a = doc.get_mut("git").and_then(|g| g.get_mut("repos")).and_then(|r| r.as_array_of_tables_mut());
            let Some(a) = a else { bail!("no repository {name}") };
            let Some(i) = a.iter().position(|t| s(t, "name") == *name) else { bail!("no repository {name}") };
            if a.get(i).is_some_and(|t| t.get("owner").is_none()) {
                bail!("{name} is one of wagudesk's repositories (the operator's)");
            }
            a.remove(i);
        }
    }
    Ok(doc.to_string())
}

/// The team's repositories on its own GitHub (their names there).
fn owned(cf: &crate::CustomerFile) -> Vec<String> {
    cf.git.repos.iter().filter(|r| r.owner.is_some()).map(|r| r.github.clone().unwrap_or_else(|| r.name.clone())).collect()
}

/// The token mcp-git uses for the team's own repositories, renewed (or
/// removed: no repository, no GitHub).
pub fn renew(ctx: &Ctx, id: &str) -> Result<bool> {
    let r = renew_inner(ctx, id);
    // The last failure, for the team page (the App removed on GitHub's
    // side, a repository renamed there): kept until a renewal works.
    let f = ctx.cdir(id).join(ERROR_FILE);
    match &r {
        Ok(_) => {
            let _ = std::fs::remove_file(&f);
        }
        Err(e) => {
            let _ = std::fs::write(&f, format!("{e:#}"));
        }
    }
    r
}

/// The last renewal's failure (.data/customers/<id>/), "" when it worked.
const ERROR_FILE: &str = "github-app.error";

/// The agent's token, as last renewed (.data/customers/<id>/): "on", "off"
/// (no repository on the team's GitHub) or "missing: <permissions>".
const PR_STATE_FILE: &str = "github-app-pr.state";

/// The agent's pull requests token as last renewed (see PR_STATE_FILE);
/// "" when never.
pub fn pr_state(ctx: &Ctx, id: &str) -> String {
    std::fs::read_to_string(ctx.cdir(id).join(PR_STATE_FILE)).unwrap_or_default().trim().to_string()
}

fn renew_inner(ctx: &Ctx, id: &str) -> Result<bool> {
    let cf = ctx.customer_file(id)?;
    let rel = format!("customers/{id}/git/{TOKEN_FILE}");
    let repos = owned(&cf);
    let git = match cf.github.installation {
        Some(n) if !repos.is_empty() => {
            let tok = App::of(ctx)?.token(n, &repos)?;
            remote::ensure_dir(ctx, &format!("customers/{id}/git"))?;
            remote::put_private(ctx, &rel, &format!("{tok}\n"))?;
            true
        }
        _ => {
            remote::remove(ctx, &rel)?;
            false
        }
    };
    renew_agent(ctx, id, cf.github.installation.filter(|_| !repos.is_empty()), &repos, cf.agent.develop)?;
    Ok(git)
}

/// The agent's token for draft pull requests (customers/<id>/agent/
/// github.token): written when the installation has PR_PERMISSIONS (and
/// DEVELOP_PERMISSIONS for a team that develops), removed otherwise (the
/// agent then has no pull requests at all).
fn renew_agent(ctx: &Ctx, id: &str, installation: Option<u64>, repos: &[String], develop: bool) -> Result<()> {
    let rel = format!("customers/{id}/agent/{AGENT_TOKEN_FILE}");
    let state = ctx.cdir(id).join(PR_STATE_FILE);
    let Some(n) = installation else {
        remote::remove(ctx, &rel)?;
        let _ = std::fs::write(&state, "off\n");
        return Ok(());
    };
    let app = App::of(ctx)?;
    let granted = app.granted(n)?;
    let missing = missing_pr_permissions(&granted, develop);
    if !missing.is_empty() {
        remote::remove(ctx, &rel)?;
        let _ = std::fs::write(&state, format!("missing: {}\n", missing.join(", ")));
        eprintln!(
            "wgd-cp: {id}: no pull requests: the GitHub App's installation {n} lacks {} (add them to the App's permissions, then accept them on the installation): no token for the agent",
            missing.join(", ")
        );
        return Ok(());
    }
    let tok = app.pr_token(n, repos, &granted, develop)?;
    remote::ensure_dir(ctx, &format!("customers/{id}/agent"))?;
    remote::put_private(ctx, &rel, &format!("{tok}\n"))?;
    let _ = std::fs::write(&state, "on\n");
    Ok(())
}

/// `wgd serve`: every team's token, now and every 50 minutes.
pub fn renew_loop(ctx: std::sync::Arc<Ctx>) {
    std::thread::spawn(move || loop {
        if ctx.cfg.github.app.is_some() {
            for id in ctx.team_ids() {
                if ctx.customer_file(&id).map(|cf| cf.github.installation.is_some()).unwrap_or(false) {
                    if let Err(e) = renew(&ctx, &id) {
                        eprintln!("wgd-cp: {id}: GitHub token: {e:#}");
                    }
                }
            }
        }
        std::thread::sleep(std::time::Duration::from_secs(RENEW_SECS));
    });
}

/// After a change: git.json, the token, mcp-git restarted (the deployed
/// stack), or git.json only (the local one: `wgd up` applies it).
fn apply(ctx: &Ctx, id: &str, remote_stack: bool) -> Result<()> {
    ctx.write_git_config(id)?;
    if !remote_stack {
        println!("  local stack: `wgd up {id}` applies it");
        return Ok(());
    }
    renew(ctx, id)?;
    remote::push_git(ctx, id)
}

/// `wgd github <id> connect|disconnect|add|remove`: customer.toml by a
/// commit, then applied; a line in the team's history either way.
pub fn change_cmd(ctx: &Ctx, id: &str, change: Edit, by: &str, remote_stack: bool) -> Result<()> {
    let (action, detail) = (change.action(), change.describe());
    let r = change_inner(ctx, id, &change, by, remote_stack);
    team::record(ctx, id, by, action, &detail, r.as_ref().map(|_| ()).map_err(|e| format!("{e:#}")));
    r
}

fn change_inner(ctx: &Ctx, id: &str, change: &Edit, by: &str, remote_stack: bool) -> Result<()> {
    let before = ctx.customer_file(id)?;
    let app = App::of(ctx)?;
    match change {
        Edit::Connect { installation, account } => {
            let real = app.account(*installation)?;
            if !real.eq_ignore_ascii_case(account) {
                bail!("installation {installation} is on {real}, not {account}");
            }
        }
        Edit::Add { repo, .. } => {
            let n = before.github.installation.context("no GitHub connected")?;
            if !app.repos(n)?.iter().any(|r| r["name"].as_str().is_some_and(|x| x.eq_ignore_ascii_case(repo))) {
                bail!("{}/{repo}: the App does not see it (pick it in the App's settings on GitHub)", before.github.account);
            }
        }
        _ => {}
    }
    team::commit_customer(ctx, id, by, &change.describe(), |t| edit(t, change))?;
    apply(ctx, id, remote_stack)?;
    if let (Edit::Disconnect, Some(n)) = (change, before.github.installation) {
        match app.uninstall(n) {
            Ok(()) => println!("  GitHub: the App removed from {}", before.github.account),
            Err(e) => println!("  GitHub: the App still on {} ({e:#}): remove it there", before.github.account),
        }
    }
    Ok(())
}

/// `wgd github <id> repos`: what the App sees, and what is added.
pub fn repos_cmd(ctx: &Ctx, id: &str) -> Result<()> {
    for r in available(ctx, id)? {
        println!(
            "{} {}{}{}",
            if r["added"].as_bool() == Some(true) { "*" } else { " " },
            r["full_name"].as_str().unwrap_or(""),
            if r["private"].as_bool() == Some(true) { " (private)" } else { "" },
            r["description"].as_str().filter(|d| !d.is_empty()).map(|d| format!(": {d}")).unwrap_or_default()
        );
    }
    Ok(())
}

/// The repositories the App sees for the team, each `added` or not.
pub fn available(ctx: &Ctx, id: &str) -> Result<Vec<Value>> {
    let cf = ctx.customer_file(id)?;
    let n = cf.github.installation.context("no GitHub connected")?;
    let have = owned(&cf);
    let mut v = App::of(ctx)?.repos(n)?;
    for r in &mut v {
        let name = r["name"].as_str().unwrap_or("").to_string();
        r["added"] = json!(have.iter().any(|h| h.eq_ignore_ascii_case(&name)));
    }
    Ok(v)
}

/// For the team page.
pub fn view(ctx: &Ctx, cf: &crate::CustomerFile) -> Value {
    let Some(app) = &ctx.cfg.github.app else { return json!({ "on": false }) };
    let repos: Vec<Value> = cf
        .git
        .repos
        .iter()
        .filter(|r| r.owner.is_some())
        .map(|r| {
            json!({ "name": r.name, "repo": format!("{}/{}", r.owner.as_deref().unwrap_or(""), r.github.as_deref().unwrap_or(&r.name)),
                    "description": r.description, "default_branch": r.default_branch, "writers": r.writers, "protected": r.protected })
        })
        .collect();
    let error = std::fs::read_to_string(ctx.cdir(&cf.customer.id).join(ERROR_FILE)).unwrap_or_default();
    let pr = pr_state(ctx, &cf.customer.id);
    json!({ "on": true, "slug": app.slug, "installation": cf.github.installation, "account": cf.github.account, "repos": repos, "error": error.trim(), "pr": pr })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pr_permissions() {
        // The mcp-git App as it was: contents only.
        assert_eq!(missing_pr_permissions(&json!({ "contents": "write", "metadata": "read" }), false), ["pull_requests: write", "statuses: read"]);
        // Read is not enough for pull requests; admin or write is.
        assert_eq!(missing_pr_permissions(&json!({ "pull_requests": "read", "checks": "write", "statuses": "read", "metadata": "read" }), false), ["pull_requests: write"]);
        // Checks is optional: statuses only without it.
        assert!(missing_pr_permissions(&json!({ "pull_requests": "write", "statuses": "read", "metadata": "read" }), false).is_empty());
        assert!(missing_pr_permissions(&json!({ "pull_requests": "write", "checks": "read", "statuses": "read", "metadata": "read", "contents": "write" }), false).is_empty());
        assert_eq!(missing_pr_permissions(&json!({}), false).len(), 3);
    }

    #[test]
    fn develop_permissions() {
        let pr = json!({ "pull_requests": "write", "checks": "read", "statuses": "read", "metadata": "read" });
        // A team that does not develop: unchanged, never Contents nor Actions.
        assert!(missing_pr_permissions(&pr, false).is_empty());
        let p = pr_token_permissions(&pr, false);
        assert!(!p.contains_key("contents") && !p.contains_key("actions"), "{p:?}");
        assert_eq!(p.get("checks"), Some(&json!("read")));
        // A team that develops: Contents and Actions write required, reported missing.
        assert_eq!(missing_pr_permissions(&pr, true), ["contents: write", "actions: write"]);
        let read = json!({ "pull_requests": "write", "statuses": "read", "metadata": "read", "contents": "read", "actions": "write" });
        assert_eq!(missing_pr_permissions(&read, true), ["contents: write"]);
        let all = json!({ "pull_requests": "write", "statuses": "read", "metadata": "read", "contents": "write", "actions": "write" });
        assert!(missing_pr_permissions(&all, true).is_empty());
        // ... and asked for in the token.
        let p = pr_token_permissions(&all, true);
        assert_eq!((p.get("contents"), p.get("actions"), p.get("pull_requests")), (Some(&json!("write")), Some(&json!("write")), Some(&json!("write"))));
        assert!(!p.contains_key("checks"));
        // The installation's Contents for mcp-git does not leak into a non-developing team's agent token.
        assert!(!pr_token_permissions(&all, false).contains_key("contents"));
    }

    const CT: &str = "[customer]\nid = \"acme\"\nname = \"Acme\"\n\n[[git.repos]]\nname = \"tools\"\n";

    fn add<'a>(name: &'a str, repo: &'a str) -> Edit<'a> {
        Edit::Add { name, repo, description: "", default_branch: "main", writers: "admin", protected: &[] }
    }

    #[test]
    fn connect_add_remove_disconnect() {
        let e = |t: &str, c| edit(t, &c).unwrap_err().to_string();
        assert!(e(CT, add("app", "app")).contains("no GitHub"));
        let t = edit(CT, &Edit::Connect { installation: 42, account: "acme-org" }).unwrap();
        assert!(t.contains("installation = 42") && t.contains("account = \"acme-org\""));
        assert!(e(&t, Edit::Connect { installation: 43, account: "x" }).contains("already connected"));
        let t = edit(&t, &add("app", "app")).unwrap();
        let cf: crate::CustomerFile = toml::from_str(&t).unwrap();
        assert_eq!(cf.github.installation, Some(42));
        assert_eq!(cf.git.repos.len(), 2);
        assert_eq!(cf.git.repos[1].owner.as_deref(), Some("acme-org"));
        assert_eq!(owned(&cf), vec!["app".to_string()]);
        assert!(e(&t, add("app", "other")).contains("already named"));
        assert!(e(&t, add("app2", "APP")).contains("already there"));
        assert!(e(&t, add("workspace", "x")).contains("name"));
        assert!(e(&t, add("user-x", "x")).contains("name"));
        assert!(e(&t, add("ok", "../x")).contains("repository"));
        assert!(e(&t, Edit::Add { name: "b", repo: "b", description: "", default_branch: "-x", writers: "admin", protected: &[] }).contains("branch"));
        assert!(e(&t, Edit::Add { name: "b", repo: "b", description: "", default_branch: "main", writers: "root", protected: &[] }).contains("writers"));
        assert!(e(&t, Edit::Remove { name: "tools" }).contains("wagudesk's"));
        let t2 = edit(&t, &Edit::Remove { name: "app" }).unwrap();
        assert_eq!(toml::from_str::<crate::CustomerFile>(&t2).unwrap().git.repos.len(), 1);
        // Disconnect: the App's repositories go, the org's stay.
        let t3 = edit(&t, &Edit::Disconnect).unwrap();
        let cf: crate::CustomerFile = toml::from_str(&t3).unwrap();
        assert!(cf.github.installation.is_none() && cf.git.repos.len() == 1 && cf.git.repos[0].name == "tools");
        assert!(e(&t3, Edit::Disconnect).contains("no GitHub"));
    }
}
