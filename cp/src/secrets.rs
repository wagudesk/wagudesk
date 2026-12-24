//! Where wgd keeps its secrets: gopass on the operator's machine, or the
//! server's vault (docs/CONTROL-PLANE.md §4) when wagudesk.toml has
//! `[server] vault = "<dir>"`.
//!
//! The vault: one file per secret, `<dir>/<gopass path>.age`, encrypted with
//! age for every recipient of `<dir>/.recipients` (the server's key and the
//! operator's own), 0600. The server's private key: the file named by
//! WGD_VAULT_IDENTITY, else `[server] identity` (0400, the service's user
//! only: `wgd serve` and the commands over SSH read it alike), else a systemd
//! credential (`$CREDENTIALS_DIRECTORY/wgd-vault-key`). The paths are
//! gopass's, so migrating is a copy
//! (`wgd secrets migrate`, `wgd secrets export`).

use anyhow::{anyhow, bail, Context, Result};
use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::OnceLock;

use crate::util::{run, run_out, Cmd};

pub enum Backend {
    Gopass,
    Vault(Vault),
}

static BACKEND: OnceLock<Backend> = OnceLock::new();
/// `[server] identity`: the server's key, when no env says otherwise.
static IDENTITY: OnceLock<PathBuf> = OnceLock::new();

/// Once, from wagudesk.toml (main).
pub fn init(vault: Option<&str>, identity: Option<&str>) {
    let b = match vault {
        Some(d) if !d.is_empty() => Backend::Vault(Vault { dir: PathBuf::from(d) }),
        _ => Backend::Gopass,
    };
    let _ = BACKEND.set(b);
    if let Some(i) = identity.filter(|i| !i.is_empty()) {
        let _ = IDENTITY.set(PathBuf::from(i));
    }
}

/// `[server] identity`, if set.
pub fn configured_identity() -> Option<&'static Path> {
    IDENTITY.get().map(PathBuf::as_path)
}

fn backend() -> &'static Backend {
    BACKEND.get_or_init(|| Backend::Gopass)
}

pub fn vault() -> Option<&'static Vault> {
    match backend() {
        Backend::Vault(v) => Some(v),
        Backend::Gopass => None,
    }
}

/// The whole secret (every line).
pub fn get_full(path: &str) -> Result<String> {
    match backend() {
        Backend::Gopass => run_out(Cmd::new("gopass").args(["cat", path]).null_stdin().quiet_stderr())
            .with_context(|| format!("gopass cat {path}")),
        Backend::Vault(v) => v.get(path),
    }
}

/// The first line of a secret: single-line values only.
pub fn get(path: &str) -> Result<String> {
    let s = match backend() {
        Backend::Gopass => run_out(Cmd::new("gopass").args(["show", "-o", path]).null_stdin().quiet_stderr())
            .with_context(|| format!("gopass show {path}"))?,
        Backend::Vault(v) => v.get(path)?.lines().next().unwrap_or_default().to_string(),
    };
    Ok(s.trim_end_matches('\n').to_string())
}

/// Whether a secret is there, without reading it (the vault: its file;
/// gopass: a read).
pub fn exists(path: &str) -> bool {
    match backend() {
        Backend::Gopass => get_full(path).is_ok(),
        Backend::Vault(v) => v.file(path).is_ok_and(|f| f.is_file()),
    }
}

/// Store a secret (stdin, not argv). Overwrites.
pub fn put(path: &str, value: &str) -> Result<()> {
    match backend() {
        Backend::Gopass => run(Cmd::new("gopass").args(["insert", "-f", path]).stdin(value).quiet_stderr())
            .with_context(|| format!("gopass insert {path}")),
        Backend::Vault(v) => v.put(path, value),
    }
}

/// Remove a secret; nothing if there is none.
pub fn remove(path: &str) -> Result<()> {
    match backend() {
        Backend::Gopass => {
            if get_full(path).is_err() {
                return Ok(());
            }
            run(Cmd::new("gopass").args(["rm", "-f", path]).null_stdin().quiet_stderr()).with_context(|| format!("gopass rm {path}"))
        }
        Backend::Vault(v) => v.remove(path),
    }
}

/// Every secret under `prefix` (its paths).
pub fn list(prefix: &str) -> Result<Vec<String>> {
    match backend() {
        Backend::Gopass => {
            let out = run_out(Cmd::new("gopass").args(["ls", "--flat", prefix]).null_stdin().quiet_stderr())
                .with_context(|| format!("gopass ls {prefix}"))?;
            Ok(out.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string).collect())
        }
        Backend::Vault(v) => v.list(prefix),
    }
}

/// A gopass path as a relative file path: [A-Za-z0-9._@+-] parts, no
/// `.` or `..`, nothing empty.
fn check_path(path: &str) -> Result<()> {
    let ok = !path.is_empty()
        && path.split('/').all(|p| {
            !p.is_empty() && p != "." && p != ".." && !p.starts_with('.') && p.chars().all(|c| c.is_ascii_alphanumeric() || "._@+-".contains(c))
        });
    if !ok {
        bail!("invalid secret path {path:?}");
    }
    Ok(())
}

pub struct Vault {
    pub dir: PathBuf,
}

/// The server's identity: WGD_VAULT_IDENTITY, else `[server] identity`,
/// else the systemd credential.
fn identity_file() -> Result<PathBuf> {
    if let Ok(f) = std::env::var("WGD_VAULT_IDENTITY") {
        if !f.is_empty() {
            return Ok(PathBuf::from(f));
        }
    }
    if let Some(f) = configured_identity() {
        return Ok(f.to_path_buf());
    }
    if let Ok(d) = std::env::var("CREDENTIALS_DIRECTORY") {
        return Ok(Path::new(&d).join("wgd-vault-key"));
    }
    bail!("vault: no identity ([server] identity, WGD_VAULT_IDENTITY, or the systemd credential wgd-vault-key)")
}

/// The AGE-SECRET-KEY lines of an identity file (age-keygen's format).
pub fn parse_identities(text: &str) -> Result<Vec<age::x25519::Identity>> {
    let ids: Vec<_> = text
        .lines()
        .map(str::trim)
        .filter(|l| l.starts_with("AGE-SECRET-KEY-"))
        .map(|l| age::x25519::Identity::from_str(l).map_err(|e| anyhow!("age identity: {e}")))
        .collect::<Result<_>>()?;
    if ids.is_empty() {
        bail!("no AGE-SECRET-KEY in the identity");
    }
    Ok(ids)
}

pub fn parse_recipients(text: &str) -> Result<Vec<age::x25519::Recipient>> {
    text.lines()
        .map(|l| l.split('#').next().unwrap_or("").trim())
        .filter(|l| !l.is_empty())
        .map(|l| age::x25519::Recipient::from_str(l).map_err(|e| anyhow!("age recipient {l:?}: {e}")))
        .collect()
}

pub fn encrypt(recipients: &[age::x25519::Recipient], plain: &[u8]) -> Result<Vec<u8>> {
    let enc = age::Encryptor::with_recipients(recipients.iter().map(|r| r as &dyn age::Recipient))
        .map_err(|e| anyhow!("age: {e}"))?;
    let mut out = Vec::new();
    let mut w = enc.wrap_output(&mut out)?;
    w.write_all(plain)?;
    w.finish()?;
    Ok(out)
}

pub fn decrypt(identities: &[age::x25519::Identity], data: &[u8]) -> Result<Vec<u8>> {
    let d = age::Decryptor::new(data).map_err(|e| anyhow!("age: {e}"))?;
    let mut r = d.decrypt(identities.iter().map(|i| i as &dyn age::Identity)).map_err(|e| anyhow!("age: {e}"))?;
    let mut out = Vec::new();
    r.read_to_end(&mut out)?;
    Ok(out)
}

/// A new key pair, age-keygen's format (`# public key: age1…` then the key).
pub fn keygen() -> (String, String) {
    use age::secrecy::ExposeSecret;
    let k = age::x25519::Identity::generate();
    let public = k.to_public().to_string();
    let text = format!("# public key: {public}\n{}\n", k.to_string().expose_secret());
    (text, public)
}

impl Vault {
    fn file(&self, path: &str) -> Result<PathBuf> {
        check_path(path)?;
        Ok(self.dir.join(format!("{path}.age")))
    }
    pub fn recipients(&self) -> Result<Vec<age::x25519::Recipient>> {
        let f = self.dir.join(".recipients");
        let r = parse_recipients(&fs::read_to_string(&f).with_context(|| format!("vault: read {}", f.display()))?)?;
        if r.is_empty() {
            bail!("vault: no recipient in {}", f.display());
        }
        Ok(r)
    }
    fn identities(&self) -> Result<Vec<age::x25519::Identity>> {
        let f = identity_file()?;
        parse_identities(&fs::read_to_string(&f).with_context(|| format!("vault: read the identity {}", f.display()))?)
    }
    pub fn get(&self, path: &str) -> Result<String> {
        let f = self.file(path)?;
        let data = fs::read(&f).with_context(|| format!("no secret {path} in the vault"))?;
        let plain = decrypt(&self.identities()?, &data).with_context(|| format!("vault: decrypt {path}"))?;
        String::from_utf8(plain).with_context(|| format!("vault: {path} is not text"))
    }
    pub fn put(&self, path: &str, value: &str) -> Result<()> {
        let f = self.file(path)?;
        let recipients = self.recipients()?;
        // The server must read back what it writes.
        let own: Vec<String> = self.identities()?.iter().map(|i| i.to_public().to_string()).collect();
        if !recipients.iter().any(|r| own.contains(&r.to_string())) {
            bail!("vault: the server's key is not among the recipients ({})", self.dir.join(".recipients").display());
        }
        let data = encrypt(&recipients, value.as_bytes())?;
        let parent = f.parent().context("vault path")?;
        fs::create_dir_all(parent)?;
        let tmp = parent.join(format!(".{}.tmp", f.file_name().unwrap().to_string_lossy()));
        let _ = fs::remove_file(&tmp);
        let mut w = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp)?;
        w.write_all(&data)?;
        w.sync_all()?;
        fs::rename(&tmp, &f)?;
        Ok(())
    }
    pub fn remove(&self, path: &str) -> Result<()> {
        match fs::remove_file(self.file(path)?) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        }
    }
    pub fn list(&self, prefix: &str) -> Result<Vec<String>> {
        let mut out = Vec::new();
        let start = if prefix.is_empty() { self.dir.clone() } else { self.dir.join(prefix) };
        fn walk(dir: &Path, base: &Path, out: &mut Vec<String>) -> Result<()> {
            let Ok(rd) = fs::read_dir(dir) else { return Ok(()) };
            for e in rd.filter_map(|e| e.ok()) {
                let p = e.path();
                let name = e.file_name().to_string_lossy().into_owned();
                if name.starts_with('.') {
                    continue;
                }
                if p.is_dir() {
                    walk(&p, base, out)?;
                } else if let Some(stem) = name.strip_suffix(".age") {
                    let rel = p.parent().unwrap().strip_prefix(base).unwrap_or(Path::new(""));
                    let rel = rel.to_string_lossy();
                    out.push(if rel.is_empty() { stem.to_string() } else { format!("{rel}/{stem}") });
                }
            }
            Ok(())
        }
        walk(&start, &self.dir, &mut out)?;
        out.sort();
        Ok(out)
    }
    /// Every secret encrypted again for the current recipients (one changed).
    pub fn rekey(&self) -> Result<usize> {
        let all = self.list("")?;
        for p in &all {
            let v = self.get(p)?;
            self.put(p, &v)?;
        }
        Ok(all.len())
    }
}

/// `wgd secrets init`: the vault's directory and recipients (the server's
/// key, made if needed into `identity`, and the operator's public key).
pub fn init_vault(v: &Vault, identity: &Path, operator: &str) -> Result<()> {
    if parse_recipients(operator).map(|r| r.len()).unwrap_or(0) != 1 {
        bail!("the operator's public key: one age1… recipient");
    }
    fs::create_dir_all(&v.dir)?;
    fs::set_permissions(&v.dir, fs::Permissions::from_mode(0o700))?;
    let server = if identity.exists() {
        parse_identities(&fs::read_to_string(identity)?)?[0].to_public().to_string()
    } else {
        let (text, public) = keygen();
        let mut f = fs::OpenOptions::new().write(true).create_new(true).mode(0o400).open(identity)
            .with_context(|| format!("create {}", identity.display()))?;
        f.write_all(text.as_bytes())?;
        println!("server key: {} (0400, [server] identity)", identity.display());
        public
    };
    let body = format!("# the server ([server] identity)\n{server}\n# the operator\n{}\n", operator.trim());
    let f = v.dir.join(".recipients");
    let changed = fs::read_to_string(&f).map(|s| s != body).unwrap_or(true);
    fs::write(&f, &body)?;
    println!("vault {}: recipients {server} (server), {} (operator)", v.dir.display(), operator.trim());
    if changed && !v.list("")?.is_empty() {
        println!("recipients changed: {} secret(s) encrypted again", v.rekey()?);
    }
    Ok(())
}

/// What travels between the laptop and the server (over ssh stdin): every
/// secret under a prefix, as JSON {path: value}.
pub type Bundle = BTreeMap<String, String>;

pub fn dump(prefix: &str) -> Result<Bundle> {
    let mut b = Bundle::new();
    for p in list(prefix)? {
        b.insert(p.clone(), get_full(&p)?);
    }
    Ok(b)
}

/// Store a bundle; with `only_changed`, leave equal secrets untouched (no
/// gopass commit for nothing). Returns (written, unchanged).
pub fn load(b: &Bundle, only_changed: bool) -> Result<(usize, usize)> {
    let (mut w, mut same) = (0, 0);
    for (p, v) in b {
        check_path(p)?;
        if only_changed && get_full(p).ok().as_deref().map(|s| s.trim_end_matches('\n')) == Some(v.trim_end_matches('\n')) {
            same += 1;
            continue;
        }
        put(p, v)?;
        w += 1;
    }
    Ok((w, same))
}

/// Two secret values alike (gopass may add or drop the trailing newline).
fn same_secret(a: &str, b: &str) -> bool {
    a == b || a.trim_end_matches('\n') == b.trim_end_matches('\n')
}

/// `wgd secrets migrate-paths [--dry-run]`: each of wgd's own secrets
/// (config::SECRET_DEFAULTS) whose configured path is outside
/// `<prefix>/` is copied to its default path, read back and compared; then
/// its key is dropped from the deployment's wagudesk.toml (comments kept),
/// the default now applying. Old entries are never removed: the `gopass rm`
/// commands are printed.
pub fn migrate_paths(ctx: &crate::Ctx, dry_run: bool) -> Result<()> {
    use toml_edit::DocumentMut;
    if vault().is_some() {
        bail!("run it on the operator's machine (gopass), not on the server");
    }
    let dep = ctx.deployment.as_deref().context("no deployment (its wagudesk.toml is rewritten): --deployment <dir> or WGD_DEPLOYMENT=<dir>")?;
    let file = dep.join("wagudesk.toml");
    let mut doc: DocumentMut = fs::read_to_string(&file)?.parse().with_context(|| format!("parse {}", file.display()))?;
    let merged: toml::Table = toml::from_str(&ctx.toml)?;
    let prefix = ctx.cfg.gopass.prefix.trim_end_matches('/');
    let under = format!("{prefix}/");
    let (mut dropped, mut old_paths, mut skipped) = (0, Vec::new(), 0);
    println!("secret paths under {under}{}", if dry_run { " (dry run: nothing changes)" } else { "" });
    for (tables, key, rest) in crate::config::SECRET_DEFAULTS {
        let name = format!("[{}] {key}", tables.join("."));
        let mut t = Some(&merged);
        for n in *tables {
            t = t.and_then(|t| t.get(*n)).and_then(toml::Value::as_table);
        }
        // Not set: its default applies already.
        let Some(old) = t.and_then(|t| t.get(*key)).and_then(toml::Value::as_str).filter(|s| !s.is_empty()) else { continue };
        let new = crate::config::default_secret(prefix, rest);
        let mut tl = Some(doc.as_table_mut() as &mut dyn toml_edit::TableLike);
        for n in *tables {
            tl = tl.and_then(|t| t.get_mut(n)).and_then(toml_edit::Item::as_table_like_mut);
        }
        let in_dep = tl.as_ref().is_some_and(|t| t.contains_key(key));
        if old == new {
            if in_dep {
                println!("  {name}: {old} is the default: {}", if dry_run { "the key would be dropped" } else { "key dropped" });
                if !dry_run {
                    tl.expect("table").remove(key);
                    dropped += 1;
                }
            }
            continue;
        }
        if old.starts_with(&under) {
            println!("  {name}: {old} (under the prefix, not the default: kept)");
            continue;
        }
        if !in_dep {
            println!("  {name}: {old} is set by the product's wagudesk.toml, not the deployment's: skipped");
            skipped += 1;
            continue;
        }
        let Ok(value) = get_full(old) else {
            println!("  {name}: {old} is not in gopass: skipped");
            skipped += 1;
            continue;
        };
        let there = get_full(&new).ok();
        if there.as_deref().is_some_and(|t| !same_secret(t, &value)) {
            println!("  {name}: {new} already holds another value: skipped (compare them by hand)");
            skipped += 1;
            continue;
        }
        if dry_run {
            println!("  {name}: {old} would be copied to {new}, the key dropped from {}", file.display());
            continue;
        }
        if there.is_none() {
            put(&new, &value)?;
        }
        let back = get_full(&new).with_context(|| format!("read back {new}"))?;
        if !same_secret(&back, &value) {
            bail!("{new}: what was written differs from {old} (nothing rewritten for {name}; check gopass)");
        }
        tl.expect("table").remove(key);
        dropped += 1;
        old_paths.push(old.to_string());
        println!("  {name}: {old} -> {new} (copied, read back: the same); key dropped");
    }
    if dropped > 0 {
        let tmp = file.with_extension("toml.tmp");
        fs::write(&tmp, doc.to_string())?;
        fs::rename(&tmp, &file)?;
        println!("{} rewritten ({dropped} key(s) dropped)", file.display());
    } else if !dry_run {
        println!("nothing to rewrite in {}", file.display());
    }
    if !old_paths.is_empty() {
        println!("the old entries are kept; once everything works (wgd secrets migrate, a deploy), remove them:");
        for p in &old_paths {
            println!("  gopass rm {p}");
        }
    }
    if skipped > 0 {
        println!("{skipped} skipped (see above)");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vault_roundtrip_two_recipients() {
        let dir = std::env::temp_dir().join(format!("wgd-vault-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let v = Vault { dir: dir.join("secrets") };
        let id_file = dir.join("server.key");
        fs::create_dir_all(&dir).unwrap();
        let (op_text, op_public) = keygen();
        init_vault(&v, &id_file, &op_public).unwrap();
        std::env::set_var("WGD_VAULT_IDENTITY", &id_file);
        v.put("wagudesk/acme/openrouter/key", "sk-or-123\nsecond line\n").unwrap();
        assert_eq!(v.get("wagudesk/acme/openrouter/key").unwrap(), "sk-or-123\nsecond line\n");
        // 0600, and the operator reads it without the server's key.
        let f = dir.join("secrets/wagudesk/acme/openrouter/key.age");
        assert_eq!(fs::metadata(&f).unwrap().permissions().mode() & 0o777, 0o600);
        let plain = decrypt(&parse_identities(&op_text).unwrap(), &fs::read(&f).unwrap()).unwrap();
        assert_eq!(plain, b"sk-or-123\nsecond line\n");
        assert_eq!(v.list("wagudesk").unwrap(), vec!["wagudesk/acme/openrouter/key"]);
        assert_eq!(v.list("").unwrap(), vec!["wagudesk/acme/openrouter/key"]);
        assert!(v.put("wagudesk/../x", "no").is_err());
        assert!(v.put("wagudesk/.hidden", "no").is_err());
        v.remove("wagudesk/acme/openrouter/key").unwrap();
        v.remove("wagudesk/acme/openrouter/key").unwrap();
        assert!(v.get("wagudesk/acme/openrouter/key").is_err());
        let _ = fs::remove_dir_all(&dir);
    }
}
