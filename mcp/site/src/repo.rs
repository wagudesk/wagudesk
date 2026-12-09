//! The customer's site: workspace git clone, proposals (one branch + one git
//! worktree each), Hugo builds (previews, live releases).
//!
//! Layout (container paths, all from the environment):
//!   WORKSPACE  /workspace          clone of ws-<id>, branch main = what is live
//!   WORK_DIR   /work               proposals/<id>/ (worktrees), proposals.json,
//!                                  hugo-cache/
//!   WWW_DIR    /www                live/r-<time>/ + live/current -> r-<time>
//!                                  (served at SITE_URL), preview/<token>/
//!                                  (PREVIEW_URL<token>/ sets a cookie; the
//!                                  edge then serves that build at PREVIEW_URL)
//!   GIT_KEY    /etc/wgd-git/deploy_key   deploy key of ws-<id> (write); absent
//!                                  locally: no fetch/push, local commits only.
//!
//! Every edit is a commit on the proposal's branch, authored by the caller;
//! publishing merges it into main (no fast-forward: one merge = one
//! publication), pushes, builds a new live release and switches `current`.

use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use serde_yaml::{Mapping, Value as Yaml};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

/// The site inside the workspace.
const SITE: &str = "sites/main";
/// Live releases kept besides the current one (rollback by hand).
const KEEP_RELEASES: usize = 3;

pub struct Cfg {
    pub ws: PathBuf,
    pub work: PathBuf,
    pub www: PathBuf,
    pub git_key: PathBuf,
    pub known_hosts: String,
    pub site_url: String,
    pub preview_url: String,
    /// Hugo config applied last on every build (hugo-lock.toml).
    pub hugo_lock: String,
}

fn env_or(k: &str, d: &str) -> String {
    std::env::var(k).ok().filter(|v| !v.is_empty()).unwrap_or_else(|| d.to_string())
}

fn with_slash(mut s: String) -> String {
    if !s.ends_with('/') {
        s.push('/');
    }
    s
}

impl Cfg {
    pub fn from_env() -> Cfg {
        Cfg {
            ws: env_or("WORKSPACE", "/workspace").into(),
            work: env_or("WORK_DIR", "/work").into(),
            www: env_or("WWW_DIR", "/www").into(),
            git_key: env_or("GIT_KEY", "/etc/wgd-git/deploy_key").into(),
            known_hosts: env_or("GIT_KNOWN_HOSTS", "/etc/mcp-site/known_hosts"),
            site_url: with_slash(env_or("SITE_URL", "http://localhost/")),
            preview_url: with_slash(env_or("PREVIEW_URL", "http://localhost/preview/")),
            hugo_lock: env_or("HUGO_LOCK", "/etc/mcp-site/hugo-lock.toml"),
        }
    }
    fn has_key(&self) -> bool {
        self.git_key.is_file()
    }
    fn proposals_file(&self) -> PathBuf {
        self.work.join("proposals.json")
    }
    fn worktree(&self, id: &str) -> PathBuf {
        self.work.join("proposals").join(id)
    }
}

/// Who acts: the authenticated caller (commit author).
pub struct Who {
    pub login: String,
    pub email: String,
}

// ---------------------------------------------------------------- git, hugo

fn git_cmd(cfg: &Cfg, dir: &Path, who: Option<&Who>) -> Command {
    let mut c = Command::new("git");
    c.arg("-C").arg(dir);
    if let Some(w) = who {
        c.args(["-c", &format!("user.name={}", w.login), "-c", &format!("user.email={}", w.email)]);
        c.env("GIT_COMMITTER_NAME", "Wagu (wagudesk)").env("GIT_COMMITTER_EMAIL", "wagu@wagudesk.invalid");
    }
    c.env("GIT_TERMINAL_PROMPT", "0");
    if cfg.has_key() {
        c.env(
            "GIT_SSH_COMMAND",
            format!(
                "ssh -i {} -o IdentitiesOnly=yes -o BatchMode=yes -o StrictHostKeyChecking=yes -o UserKnownHostsFile={}",
                cfg.git_key.display(),
                cfg.known_hosts
            ),
        );
    }
    c
}

fn output(mut c: Command, what: &str) -> Result<String> {
    let out = c.output().with_context(|| format!("{what}: cannot run"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let so = String::from_utf8_lossy(&out.stdout);
        bail!("{what} failed: {}{}", err.trim(), if so.trim().is_empty() { String::new() } else { format!(" / {}", so.trim()) });
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim_end().to_string())
}

fn git(cfg: &Cfg, dir: &Path, args: &[&str]) -> Result<String> {
    let mut c = git_cmd(cfg, dir, None);
    c.args(args);
    output(c, &format!("git {}", args.first().unwrap_or(&"")))
}

fn git_as(cfg: &Cfg, dir: &Path, who: &Who, args: &[&str]) -> Result<String> {
    let mut c = git_cmd(cfg, dir, Some(who));
    c.args(args);
    output(c, &format!("git {}", args.first().unwrap_or(&"")))
}

/// lock over site, recursively; keys compared without case (as Hugo does),
/// the lock's spelling wins.
fn overlay(site: &mut toml::Table, lock: &toml::Table) {
    for (k, v) in lock {
        let existing = site.keys().find(|s| s.eq_ignore_ascii_case(k)).cloned();
        match (existing.and_then(|e| site.remove(&e)), v) {
            (Some(toml::Value::Table(mut s)), toml::Value::Table(l)) => {
                overlay(&mut s, l);
                site.insert(k.clone(), toml::Value::Table(s));
            }
            _ => {
                site.insert(k.clone(), v.clone());
            }
        }
    }
}

/// The site's hugo.toml with hugo-lock.toml applied over it, in a temp file.
/// (Hugo's own `--config a,b` merge drops root settings of the site such as
/// defaultContentLanguage and disableKinds: merged here instead.)
fn locked_config(cfg: &Cfg, source: &Path) -> Result<PathBuf> {
    // Fail closed: never build the assistant's templates without the lock.
    let lock: toml::Table = fs::read_to_string(&cfg.hugo_lock)
        .with_context(|| format!("Hugo security lock missing ({})", cfg.hugo_lock))?
        .parse()
        .context("hugo-lock.toml")?;
    let mut site: toml::Table = fs::read_to_string(source.join("hugo.toml"))
        .context("the site has no hugo.toml")?
        .parse()
        .context("hugo.toml is not valid TOML")?;
    overlay(&mut site, &lock);
    let dir = cfg.work.join("hugo-config");
    fs::create_dir_all(&dir)?;
    let file = dir.join(format!("{}.toml", random_hex(8)));
    fs::write(&file, toml::to_string(&site)?)?;
    Ok(file)
}

fn hugo(cfg: &Cfg, source: &Path, dest: &Path, base_url: &str) -> Result<()> {
    let conf = locked_config(cfg, source)?;
    let r = hugo_with(cfg, &conf, source, dest, base_url);
    let _ = fs::remove_file(&conf);
    r
}

fn hugo_with(cfg: &Cfg, conf: &Path, source: &Path, dest: &Path, base_url: &str) -> Result<()> {
    let mut c = Command::new("hugo");
    c.arg("--config")
        .arg(conf)
        .arg("--source")
        .arg(source)
        .arg("--destination")
        .arg(dest)
        .args(["--baseURL", base_url, "--minify", "--cleanDestinationDir", "--logLevel", "error", "--noBuildLock"])
        .arg("--cacheDir")
        .arg(cfg.work.join("hugo-cache"));
    output(c, "hugo build").map(|_| ())
}

pub fn random_hex(bytes: usize) -> String {
    let mut b = vec![0u8; bytes];
    use std::io::Read;
    fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut b)).expect("/dev/urandom");
    hex::encode(b)
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// main up to date with GitHub (when there is a key): fast-forward only.
fn sync_main(cfg: &Cfg) -> Result<()> {
    if !cfg.has_key() {
        return Ok(());
    }
    git(cfg, &cfg.ws, &["fetch", "--quiet", "origin", "main"])?;
    git(cfg, &cfg.ws, &["merge", "--ff-only", "--quiet", "origin/main"])
        .map(|_| ())
        .context("main has diverged from GitHub (wagudesk/ws-<id>): the operator must reconcile it")
}

// --------------------------------------------------------------- proposals

#[derive(Serialize, Deserialize, Clone)]
pub struct Proposal {
    pub id: String,
    pub title: String,
    pub author: String,
    pub created: u64,
    #[serde(default)]
    pub preview: Option<String>,
    /// Branch head when the preview was built (stale preview detection).
    #[serde(default)]
    pub preview_commit: Option<String>,
}

fn load(cfg: &Cfg) -> Result<BTreeMap<String, Proposal>> {
    match fs::read_to_string(cfg.proposals_file()) {
        Ok(s) => Ok(serde_json::from_str(&s).context("proposals.json")?),
        Err(_) => Ok(BTreeMap::new()),
    }
}

fn save(cfg: &Cfg, all: &BTreeMap<String, Proposal>) -> Result<()> {
    fs::create_dir_all(&cfg.work)?;
    let tmp = cfg.proposals_file().with_extension("json.tmp");
    fs::write(&tmp, serde_json::to_string_pretty(all)?)?;
    fs::rename(tmp, cfg.proposals_file())?;
    Ok(())
}

fn slugify(s: &str) -> String {
    let mut out = String::new();
    for ch in s.to_lowercase().chars() {
        let c = match ch {
            'à' | 'â' | 'ä' | 'á' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'î' | 'ï' | 'í' => 'i',
            'ô' | 'ö' | 'ó' => 'o',
            'ù' | 'û' | 'ü' | 'ú' => 'u',
            'ç' => 'c',
            c if c.is_ascii_alphanumeric() => c,
            _ => '-',
        };
        if c == '-' && (out.is_empty() || out.ends_with('-')) {
            continue;
        }
        out.push(c);
    }
    let out = out.trim_end_matches('-');
    out.chars().take(40).collect::<String>().trim_end_matches('-').to_string()
}

fn get(cfg: &Cfg, id: &str) -> Result<Proposal> {
    let all = load(cfg)?;
    match all.get(id.trim()) {
        Some(p) => Ok(p.clone()),
        None if all.is_empty() => bail!("unknown proposal `{id}`: none is open; start one with proposal_start"),
        None => bail!(
            "unknown proposal `{id}`; open proposals: {}",
            all.keys().cloned().collect::<Vec<_>>().join(", ")
        ),
    }
}

fn create(cfg: &Cfg, who: &Who, title: &str) -> Result<Proposal> {
    let title = title.trim();
    if title.is_empty() {
        bail!("title is required (what the change is about, e.g. \"Prix de la bague Louise\")");
    }
    sync_main(cfg)?;
    let base = slugify(title);
    let id = format!("{}-{}", if base.is_empty() { "modif" } else { &base }, random_hex(2));
    let dir = cfg.worktree(&id);
    fs::create_dir_all(cfg.work.join("proposals"))?;
    git(cfg, &cfg.ws, &["worktree", "add", "--quiet", "-b", &format!("wagu/{id}"), &dir.to_string_lossy(), "main"])?;
    let p = Proposal {
        id: id.clone(),
        title: title.into(),
        author: who.login.clone(),
        created: now(),
        preview: None,
        preview_commit: None,
    };
    let mut all = load(cfg)?;
    all.insert(id, p.clone());
    save(cfg, &all)?;
    push_branch(cfg, &p.id);
    Ok(p)
}

pub fn start(cfg: &Cfg, who: &Who, title: &str) -> Result<String> {
    let p = create(cfg, who, title)?;
    Ok(format!(
        "proposal `{id}` started (\"{title}\"). Make the changes (page_edit / piece_upsert / page_delete for \
         content; file_replace / file_write / file_delete for the design), with proposal: \"{id}\", then \
         proposal_preview to get a preview link.",
        id = p.id,
        title = p.title
    ))
}

/// Its author or an admin may discard a proposal.
pub fn discard(cfg: &Cfg, who: &Who, admin: bool, id: &str) -> Result<String> {
    let p = get(cfg, id)?;
    if !admin && p.author != who.login {
        bail!("`{}` was prepared by {}: only its author or an admin can discard it", p.id, p.author);
    }
    remove(cfg, &p)?;
    Ok(format!("proposal `{}` discarded; nothing was published.", p.id))
}

fn remove(cfg: &Cfg, p: &Proposal) -> Result<()> {
    let dir = cfg.worktree(&p.id);
    if dir.exists() {
        git(cfg, &cfg.ws, &["worktree", "remove", "--force", &dir.to_string_lossy()])?;
    }
    let _ = git(cfg, &cfg.ws, &["worktree", "prune"]);
    let _ = git(cfg, &cfg.ws, &["branch", "-D", "--quiet", &format!("wagu/{}", p.id)]);
    if cfg.has_key() {
        // Best effort: the branch may never have reached GitHub.
        let _ = git(cfg, &cfg.ws, &["push", "--quiet", "origin", "--delete", &format!("wagu/{}", p.id)]);
    }
    if let Some(t) = &p.preview {
        let _ = fs::remove_dir_all(cfg.www.join("preview").join(t));
    }
    let mut all = load(cfg)?;
    all.remove(&p.id);
    save(cfg, &all)
}

pub fn list(cfg: &Cfg) -> Result<Vec<Proposal>> {
    Ok(load(cfg)?.into_values().collect())
}

// ----------------------------------------------------------------- content

/// A path inside the site, given as "a-propos", "content/a-propos.md",
/// "creations/collier" (a section: its _index.md)... Never outside content/
/// (except hugo.toml for reading).
fn resolve(site: &Path, rel: &str, allow_settings: bool) -> Result<String> {
    let mut r = rel.trim().trim_start_matches('/').replace('\\', "/");
    if allow_settings && (r == "hugo.toml" || r == "settings") {
        return Ok("hugo.toml".into());
    }
    if r.is_empty() || r == "content" || r == "content/" || r == "home" || r == "accueil" {
        return Ok("content/_index.md".into());
    }
    if !r.starts_with("content/") {
        r = format!("content/{r}");
    }
    let p = Path::new(&r);
    if p.components().any(|c| !matches!(c, Component::Normal(_))) {
        bail!("invalid path `{rel}`");
    }
    let r = r.trim_end_matches('/').to_string();
    if r.ends_with(".md") {
        return Ok(r);
    }
    if site.join(&r).is_dir() {
        return Ok(format!("{r}/_index.md"));
    }
    Ok(format!("{r}.md"))
}

fn split_front(text: &str) -> Result<(Mapping, String)> {
    let Some(rest) = text.strip_prefix("---\n").or_else(|| text.strip_prefix("---\r\n")) else {
        return Ok((Mapping::new(), text.to_string()));
    };
    let (yaml, body) = match rest.find("\n---") {
        Some(i) => {
            let after = &rest[i + 4..];
            let body = after.strip_prefix("\r\n").or_else(|| after.strip_prefix('\n')).unwrap_or(after);
            (&rest[..i + 1], body)
        }
        None => bail!("front matter not closed by ---"),
    };
    let map: Mapping = if yaml.trim().is_empty() { Mapping::new() } else { serde_yaml::from_str(yaml).context("front matter (YAML)")? };
    Ok((map, body.to_string()))
}

fn join_front(map: &Mapping, body: &str) -> Result<String> {
    let mut s = String::from("---\n");
    if !map.is_empty() {
        s.push_str(&serde_yaml::to_string(map)?);
    }
    s.push_str("---\n");
    let body = body.trim_start_matches('\n');
    if !body.trim().is_empty() {
        s.push_str(body);
        if !body.ends_with('\n') {
            s.push('\n');
        }
    }
    Ok(s)
}

fn root(cfg: &Cfg, proposal: Option<&str>) -> Result<PathBuf> {
    match proposal.map(str::trim).filter(|p| !p.is_empty()) {
        // Only ids from proposals.json reach a path (never the raw input).
        Some(id) => Ok(cfg.worktree(&get(cfg, id)?.id)),
        None => Ok(cfg.ws.clone()),
    }
}

pub fn read(cfg: &Cfg, proposal: Option<&str>, path: &str) -> Result<String> {
    let site = root(cfg, proposal)?.join(SITE);
    let rel = resolve(&site, path, true)?;
    fs::read_to_string(site.join(&rel)).map_err(|_| anyhow!("no file `{rel}` in the site (see site_overview for the paths)"))
}

fn scalar(v: Option<&Yaml>) -> Option<String> {
    match v? {
        Yaml::String(s) => Some(s.clone()),
        Yaml::Number(n) => Some(n.to_string()),
        Yaml::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

pub fn overview(cfg: &Cfg, proposal: Option<&str>) -> Result<String> {
    let base = root(cfg, proposal)?;
    let site = base.join(SITE);
    let mut out = String::new();
    match proposal.map(str::trim).filter(|p| !p.is_empty()) {
        Some(id) => out.push_str(&format!("Site as in proposal `{id}` (not published).\n")),
        None => out.push_str(&format!("Live site: {}\n", cfg.site_url)),
    }
    out.push_str("Pages (path — title [details]); read one with site_read:\n");
    walk(&site.join("content"), &site, 0, &mut out)?;
    let props = list(cfg)?;
    if props.is_empty() {
        out.push_str("\nOpen proposals: none.\n");
    } else {
        out.push_str("\nOpen proposals:\n");
        for p in props {
            let prev = p.preview.map(|t| format!(", preview {}{t}/", cfg.preview_url)).unwrap_or_default();
            out.push_str(&format!("- {} — \"{}\" by {}{prev}\n", p.id, p.title, p.author));
        }
    }
    out.push_str("\nSite settings (name, contact, menu, colours): hugo.toml (site_read path \"hugo.toml\"; read-only for now).\n");
    Ok(out)
}

fn walk(dir: &Path, site: &Path, depth: usize, out: &mut String) -> Result<()> {
    let mut files = Vec::new();
    let mut dirs = Vec::new();
    for e in fs::read_dir(dir)? {
        let e = e?;
        let p = e.path();
        if p.is_dir() {
            dirs.push(p);
        } else if p.extension().is_some_and(|x| x == "md") {
            files.push(p);
        }
    }
    let info = |p: &Path| -> (i64, String) {
        let text = fs::read_to_string(p).unwrap_or_default();
        let (fm, _) = split_front(&text).unwrap_or_default();
        let weight = fm.get("weight").and_then(Yaml::as_i64).unwrap_or(0);
        let mut d = scalar(fm.get("title")).unwrap_or_else(|| "(no title)".into());
        let mut extra = Vec::new();
        if let Some(pr) = scalar(fm.get("price")) {
            extra.push(format!("CHF {pr}"));
        }
        if fm.get("sold_out").and_then(Yaml::as_bool) == Some(true) {
            extra.push("sold out".into());
        }
        if fm.get("unique_piece").and_then(Yaml::as_bool) == Some(true) {
            extra.push("unique piece".into());
        }
        if fm.get("draft").and_then(Yaml::as_bool) == Some(true) {
            extra.push("draft, hidden".into());
        }
        if !extra.is_empty() {
            d.push_str(&format!(" [{}]", extra.join(", ")));
        }
        (weight, d)
    };
    let pad = "  ".repeat(depth);
    let rel = |p: &Path| p.strip_prefix(site.join("content")).map(|r| r.to_string_lossy().into_owned()).unwrap_or_default();
    // The section's own page first, then pages by weight, then subsections.
    if let Some(i) = files.iter().position(|p| p.file_name().is_some_and(|n| n == "_index.md")) {
        let p = files.remove(i);
        let (_, d) = info(&p);
        out.push_str(&format!("{pad}- {} — {d}\n", rel(&p)));
    }
    let mut pages: Vec<_> = files.iter().map(|p| (info(p), p)).collect();
    pages.sort_by(|a, b| a.0 .0.cmp(&b.0 .0).then(a.1.cmp(b.1)));
    let inner = if depth == 0 { pad.clone() } else { "  ".repeat(depth + 1) };
    for ((_, d), p) in pages {
        out.push_str(&format!("{inner}- {} — {d}\n", rel(p)));
    }
    dirs.sort();
    for d in dirs {
        walk(&d, site, depth + 1, out)?;
    }
    Ok(())
}

fn to_yaml(v: &Json) -> Result<Yaml> {
    // Whole numbers stay integers (prices are plain CHF numbers).
    if let Some(f) = v.as_f64() {
        if v.is_f64() && f.fract() == 0.0 && f.abs() < 1e15 {
            return Ok(Yaml::Number((f as i64).into()));
        }
    }
    Ok(serde_yaml::to_value(v)?)
}

/// `set` may arrive as an object or as a JSON string holding one.
pub fn object(v: Option<Json>, name: &str) -> Result<serde_json::Map<String, Json>> {
    match v {
        None | Some(Json::Null) => Ok(Default::default()),
        Some(Json::Object(m)) => Ok(m),
        Some(Json::String(s)) if s.trim().is_empty() => Ok(Default::default()),
        Some(Json::String(s)) => match serde_json::from_str::<Json>(&s) {
            Ok(Json::Object(m)) => Ok(m),
            _ => bail!("`{name}` must be an object of front matter fields, e.g. {{\"price\": 640}}"),
        },
        Some(_) => bail!("`{name}` must be an object of front matter fields, e.g. {{\"price\": 640}}"),
    }
}

pub struct Edit {
    pub path: String,
    pub set: serde_json::Map<String, Json>,
    pub unset: Vec<String>,
    pub body: Option<String>,
    pub summary: Option<String>,
    /// Create the page when missing (piece_upsert, or page_edit with create).
    pub create: bool,
}

pub fn edit(cfg: &Cfg, who: &Who, id: &str, e: Edit) -> Result<String> {
    let p = get(cfg, id)?;
    let wt = cfg.worktree(&p.id);
    let site = wt.join(SITE);
    let rel = resolve(&site, &e.path, false)?;
    let file = site.join(&rel);
    let existed = file.exists();
    if !existed && !e.create {
        bail!("no page `{rel}`; pass create: true to add a new page (see site_overview for existing paths)");
    }
    let (mut fm, mut body) = if existed { split_front(&fs::read_to_string(&file)?)? } else { (Mapping::new(), String::new()) };
    for (k, v) in &e.set {
        if v.is_null() {
            fm.remove(k.as_str());
        } else {
            fm.insert(Yaml::String(k.clone()), to_yaml(v)?);
        }
    }
    for k in &e.unset {
        fm.remove(k.as_str());
    }
    if let Some(b) = e.body {
        body = b;
    }
    if !existed && scalar(fm.get("title")).is_none() {
        bail!("a new page needs a title (set: {{\"title\": \"...\"}})");
    }
    if let Some(dir) = file.parent() {
        fs::create_dir_all(dir)?;
    }
    let text = join_front(&fm, &body)?;
    fs::write(&file, &text)?;
    let path_in_ws = format!("{SITE}/{rel}");
    git(cfg, &wt, &["add", "--", &path_in_ws])?;
    if git(cfg, &wt, &["diff", "--cached", "--quiet"]).is_ok() {
        return Ok(format!("no change: `{rel}` already had these values."));
    }
    let msg = e
        .summary
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| format!("{} {rel}", if existed { "Edit" } else { "Add" }));
    git_as(cfg, &wt, who, &["commit", "--quiet", "-m", &msg])?;
    let shown = if text.len() > 2500 {
        let mut cut = 2500;
        while !text.is_char_boundary(cut) {
            cut -= 1;
        }
        format!("{}\n[… {} more bytes]", &text[..cut], text.len() - cut)
    } else {
        text
    };
    saved(cfg, &p.id, &rel)?;
    Ok(format!(
        "{} `{rel}` in proposal `{}`. The file now reads:\n{shown}\nNot visible yet: proposal_preview shows it.",
        if existed { "edited" } else { "created" },
        p.id
    ))
}

pub fn delete(cfg: &Cfg, who: &Who, id: &str, path: &str) -> Result<String> {
    let p = get(cfg, id)?;
    let wt = cfg.worktree(&p.id);
    let site = wt.join(SITE);
    let rel = resolve(&site, path, false)?;
    if rel == "content/_index.md" {
        bail!("the home page cannot be deleted");
    }
    if !site.join(&rel).exists() {
        bail!("no page `{rel}`");
    }
    if rel.ends_with("/_index.md") {
        let dir = site.join(rel.trim_end_matches("/_index.md"));
        let others = fs::read_dir(&dir)?.filter_map(|e| e.ok()).filter(|e| e.file_name() != "_index.md").count();
        if others > 0 {
            bail!("`{rel}` is a section with {others} page(s) in it: delete or move them first");
        }
    }
    git(cfg, &wt, &["rm", "--quiet", "--", &format!("{SITE}/{rel}")])?;
    git_as(cfg, &wt, who, &["commit", "--quiet", "-m", &format!("Delete {rel}")])?;
    saved(cfg, &p.id, &rel)?;
    Ok(format!("deleted `{rel}` in proposal `{}`. Not visible yet: proposal_preview shows it.", p.id))
}

/// Files changed by the proposal compared with main.
fn changes(cfg: &Cfg, id: &str) -> Result<String> {
    let s = git(cfg, &cfg.ws, &["diff", "--name-status", &format!("main...wagu/{id}")])?;
    Ok(s.lines()
        .map(|l| {
            let mut it = l.splitn(2, '\t');
            let k = match it.next().unwrap_or("") {
                "A" => "added",
                "D" => "deleted",
                _ => "changed",
            };
            format!("- {k}: {}", it.next().unwrap_or("").trim_start_matches(&format!("{SITE}/")))
        })
        .collect::<Vec<_>>()
        .join("\n"))
}

pub fn preview(cfg: &Cfg, id: &str) -> Result<String> {
    let mut p = get(cfg, id)?;
    let changed = changes(cfg, &p.id)?;
    if changed.is_empty() {
        bail!("proposal `{}` has no change yet: edit pages first", p.id);
    }
    let token = p.preview.clone().unwrap_or_else(|| random_hex(16));
    // Built for the preview host's root (links identical to the live site);
    // the edge maps <host>/<token>/ to a cookie, then serves that build.
    let url = format!("{}{token}/", cfg.preview_url);
    hugo(cfg, &cfg.worktree(&p.id).join(SITE), &cfg.www.join("preview").join(&token), &cfg.preview_url)
        .map_err(|e| anyhow!("the preview does not build: {}", tidy(cfg, &p.id, &format!("{e:#}"))))?;
    p.preview = Some(token);
    p.preview_commit = Some(git(cfg, &cfg.ws, &["rev-parse", &format!("wagu/{}", p.id)])?);
    let mut all = load(cfg)?;
    all.insert(p.id.clone(), p.clone());
    save(cfg, &all)?;
    Ok(format!(
        "preview of `{}` (\"{}\"): {url}\nChanges compared with the live site:\n{changed}\n\
         Share the link; publish only after an explicit yes (proposal_publish, admins only).",
        p.id, p.title
    ))
}

pub fn publish(cfg: &Cfg, who: &Who, id: &str) -> Result<String> {
    let p = get(cfg, id)?;
    let changed = changes(cfg, &p.id)?;
    if changed.is_empty() {
        bail!("proposal `{}` has no change: nothing to publish", p.id);
    }
    let dirty = git(cfg, &cfg.ws, &["status", "--porcelain", "--untracked-files=no"])?;
    if !dirty.is_empty() {
        bail!("the workspace has uncommitted changes: the operator must clean it before publishing");
    }
    sync_main(cfg)?;
    let msg = format!("Publish: {} (proposal {}, by {}, approved by {})", p.title, p.id, p.author, who.login);
    if let Err(e) = git_as(cfg, &cfg.ws, who, &["merge", "--no-ff", "--quiet", "-m", &msg, &format!("wagu/{}", p.id)]) {
        let _ = git(cfg, &cfg.ws, &["merge", "--abort"]);
        bail!("cannot merge `{}` into the live site (conflict with a newer publication?): {e}. Discard it and start again.", p.id);
    }
    // Live first, GitHub after: a merge whose build fails is undone (it was
    // not pushed), so main never holds a site that does not build.
    let live = match build_live(cfg) {
        Ok(l) => l,
        Err(e) => {
            let _ = git(cfg, &cfg.ws, &["reset", "--hard", "--quiet", "ORIG_HEAD"]);
            bail!("the merged site does not build, nothing was published: {}", tidy(cfg, &p.id, &format!("{e:#}")));
        }
    };
    let commit = git(cfg, &cfg.ws, &["rev-parse", "--short", "HEAD"])?;
    let push = if cfg.has_key() {
        match git(cfg, &cfg.ws, &["push", "--quiet", "origin", "HEAD:main"]) {
            Ok(_) => "saved to GitHub".to_string(),
            Err(e) => {
                tracing::warn!("push after publish failed: {e:#}");
                "NOT saved to GitHub (push failed; the next publication retries)".to_string()
            }
        }
    } else {
        "local only (no deploy key)".to_string()
    };
    remove(cfg, &p)?;
    Ok(format!("published `{}` (\"{}\") at {live} — commit {commit}, {push}.\nChanged:\n{changed}", p.id, p.title))
}

/// Build main into a new release and switch `current` to it (atomic rename
/// of a symlink); keep a few older releases.
pub fn build_live(cfg: &Cfg) -> Result<String> {
    let live = cfg.www.join("live");
    fs::create_dir_all(&live)?;
    let name = format!("r-{}-{}", now(), random_hex(2));
    let dest = live.join(&name);
    if let Err(e) = hugo(cfg, &cfg.ws.join(SITE), &dest, &cfg.site_url) {
        let _ = fs::remove_dir_all(&dest);
        return Err(e);
    }
    let tmp = live.join("current.tmp");
    let _ = fs::remove_file(&tmp);
    std::os::unix::fs::symlink(&name, &tmp)?;
    fs::rename(&tmp, live.join("current"))?;
    let mut releases: Vec<String> = fs::read_dir(&live)?
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with("r-") && *n != name)
        .collect();
    releases.sort();
    let drop = releases.len().saturating_sub(KEEP_RELEASES);
    for old in &releases[..drop] {
        let _ = fs::remove_dir_all(live.join(old));
    }
    Ok(cfg.site_url.clone())
}

/// `mcp-site sync <remote>`: make /workspace a clone of <remote> (ssh, deploy
/// key) on main, fast-forwarded; push local publications not on GitHub yet.
pub fn sync(cfg: &Cfg, remote: &str) -> Result<String> {
    if !cfg.has_key() {
        bail!("no deploy key at {}", cfg.git_key.display());
    }
    fs::create_dir_all(&cfg.ws)?;
    if !cfg.ws.join(".git").exists() {
        if fs::read_dir(&cfg.ws)?.next().is_some() {
            bail!("{} is not empty and not a git clone", cfg.ws.display());
        }
        git(cfg, &cfg.ws, &["clone", "--quiet", remote, "."])?;
        return Ok("cloned".into());
    }
    git(cfg, &cfg.ws, &["remote", "set-url", "origin", remote])?;
    git(cfg, &cfg.ws, &["fetch", "--quiet", "origin", "main"])?;
    let _ = git(cfg, &cfg.ws, &["worktree", "prune"]);
    let head = git(cfg, &cfg.ws, &["rev-parse", "HEAD"])?;
    let remote_head = git(cfg, &cfg.ws, &["rev-parse", "origin/main"])?;
    if head == remote_head {
        return Ok("up to date".into());
    }
    if git(cfg, &cfg.ws, &["merge-base", "--is-ancestor", "HEAD", "origin/main"]).is_ok() {
        git(cfg, &cfg.ws, &["merge", "--ff-only", "--quiet", "origin/main"])?;
        return Ok("fast-forwarded from GitHub".into());
    }
    if git(cfg, &cfg.ws, &["merge-base", "--is-ancestor", "origin/main", "HEAD"]).is_ok() {
        git(cfg, &cfg.ws, &["push", "--quiet", "origin", "HEAD:main"])?;
        return Ok("pushed local publications to GitHub".into());
    }
    bail!("the server's main and GitHub's main have diverged: reconcile by hand")
}

pub fn collection_exists(cfg: &Cfg, id: &str, col: &str) -> Result<bool> {
    let p = get(cfg, id)?;
    if col.is_empty() || col.contains('/') || col.starts_with('.') {
        return Ok(false);
    }
    Ok(cfg.worktree(&p.id).join(SITE).join("content/creations").join(col).join("_index.md").is_file())
}

// ------------------------------------------------------------- build check

/// Hugo errors name container paths: show them relative to the site.
fn tidy(cfg: &Cfg, id: &str, err: &str) -> String {
    let wt = format!("{}/", cfg.worktree(id).join(SITE).display());
    let ws = format!("{}/", cfg.ws.join(SITE).display());
    err.replace(&wt, "").replace(&ws, "").replace("hugo build failed: ", "")
}

/// After a saved change: does the proposal still build? The change stays
/// (it is committed); the error tells the model what to fix.
fn broken_build(cfg: &Cfg, id: &str, rel: &str) -> Result<()> {
    let dest = cfg.work.join("check").join(id);
    let r = hugo(cfg, &cfg.worktree(id).join(SITE), &dest, &cfg.preview_url);
    let _ = fs::remove_dir_all(&dest);
    if let Err(e) = r {
        bail!(
            "`{rel}` was saved in proposal `{id}`, BUT the site no longer builds:\n{}\n\
             Fix it now (file_read, then file_replace or file_write); the preview and the \
             publication are impossible until it builds.",
            tidy(cfg, id, &format!("{e:#}"))
        );
    }
    Ok(())
}

// ------------------------------------------------------------ theme files

/// Text files the assistant may edit (templates, styles, scripts, data).
const TEXT_EXT: &[&str] = &["html", "css", "js", "mjs", "md", "toml", "yaml", "yml", "json", "txt", "svg", "xml", "webmanifest"];
/// Never edited: generated, Hugo configuration directories, git.
const DENIED_TOP: &[&str] = &["config", "themes", "public", "resources", "node_modules", "_vendor"];
const MAX_FILE: usize = 256 * 1024;

/// A file of the site (relative to sites/main), never outside it, never a
/// hidden or generated file, never through a symbolic link.
fn resolve_file(site: &Path, rel: &str) -> Result<String> {
    let r = rel.trim().trim_start_matches('/').replace('\\', "/");
    let r = r.strip_prefix("sites/main/").map(str::to_string).unwrap_or(r);
    if r.is_empty() {
        bail!("a path is required (see file_list)");
    }
    let p = Path::new(&r);
    if p.components().any(|c| !matches!(c, Component::Normal(_))) {
        bail!("invalid path `{rel}`: relative to the site, without ..");
    }
    let first = r.split('/').next().unwrap_or("");
    if DENIED_TOP.contains(&first) || r.split('/').any(|s| s.starts_with('.')) {
        bail!("`{r}` cannot be edited (generated, hidden or Hugo configuration directory)");
    }
    if matches!(r.as_str(), "go.mod" | "go.sum" | "package.json" | "package-lock.json") {
        bail!("`{r}` cannot be edited (no Hugo modules or npm packages)");
    }
    let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
    if !TEXT_EXT.contains(&ext.as_str()) {
        bail!(
            "`{r}`: only text files can be read or edited ({}); images and fonts are not editable here",
            TEXT_EXT.join(", ")
        );
    }
    let mut cur = site.to_path_buf();
    for c in p.components() {
        cur.push(c);
        if fs::symlink_metadata(&cur).is_ok_and(|m| m.file_type().is_symlink()) {
            bail!("`{r}` goes through a symbolic link: not editable");
        }
    }
    Ok(r)
}

/// hugo.toml keys that could reach outside the site or loosen the build
/// (hugo-lock.toml also overrides them): refused anywhere outside params
/// and menus (Hugo keys are case-insensitive).
fn check_config(text: &str) -> Result<()> {
    let t: toml::Table = text.parse().context("hugo.toml is not valid TOML")?;
    fn walk(t: &toml::Table, at: &str) -> Result<()> {
        for (k, v) in t {
            let lk = k.to_lowercase();
            if at.is_empty() && (lk == "params" || lk == "menus" || lk == "menu") {
                continue;
            }
            if matches!(lk.as_str(), "module" | "theme" | "security" | "imports" | "mounts" | "ignorefiles" | "cachedir" | "workingdir")
                || lk.ends_with("dir")
            {
                bail!("hugo.toml: the setting `{at}{k}` cannot be changed by the assistant");
            }
            if let toml::Value::Table(sub) = v {
                walk(sub, &format!("{at}{k}."))?;
            }
        }
        Ok(())
    }
    walk(&t, "")
}

fn site_of(cfg: &Cfg, id: &str) -> Result<(Proposal, PathBuf, PathBuf)> {
    let p = get(cfg, id)?;
    let wt = cfg.worktree(&p.id);
    let site = wt.join(SITE);
    Ok((p, wt, site))
}

fn commit(cfg: &Cfg, wt: &Path, who: &Who, rel: &str, msg: Option<String>, default: String) -> Result<bool> {
    // A deleted file is already staged (git rm).
    if wt.join(SITE).join(rel).exists() {
        git(cfg, wt, &["add", "--all", "--", &format!("{SITE}/{rel}")])?;
    }
    if git(cfg, wt, &["diff", "--cached", "--quiet"]).is_ok() {
        return Ok(false);
    }
    let msg = msg.filter(|s| !s.trim().is_empty()).unwrap_or(default);
    git_as(cfg, wt, who, &["commit", "--quiet", "-m", &msg])?;
    Ok(true)
}

pub fn file_list(cfg: &Cfg, proposal: Option<&str>, dir: Option<&str>) -> Result<String> {
    let site = root(cfg, proposal)?.join(SITE);
    let start = match dir.map(|d| d.trim().trim_matches('/')).filter(|d| !d.is_empty()) {
        Some(d) => {
            if Path::new(d).components().any(|c| !matches!(c, Component::Normal(_))) {
                bail!("invalid directory `{d}`");
            }
            d.to_string()
        }
        None => String::new(),
    };
    let mut text = Vec::new();
    let mut other: BTreeMap<String, usize> = BTreeMap::new();
    fn walk(base: &Path, rel: &str, text: &mut Vec<String>, other: &mut BTreeMap<String, usize>) -> Result<()> {
        let dir = if rel.is_empty() { base.to_path_buf() } else { base.join(rel) };
        let mut entries: Vec<_> = fs::read_dir(&dir).with_context(|| format!("no directory `{rel}`"))?.filter_map(|e| e.ok()).collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let name = e.file_name().to_string_lossy().into_owned();
            let r = if rel.is_empty() { name.clone() } else { format!("{rel}/{name}") };
            if name.starts_with('.') || (rel.is_empty() && DENIED_TOP.contains(&name.as_str())) {
                continue;
            }
            let ft = e.file_type()?;
            if ft.is_dir() {
                walk(base, &r, text, other)?;
            } else if ft.is_file() {
                let ext = Path::new(&name).extension().and_then(|x| x.to_str()).unwrap_or("").to_lowercase();
                if TEXT_EXT.contains(&ext.as_str()) {
                    text.push(format!("{r} ({} B)", e.metadata().map(|m| m.len()).unwrap_or(0)));
                } else {
                    *other.entry(rel.to_string()).or_default() += 1;
                }
            }
        }
        Ok(())
    }
    walk(&site, &start, &mut text, &mut other)?;
    let mut out = String::from(
        "Site files (relative to the site). Theme: layouts/ (Hugo templates: baseof.html = frame of every page, \
         home.html, section.html, page.html, <section>/page.html, _partials/), assets/css/ and assets/js/ \
         (processed: minified, fingerprinted), static/ (copied as is), content/ (pages: prefer page_edit), \
         hugo.toml (settings; [params.theme] = colours and fonts).\n",
    );
    for t in text {
        out.push_str(&format!("- {t}\n"));
    }
    for (d, n) in other {
        out.push_str(&format!("- {d}/: {n} image/font/other file(s), not editable here\n"));
    }
    Ok(out)
}

pub fn file_read(cfg: &Cfg, proposal: Option<&str>, path: &str) -> Result<String> {
    let site = root(cfg, proposal)?.join(SITE);
    let rel = resolve_file(&site, path)?;
    fs::read_to_string(site.join(&rel)).map_err(|_| anyhow!("no file `{rel}` (see file_list)"))
}

pub fn file_write(cfg: &Cfg, who: &Who, id: &str, path: &str, content: &str, summary: Option<String>) -> Result<String> {
    let (p, wt, site) = site_of(cfg, id)?;
    let rel = resolve_file(&site, path)?;
    if content.len() > MAX_FILE {
        bail!("`{rel}`: {} bytes, the limit is {MAX_FILE}", content.len());
    }
    if rel == "hugo.toml" {
        check_config(content)?;
    }
    let file = site.join(&rel);
    let existed = file.exists();
    if let Some(d) = file.parent() {
        fs::create_dir_all(d)?;
    }
    fs::write(&file, content)?;
    if !commit(cfg, &wt, who, &rel, summary, format!("{} {rel}", if existed { "Rewrite" } else { "Add" }))? {
        return Ok(format!("no change: `{rel}` already had this content."));
    }
    saved(cfg, &p.id, &rel)?;
    Ok(format!(
        "{} `{rel}` in proposal `{}` ({} bytes); the site still builds. Not visible yet: proposal_preview shows it.",
        if existed { "rewrote" } else { "created" },
        p.id,
        content.len()
    ))
}

pub fn file_replace(cfg: &Cfg, who: &Who, id: &str, path: &str, old: &str, new: &str, summary: Option<String>) -> Result<String> {
    let (p, wt, site) = site_of(cfg, id)?;
    let rel = resolve_file(&site, path)?;
    if old.is_empty() {
        bail!("`old` is empty: give the exact text to replace (copied from file_read)");
    }
    let file = site.join(&rel);
    let text = fs::read_to_string(&file).map_err(|_| anyhow!("no file `{rel}` (see file_list)"))?;
    match text.matches(old).count() {
        0 => bail!("`old` was not found in `{rel}`: read the file again (file_read) and copy the exact text, spaces and line breaks included"),
        1 => {}
        n => bail!("`old` appears {n} times in `{rel}`: include more surrounding text so it is unique"),
    }
    let updated = text.replacen(old, new, 1);
    if updated.len() > MAX_FILE {
        bail!("`{rel}` would be {} bytes, the limit is {MAX_FILE}", updated.len());
    }
    if rel == "hugo.toml" {
        check_config(&updated)?;
    }
    fs::write(&file, &updated)?;
    if !commit(cfg, &wt, who, &rel, summary, format!("Edit {rel}"))? {
        return Ok(format!("no change: `{rel}` unchanged."));
    }
    saved(cfg, &p.id, &rel)?;
    Ok(format!("edited `{rel}` in proposal `{}`; the site still builds. Not visible yet: proposal_preview shows it.", p.id))
}

pub fn file_delete(cfg: &Cfg, who: &Who, id: &str, path: &str, summary: Option<String>) -> Result<String> {
    let (p, wt, site) = site_of(cfg, id)?;
    let rel = resolve_file(&site, path)?;
    if rel == "hugo.toml" || rel == "content/_index.md" {
        bail!("`{rel}` cannot be deleted");
    }
    if !site.join(&rel).is_file() {
        bail!("no file `{rel}`");
    }
    git(cfg, &wt, &["rm", "--quiet", "--", &format!("{SITE}/{rel}")])?;
    commit(cfg, &wt, who, &rel, summary, format!("Delete {rel}"))?;
    saved(cfg, &p.id, &rel)?;
    Ok(format!("deleted `{rel}` in proposal `{}`; the site still builds.", p.id))
}

// ---------------------------------------------------- proposals for admins

fn ago(t: u64) -> String {
    let s = now().saturating_sub(t);
    match s {
        0..=119 => "just now".into(),
        120..=7199 => format!("{} min ago", s / 60),
        7200..=172_799 => format!("{} h ago", s / 3600),
        _ => format!("{} days ago", s / 86400),
    }
}

/// Every prepared proposal, with what an admin needs to choose: author(s),
/// age, kind (content only, or theme: layout/CSS/JS/settings), changed
/// files, preview state, whether the live site moved since.
pub fn list_detailed(cfg: &Cfg) -> Result<String> {
    let all = list(cfg)?;
    if all.is_empty() {
        return Ok("No prepared proposal.".into());
    }
    let main = git(cfg, &cfg.ws, &["rev-parse", "main"])?;
    let mut out = format!("{} prepared proposal(s):\n", all.len());
    for p in all {
        let br = format!("wagu/{}", p.id);
        let files = changes(cfg, &p.id)?;
        let theme = files.lines().any(|l| !l.contains(": content/"));
        let authors: Vec<String> = git(cfg, &cfg.ws, &["log", "--format=%an", &format!("main..{br}")])?
            .lines()
            .map(str::to_string)
            .fold(Vec::new(), |mut v, a| {
                if !v.contains(&a) {
                    v.push(a);
                }
                v
            });
        let head = git(cfg, &cfg.ws, &["rev-parse", &br])?;
        let base = git(cfg, &cfg.ws, &["merge-base", "main", &br])?;
        let preview = match (&p.preview, &p.preview_commit) {
            (Some(t), Some(c)) if *c == head => format!("{}{t}/", cfg.preview_url),
            (Some(t), _) => format!("{}{t}/ (OUTDATED: changed since; run proposal_preview again)", cfg.preview_url),
            _ => "none yet (proposal_preview)".into(),
        };
        out.push_str(&format!(
            "\n- `{}` — \"{}\"\n  prepared by {} ({}), {}\n  kind: {}\n  preview: {preview}\n",
            p.id,
            p.title,
            p.author,
            if authors.is_empty() { "no change yet".to_string() } else { format!("changes by {}", authors.join(", ")) },
            ago(p.created),
            if files.is_empty() {
                "empty"
            } else if theme {
                "DESIGN (templates, styles, scripts or settings: check the preview on several pages)"
            } else {
                "content (texts, products)"
            },
        ));
        if base != main {
            out.push_str("  note: the live site changed since it was started (publishing may conflict)\n");
        }
        for f in files.lines() {
            out.push_str(&format!("  {f}\n"));
        }
    }
    out.push_str("\nAn admin publishes one with proposal_publish (after looking at its preview), or discards it with proposal_discard.");
    Ok(out)
}

// ------------------------------------------------------ history and revert

/// Last changes of the live site (first parent of main: one line per
/// publication or operator change).
pub fn history(cfg: &Cfg) -> Result<String> {
    let log = git(cfg, &cfg.ws, &["log", "--first-parent", "-n", "15", "--date=format:%Y-%m-%d %H:%M", "--format=%h  %ad  %an  %s", "main"])?;
    Ok(format!(
        "Last changes of the live site (newest first; commit  date  by  what):\n{log}\n\
         To undo one: publication_revert with its commit (prepares a proposal, then preview and publish as usual)."
    ))
}

pub fn revert(cfg: &Cfg, who: &Who, commit_id: &str) -> Result<String> {
    let c = commit_id.trim();
    if c.len() < 7 || c.len() > 40 || !c.chars().all(|ch| ch.is_ascii_hexdigit()) {
        bail!("give a commit as listed by site_history (7 to 40 hexadecimal characters)");
    }
    sync_main(cfg)?;
    let full = git(cfg, &cfg.ws, &["rev-parse", "--verify", "--quiet", &format!("{c}^{{commit}}")])
        .map_err(|_| anyhow!("unknown commit `{c}` (see site_history)"))?;
    let on_main = git(cfg, &cfg.ws, &["rev-list", "--first-parent", "main"])?;
    if !on_main.lines().any(|l| l == full) {
        bail!("`{c}` is not a change of the live site (see site_history)");
    }
    let subject = git(cfg, &cfg.ws, &["log", "-1", "--format=%s", &full])?;
    let parents = git(cfg, &cfg.ws, &["log", "-1", "--format=%P", &full])?.split_whitespace().count();
    if parents == 0 {
        bail!("the very first version of the site cannot be undone");
    }
    let title = format!("Annuler : {}", subject.trim_start_matches("Publish: "));
    let p = create(cfg, who, &title)?;
    let wt = cfg.worktree(&p.id);
    let mut args = vec!["revert", "--no-edit"];
    if parents > 1 {
        args.extend(["-m", "1"]);
    }
    args.push(&full);
    if let Err(e) = git_as(cfg, &wt, who, &args) {
        let _ = git(cfg, &wt, &["revert", "--abort"]);
        remove(cfg, &p)?;
        bail!("cannot undo `{c}` automatically (later changes touch the same files): {e}");
    }
    saved(cfg, &p.id, "(revert)")?;
    Ok(format!(
        "proposal `{}` (\"{title}\") prepared: it undoes {c}. Next: proposal_preview, then an admin publishes it.\nChanges:\n{}",
        p.id,
        changes(cfg, &p.id)?
    ))
}

// ------------------------------------------------- proposals are branches

/// A proposal is the branch wagu/<id>: mirrored on GitHub after every
/// change (best effort: a failed push is logged, the work is kept on the
/// server and pushed with the next change), deleted there when the
/// proposal is published or discarded. Publishing = merging it into main.
fn push_branch(cfg: &Cfg, id: &str) {
    if !cfg.has_key() {
        return;
    }
    let br = format!("wagu/{id}");
    if let Err(e) = git(cfg, &cfg.ws, &["push", "--quiet", "--force", "origin", &format!("{br}:{br}")]) {
        tracing::warn!("push of {br} failed: {e:#}");
    }
}

/// After every saved change of a proposal: mirror its branch, then check
/// that the site still builds.
fn saved(cfg: &Cfg, id: &str, rel: &str) -> Result<()> {
    push_branch(cfg, id);
    broken_build(cfg, id, rel)
}

// ------------------------------------------------- batch: src_get, src_apply

/// What src_get returns at most (the model's context is not infinite).
const MAX_GET: usize = 64 * 1024;
const MAX_CHANGES: usize = 40;

/// Several files at once, to see the theme as a whole before a redesign.
/// Default: the theme (layouts/, assets/, hugo.toml).
pub fn src_get(cfg: &Cfg, proposal: Option<&str>, paths: &[String], dir: Option<&str>) -> Result<String> {
    let site = root(cfg, proposal)?.join(SITE);
    let mut wanted: Vec<String> = Vec::new();
    for p in paths {
        wanted.push(resolve_file(&site, p)?);
    }
    let dirs: Vec<String> = match dir.map(|d| d.trim().trim_matches('/')).filter(|d| !d.is_empty()) {
        Some(d) => vec![d.to_string()],
        None if wanted.is_empty() => vec!["layouts".into(), "assets".into()],
        None => vec![],
    };
    for d in &dirs {
        if Path::new(d).components().any(|c| !matches!(c, Component::Normal(_))) {
            bail!("invalid directory `{d}`");
        }
        collect(&site, d, &mut wanted)?;
    }
    if paths.is_empty() && dir.is_none() && site.join("hugo.toml").is_file() {
        wanted.push("hugo.toml".into());
    }
    let mut seen = std::collections::HashSet::new();
    wanted.retain(|r| seen.insert(r.clone()));
    let mut out = String::new();
    let mut left = Vec::new();
    let mut used = 0;
    for rel in wanted {
        let text = match fs::read_to_string(site.join(&rel)) {
            Ok(t) => t,
            Err(_) => bail!("no file `{rel}` (see file_list)"),
        };
        if used + text.len() > MAX_GET {
            left.push(format!("{rel} ({} B)", text.len()));
            continue;
        }
        used += text.len();
        out.push_str(&format!("===== {rel} ({} B) =====\n{text}", text.len()));
        if !text.ends_with('\n') {
            out.push('\n');
        }
    }
    if !left.is_empty() {
        out.push_str(&format!(
            "===== not included (over {} KiB in total): read them with src_get paths =====\n{}\n",
            MAX_GET / 1024,
            left.join("\n")
        ));
    }
    Ok(out)
}

/// Text files under `rel` (editable ones only), sorted.
fn collect(site: &Path, rel: &str, out: &mut Vec<String>) -> Result<()> {
    let dir = site.join(rel);
    if !dir.is_dir() {
        bail!("no directory `{rel}` (see file_list)");
    }
    let mut entries: Vec<_> = fs::read_dir(&dir)?.filter_map(|e| e.ok()).collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let r = format!("{rel}/{}", e.file_name().to_string_lossy());
        let ft = e.file_type()?;
        if ft.is_dir() {
            collect(site, &r, out)?;
        } else if ft.is_file() && resolve_file(site, &r).is_ok() {
            out.push(r);
        }
    }
    Ok(())
}

/// One change of a src_apply batch.
#[derive(Deserialize, schemars::JsonSchema)]
pub struct Change {
    /// File path relative to the site (e.g. "layouts/_partials/card.html").
    pub path: String,
    /// "write" (whole content), "replace" (one exact passage) or "delete".
    /// Optional: deduced from the fields given.
    #[serde(default)]
    pub op: Option<String>,
    /// write: the whole new content of the file.
    #[serde(default)]
    pub content: Option<String>,
    /// replace: exact text to replace (unique in the file, as it is at this
    /// point of the batch).
    #[serde(default)]
    pub old: Option<String>,
    /// replace: the replacement text.
    #[serde(default)]
    pub new: Option<String>,
}

/// All or nothing: every change is checked first (paths, passages,
/// hugo.toml); then one commit and one build. If the site does not build,
/// the commit is undone and the proposal stays as it was.
pub fn src_apply(cfg: &Cfg, who: &Who, id: &str, changes: Vec<Change>, summary: Option<String>) -> Result<String> {
    let (p, wt, site) = site_of(cfg, id)?;
    if changes.is_empty() {
        bail!("no change given");
    }
    if changes.len() > MAX_CHANGES {
        bail!("{} changes: at most {MAX_CHANGES} per batch, split it", changes.len());
    }
    // Planned final state per file: Some(text) or None (deleted).
    let mut plan: BTreeMap<String, Option<String>> = BTreeMap::new();
    let mut errors = Vec::new();
    for (i, c) in changes.into_iter().enumerate() {
        let n = i + 1;
        let rel = match resolve_file(&site, &c.path) {
            Ok(r) => r,
            Err(e) => {
                errors.push(format!("#{n} {}: {e}", c.path));
                continue;
            }
        };
        let op = c.op.as_deref().map(str::to_lowercase).unwrap_or_else(|| {
            if c.content.is_some() {
                "write".into()
            } else if c.old.is_some() {
                "replace".into()
            } else {
                String::new()
            }
        });
        let current = |plan: &BTreeMap<String, Option<String>>| -> Option<String> {
            match plan.get(&rel) {
                Some(state) => state.clone(),
                None => fs::read_to_string(site.join(&rel)).ok(),
            }
        };
        match op.as_str() {
            "write" => match c.content {
                Some(t) if t.len() <= MAX_FILE => {
                    plan.insert(rel, Some(t));
                }
                Some(t) => errors.push(format!("#{n} {rel}: {} bytes, the limit is {MAX_FILE}", t.len())),
                None => errors.push(format!("#{n} {rel}: write needs `content`")),
            },
            "replace" => {
                let (Some(old), Some(new)) = (c.old, c.new) else {
                    errors.push(format!("#{n} {rel}: replace needs `old` and `new`"));
                    continue;
                };
                let Some(text) = current(&plan) else {
                    errors.push(format!("#{n} {rel}: no such file (deleted or never created)"));
                    continue;
                };
                match (old.is_empty(), text.matches(old.as_str()).count()) {
                    (true, _) => errors.push(format!("#{n} {rel}: `old` is empty")),
                    (_, 0) => errors.push(format!("#{n} {rel}: `old` not found (copy it exactly from src_get, as the file is at this point of the batch)")),
                    (_, 1) => {
                        plan.insert(rel, Some(text.replacen(old.as_str(), &new, 1)));
                    }
                    (_, k) => errors.push(format!("#{n} {rel}: `old` appears {k} times; include more surrounding text")),
                }
            }
            "delete" => {
                if rel == "hugo.toml" || rel == "content/_index.md" {
                    errors.push(format!("#{n} {rel}: cannot be deleted"));
                } else if current(&plan).is_none() {
                    errors.push(format!("#{n} {rel}: no such file"));
                } else {
                    plan.insert(rel, None);
                }
            }
            other => errors.push(format!("#{n} {rel}: unknown op `{other}` (write, replace or delete)")),
        }
    }
    apply_plan(cfg, who, &p, &wt, &site, plan, errors, summary)
}

/// Write a planned final state (path -> Some(text) | None for deleted) as
/// one commit, all or nothing: any error, or a site that no longer builds,
/// and the proposal stays as it was.
#[allow(clippy::too_many_arguments)]
fn apply_plan(
    cfg: &Cfg,
    who: &Who,
    p: &Proposal,
    wt: &Path,
    site: &Path,
    plan: BTreeMap<String, Option<String>>,
    mut errors: Vec<String>,
    summary: Option<String>,
) -> Result<String> {
    let wt = wt.to_path_buf();
    if let Some(Some(conf)) = plan.get("hugo.toml") {
        if let Err(e) = check_config(conf) {
            errors.push(format!("hugo.toml: {e:#}"));
        }
    }
    if !errors.is_empty() {
        bail!("nothing was applied ({} problem(s)):\n{}", errors.len(), errors.join("\n"));
    }
    if plan.is_empty() {
        return Ok("no change: the files already had this content.".into());
    }
    let before = git(cfg, &wt, &["rev-parse", "HEAD"])?;
    for (rel, state) in &plan {
        let f = site.join(rel);
        match state {
            Some(t) => {
                if let Some(d) = f.parent() {
                    fs::create_dir_all(d)?;
                }
                fs::write(&f, t)?;
            }
            None => {
                let _ = fs::remove_file(&f);
            }
        }
    }
    let mut args = vec!["add".to_string(), "--all".into(), "--".into()];
    args.extend(plan.keys().map(|r| format!("{SITE}/{r}")));
    git(cfg, &wt, &args.iter().map(String::as_str).collect::<Vec<_>>())?;
    if git(cfg, &wt, &["diff", "--cached", "--quiet"]).is_ok() {
        return Ok("no change: the files already had this content.".into());
    }
    let msg = summary.filter(|s| !s.trim().is_empty()).unwrap_or_else(|| format!("Update {} file(s)", plan.len()));
    git_as(cfg, &wt, who, &["commit", "--quiet", "-m", &msg])?;
    if let Err(e) = broken_build(cfg, &p.id, "the batch") {
        // Undo the whole batch: the proposal stays as it was.
        git(cfg, &wt, &["reset", "--hard", "--quiet", &before])?;
        let why = format!("{e:#}");
        let why = why.split_once("no longer builds:\n").map(|(_, r)| r).unwrap_or(&why);
        let why = why.split("\nFix it now").next().unwrap_or(why);
        bail!("nothing was applied: with these changes the site does not build:\n{why}\nFix the batch and send it again.");
    }
    push_branch(cfg, &p.id);
    let list = plan
        .iter()
        .map(|(r, s)| format!("- {}: {r}", if s.is_some() { "written" } else { "deleted" }))
        .collect::<Vec<_>>()
        .join("\n");
    Ok(format!(
        "applied {} change(s) in proposal `{}` (one commit); the site still builds:\n{list}\nNot visible yet: proposal_preview shows it.",
        plan.len(),
        p.id
    ))
}

// ------------------------------------- code workspace: site <-> VM archives

/// At most, compressed, either way (the archive crosses the user's browser).
pub const MAX_TGZ: usize = 5 * 1024 * 1024;
/// At most, uncompressed, in an archive from the VM (no bomb).
const MAX_UNPACKED: u64 = 40 * 1024 * 1024;
const MAX_ENTRIES: usize = 5000;
/// Never in an archive, either way (generated, dependencies, git).
fn skipped_dir(name: &str) -> bool {
    name.starts_with('.') || matches!(name, "public" | "resources" | "node_modules" | "_vendor")
}

/// The site (sites/main of a proposal, or of the live workspace) as a
/// .tar.gz: every file, images included, without generated directories,
/// hidden files or symbolic links. For the code workspace (vm_import_site).
pub fn site_tgz(cfg: &Cfg, proposal: Option<&str>) -> Result<Vec<u8>> {
    let site = root(cfg, proposal)?.join(SITE);
    let gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    let mut tar = tar::Builder::new(gz);
    tar.follow_symlinks(false);
    fn add(tar: &mut tar::Builder<flate2::write::GzEncoder<Vec<u8>>>, site: &Path, rel: &Path) -> Result<()> {
        let mut entries: Vec<_> = fs::read_dir(site.join(rel))?.filter_map(|e| e.ok()).collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let name = e.file_name().to_string_lossy().into_owned();
            let r = rel.join(&name);
            let ft = e.file_type()?;
            if ft.is_dir() && !skipped_dir(&name) {
                add(tar, site, &r)?;
            } else if ft.is_file() && !name.starts_with('.') {
                tar.append_path_with_name(site.join(&r), &r)?;
            }
        }
        Ok(())
    }
    add(&mut tar, &site, Path::new(""))?;
    let bytes = tar.into_inner()?.finish()?;
    if bytes.len() > MAX_TGZ {
        bail!("the site is {} KiB compressed, over the {} KiB a transfer allows", bytes.len() / 1024, MAX_TGZ / 1024);
    }
    Ok(bytes)
}

/// Load an archive of the site made in the code workspace (vm_export_tar)
/// into a proposal: every editable text file that differs is written, all
/// in one commit, checked and built like src_apply (all or nothing). With
/// `delete_missing`, the site's editable files absent from the archive are
/// deleted. Binaries (images, fonts) and non-editable paths are skipped and
/// listed. The archive may hold the site itself, or a whole workspace
/// (only its sites/main/ is taken).
pub fn load_tar(cfg: &Cfg, who: &Who, id: &str, tgz: &[u8], delete_missing: bool, summary: Option<String>) -> Result<String> {
    use std::io::Read;
    let (p, wt, site) = site_of(cfg, id)?;
    let mut files: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut total = 0u64;
    let mut ar = tar::Archive::new(flate2::read::GzDecoder::new(tgz));
    for (n, e) in ar.entries().context("not a .tar.gz archive")?.enumerate() {
        if n >= MAX_ENTRIES {
            bail!("more than {MAX_ENTRIES} entries in the archive: export the site's folder only");
        }
        let mut e = e.context("damaged archive")?;
        if !e.header().entry_type().is_file() {
            continue;
        }
        let path = e.path().context("damaged archive")?.to_string_lossy().replace('\\', "/");
        let path = path.trim_start_matches("./").to_string();
        total += e.size();
        if total > MAX_UNPACKED {
            bail!("the archive unpacks to more than {} MiB: export the site's folder only", MAX_UNPACKED >> 20);
        }
        let mut buf = Vec::new();
        e.read_to_end(&mut buf)?;
        files.insert(path, buf);
    }
    // A whole workspace: keep its site only.
    if files.keys().any(|k| k.starts_with(&format!("{SITE}/"))) {
        files = files
            .into_iter()
            .filter_map(|(k, v)| k.strip_prefix(&format!("{SITE}/")).map(|r| (r.to_string(), v)))
            .collect();
    }
    if !files.contains_key("hugo.toml") {
        bail!("no hugo.toml at the top of the archive: export the site's own folder (the one with hugo.toml), e.g. vm_export_tar folder \"site\"");
    }
    let mut plan: BTreeMap<String, Option<String>> = BTreeMap::new();
    let mut skipped: Vec<String> = Vec::new();
    let mut errors = Vec::new();
    let mut unchanged = 0;
    for (path, bytes) in &files {
        if path.split('/').any(skipped_dir) {
            continue;
        }
        let rel = match resolve_file(&site, path) {
            Ok(r) => r,
            Err(e) => {
                // Not worth saying when the site already has that very file.
                let same = !path.split('/').any(|s| s == "..") && fs::read(site.join(path)).is_ok_and(|b| &b == bytes);
                if same {
                    continue;
                }
                let why = format!("{e:#}");
                skipped.push(format!("{path} ({})", if why.contains("only text files") { "not a text file" } else { "not editable" }));
                continue;
            }
        };
        let Ok(text) = String::from_utf8(bytes.clone()) else {
            errors.push(format!("{rel}: not UTF-8 text"));
            continue;
        };
        if text.len() > MAX_FILE {
            errors.push(format!("{rel}: {} bytes, the limit is {MAX_FILE}", text.len()));
            continue;
        }
        if fs::read_to_string(site.join(&rel)).ok().as_deref() == Some(text.as_str()) {
            unchanged += 1;
            continue;
        }
        plan.insert(rel, Some(text));
    }
    if delete_missing {
        let mut existing = Vec::new();
        for top in fs::read_dir(&site)?.filter_map(|e| e.ok()) {
            let name = top.file_name().to_string_lossy().into_owned();
            if top.file_type()?.is_dir() && !skipped_dir(&name) && !DENIED_TOP.contains(&name.as_str()) {
                collect(&site, &name, &mut existing)?;
            }
        }
        for rel in existing {
            if !files.contains_key(&rel) && rel != "content/_index.md" {
                plan.insert(rel, None);
            }
        }
    }
    let (written, deleted) = (plan.values().filter(|v| v.is_some()).count(), plan.values().filter(|v| v.is_none()).count());
    let summary = summary.or_else(|| Some(format!("From the code workspace: {written} file(s) written, {deleted} deleted")));
    let mut out = apply_plan(cfg, who, &p, &wt, &site, plan, errors, summary)?;
    out.push_str(&format!("\n{unchanged} file(s) unchanged."));
    if !skipped.is_empty() {
        out.push_str(&format!(
            "\nSkipped (images, fonts and other binaries are not loaded: put images on the site by URL):\n- {}",
            skipped.join("\n- ")
        ));
    }
    Ok(out)
}
