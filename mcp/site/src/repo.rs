//! The customer's sites: proposals, previews, publication, Hugo builds. The
//! code itself lives in mcp-git (gitapi.rs): the workspace repository, its
//! branch `main` = what is live, a proposal = its branch `wagu/<id>`, for
//! one site. A site = a folder `sites/<name>/` with a hugo.toml; `main`
//! always, others added and removed by wgd (the team page), up to a limit.
//! This server never holds a clone: it reads snapshots (git archive of
//! sites/ at a commit, unpacked once per commit) and writes commits through
//! mcp-git, whose check (check() below, via /internal/check) builds every
//! new commit: a change that breaks a site is refused, not saved.
//!
//! Layout (container paths, all from the environment):
//!   WORK_DIR   /work   proposals.json, trees/<commit>/ (snapshots),
//!                      hugo-cache/, check/ (temporary)
//!   WWW_DIR    /www    live/r-<time>/ + live/current -> r-<time> (site
//!                      `main`, served at SITE_URL), live-<name>/… (site
//!                      <name>, at SITE_URL with `<name>-` before its host),
//!                      preview/<token>/ (PREVIEW_URL<token>/ sets a cookie;
//!                      the edge then serves that build; tokens of all sites)
//!
//! Publishing = a merge commit of the proposal into main (made by mcp-git,
//! not applied), built into a new release, then main moves to it (only if
//! it did not move meanwhile) and `current` switches: main never holds a
//! site that does not build.

use crate::gitapi::{Author, Git, LogEntry};
use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use serde_yaml::{Mapping, Value as Yaml};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

/// The sites inside the workspace: sites/<name>/.
pub const SITES: &str = "sites";
/// The team's first site, never removed (`<id>.<domain>`).
pub const MAIN: &str = "main";
/// Live releases kept besides the current one (rollback by hand).
const KEEP_RELEASES: usize = 3;
/// Snapshots kept (one per commit read or built).
const KEEP_TREES: usize = 16;
/// At most, unpacked, in one snapshot or checked archive.
const MAX_UNPACKED: u64 = 512 << 20;
const MAX_ENTRIES: usize = 20_000;

pub struct Cfg {
    pub work: PathBuf,
    pub www: PathBuf,
    pub site_url: String,
    pub preview_url: String,
    /// Hugo config applied last on every build (hugo-lock.toml).
    pub hugo_lock: String,
    pub git: Git,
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
            work: env_or("WORK_DIR", "/work").into(),
            www: env_or("WWW_DIR", "/www").into(),
            site_url: with_slash(env_or("SITE_URL", "http://localhost/")),
            preview_url: with_slash(env_or("PREVIEW_URL", "http://localhost/preview/")),
            hugo_lock: env_or("HUGO_LOCK", "/etc/mcp-site/hugo-lock.toml"),
            git: Git::from_env(),
        }
    }
    fn proposals_file(&self) -> PathBuf {
        self.work.join("proposals.json")
    }
    /// Where a site is visited: SITE_URL for main, `<name>-` before its
    /// host for the others (https://atelier.desk.example/ ->
    /// https://boutique-atelier.desk.example/).
    pub fn site_url(&self, site: &str) -> String {
        if site == MAIN {
            return self.site_url.clone();
        }
        match self.site_url.split_once("://") {
            Some((scheme, rest)) => format!("{scheme}://{site}-{rest}"),
            None => format!("{site}-{}", self.site_url),
        }
    }
    /// Its live releases (current -> r-<time>).
    fn live(&self, site: &str) -> PathBuf {
        if site == MAIN { self.www.join("live") } else { self.www.join(format!("live-{site}")) }
    }
}

/// A site's name: lowercase letters, digits and dashes, at most 30.
pub fn valid_site(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 30
        && !name.starts_with('-')
        && !name.ends_with('-')
        && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

fn site_prefix(site: &str) -> String {
    format!("{SITES}/{site}/")
}

/// Who acts: the authenticated caller (commit author).
pub struct Who {
    pub login: String,
    pub email: String,
    pub role: String,
}
impl Who {
    fn author(&self) -> Author<'_> {
        Author { login: &self.login, email: &self.email, role: &self.role }
    }
}

fn branch(id: &str) -> String {
    format!("wagu/{id}")
}

// ------------------------------------------------------------------- hugo

fn output(mut c: Command, what: &str) -> Result<String> {
    let out = c.output().with_context(|| format!("{what}: cannot run"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let so = String::from_utf8_lossy(&out.stdout);
        bail!("{what} failed: {}{}", err.trim(), if so.trim().is_empty() { String::new() } else { format!(" / {}", so.trim()) });
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim_end().to_string())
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

/// Build `source` (a site folder) into `dest`. `cache`: Hugo's cache folder
/// (builds running at the same time use different ones).
fn hugo(cfg: &Cfg, source: &Path, dest: &Path, base_url: &str, cache: &str) -> Result<()> {
    let conf = locked_config(cfg, source)?;
    let mut c = Command::new("hugo");
    c.arg("--config")
        .arg(&conf)
        .arg("--source")
        .arg(source)
        .arg("--destination")
        .arg(dest)
        .args(["--baseURL", base_url, "--minify", "--cleanDestinationDir", "--logLevel", "error", "--noBuildLock"])
        .arg("--cacheDir")
        .arg(cfg.work.join(cache));
    let r = output(c, "hugo build").map(|_| ());
    let _ = fs::remove_file(&conf);
    r.map_err(|e| anyhow!("{}", tidy(source, &format!("{e:#}"))))?;
    crate::favicon::ensure(source, dest).context("favicon.ico")
}

/// Hugo errors name container paths: show them relative to the site.
fn tidy(source: &Path, err: &str) -> String {
    err.replace(&format!("{}/", source.display()), "").replace("hugo build failed: ", "")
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

// -------------------------------------------------------------- snapshots

/// What an archive held besides plain files and folders.
struct Unpacked {
    /// path -> size, every regular file.
    files: BTreeMap<String, u64>,
    links: Vec<String>,
}

/// Unpack a .tar.gz into `dest`: regular files and folders only (links are
/// listed, never created), no path outside `dest`, bounded.
fn unpack(tgz: &[u8], dest: &Path) -> Result<Unpacked> {
    use tar::EntryType;
    let mut ar = tar::Archive::new(flate2::read::GzDecoder::new(tgz));
    let mut out = Unpacked { files: BTreeMap::new(), links: Vec::new() };
    let mut total = 0u64;
    fs::create_dir_all(dest)?;
    for (n, e) in ar.entries().context("not a .tar.gz archive")?.enumerate() {
        if n >= MAX_ENTRIES {
            bail!("more than {MAX_ENTRIES} files");
        }
        let mut e = e.context("damaged archive")?;
        let kind = e.header().entry_type();
        let path = e.path().context("damaged archive")?.to_string_lossy().replace('\\', "/");
        let rel = path.trim_start_matches("./").trim_end_matches('/').to_string();
        if rel.is_empty() || matches!(kind, EntryType::XGlobalHeader | EntryType::XHeader) {
            continue;
        }
        if Path::new(&rel).components().any(|c| !matches!(c, Component::Normal(_))) {
            bail!("invalid path in the archive: {rel}");
        }
        match kind {
            EntryType::Directory => fs::create_dir_all(dest.join(&rel))?,
            EntryType::Regular | EntryType::Continuous => {
                total += e.size();
                if total > MAX_UNPACKED {
                    bail!("over {} MiB unpacked", MAX_UNPACKED >> 20);
                }
                let f = dest.join(&rel);
                if let Some(d) = f.parent() {
                    fs::create_dir_all(d)?;
                }
                let mut w = fs::File::create(&f)?;
                std::io::copy(&mut e, &mut w)?;
                out.files.insert(rel, e.size());
            }
            EntryType::Symlink | EntryType::Link => out.links.push(rel),
            _ => {}
        }
    }
    Ok(out)
}

/// The sites (sites/ folder) at a commit, unpacked once and kept: the
/// folder holding sites/.
fn tree(cfg: &Cfg, commit: &str) -> Result<PathBuf> {
    if commit.len() != 40 || !commit.chars().all(|c| c.is_ascii_hexdigit()) {
        bail!("not a commit id: {commit}");
    }
    let trees = cfg.work.join("trees");
    let dir = trees.join(commit);
    if dir.join(".complete").is_file() {
        let _ = fs::write(dir.join(".complete"), now().to_string());
        return Ok(dir);
    }
    let tgz = cfg.git.archive(commit, SITES)?;
    let tmp = trees.join(format!(".tmp-{}", random_hex(6)));
    let r = unpack(&tgz, &tmp);
    if let Err(e) = r {
        let _ = fs::remove_dir_all(&tmp);
        return Err(e.context(format!("snapshot of {commit}")));
    }
    fs::write(tmp.join(".complete"), now().to_string())?;
    let _ = fs::remove_dir_all(&dir);
    fs::rename(&tmp, &dir)?;
    // Keep the most recently used.
    let mut all: Vec<(u64, PathBuf)> = fs::read_dir(&trees)?
        .filter_map(|e| e.ok())
        .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
        .map(|e| (fs::read_to_string(e.path().join(".complete")).ok().and_then(|s| s.trim().parse().ok()).unwrap_or(0), e.path()))
        .collect();
    all.sort();
    let drop = all.len().saturating_sub(KEEP_TREES);
    for (_, p) in &all[..drop] {
        if *p != dir {
            let _ = fs::remove_dir_all(p);
        }
    }
    Ok(dir)
}

/// The sites in a snapshot: folders of sites/ with a hugo.toml, main first.
fn sites_in(root: &Path) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(root.join(SITES))
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .filter(|e| e.path().join("hugo.toml").is_file())
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| valid_site(n))
                .collect()
        })
        .unwrap_or_default();
    v.sort_by_key(|n| (n != MAIN, n.clone()));
    v
}

/// The live sites (on main).
pub fn sites(cfg: &Cfg) -> Result<Vec<String>> {
    Ok(sites_in(&tree(cfg, &cfg.git.must_rev("main")?)?))
}

/// One site's folder at a commit.
fn site_at(cfg: &Cfg, commit: &str, site: &str) -> Result<PathBuf> {
    let root = tree(cfg, commit)?;
    let dir = root.join(SITES).join(site);
    if !valid_site(site) || !dir.join("hugo.toml").is_file() {
        let all = sites_in(&root);
        bail!("no site `{site}`; the team's sites: {}", all.join(", "));
    }
    Ok(dir)
}

/// The site a reader means: the proposal's (`site`, if given, must be the
/// same), or `site` (default main) on the live branch. (site name, commit)
fn target(cfg: &Cfg, site: Option<&str>, proposal: Option<&str>) -> Result<(String, String)> {
    let site = site.map(str::trim).filter(|s| !s.is_empty());
    match proposal.map(str::trim).filter(|p| !p.is_empty()) {
        Some(id) => {
            let p = get(cfg, id)?;
            if let Some(s) = site.filter(|s| *s != p.site) {
                bail!("proposal `{}` is for the site `{}`, not `{s}`", p.id, p.site);
            }
            Ok((p.site.clone(), head(cfg, Some(&p.id))?))
        }
        None => Ok((site.unwrap_or(MAIN).to_string(), cfg.git.must_rev("main")?)),
    }
}

/// The commit a reader sees: a proposal's branch head, or main.
fn head(cfg: &Cfg, proposal: Option<&str>) -> Result<String> {
    match proposal.map(str::trim).filter(|p| !p.is_empty()) {
        // Only ids from proposals.json reach a branch name (never the raw input).
        Some(id) => {
            let p = get(cfg, id)?;
            cfg.git.rev(&branch(&p.id))?.ok_or_else(|| anyhow!("the branch of proposal `{}` is gone: discard it", p.id))
        }
        None => cfg.git.must_rev("main"),
    }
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
    /// The site it changes (sites/<site>/); older ones: main.
    #[serde(default = "main_site")]
    pub site: String,
}

fn main_site() -> String {
    MAIN.into()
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
        None => bail!("unknown proposal `{id}`; open proposals: {}", all.keys().cloned().collect::<Vec<_>>().join(", ")),
    }
}

fn create(cfg: &Cfg, who: &Who, title: &str, site: &str) -> Result<Proposal> {
    let title = title.trim();
    if title.is_empty() {
        bail!("title is required (what the change is about, e.g. \"Prix de la bague Louise\")");
    }
    site_at(cfg, &cfg.git.must_rev("main")?, site)?;
    let base = slugify(title);
    let id = format!("{}-{}", if base.is_empty() { "modif" } else { &base }, random_hex(2));
    cfg.git.branch(&branch(&id), "main")?;
    let p = Proposal { id: id.clone(), title: title.into(), author: who.login.clone(), created: now(), preview: None, preview_commit: None, site: site.into() };
    let mut all = load(cfg)?;
    all.insert(id, p.clone());
    save(cfg, &all)?;
    Ok(p)
}

pub fn start(cfg: &Cfg, who: &Who, title: &str, site: Option<&str>) -> Result<String> {
    let p = create(cfg, who, title, site.map(str::trim).filter(|s| !s.is_empty()).unwrap_or(MAIN))?;
    Ok(format!(
        "proposal `{id}` started (\"{title}\") for the site `{site}`. Make the changes with proposal: \"{id}\" \
         (page_edit / piece_upsert / page_delete for content). For the design (templates, CSS, JS, settings), use the \
         code tools (server Git: file_read, file_replace, src_apply…) with repo \"workspace\", branch \
         \"wagu/{id}\", paths under sites/{site}/ only. Then proposal_preview for a preview link.",
        id = p.id,
        title = p.title,
        site = p.site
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
    cfg.git.branch_delete(&branch(&p.id))?;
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

pub fn read(cfg: &Cfg, site: Option<&str>, proposal: Option<&str>, path: &str) -> Result<String> {
    let (name, at) = target(cfg, site, proposal)?;
    let site = site_at(cfg, &at, &name)?;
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

pub fn overview(cfg: &Cfg, site: Option<&str>, proposal: Option<&str>) -> Result<String> {
    let (name, at) = target(cfg, site, proposal)?;
    let dir = site_at(cfg, &at, &name)?;
    let all = sites(cfg)?;
    let mut out = String::new();
    if all.len() > 1 {
        out.push_str("The team's sites (give `site` to see another; a proposal is for one site):\n");
        for s in &all {
            out.push_str(&format!("- {s}: {}{}\n", cfg.site_url(s), if *s == name { "  <- shown below" } else { "" }));
        }
        out.push('\n');
    }
    match proposal.map(str::trim).filter(|p| !p.is_empty()) {
        Some(id) => out.push_str(&format!("Site `{name}` as in proposal `{id}` (not published).\n")),
        None => out.push_str(&format!("Live site `{name}`: {}\n", cfg.site_url(&name))),
    }
    let site = dir;
    out.push_str("Pages (path — title [details]); read one with site_read:\n");
    walk(&site.join("content"), &site, 0, &mut out)?;
    let props = list(cfg)?;
    if props.is_empty() {
        out.push_str("\nOpen proposals: none.\n");
    } else {
        out.push_str("\nOpen proposals:\n");
        for p in props {
            let prev = p.preview.map(|t| format!(", preview {}{t}/", cfg.preview_url)).unwrap_or_default();
            out.push_str(&format!("- {} — \"{}\" by {}, site {}{prev}\n", p.id, p.title, p.author, p.site));
        }
    }
    out.push_str(
        &format!(
            "\nSite settings (name, contact, menu, colours): hugo.toml (site_read path \"hugo.toml\"). Templates, styles, \
             scripts and settings are changed with the code tools (server Git, repo \"workspace\", branch wagu/<proposal>, \
             paths under sites/{name}/).\n"
        ),
    );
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
    pages.sort_by(|a, b| a.0.0.cmp(&b.0.0).then(a.1.cmp(b.1)));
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

/// One commit on the proposal's branch (checked: built); its errors say
/// nothing was saved.
fn save_change(cfg: &Cfg, who: &Who, p: &Proposal, expect: &str, msg: &str, rel: &str, content: Option<String>) -> Result<Option<String>> {
    cfg.git
        .commit(&branch(&p.id), expect, &who.author(), msg, &[(format!("{}{rel}", site_prefix(&p.site)), content)])
        .map_err(|e| anyhow!("nothing was saved: {e:#}"))
}

pub fn edit(cfg: &Cfg, who: &Who, id: &str, e: Edit) -> Result<String> {
    let p = get(cfg, id)?;
    let at = head(cfg, Some(&p.id))?;
    let site = site_at(cfg, &at, &p.site)?;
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
    let text = join_front(&fm, &body)?;
    let msg = e.summary.filter(|s| !s.trim().is_empty()).unwrap_or_else(|| format!("{} {rel}", if existed { "Edit" } else { "Add" }));
    if save_change(cfg, who, &p, &at, &msg, &rel, Some(text.clone()))?.is_none() {
        return Ok(format!("no change: `{rel}` already had these values."));
    }
    let shown = if text.len() > 2500 {
        let mut cut = 2500;
        while !text.is_char_boundary(cut) {
            cut -= 1;
        }
        format!("{}\n[… {} more bytes]", &text[..cut], text.len() - cut)
    } else {
        text
    };
    Ok(format!(
        "{} `{rel}` in proposal `{}`; the site still builds. The file now reads:\n{shown}\nNot visible yet: proposal_preview shows it.",
        if existed { "edited" } else { "created" },
        p.id
    ))
}

pub fn delete(cfg: &Cfg, who: &Who, id: &str, path: &str) -> Result<String> {
    let p = get(cfg, id)?;
    let at = head(cfg, Some(&p.id))?;
    let site = site_at(cfg, &at, &p.site)?;
    let rel = resolve(&site, path, false)?;
    if rel == "content/_index.md" {
        bail!("the home page cannot be deleted");
    }
    if !site.join(&rel).is_file() {
        bail!("no page `{rel}`");
    }
    if rel.ends_with("/_index.md") {
        let dir = site.join(rel.trim_end_matches("/_index.md"));
        let others = fs::read_dir(&dir)?.filter_map(|e| e.ok()).filter(|e| e.file_name() != "_index.md").count();
        if others > 0 {
            bail!("`{rel}` is a section with {others} page(s) in it: delete or move them first");
        }
    }
    save_change(cfg, who, &p, &at, &format!("Delete {rel}"), &rel, None)?;
    Ok(format!("deleted `{rel}` in proposal `{}`; the site still builds. Not visible yet: proposal_preview shows it.", p.id))
}

/// Files changed by the proposal since it left main (its site's: relative).
fn changes(cfg: &Cfg, p: &Proposal) -> Result<String> {
    let (id, prefix) = (&p.id, site_prefix(&p.site));
    let br = branch(id);
    let base = cfg.git.merge_base("main", &br)?.ok_or_else(|| anyhow!("proposal `{id}` has nothing in common with the live site"))?;
    Ok(cfg
        .git
        .changes(&base, &br)?
        .into_iter()
        .map(|c| {
            let k = match c.status.as_str() {
                "A" => "added",
                "D" => "deleted",
                _ => "changed",
            };
            format!("- {k}: {}", c.path.trim_start_matches(&prefix))
        })
        .collect::<Vec<_>>()
        .join("\n"))
}

pub fn preview(cfg: &Cfg, id: &str) -> Result<String> {
    let mut p = get(cfg, id)?;
    let changed = changes(cfg, &p)?;
    if changed.is_empty() {
        bail!("proposal `{}` has no change yet: edit pages first", p.id);
    }
    let at = head(cfg, Some(&p.id))?;
    let token = p.preview.clone().unwrap_or_else(|| random_hex(16));
    // Built for the preview host's root (links identical to the live site);
    // the edge maps <host>/<token>/ to a cookie, then serves that build.
    let url = format!("{}{token}/", cfg.preview_url);
    hugo(cfg, &site_at(cfg, &at, &p.site)?, &cfg.www.join("preview").join(&token), &cfg.preview_url, "hugo-cache").map_err(|e| anyhow!("the preview does not build: {e:#}"))?;
    p.preview = Some(token);
    p.preview_commit = Some(at);
    let mut all = load(cfg)?;
    all.insert(p.id.clone(), p.clone());
    save(cfg, &all)?;
    Ok(format!(
        "preview of `{}` (\"{}\"): {url}\nChanges compared with the live site:\n{changed}\n\
         Share the link; publish when an admin decides (proposal_publish: the chat asks them to confirm).",
        p.id, p.title
    ))
}

pub fn publish(cfg: &Cfg, who: &Who, id: &str) -> Result<String> {
    let p = get(cfg, id)?;
    let changed = changes(cfg, &p)?;
    if changed.is_empty() {
        bail!("proposal `{}` has no change: nothing to publish", p.id);
    }
    let main0 = cfg.git.must_rev("main")?;
    let msg = format!("Publish: {} (proposal {}, by {}, approved by {})", p.title, p.id, p.author, who.login);
    let merged = cfg
        .git
        .merge(&branch(&p.id), "main", &who.author(), &msg)
        .map_err(|e| anyhow!("cannot merge `{}` into the live site ({e:#}). Discard it and start again.", p.id))?;
    // Built first; main moves only if the build passed (and main did not
    // move meanwhile); then the live site switches.
    let release = build_release(cfg, &p.site, &merged).map_err(|e| anyhow!("the merged site does not build, nothing was published: {e:#}"))?;
    let note = match cfg.git.update("main", &merged, &main0) {
        Ok(n) => n,
        Err(e) => {
            let _ = fs::remove_dir_all(cfg.live(&p.site).join(&release));
            bail!("nothing was published: {e:#}. Try again.");
        }
    };
    switch_live(cfg, &p.site, &release)?;
    remove(cfg, &p)?;
    Ok(format!("published `{}` (\"{}\") at {} — commit {}, {note}.\nChanged:\n{changed}", p.id, p.title, cfg.site_url(&p.site), &merged[..7]))
}

/// Build a site at a commit into a new release folder (not live yet).
fn build_release(cfg: &Cfg, site: &str, commit: &str) -> Result<String> {
    let live = cfg.live(site);
    fs::create_dir_all(&live)?;
    let name = format!("r-{}-{}", now(), random_hex(2));
    let dest = live.join(&name);
    if let Err(e) = hugo(cfg, &site_at(cfg, commit, site)?, &dest, &cfg.site_url(site), "hugo-cache") {
        let _ = fs::remove_dir_all(&dest);
        return Err(e);
    }
    Ok(name)
}

/// Switch `current` to a release (atomic rename of a symlink); keep a few
/// older releases.
fn switch_live(cfg: &Cfg, site: &str, name: &str) -> Result<()> {
    let live = cfg.live(site);
    let tmp = live.join("current.tmp");
    let _ = fs::remove_file(&tmp);
    std::os::unix::fs::symlink(name, &tmp)?;
    fs::rename(&tmp, live.join("current"))?;
    let mut releases: Vec<String> = fs::read_dir(&live)?
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with("r-") && n != name)
        .collect();
    releases.sort();
    let drop = releases.len().saturating_sub(KEEP_RELEASES);
    for old in &releases[..drop] {
        let _ = fs::remove_dir_all(live.join(old));
    }
    Ok(())
}

/// Build every site of main into a new live release (after a deploy, a
/// site added, or by hand); the releases of a removed site go (its
/// sources stay in the history), and its open proposals with them.
pub fn build_live(cfg: &Cfg) -> Result<String> {
    let main = cfg.git.must_rev("main")?;
    let all = sites_in(&tree(cfg, &main)?);
    let mut out = Vec::new();
    for s in &all {
        let name = build_release(cfg, s, &main).with_context(|| format!("site `{s}`"))?;
        switch_live(cfg, s, &name)?;
        out.push(format!("{s}: {}", cfg.site_url(s)));
    }
    for e in fs::read_dir(&cfg.www).into_iter().flatten().filter_map(|e| e.ok()) {
        let n = e.file_name().to_string_lossy().into_owned();
        if let Some(s) = n.strip_prefix("live-").filter(|s| !all.iter().any(|a| a == s)) {
            let _ = fs::remove_dir_all(e.path());
            out.push(format!("{s}: removed"));
        }
    }
    for p in list(cfg)?.into_iter().filter(|p| !all.contains(&p.site)) {
        let _ = remove(cfg, &p);
        out.push(format!("proposal {} (site {}, removed): discarded", p.id, p.site));
    }
    Ok(format!("{} (commit {})", out.join(", "), &main[..7]))
}

pub fn collection_exists(cfg: &Cfg, id: &str, col: &str) -> Result<bool> {
    if col.is_empty() || col.contains('/') || col.starts_with('.') {
        return Ok(false);
    }
    let p = get(cfg, id)?;
    let site = site_at(cfg, &head(cfg, Some(&p.id))?, &p.site)?;
    Ok(site.join("content/creations").join(col).join("_index.md").is_file())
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
    let main = cfg.git.must_rev("main")?;
    let mut out = format!("{} prepared proposal(s):\n", all.len());
    for p in all {
        let br = branch(&p.id);
        let Some(at) = cfg.git.rev(&br)? else {
            out.push_str(&format!("\n- `{}` — \"{}\": its branch is gone (discard it)\n", p.id, p.title));
            continue;
        };
        let files = changes(cfg, &p)?;
        let theme = files.lines().any(|l| !l.contains(": content/"));
        let authors: Vec<String> = cfg.git.log_range(&main, &at, 200)?.into_iter().map(|l| l.author).fold(Vec::new(), |mut v, a| {
            if !v.contains(&a) {
                v.push(a);
            }
            v
        });
        let base = cfg.git.merge_base(&main, &at)?.unwrap_or_default();
        let preview = match (&p.preview, &p.preview_commit) {
            (Some(t), Some(c)) if *c == at => format!("{}{t}/", cfg.preview_url),
            (Some(t), _) => format!("{}{t}/ (OUTDATED: changed since; run proposal_preview again)", cfg.preview_url),
            _ => "none yet (proposal_preview)".into(),
        };
        out.push_str(&format!(
            "\n- `{}` — \"{}\" (site {})\n  prepared by {} ({}), {}\n  kind: {}\n  preview: {preview}\n",
            p.id,
            p.title,
            p.site,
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

fn live_log(cfg: &Cfg, site: &str, n: u32) -> Result<Vec<LogEntry>> {
    cfg.git.log_path("main", true, n, &format!("{SITES}/{site}"))
}

/// Last changes of a live site (first parent of main, touching it: one line
/// per publication or operator change).
pub fn history(cfg: &Cfg, site: Option<&str>) -> Result<String> {
    let site = site.map(str::trim).filter(|s| !s.is_empty()).unwrap_or(MAIN);
    site_at(cfg, &cfg.git.must_rev("main")?, site)?;
    let log = live_log(cfg, site, 15)?
        .into_iter()
        .map(|l| format!("{}  {}  {}  {}", &l.commit[..7], l.date, l.author, l.subject))
        .collect::<Vec<_>>()
        .join("\n");
    Ok(format!(
        "Last changes of the live site `{site}` (newest first; commit  date  by  what):\n{log}\n\
         To undo one: publication_revert with its commit (prepares a proposal, then preview and publish as usual)."
    ))
}

pub fn revert(cfg: &Cfg, who: &Who, commit_id: &str) -> Result<String> {
    let c = commit_id.trim();
    if c.len() < 7 || c.len() > 40 || !c.chars().all(|ch| ch.is_ascii_hexdigit()) {
        bail!("give a commit as listed by site_history (7 to 40 hexadecimal characters)");
    }
    let full = cfg.git.rev(c)?.ok_or_else(|| anyhow!("unknown commit `{c}` (see site_history)"))?;
    let Some(entry) = cfg.git.log("main", true, 200)?.into_iter().find(|l| l.commit == full) else {
        bail!("`{c}` is not a recent change of the live site (see site_history)");
    };
    if entry.parents.is_empty() {
        bail!("the very first version of the site cannot be undone");
    }
    // The site it changed (a proposal is for one site).
    let mut touched: Vec<String> = cfg
        .git
        .changes(&entry.parents[0], &full)?
        .into_iter()
        .filter_map(|ch| ch.path.strip_prefix(&format!("{SITES}/")).and_then(|r| r.split_once('/')).map(|(s, _)| s.to_string()))
        .collect();
    touched.sort();
    touched.dedup();
    let site = match touched.as_slice() {
        [s] => s.clone(),
        [] => bail!("`{c}` changed no site"),
        _ => bail!("`{c}` changed several sites ({}): undo it with the code tools", touched.join(", ")),
    };
    let title = format!("Annuler : {}", entry.subject.trim_start_matches("Publish: "));
    let p = create(cfg, who, &title, &site)?;
    if let Err(e) = cfg.git.revert(&branch(&p.id), &full, &who.author(), &format!("Revert \"{}\"", entry.subject)) {
        remove(cfg, &p)?;
        bail!("cannot undo `{c}`: {e:#}");
    }
    Ok(format!(
        "proposal `{}` (\"{title}\") prepared: it undoes {c}. Next: proposal_preview, then an admin publishes it.\nChanges:\n{}",
        p.id,
        changes(cfg, &p)?
    ))
}

// ------------------------------------------------- the check (mcp-git asks)

/// Text files of the site (templates, styles, scripts, data, pages).
const TEXT_EXT: &[&str] = &["html", "css", "js", "mjs", "md", "toml", "yaml", "yml", "json", "txt", "svg", "xml", "webmanifest"];
/// Media a commit may add (pushed from the code workspace).
const MEDIA_EXT: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "avif", "ico", "woff", "woff2", "pdf"];
/// Front-end sources a site may keep in SOURCE_DIR only (compiled on a
/// computer or in the code workspace; only the bundle, under assets/ or
/// static/, is served). Hugo neither reads nor publishes that folder: it is
/// not one of the standard directories that hugo-lock.toml pins, and mounts
/// cannot be changed (check_config).
const SOURCE_EXT: &[&str] = &["svelte", "vue", "ts", "tsx", "jsx", "mts", "cts", "cjs", "scss", "sass", "less", "astro"];
/// The site's folder for those sources (sites/<site>/src/).
const SOURCE_DIR: &str = "src";
/// Never changed: generated, Hugo configuration directories.
const DENIED_TOP: &[&str] = &["config", "themes", "public", "resources", "node_modules", "_vendor"];
const MAX_TEXT: u64 = 256 * 1024;
const MAX_MEDIA: u64 = 5 * 1024 * 1024;

/// The assistant's memory in the workspace (wgd-agent): what it knows of the
/// team (assistant/context.md, assistant.toml) and its skills.
const MEMORY: [&str; 2] = ["assistant/", "skills/"];
/// The team's confirmation rules (wgd-agent): on main only.
const PERMISSIONS: &str = "assistant/permissions.toml";

fn memory_path_ok(path: &str) -> Result<()> {
    let p = Path::new(path);
    if p.components().any(|c| !matches!(c, Component::Normal(_))) {
        bail!("`{path}`: invalid path");
    }
    let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
    if !["md", "toml", "txt", "yaml", "yml", "json"].contains(&ext.as_str()) {
        bail!("`{path}`: the assistant's memory holds text only (.md, .toml, .txt, .yaml, .json)");
    }
    Ok(())
}

fn site_path_ok(rel: &str) -> Result<()> {
    let first = rel.split('/').next().unwrap_or("");
    if DENIED_TOP.contains(&first) || rel.split('/').any(|s| s.starts_with('.') || s == "node_modules") {
        bail!("`{rel}` cannot change (generated, hidden or Hugo configuration directory)");
    }
    if matches!(rel, "go.mod" | "go.sum" | "package.json" | "package-lock.json") {
        bail!("`{rel}` cannot change (no Hugo modules or npm packages)");
    }
    let ext = Path::new(rel).extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
    if SOURCE_EXT.contains(&ext.as_str()) {
        if first != SOURCE_DIR || !rel.contains('/') {
            bail!(
                "`{rel}`: front-end sources ({}) go in the site's `{SOURCE_DIR}/` folder, which is never published; only their compiled bundle (.js, .css) goes under assets/ or static/",
                SOURCE_EXT.join(", ")
            );
        }
        return Ok(());
    }
    if !TEXT_EXT.contains(&ext.as_str()) && !MEDIA_EXT.contains(&ext.as_str()) {
        bail!(
            "`{rel}`: not a file type of the site ({}, or images and fonts: {}; front-end sources in `{SOURCE_DIR}/` only: {})",
            TEXT_EXT.join(", "),
            MEDIA_EXT.join(", "),
            SOURCE_EXT.join(", ")
        );
    }
    Ok(())
}

/// A text file, for the size limit (the site's text or a front-end source).
fn is_text_path(path: &str) -> bool {
    Path::new(path).extension().and_then(|e| e.to_str()).is_some_and(|e| {
        let e = e.to_lowercase();
        TEXT_EXT.contains(&e.as_str()) || SOURCE_EXT.contains(&e.as_str())
    })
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
                bail!("hugo.toml: the setting `{at}{k}` cannot be changed");
            }
            if let toml::Value::Table(sub) = v {
                walk(sub, &format!("{at}{k}."))?;
            }
        }
        Ok(())
    }
    walk(&t, "")
}

#[derive(Deserialize)]
pub struct CheckMeta {
    #[serde(default)]
    pub branch: String,
    #[serde(default)]
    pub login: String,
    #[serde(default)]
    pub changed: Vec<CheckPath>,
    /// The folders of sites/ on main (mcp-git: `known`, the check_path's
    /// subfolders on the default branch). None: an older mcp-git.
    #[serde(default)]
    pub known: Option<Vec<String>>,
}
#[derive(Deserialize)]
pub struct CheckPath {
    pub status: String,
    pub path: String,
}

/// A new commit of the workspace (archive of its sites/, the changed
/// paths): only the sites' own files change, by the sites' rules, and each
/// site changed builds. A proposal changes its own site only; a site is
/// added or removed on main only (wgd, the team page). Err: the reason, for
/// the assistant or `git push`.
pub fn check(cfg: &Cfg, meta: &CheckMeta, tgz: &[u8]) -> Result<()> {
    let on_main = meta.branch == "main";
    // A proposal's branch: its site (proposals.json; a branch of the code
    // workspace without a proposal: any existing site).
    let own = meta.branch.strip_prefix("wagu/").and_then(|id| load(cfg).ok()?.remove(id)).map(|p| p.site);
    let mut errors = Vec::new();
    // site -> hugo.toml changed
    let mut changed_sites: BTreeMap<String, bool> = BTreeMap::new();
    for c in &meta.changed {
        // What asks for confirmation (wgd-agent tools.rs): written on main
        // by the agent for an admin (its page « Confirmations »), never
        // brought in by a proposal (a publication would carry it).
        if c.path == PERMISSIONS && meta.branch != "main" {
            errors.push(format!("`{}`: changed by an admin on the page « Confirmations », not in a proposal", c.path));
            continue;
        }
        // The assistant's memory (wgd-agent, memory.rs): text files only.
        if MEMORY.iter().any(|m| c.path.starts_with(m)) {
            if let Err(e) = memory_path_ok(&c.path) {
                errors.push(format!("{e:#}"));
            }
            continue;
        }
        let Some((site, rel)) = c.path.strip_prefix(&format!("{SITES}/")).and_then(|r| r.split_once('/')) else {
            errors.push(format!("`{}`: only the sites' files ({SITES}/<site>/…) and the assistant's memory ({}) change here", c.path, MEMORY.join(", ")));
            continue;
        };
        if !valid_site(site) {
            errors.push(format!("`{}`: `{site}` is not a site name (lowercase letters, digits, dashes)", c.path));
            continue;
        }
        // Without main in it, `known` is not the list of sites (an older
        // check_path, sites/main: its subfolders): not used.
        let known = meta.known.as_ref().filter(|k| k.iter().any(|x| x == MAIN)).is_none_or(|k| k.iter().any(|x| x == site));
        if !known && !on_main {
            errors.push(format!("`{}`: there is no site `{site}`: sites are added by an admin on the team page", c.path));
            continue;
        }
        if let Some(o) = own.as_deref().filter(|o| *o != site) {
            errors.push(format!("`{}`: this proposal is for the site `{o}`, not `{site}` (start another proposal for it)", c.path));
            continue;
        }
        // A deletion opens nothing (a hidden file of a removed site too).
        if c.status != "D" {
            if let Err(e) = site_path_ok(rel) {
                errors.push(format!("{e:#}"));
            }
        }
        *changed_sites.entry(site.to_string()).or_default() |= rel == "hugo.toml";
    }
    // Only the memory changed: nothing of a site to build.
    if changed_sites.is_empty() {
        if !errors.is_empty() {
            bail!("refused ({} problem(s)):\n{}", errors.len(), errors.join("\n"));
        }
        tracing::info!(branch = meta.branch, login = meta.login, files = meta.changed.len(), "check: accepted (memory only)");
        return Ok(());
    }
    let dir = cfg.work.join("check").join(random_hex(8));
    let r = (|| -> Result<()> {
        let un = unpack(tgz, &dir).context("the commit's archive")?;
        if !un.links.is_empty() {
            errors.push(format!("symbolic links are not allowed in the site: {}", un.links.join(", ")));
        }
        for c in meta.changed.iter().filter(|c| c.status != "D") {
            let size = un.files.get(&c.path).copied().unwrap_or(0);
            let max = if is_text_path(&c.path) { MAX_TEXT } else { MAX_MEDIA };
            if size > max {
                errors.push(format!("`{}`: {size} bytes, the limit is {max}", c.path));
            }
        }
        let mut build = Vec::new();
        for (name, config_changed) in &changed_sites {
            let site = dir.join(SITES).join(name);
            if !site.exists() {
                // Removed whole: on main (wgd, the team page), never main itself.
                if !on_main || name == MAIN {
                    errors.push(format!("the site `{name}` cannot be removed here{}", if name == MAIN { "" } else { ": an admin removes it on the team page" }));
                }
                continue;
            }
            match fs::read_to_string(site.join("hugo.toml")) {
                Err(_) => errors.push(format!("{SITES}/{name}/hugo.toml cannot be deleted")),
                Ok(t) if *config_changed => {
                    if let Err(e) = check_config(&t) {
                        errors.push(format!("{SITES}/{name}/{e:#}"));
                    }
                }
                Ok(_) => {}
            }
            build.push((name.clone(), site));
        }
        if !errors.is_empty() {
            bail!("refused ({} problem(s)):\n{}", errors.len(), errors.join("\n"));
        }
        for (name, site) in build {
            let what = if changed_sites.len() > 1 || name != MAIN { format!("the site `{name}`") } else { "the site".into() };
            hugo(cfg, &site, &dir.join("public-check"), &cfg.preview_url, "hugo-cache-check").map_err(|e| anyhow!("with this change {what} does not build:\n{e:#}"))?;
        }
        Ok(())
    })();
    let _ = fs::remove_dir_all(&dir);
    match &r {
        Ok(()) => tracing::info!(branch = meta.branch, login = meta.login, files = meta.changed.len(), "check: accepted"),
        Err(e) => tracing::info!(branch = meta.branch, login = meta.login, "check: refused: {e:#}"),
    }
    r
}

/// A media file of a site (photos, for image_read): `/images/x.jpg` (as
/// in the pages), `static/images/x.jpg` or `assets/…`, from main or a proposal.
pub fn media(cfg: &Cfg, site: Option<&str>, proposal: Option<&str>, path: &str) -> Result<(String, Vec<u8>)> {
    let (name, at) = target(cfg, site, proposal)?;
    let site = site_at(cfg, &at, &name)?;
    let r = path.trim().trim_start_matches('/').trim_start_matches(&site_prefix(&name)).replace('\\', "/");
    if r.is_empty() || Path::new(&r).components().any(|c| !matches!(c, Component::Normal(_))) {
        bail!("invalid path `{path}`");
    }
    for cand in [r.clone(), format!("static/{r}")] {
        let p = site.join(&cand);
        if p.is_file() {
            return Ok((cand, fs::read(p)?));
        }
    }
    bail!(
        "no file `{r}` in the site (images are under static/, e.g. /images/photo.jpg). image_read also reads a chat attachment by its path \
         /workspace/attachments/… and a public photo on the web by its full address (https://…)"
    )
}

/// A photo added to a proposal (photo_upload, GitHub issue #29): the bytes
/// of an image (photos::sniff gave its extension) as
/// static/images/<name>.<ext> of the proposal's site, a free name (`-2`…
/// when taken); one commit, checked like any. The path for the pages back.
pub fn add_image(cfg: &Cfg, who: &Who, id: &str, name: &str, ext: &str, bytes: &[u8]) -> Result<String> {
    if bytes.len() as u64 > MAX_MEDIA {
        bail!(
            "image too large ({:.1} MB, the site takes {} MB at most): ask for a smaller version of the photo",
            bytes.len() as f64 / (1 << 20) as f64,
            MAX_MEDIA >> 20
        );
    }
    let p = get(cfg, id)?;
    let at = head(cfg, Some(&p.id))?;
    let site = site_at(cfg, &at, &p.site)?;
    let base = match slugify(name) {
        s if s.is_empty() => "photo".to_string(),
        s => s,
    };
    let rel = (1..100)
        .map(|n| if n == 1 { format!("static/images/{base}.{ext}") } else { format!("static/images/{base}-{n}.{ext}") })
        .find(|r| !site.join(r).exists())
        .ok_or_else(|| anyhow!("too many images named `{base}`: choose another name"))?;
    cfg.git
        .commit_bytes(&branch(&p.id), &at, &who.author(), &format!("Add {rel}"), &format!("{}{rel}", site_prefix(&p.site)), bytes)
        .map_err(|e| anyhow!("nothing was saved: {e:#}"))?;
    let url = rel.trim_start_matches("static");
    Ok(format!(
        "added `{rel}` ({} KB) to proposal `{}`; the site still builds. In the pages, use the path {url} (e.g. piece_upsert set image: \"{url}\", \
         or in a text: ![description]({url})). Not visible yet: proposal_preview shows it.",
        bytes.len().div_ceil(1024),
        p.id
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn front_end_sources_in_src_only() {
        for ok in ["src/App.svelte", "src/components/Card.vue", "src/main.ts", "src/x.tsx", "src/styles/site.scss", "src/package.json", "src/README.md", "assets/js/app.js", "static/js/app.min.js"] {
            assert!(site_path_ok(ok).is_ok(), "{ok}");
        }
        for bad in ["App.svelte", "assets/js/App.svelte", "static/app.ts", "layouts/x.vue", "content/page/x.jsx", "src/node_modules/x/index.js", "src/.env", "package.json", "public/x.js", "src/x.exe"] {
            assert!(site_path_ok(bad).is_err(), "{bad}");
        }
        assert!(is_text_path("src/App.svelte") && is_text_path("assets/main.css") && !is_text_path("static/a.png"));
    }
}
