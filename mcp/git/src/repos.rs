//! The customer's repositories: one bare clone each (REPOS_DIR/<name>.git),
//! mirrored on GitHub with a deploy key per repository, and their rules.
//!
//! Configuration (GIT_CONFIG_FILE, written by wgd):
//!   {"repos": [{"name", "url", "key", "token_file", "default_branch",
//!               "protected", "branches", "writers", "create_branches",
//!               "check", "check_path", "seed", "description"}],
//!    "personal": bool}
//! - key: an SSH deploy key (the org's repositories, git@github.com:…), or
//!   token_file: a file holding a GitHub token (a team's own GitHub,
//!   https://github.com/…: the App's installation token, renewed in place
//!   by wgd-cp, read again on each fetch or push).
//! - protected: branches nobody changes here (the default branch always).
//! - branches: if set, the only branches that may change ("wagu/*").
//! - writers: "admin" (default) or "all".
//! - check: URL that must accept every new commit (mcp-site for the
//!   workspace: paths, Hugo lock, build); it gets `git archive` of
//!   check_path as a .tar.gz and the changed paths.
//! - seed: a local clone to start from when the bare repo does not exist
//!   yet (the workspace clone of mcp-site's time: its branches come along).
//!
//! Writes are commits made without a checkout (read-tree, update-index,
//! write-tree, commit-tree on a temporary index), checked, then the branch
//! moves with `update-ref <new> <old>` (no lost update) and is pushed.

use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const ZERO: &str = "0000000000000000000000000000000000000000";
pub const MAX_FILE: usize = 256 * 1024;

/// The prefix of a member's personal repository: `user-<login>`.
pub const PERSONAL: &str = "user-";

/// The proposal made of GitHub's commits on guarded paths (sync):
/// `wagu/memoire-github-<commit>`, listed with the members' proposals.
pub const GITHUB_PROPOSAL: &str = "wagu/memoire-github-";

/// A login fit for a repository name and a directory.
/// Why a write to a personal repository was refused (lib/secrets).
pub fn secret_refusal(what: &str) -> String {
    format!(
        "refused, nothing was saved: this looks like {what}, and a personal repository (user-<login>) is the assistant's memory of its member. Never keep a password, a key or bank details there: keep them in a password manager, and at most where they are (\"in my password manager\")"
    )
}

/// The empty tree: what a first push is compared with.
pub const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

/// What a push brings to a personal repository that looks like a secret
/// (the files it changes, the messages of its new commits): the refusal.
pub fn push_secret(rs: &Repos, repo: &Repo, old: &str, new: &str) -> Result<Option<String>> {
    let base = if old != ZERO {
        old.to_string()
    } else {
        rs.rev(repo, &repo.cfg.default_branch).unwrap_or_else(|| EMPTY_TREE.to_string())
    };
    for (status, path) in rs.changed(repo, &base, new)? {
        if status.starts_with('D') {
            continue;
        }
        let Some(after) = rs.blob(repo, new, &path)? else { continue };
        let Ok(after) = String::from_utf8(after) else { continue }; // binary
        let before = if base == EMPTY_TREE { None } else { rs.blob(repo, &base, &path)?.map(|b| String::from_utf8_lossy(&b).into_owned()) };
        if let Some(what) = wgd_secrets::added(before.as_deref(), &after) {
            return Ok(Some(format!("{path}: {}", secret_refusal(what))));
        }
    }
    // The new commits' messages (not already on a branch).
    let log = rs.git(repo, &["log", "--format=%B", new, "--not", "--all"])?;
    if let Some(what) = wgd_secrets::secret(&log) {
        return Ok(Some(format!("a commit message: {}", secret_refusal(what))));
    }
    Ok(None)
}

pub fn valid_login(l: &str) -> bool {
    !l.is_empty() && l.len() <= 64 && !l.starts_with(['.', '-']) && l.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

#[derive(Deserialize, Serialize, Clone, Debug)]
pub struct RepoCfg {
    pub name: String,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub key: Option<String>,
    #[serde(default)]
    pub token_file: Option<String>,
    #[serde(default = "default_branch")]
    pub default_branch: String,
    #[serde(default)]
    pub protected: Vec<String>,
    #[serde(default)]
    pub branches: Option<String>,
    #[serde(default = "default_writers")]
    pub writers: String,
    #[serde(default)]
    pub create_branches: bool,
    #[serde(default)]
    pub check: Option<String>,
    #[serde(default)]
    pub check_path: Option<String>,
    #[serde(default)]
    pub seed: Option<String>,
    /// Paths (prefixes, "assistant/") of the default branch that only change
    /// through a proposal: GitHub moving them is not taken as is (sync).
    #[serde(default)]
    pub guarded: Vec<String>,
    #[serde(default)]
    pub description: String,
    /// A member's personal repository (`user-<login>`): only they see it,
    /// and its default branch is theirs to change.
    #[serde(default)]
    pub owner: Option<String>,
}
fn default_branch() -> String {
    "main".into()
}
fn default_writers() -> String {
    "admin".into()
}

#[derive(Deserialize, Default)]
struct ConfigFile {
    #[serde(default)]
    repos: Vec<RepoCfg>,
    /// Personal repositories (`user-<login>`, made on first use).
    #[serde(default)]
    personal: bool,
}

pub struct Repo {
    pub cfg: RepoCfg,
    pub dir: PathBuf,
    lock: Mutex<()>,
}

/// A git access for the code workspace (one user, some repositories).
#[derive(Clone)]
pub struct Token {
    pub login: String,
    pub email: String,
    pub role: String,
    pub repos: Vec<String>,
    until: Instant,
}

pub struct Repos {
    pub list: Vec<Arc<Repo>>,
    /// The members' personal repositories made so far (REPOS_DIR/users/).
    mine: Mutex<HashMap<String, Arc<Repo>>>,
    personal: bool,
    root: PathBuf,
    known_hosts: String,
    tokens: Mutex<HashMap<String, Token>>,
}

/// Who acts (commit author, rights).
#[derive(Clone, Debug)]
pub struct Who {
    pub login: String,
    pub email: String,
    pub role: String,
}
impl Who {
    pub fn admin(&self) -> bool {
        self.role == "admin" || self.role == "owner"
    }
}

pub fn env_or(k: &str, d: &str) -> String {
    std::env::var(k).ok().filter(|v| !v.is_empty()).unwrap_or_else(|| d.to_string())
}

pub fn random_hex(bytes: usize) -> String {
    use std::io::Read;
    let mut b = vec![0u8; bytes];
    fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut b)).expect("/dev/urandom");
    hex::encode(b)
}

/// Is `path` under one of the guarded prefixes ("assistant/": the folder;
/// "x.toml": that file)?
pub fn guarded(prefixes: &[String], path: &str) -> bool {
    prefixes.iter().any(|g| if g.ends_with('/') { path.starts_with(g.as_str()) } else { path == g })
}

/// "wagu/*" matches every branch under wagu/; anything else matches itself.
pub fn glob(pattern: &str, name: &str) -> bool {
    match pattern.strip_suffix('*') {
        Some(prefix) => name.starts_with(prefix),
        None => pattern == name,
    }
}

/// "owner/name" of a repository on github.com, from its remote URL
/// (git@github.com:o/n.git, https://github.com/o/n(.git),
/// ssh://git@github.com/o/n); None: not on github.com.
pub fn github_of(url: &str) -> Option<String> {
    let u = url.trim();
    let rest = u.strip_prefix("git@github.com:").or_else(|| u.strip_prefix("https://github.com/")).or_else(|| u.strip_prefix("ssh://git@github.com/"))?;
    let rest = rest.trim_end_matches('/');
    let rest = rest.strip_suffix(".git").unwrap_or(rest);
    let (o, n) = rest.split_once('/')?;
    let ok = |s: &str| !s.is_empty() && s.len() <= 100 && s != "." && s != ".." && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
    (ok(o) && ok(n)).then(|| format!("{o}/{n}"))
}

/// A branch name we accept (git's own rules, simplified and stricter).
pub fn valid_branch(b: &str) -> bool {
    !b.is_empty()
        && b.len() <= 100
        && !b.starts_with(['-', '/', '.'])
        && !b.ends_with(['/', '.'])
        && !b.contains("..")
        && !b.contains("//")
        && !b.ends_with(".lock")
        && b.chars().all(|c| c.is_ascii_alphanumeric() || "-_./".contains(c))
}

/// A path inside a repository: relative, normalised, never into .git.
pub fn clean_path(p: &str) -> Result<String> {
    let r = p.trim().trim_start_matches("./").trim_start_matches('/').replace('\\', "/");
    if r.is_empty() || r.contains('\0') {
        bail!("a file path is required (relative to the repository root)");
    }
    let path = Path::new(&r);
    if path.components().any(|c| !matches!(c, Component::Normal(_))) {
        bail!("invalid path `{p}`: relative to the repository root, without ..");
    }
    if r.split('/').any(|s| s == ".git") {
        bail!("`{r}`: git's own files cannot be touched");
    }
    Ok(r.trim_end_matches('/').to_string())
}

impl Repos {
    pub fn load() -> Result<Repos> {
        let file = env_or("GIT_CONFIG_FILE", "/etc/wgd/git.json");
        let cf: ConfigFile = match fs::read_to_string(&file) {
            Ok(s) => serde_json::from_str(&s).with_context(|| format!("{file}"))?,
            Err(_) => ConfigFile::default(),
        };
        let root = PathBuf::from(env_or("REPOS_DIR", "/repos"));
        let mut list = Vec::new();
        for c in cf.repos {
            if !c.name.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_') || c.name.is_empty() {
                bail!("{file}: invalid repository name {:?}", c.name);
            }
            let dir = root.join(format!("{}.git", c.name));
            list.push(Arc::new(Repo { cfg: c, dir, lock: Mutex::new(()) }));
        }
        Ok(Repos {
            list,
            mine: Mutex::new(HashMap::new()),
            personal: cf.personal,
            root,
            known_hosts: env_or("GIT_KNOWN_HOSTS", "/etc/mcp-git/known_hosts"),
            tokens: Mutex::new(HashMap::new()),
        })
    }

    /// A repository by name: the configured ones, or a member's personal
    /// one (`user-<login>`, made empty on first use). No access check: the
    /// internal API and the hooks; members go through `get_as`.
    pub fn get(&self, name: &str) -> Result<Arc<Repo>> {
        let name = name.trim();
        if let Some(r) = self.list.iter().find(|r| r.cfg.name == name) {
            return Ok(r.clone());
        }
        if let Some(login) = name.strip_prefix(PERSONAL).filter(|l| self.personal && valid_login(l)) {
            let mut mine = self.mine.lock().unwrap_or_else(|e| e.into_inner());
            // Gone (archived by `wgd member remove`, docs/MEMORY.md M6): made
            // anew, empty, if the login comes back.
            if let Some(r) = mine.get(login).filter(|r| r.dir.exists()) {
                return Ok(r.clone());
            }
            let cfg = RepoCfg {
                name: name.to_string(),
                url: None,
                key: None,
                token_file: None,
                default_branch: default_branch(),
                protected: vec![],
                branches: None,
                writers: "all".into(),
                create_branches: true,
                check: None,
                check_path: None,
                seed: None,
                guarded: vec![],
                description: format!("La mémoire personnelle de {login} (privée) : context.md (ce que tu sais de lui, ses préférences), skills/<nom>/SKILL.md, notes/."),
                owner: Some(login.to_string()),
            };
            let r = Arc::new(Repo { cfg, dir: self.root.join("users").join(format!("{login}.git")), lock: Mutex::new(()) });
            self.init(&r)?;
            // A first, empty commit: its default branch exists from the start.
            if self.rev(&r, &format!("refs/heads/{}", r.cfg.default_branch)).is_none() {
                let tree = self.git_env(&r, &["hash-object", "-t", "tree", "-w", "--stdin"], &[], Some(b""))?;
                let env = [("GIT_AUTHOR_NAME", "Wagu (wagudesk)"), ("GIT_AUTHOR_EMAIL", "wagu@wagudesk.invalid"), ("GIT_COMMITTER_NAME", "Wagu (wagudesk)"), ("GIT_COMMITTER_EMAIL", "wagu@wagudesk.invalid")];
                let c = self.git_env(&r, &["commit-tree", tree.trim(), "-m", &format!("Mémoire de {login}")], &env, None)?;
                self.git(&r, &["update-ref", &format!("refs/heads/{}", r.cfg.default_branch), c.trim()])?;
            }
            mine.insert(login.to_string(), r.clone());
            return Ok(r);
        }
        Err(anyhow!(
            "unknown repository `{name}`; known: {}",
            self.list.iter().map(|r| r.cfg.name.clone()).collect::<Vec<_>>().join(", ")
        ))
    }

    /// A repository `who` may see: not someone else's personal one.
    pub fn get_as(&self, name: &str, who: &Who) -> Result<Arc<Repo>> {
        let r = self.get(name)?;
        match &r.cfg.owner {
            Some(o) if *o != who.login => Err(anyhow!("`{}` is someone else's personal repository", name.trim())),
            _ => Ok(r),
        }
    }

    /// This member's personal repository, if they are on.
    pub fn personal_of(&self, who: &Who) -> Option<Arc<Repo>> {
        (self.personal && valid_login(&who.login)).then(|| self.get(&format!("{PERSONAL}{}", who.login)).ok()).flatten()
    }

    // ------------------------------------------------------------- tokens

    pub fn issue_token(&self, who: &Who, repos: Vec<String>, ttl: Duration) -> String {
        let t = random_hex(24);
        let mut all = self.tokens.lock().unwrap_or_else(|e| e.into_inner());
        all.retain(|_, v| v.until > Instant::now());
        all.insert(t.clone(), Token { login: who.login.clone(), email: who.email.clone(), role: who.role.clone(), repos, until: Instant::now() + ttl });
        t
    }

    pub fn token(&self, t: &str) -> Option<Token> {
        let all = self.tokens.lock().unwrap_or_else(|e| e.into_inner());
        all.get(t).filter(|v| v.until > Instant::now()).cloned()
    }

    // --------------------------------------------------------------- git

    pub fn git(&self, repo: &Repo, args: &[&str]) -> Result<String> {
        self.git_env(repo, args, &[], None)
    }

    pub fn git_env(&self, repo: &Repo, args: &[&str], env: &[(&str, &str)], stdin: Option<&[u8]>) -> Result<String> {
        let out = self.git_raw(repo, args, env, stdin)?;
        Ok(String::from_utf8_lossy(&out).trim_end().to_string())
    }

    pub fn git_raw(&self, repo: &Repo, args: &[&str], env: &[(&str, &str)], stdin: Option<&[u8]>) -> Result<Vec<u8>> {
        let mut c = self.command(repo);
        c.args(args);
        for (k, v) in env {
            c.env(k, v);
        }
        c.stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() }).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = c.spawn().context("git: cannot run")?;
        if let Some(data) = stdin {
            let mut si = child.stdin.take().expect("stdin");
            si.write_all(data)?;
        }
        let out = child.wait_with_output()?;
        if !out.status.success() {
            bail!(
                "git {} failed: {}",
                args.first().unwrap_or(&""),
                String::from_utf8_lossy(&out.stderr).trim()
            );
        }
        Ok(out.stdout)
    }

    /// git -C <bare repo>, with the repository's way to GitHub.
    pub fn command(&self, repo: &Repo) -> Command {
        let mut c = Command::new("git");
        c.arg("-C").arg(&repo.dir);
        self.auth(&mut c, &repo.cfg);
        c
    }

    /// The deploy key (SSH), or the token (HTTPS: an Authorization header
    /// given through the environment, not the command line, read from its
    /// file each time: wgd-cp renews it in place).
    fn auth(&self, c: &mut Command, cfg: &RepoCfg) {
        c.env("GIT_TERMINAL_PROMPT", "0");
        if let Some(k) = cfg.key.as_deref().filter(|k| Path::new(k).is_file()) {
            c.env(
                "GIT_SSH_COMMAND",
                format!("ssh -i {k} -o IdentitiesOnly=yes -o BatchMode=yes -o StrictHostKeyChecking=yes -o UserKnownHostsFile={}", self.known_hosts),
            );
        } else if let Some(t) = token(cfg) {
            use base64::Engine;
            let basic = base64::engine::general_purpose::STANDARD.encode(format!("x-access-token:{t}"));
            c.env("GIT_CONFIG_COUNT", "1")
                .env("GIT_CONFIG_KEY_0", "http.extraHeader")
                .env("GIT_CONFIG_VALUE_0", format!("Authorization: Basic {basic}"));
        }
    }

    pub fn has_remote(&self, repo: &Repo) -> bool {
        repo.cfg.url.is_some() && (repo.cfg.key.as_deref().is_some_and(|k| Path::new(k).is_file()) || token(&repo.cfg).is_some())
    }

    /// Create the bare repository if needed (from the seed, GitHub or empty).
    pub fn init(&self, repo: &Repo) -> Result<String> {
        let _g = repo.lock.lock().unwrap_or_else(|e| e.into_inner());
        let what = if repo.dir.join("HEAD").is_file() {
            "ready".to_string()
        } else {
            fs::create_dir_all(repo.dir.parent().unwrap_or(Path::new("/")))?;
            let dir = repo.dir.to_string_lossy().into_owned();
            let seed = repo.cfg.seed.as_deref().filter(|s| Path::new(s).join(".git").exists() || Path::new(s).join("HEAD").is_file());
            let mut c = Command::new("git");
            c.env("GIT_TERMINAL_PROMPT", "0");
            let from = if let Some(s) = seed {
                // The local clone with every branch (open proposals included).
                c.args(["-c", &format!("safe.directory={s}"), "clone", "--bare", "--quiet", s, &dir]);
                format!("cloned from {s}")
            } else if let (Some(url), true) = (&repo.cfg.url, self.has_remote(repo)) {
                c.args(["clone", "--bare", "--quiet", url, &dir]);
                self.auth(&mut c, &repo.cfg);
                format!("cloned from {url}")
            } else {
                c.args(["init", "--bare", "--quiet", "-b", &repo.cfg.default_branch, &dir]);
                "empty (no seed, no remote)".to_string()
            };
            let out = c.output()?;
            if !out.status.success() {
                bail!("{}: {}", repo.cfg.name, String::from_utf8_lossy(&out.stderr).trim());
            }
            from
        };
        // Remote-tracking refs of their own (a bare clone maps them onto
        // the local branches), the GitHub URL as origin.
        let _ = self.git(repo, &["remote", "remove", "origin"]);
        if let Some(url) = &repo.cfg.url {
            self.git(repo, &["remote", "add", "origin", url])?;
            self.git(repo, &["config", "remote.origin.fetch", "+refs/heads/*:refs/remotes/origin/*"])?;
        }
        self.git(repo, &["config", "receive.denyDeletes", "true"])?;
        self.git(repo, &["config", "receive.denyNonFastForwards", "false"])?;
        self.git(repo, &["config", "core.logAllRefUpdates", "true"])?;
        Ok(what)
    }

    // ------------------------------------------------------------- reading

    pub fn rev(&self, repo: &Repo, rev: &str) -> Option<String> {
        self.try_rev(repo, rev).ok().flatten()
    }

    /// A revision as a commit id: Ok(None) only when git says there is no
    /// such one (exit 1, nothing said); git failing otherwise (not run, the
    /// repository unreadable…) is an error, not « no such revision » (#56).
    pub fn try_rev(&self, repo: &Repo, rev: &str) -> Result<Option<String>> {
        if rev.starts_with('-') {
            return Ok(None);
        }
        let mut c = self.command(repo);
        c.args(["rev-parse", "--verify", "--quiet", &format!("{rev}^{{commit}}")]);
        let out = c.stdin(Stdio::null()).output().context("git: cannot run")?;
        let said = String::from_utf8_lossy(&out.stdout).trim().to_string();
        match out.status.code() {
            Some(0) if !said.is_empty() => Ok(Some(said)),
            Some(1) if out.stderr.is_empty() => Ok(None),
            _ => bail!("git rev-parse failed: {}", String::from_utf8_lossy(&out.stderr).trim()),
        }
    }

    /// The repository has at least one reference (a branch, a tag): false
    /// only for a repository really empty (a personal one never written).
    pub fn has_refs(&self, repo: &Repo) -> Result<bool> {
        Ok(!self.git(repo, &["for-each-ref", "--count=1", "--format=%(refname)"])?.trim().is_empty())
    }

    pub fn branch_head(&self, repo: &Repo, branch: &str) -> Result<String> {
        if !valid_branch(branch) {
            bail!("invalid branch name `{branch}`");
        }
        self.rev(repo, &format!("refs/heads/{branch}"))
            .ok_or_else(|| anyhow!("no branch `{branch}` in `{}` (branch_list)", repo.cfg.name))
    }

    /// A branch name or a commit given by the assistant, as a commit id.
    pub fn resolve(&self, repo: &Repo, rev: Option<&str>) -> Result<String> {
        let r = rev.map(str::trim).filter(|r| !r.is_empty()).unwrap_or(&repo.cfg.default_branch);
        if valid_branch(r) {
            if let Some(s) = self.try_rev(repo, &format!("refs/heads/{r}"))? {
                return Ok(s);
            }
        }
        if r.len() >= 7 && r.len() <= 40 && r.chars().all(|c| c.is_ascii_hexdigit()) {
            if let Some(s) = self.try_rev(repo, r)? {
                return Ok(s);
            }
        }
        bail!("no branch or commit `{r}` in `{}` (branch_list)", repo.cfg.name)
    }

    pub fn branches(&self, repo: &Repo) -> Result<Vec<(String, String)>> {
        let s = self.git(repo, &["for-each-ref", "--format=%(refname:lstrip=2) %(objectname)", "refs/heads/"])?;
        Ok(s.lines().filter_map(|l| l.split_once(' ').map(|(a, b)| (a.to_string(), b.to_string()))).collect())
    }

    /// The bytes of a file at a commit (None: no such file).
    pub fn blob(&self, repo: &Repo, commit: &str, path: &str) -> Result<Option<Vec<u8>>> {
        let spec = format!("{commit}:{path}");
        match self.git(repo, &["cat-file", "-t", &spec]) {
            Ok(t) if t == "blob" => Ok(Some(self.git_raw(repo, &["cat-file", "blob", &spec], &[], None)?)),
            Ok(t) if t == "tree" => bail!("`{path}` is a directory"),
            _ => Ok(None),
        }
    }

    /// Files under `dir` at a commit: (path, size).
    pub fn files(&self, repo: &Repo, commit: &str, dir: Option<&str>) -> Result<Vec<(String, u64)>> {
        let mut args = vec!["ls-tree", "-r", "-l", "--full-tree", commit];
        let d;
        if let Some(x) = dir.map(str::trim).filter(|x| !x.is_empty() && *x != "/" && *x != ".") {
            d = clean_path(x)?;
            args.push("--");
            args.push(&d);
        }
        let s = self.git(repo, &args)?;
        Ok(s.lines()
            .filter_map(|l| {
                let (meta, path) = l.split_once('\t')?;
                let mut m = meta.split_whitespace();
                let (_mode, kind, _sha, size) = (m.next()?, m.next()?, m.next()?, m.next()?);
                (kind == "blob").then(|| (path.to_string(), size.parse().unwrap_or(0)))
            })
            .collect())
    }

    /// `git archive` (tar.gz) of a commit, or of a directory of it.
    pub fn archive(&self, repo: &Repo, commit: &str, path: Option<&str>) -> Result<Vec<u8>> {
        let mut args = vec!["archive", "--format=tar.gz", commit];
        let p;
        if let Some(x) = path.filter(|x| !x.is_empty()) {
            p = clean_path(x)?;
            args.push("--");
            args.push(&p);
        }
        self.git_raw(repo, &args, &[], None)
    }

    /// Paths changed between two commits: (status letter, path).
    pub fn changed(&self, repo: &Repo, from: &str, to: &str) -> Result<Vec<(String, String)>> {
        let raw = self.git_raw(repo, &["diff", "--name-status", "--no-renames", "-z", from, to], &[], None)?;
        let parts: Vec<String> = raw.split(|b| *b == 0).filter(|p| !p.is_empty()).map(|p| String::from_utf8_lossy(p).into_owned()).collect();
        Ok(parts.chunks(2).filter(|c| c.len() == 2).map(|c| (c[0].clone(), c[1].clone())).collect())
    }

    pub fn merge_base(&self, repo: &Repo, a: &str, b: &str) -> Option<String> {
        self.git(repo, &["merge-base", a, b]).ok()
    }

    pub fn is_ancestor(&self, repo: &Repo, a: &str, b: &str) -> bool {
        self.git(repo, &["merge-base", "--is-ancestor", a, b]).is_ok()
    }

    /// Does going from `from` to `to` change a guarded path?
    pub fn touches_guarded(&self, repo: &Repo, from: &str, to: &str) -> Result<bool> {
        if repo.cfg.guarded.is_empty() {
            return Ok(false);
        }
        Ok(self.changed(repo, from, to)?.iter().any(|(_, p)| guarded(&repo.cfg.guarded, p)))
    }

    // -------------------------------------------------------------- rules

    pub fn protected(&self, repo: &Repo, branch: &str) -> bool {
        // A personal repository's default branch is its owner's to change.
        (branch == repo.cfg.default_branch && repo.cfg.owner.is_none()) || repo.cfg.protected.iter().any(|p| glob(p, branch))
    }

    /// May `who` change `branch` of `repo`?
    pub fn may_write(&self, repo: &Repo, who: &Who, branch: &str) -> Result<()> {
        if repo.cfg.owner.as_ref().is_some_and(|o| *o != who.login) {
            bail!("`{}` is someone else's personal repository", repo.cfg.name);
        }
        if self.protected(repo, branch) {
            bail!(
                "`{branch}` of `{}` is protected: changes go on another branch{}",
                repo.cfg.name,
                if repo.cfg.check.is_some() { " (for the site: the branch of a proposal, wagu/<proposal id>, see proposal_start)" } else { " (branch_list, branch_create)" }
            );
        }
        if let Some(rule) = &repo.cfg.branches {
            if !glob(rule, branch) {
                bail!(
                    "in `{}`, only the branches {rule} can change{}",
                    repo.cfg.name,
                    if rule.starts_with("wagu/") { " (a proposal's branch: start one with proposal_start)" } else { "" }
                );
            }
        }
        if repo.cfg.writers != "all" && !who.admin() {
            bail!("only an admin may change `{}` ({} is {})", repo.cfg.name, who.login, who.role);
        }
        Ok(())
    }

    pub fn may_create(&self, repo: &Repo, who: &Who, branch: &str) -> Result<()> {
        if !repo.cfg.create_branches {
            bail!(
                "branches of `{}` are not created here{}",
                repo.cfg.name,
                if repo.cfg.check.is_some() { ": start a proposal with proposal_start (server Site)" } else { "" }
            );
        }
        if !valid_branch(branch) {
            bail!("invalid branch name `{branch}` (letters, digits, - _ . /)");
        }
        self.may_write(repo, who, branch)
    }

    // ------------------------------------------------------------- writing

    fn commit_env(who: &Who) -> Vec<(&'static str, String)> {
        vec![
            ("GIT_AUTHOR_NAME", who.login.clone()),
            ("GIT_AUTHOR_EMAIL", who.email.clone()),
            ("GIT_COMMITTER_NAME", "Wagu (wagudesk)".into()),
            ("GIT_COMMITTER_EMAIL", "wagu@wagudesk.invalid".into()),
        ]
    }

    /// One commit on `branch` with these changes (path -> Some(text) or None
    /// to delete). None when nothing changes. Checked (repo rule), then the
    /// branch moves (only if it did not move meanwhile) and is pushed.
    pub fn commit(&self, repo: &Repo, who: &Who, branch: &str, expect: Option<&str>, message: &str, changes: &[(String, Option<Vec<u8>>)]) -> Result<Option<String>> {
        let _g = repo.lock.lock().unwrap_or_else(|e| e.into_inner());
        let parent = self.branch_head(repo, branch)?;
        if expect.is_some_and(|e| !e.is_empty() && e != parent) {
            bail!("`{branch}` changed meanwhile: read it again and redo the change");
        }
        let index = std::env::temp_dir().join(format!("mcp-git-index-{}", random_hex(8)));
        let index_s = index.to_string_lossy().into_owned();
        let r = (|| -> Result<Option<String>> {
            let env = [("GIT_INDEX_FILE", index_s.as_str())];
            self.git_env(repo, &["read-tree", &parent], &env, None)?;
            for (path, content) in changes {
                let path = clean_path(path)?;
                match content {
                    Some(bytes) => {
                        let current = self.git_env(repo, &["ls-files", "-s", "--", &path], &env, None)?;
                        let mode = if current.starts_with("100755") { "100755" } else { "100644" };
                        if self.git(repo, &["cat-file", "-t", &format!("{parent}:{path}")]).is_ok_and(|t| t == "tree") {
                            bail!("`{path}` is a directory");
                        }
                        let blob = self.git_env(repo, &["hash-object", "-w", "--stdin"], &[], Some(bytes))?;
                        self.git_env(repo, &["update-index", "--add", "--cacheinfo", &format!("{mode},{blob},{path}")], &env, None)?;
                    }
                    None => {
                        if self.git_env(repo, &["ls-files", "--", &path], &env, None)?.is_empty() {
                            bail!("no file `{path}` to delete");
                        }
                        // Mode 0: remove the entry (--force-remove wants a work tree).
                        let line = format!("0 {ZERO}\t{path}\n");
                        self.git_env(repo, &["update-index", "--index-info"], &env, Some(line.as_bytes()))?;
                    }
                }
            }
            let tree = self.git_env(repo, &["write-tree"], &env, None)?;
            if tree == self.git(repo, &["rev-parse", &format!("{parent}^{{tree}}")])? {
                return Ok(None);
            }
            let cenv = Self::commit_env(who);
            let cenv: Vec<(&str, &str)> = cenv.iter().map(|(k, v)| (*k, v.as_str())).collect();
            let commit = self.git_env(repo, &["commit-tree", &tree, "-p", &parent, "-m", message], &cenv, None)?;
            self.check(repo, &parent, &commit, branch, who)?;
            self.git(repo, &["update-ref", &format!("refs/heads/{branch}"), &commit, &parent])
                .map_err(|_| anyhow!("`{branch}` changed meanwhile: read it again and redo the change"))?;
            Ok(Some(commit))
        })();
        let _ = fs::remove_file(&index);
        let r = r?;
        if r.is_some() {
            self.push_branch(repo, branch);
        }
        Ok(r)
    }

    /// The repository's check (if any) accepts the commit, or says why not.
    pub fn check(&self, repo: &Repo, parent: &str, commit: &str, branch: &str, who: &Who) -> Result<()> {
        let Some(url) = &repo.cfg.check else { return Ok(()) };
        let changed = self.changed(repo, parent, commit)?;
        let tgz = self.archive(repo, commit, repo.cfg.check_path.as_deref())?;
        post_check(url, &repo.cfg.name, branch, &who.login, &changed, &tgz, &self.known(repo))
    }

    /// The folders of check_path on the default branch (for the check: the
    /// workspace's sites on main). Empty without check_path.
    pub fn known(&self, repo: &Repo) -> Vec<String> {
        let Some(p) = repo.cfg.check_path.as_deref().map(|p| p.trim_end_matches('/')) else { return Vec::new() };
        let spec = format!("{p}/");
        self.git(repo, &["ls-tree", "-d", "--name-only", &format!("refs/heads/{}", repo.cfg.default_branch), "--", &spec])
            .map(|out| out.lines().filter_map(|l| l.strip_prefix(&spec)).map(str::to_string).collect())
            .unwrap_or_default()
    }

    /// Mirror a branch on GitHub (best effort, logged; non-default branches
    /// are ours: forced).
    pub fn push_branch(&self, repo: &Repo, branch: &str) -> String {
        if !self.has_remote(repo) {
            return "local only (no deploy key)".into();
        }
        let spec = format!("{}refs/heads/{branch}:refs/heads/{branch}", if branch == repo.cfg.default_branch { "" } else { "+" });
        match self.git(repo, &["push", "--quiet", "origin", &spec]) {
            Ok(_) => "saved to GitHub".into(),
            Err(e) => {
                tracing::warn!(repo = repo.cfg.name, branch, "push failed: {e:#}");
                "NOT saved to GitHub (push failed; retried with the next change or sync)".into()
            }
        }
    }

    pub fn create_branch(&self, repo: &Repo, name: &str, from: &str) -> Result<String> {
        let _g = repo.lock.lock().unwrap_or_else(|e| e.into_inner());
        if !valid_branch(name) {
            bail!("invalid branch name `{name}`");
        }
        if self.rev(repo, &format!("refs/heads/{name}")).is_some() {
            bail!("branch `{name}` already exists");
        }
        let at = self.resolve(repo, Some(from))?;
        self.git(repo, &["update-ref", &format!("refs/heads/{name}"), &at, ZERO])?;
        drop(_g);
        self.push_branch(repo, name);
        Ok(at)
    }

    /// Deletes a branch; with `expect`, only if it still points there
    /// (else "changed meanwhile": a commit made since is not lost).
    pub fn delete_branch(&self, repo: &Repo, name: &str, expect: Option<&str>) -> Result<()> {
        let _g = repo.lock.lock().unwrap_or_else(|e| e.into_inner());
        if !valid_branch(name) || name == repo.cfg.default_branch {
            bail!("cannot delete `{name}`");
        }
        let at = self.rev(repo, &format!("refs/heads/{name}"));
        if let Some(e) = expect {
            if at.is_none() || self.rev(repo, e) != at {
                bail!("`{name}` changed meanwhile");
            }
        }
        if let Some(at) = at {
            self.git(repo, &["update-ref", "-d", &format!("refs/heads/{name}"), &at])?;
        }
        if self.has_remote(repo) {
            // Best effort: it may never have reached GitHub.
            let _ = self.git(repo, &["push", "--quiet", "origin", "--delete", name]);
        }
        Ok(())
    }

    /// A merge commit of `branch` into `into` (not applied: `update` does);
    /// with `commit`, of that commit of the branch (the one reviewed).
    pub fn merge(&self, repo: &Repo, who: &Who, branch: &str, commit: Option<&str>, into: &str, message: &str) -> Result<String> {
        let ours = self.branch_head(repo, into)?;
        let theirs = match commit {
            Some(c) => self.rev(repo, c).ok_or_else(|| anyhow!("no commit `{c}`"))?,
            None => self.branch_head(repo, branch)?,
        };
        let tree = self
            .git(repo, &["merge-tree", "--write-tree", "--no-messages", &ours, &theirs])
            .map_err(|_| anyhow!("`{branch}` conflicts with `{into}` (changed since on the same lines)"))?;
        let tree = tree.lines().next().unwrap_or("").to_string();
        let cenv = Self::commit_env(who);
        let cenv: Vec<(&str, &str)> = cenv.iter().map(|(k, v)| (*k, v.as_str())).collect();
        self.git_env(repo, &["commit-tree", &tree, "-p", &ours, "-p", &theirs, "-m", message], &cenv, None)
    }

    /// Move `branch` from `expect` to `commit` (internal callers: no rule,
    /// no check), then push.
    pub fn update(&self, repo: &Repo, branch: &str, commit: &str, expect: &str) -> Result<String> {
        let _g = repo.lock.lock().unwrap_or_else(|e| e.into_inner());
        if !valid_branch(branch) {
            bail!("invalid branch `{branch}`");
        }
        self.git(repo, &["update-ref", &format!("refs/heads/{branch}"), commit, expect])
            .map_err(|_| anyhow!("`{branch}` changed meanwhile"))?;
        drop(_g);
        Ok(self.push_branch(repo, branch))
    }

    /// On `branch`, a commit undoing `target` (a merge: against its first
    /// parent), checked like any change of the branch.
    pub fn revert(&self, repo: &Repo, who: &Who, branch: &str, target: &str, message: &str) -> Result<String> {
        let _g = repo.lock.lock().unwrap_or_else(|e| e.into_inner());
        let head = self.branch_head(repo, branch)?;
        let parent = self.rev(repo, &format!("{target}^1")).ok_or_else(|| anyhow!("the very first version cannot be undone"))?;
        let tree = self
            .git(repo, &["merge-tree", "--write-tree", "--no-messages", &format!("--merge-base={target}"), &head, &parent])
            .map_err(|_| anyhow!("cannot undo automatically: later changes touch the same lines"))?;
        let tree = tree.lines().next().unwrap_or("").to_string();
        let cenv = Self::commit_env(who);
        let cenv: Vec<(&str, &str)> = cenv.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let commit = self.git_env(repo, &["commit-tree", &tree, "-p", &head, "-m", message], &cenv, None)?;
        self.check(repo, &head, &commit, branch, who)?;
        self.git(repo, &["update-ref", &format!("refs/heads/{branch}"), &commit, &head])?;
        drop(_g);
        self.push_branch(repo, branch);
        Ok(commit)
    }

    /// With GitHub: fetch; branches only there are created, branches behind
    /// are fast-forwarded, ours ahead are pushed; a diverged default branch
    /// is an error (the operator reconciles).
    pub fn sync(&self, repo: &Repo) -> Result<String> {
        if !self.has_remote(repo) {
            return Ok("local only (no deploy key)".into());
        }
        let _g = repo.lock.lock().unwrap_or_else(|e| e.into_inner());
        self.git(repo, &["fetch", "--quiet", "--prune", "origin"])?;
        let remote = self.git(repo, &["for-each-ref", "--format=%(refname:lstrip=3) %(objectname)", "refs/remotes/origin/"])?;
        let local: HashMap<String, String> = self.branches(repo)?.into_iter().collect();
        let mut notes = Vec::new();
        let mut push = Vec::new();
        let mut diverged_default = false;
        let mut put_back: Vec<(String, String, String)> = Vec::new();
        let remote: HashMap<String, String> =
            remote.lines().filter_map(|l| l.split_once(' ').map(|(a, b)| (a.to_string(), b.to_string()))).filter(|(b, _)| b != "HEAD").collect();
        for (b, r) in &remote {
            match local.get(b) {
                None => {
                    self.git(repo, &["update-ref", &format!("refs/heads/{b}"), r, ZERO])?;
                    notes.push(format!("new from GitHub: {b}"));
                }
                Some(l) if l == r => {}
                Some(l) if self.is_ancestor(repo, l, r) && *b == repo.cfg.default_branch && self.touches_guarded(repo, l, r)? => {
                    // Someone with write access on GitHub moved what only
                    // changes through a proposal (the team's memory): no
                    // branch protection there (a free org, or a team's own
                    // GitHub), so it is done here. GitHub's commits become
                    // a proposal an admin accepts or rejects, and the branch
                    // goes back on GitHub where it was.
                    let p = format!("{GITHUB_PROPOSAL}{}", &r[..7.min(r.len())]);
                    if self.rev(repo, &format!("refs/heads/{p}")).is_none() {
                        self.git(repo, &["update-ref", &format!("refs/heads/{p}"), r, ZERO])?;
                    }
                    push.push(p.clone());
                    put_back.push((b.clone(), l.clone(), r.clone()));
                    notes.push(format!("{b} changed on GitHub where only a proposal may: kept as the proposal {p}, {b} put back on GitHub"));
                }
                Some(l) if self.is_ancestor(repo, l, r) => {
                    self.git(repo, &["update-ref", &format!("refs/heads/{b}"), r, l])?;
                    notes.push(format!("fast-forwarded: {b}"));
                }
                Some(l) if self.is_ancestor(repo, r, l) => push.push(b.clone()),
                Some(_) if *b == repo.cfg.default_branch => diverged_default = true,
                Some(_) => push.push(b.clone()),
            }
        }
        for b in local.keys() {
            if !remote.contains_key(b) {
                push.push(b.clone());
            }
        }
        drop(_g);
        for b in push {
            notes.push(format!("{b}: {}", self.push_branch(repo, &b)));
        }
        for (b, ours, theirs) in put_back {
            // Only if GitHub has not moved again since the fetch.
            let lease = format!("--force-with-lease=refs/heads/{b}:{theirs}");
            if let Err(e) = self.git(repo, &["push", "--quiet", &lease, "origin", &format!("{ours}:refs/heads/{b}")]) {
                tracing::warn!(repo = repo.cfg.name, branch = b, "put back failed: {e:#}");
                notes.push(format!("{b}: NOT put back on GitHub ({e:#})"));
            }
        }
        if diverged_default {
            bail!("`{}` of `{}` has diverged from GitHub: the operator must reconcile it", repo.cfg.default_branch, repo.cfg.name);
        }
        Ok(if notes.is_empty() { "up to date".into() } else { notes.join("; ") })
    }
}

/// POST an archive to a repository's check URL: 200 = accepted, otherwise
/// the body says why (shown to the assistant or to `git push`).
pub fn post_check(url: &str, repo: &str, branch: &str, login: &str, changed: &[(String, String)], tgz: &[u8], known: &[String]) -> Result<()> {
    use base64::Engine;
    let meta = serde_json::json!({ "repo": repo, "branch": branch, "login": login, "known": known,
        "changed": changed.iter().map(|(s, p)| serde_json::json!({"status": s, "path": p})).collect::<Vec<_>>() });
    let meta = base64::engine::general_purpose::STANDARD.encode(meta.to_string());
    let key = std::env::var("INTERNAL_KEY").unwrap_or_default();
    let r = ureq::post(url)
        .timeout(Duration::from_secs(300))
        .set("x-wgd-internal-key", &key)
        .set("x-wgd-check", &meta)
        .set("content-type", "application/gzip")
        .send_bytes(tgz);
    match r {
        Ok(_) => Ok(()),
        Err(ureq::Error::Status(_, resp)) => bail!("{}", resp.into_string().unwrap_or_default().trim()),
        Err(e) => bail!("the check server cannot be reached ({e}): nothing was saved"),
    }
}

/// The token of a repository on a team's own GitHub (`token_file`), if
/// there is one now.
fn token(cfg: &RepoCfg) -> Option<String> {
    let t = fs::read_to_string(cfg.token_file.as_deref()?).ok()?;
    let t = t.trim();
    (!t.is_empty() && t.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.')).then(|| t.to_string())
}

// ------------------------------------------------- departed members (M6)

/// Days since 1970-01-01 of a civil date (proleptic Gregorian).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

/// The day (since 1970) an archive `<login>-<YYYY-MM-DD>[-n].git` was made:
/// the last date in its name (a login may hold digits and hyphens).
pub fn archived_on(name: &str) -> Option<i64> {
    let s = name.strip_suffix(".git")?.as_bytes();
    (0..s.len().saturating_sub(9)).rev().find_map(|i| {
        let w = &s[i..i + 10];
        let digit = |r: std::ops::Range<usize>| w[r].iter().all(u8::is_ascii_digit);
        if i == 0 || s[i - 1] != b'-' || !(digit(0..4) && w[4] == b'-' && digit(5..7) && w[7] == b'-' && digit(8..10)) {
            return None;
        }
        let rest = &s[i + 10..];
        if !(rest.is_empty() || (rest[0] == b'-' && rest.len() > 1 && rest[1..].iter().all(u8::is_ascii_digit))) {
            return None;
        }
        let n = |r: std::ops::Range<usize>| std::str::from_utf8(&w[r]).ok()?.parse::<i64>().ok();
        let (y, m, d) = (n(0..4)?, n(5..7)?, n(8..10)?);
        ((1..=12).contains(&m) && (1..=31).contains(&d)).then(|| days_from_civil(y, m, d))
    })
}

impl Repos {
    /// A departed member's archived memory (`users/.departed/`, made by
    /// `wgd member remove`) is erased `days` days after it was archived
    /// (docs/MEMORY.md M6; backups keep it for their own retention).
    pub fn purge_departed(&self, days: i64) -> Vec<String> {
        let dir = self.root.join("users").join(".departed");
        let today = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64 / 86400).unwrap_or(0);
        let mut gone = Vec::new();
        for e in fs::read_dir(&dir).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            match archived_on(&name) {
                Some(day) if today - day >= days => match fs::remove_dir_all(e.path()) {
                    Ok(()) => gone.push(name),
                    Err(x) => tracing::warn!("purge {name}: {x}"),
                },
                Some(_) => {}
                None => tracing::warn!("users/.departed/{name}: no date in its name, kept"),
            }
        }
        gone
    }
}

#[cfg(test)]
mod departed_tests {
    use super::*;

    #[test]
    fn archive_dates() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(days_from_civil(2026, 12, 11) - days_from_civil(2026, 11, 11), 30);
        let d = days_from_civil(2026, 12, 10);
        assert_eq!(archived_on("ana-2026-12-10.git"), Some(d));
        assert_eq!(archived_on("ana-2026-12-10-3.git"), Some(d));
        assert_eq!(archived_on("jean-2000-2026-12-10.git"), Some(d));
        assert_eq!(archived_on("x-1-2026-12-10-12.git"), Some(d));
        assert_eq!(archived_on("ana.git"), None);
        assert_eq!(archived_on("ana-2026-13-10.git"), None);
        assert_eq!(archived_on("2026-12-10.git"), None);
    }
}

#[cfg(test)]
mod github_tests {
    use super::github_of;

    #[test]
    fn github_names() {
        assert_eq!(github_of("git@github.com:wagudesk/ws-atelier.git").as_deref(), Some("wagudesk/ws-atelier"));
        assert_eq!(github_of("https://github.com/Their-Org/site.git").as_deref(), Some("Their-Org/site"));
        assert_eq!(github_of("https://github.com/o/n/").as_deref(), Some("o/n"));
        assert_eq!(github_of("ssh://git@github.com/o/n.js").as_deref(), Some("o/n.js"));
        for u in ["/tmp/x.git", "https://gitlab.com/o/n", "https://github.com/o", "https://github.com/o/n/x", "git@github.com:../n", "https://github.com.evil/o/n"] {
            assert_eq!(github_of(u), None, "{u}");
        }
    }
}
