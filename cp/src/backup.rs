//! Backups: every team's data, encrypted for the team's own age key (the
//! workspace key of `new-customer`: private part in gopass <id>/age, so
//! the server only ever has public keys), one archive per team per day on
//! S3 (Infomaniak Object Storage, wagudesk.toml [backup]).
//!
//! - Server: `wgd backup install` puts stack/backup/backup.sh and the
//!   systemd timer wagudesk-backup.timer (daily), /etc/wagudesk-backup
//!   (root, 0700: backup.conf, s3.env with the S3 keys, keys/<id> with the
//!   team's recipients) and ships the tools image (built locally,
//!   cp/src/images.rs; named wagudesk-backup there: age,
//!   zstd, rclone). Deploy runs it again when [backup] enabled.
//! - Archive: MANIFEST, postgres.dump (pg_dump -Fc), home.tar (the `attach`
//!   volume: the chat's images and files; the name is the archive format's), files.tar (customers/<id>/ but the pki volume), tar ->
//!   zstd -> age -> <bucket>/<prefix>/<id>/<UTC time>.tar.zst.age.
//!   Retention: the newest of each of the last keep_daily days,
//!   keep_weekly ISO weeks and keep_monthly months.
//! - Restore (`wgd backup restore`): downloaded and decrypted on the
//!   operator's machine (the key from gopass in a 0700 temp dir, removed
//!   after), then extracted to a directory (--to) and/or streamed to
//!   stack/backup/restore.sh, which puts it in place (--apply, locally or
//!   on the server with --remote).
//!
//! S3 keys: gopass <prefix>/<[backup] gopass> (fields access_key,
//! secret_key), or AWS_ACCESS_KEY_ID / AWS_SECRET_ACCESS_KEY in the
//! environment. They reach containers through the environment or a 0600
//! file, never argv.

use crate::remote;
use crate::util::{secret_get_full, run, run_out, Cmd};
use crate::{valid_id, Ctx};
use anyhow::{bail, Context, Result};
use serde::Deserialize;
use std::fs;
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

const IMAGE: &str = "wagudesk-backup";
/// On the server, root 0700.
const CONF: &str = "/etc/wagudesk-backup";
/// On the server: backup.sh and restore.sh (root's copies, run as root).
const LIB: &str = "/usr/local/lib/wagudesk-backup";

/// wagudesk.toml [backup].
#[derive(Deserialize)]
pub struct BackupCfg {
    #[serde(default)]
    pub enabled: bool,
    /// S3 endpoint (Infomaniak Object Storage: s3.gva1 or s3.gva2).
    #[serde(default = "default_endpoint")]
    pub endpoint: String,
    /// The signature's region (Ceph accepts us-east-1).
    #[serde(default = "default_region")]
    pub region: String,
    #[serde(default)]
    pub bucket: String,
    /// Objects under <prefix>/<id>/ ("" for none).
    #[serde(default = "default_prefix")]
    pub prefix: String,
    /// gopass entry (under [gopass] prefix): fields access_key, secret_key.
    #[serde(default = "default_gopass")]
    pub gopass: String,
    #[serde(default = "default_daily")]
    pub keep_daily: u32,
    #[serde(default = "default_weekly")]
    pub keep_weekly: u32,
    #[serde(default = "default_monthly")]
    pub keep_monthly: u32,
    /// Daily run (server time, HH:MM; up to 20 min later at random).
    #[serde(default = "default_time")]
    pub time: String,
    /// More age recipients for every archive (e.g. the operator's recovery
    /// key, kept offline): any of them decrypts.
    #[serde(default)]
    pub recipients: Vec<String>,
}
impl Default for BackupCfg {
    fn default() -> Self {
        toml::from_str("").expect("defaults")
    }
}
fn default_endpoint() -> String {
    "https://s3.gva1.infomaniak.cloud".into()
}
fn default_region() -> String {
    "us-east-1".into()
}
fn default_prefix() -> String {
    "wagudesk".into()
}
fn default_gopass() -> String {
    "backup/s3".into()
}
fn default_daily() -> u32 {
    14
}
fn default_weekly() -> u32 {
    8
}
fn default_monthly() -> u32 {
    12
}
fn default_time() -> String {
    "03:30".into()
}

fn check_cfg(c: &BackupCfg) -> Result<()> {
    let safe = |s: &str| s.chars().all(|c| c.is_ascii_alphanumeric() || "-_./".contains(c));
    if !(3..=63).contains(&c.bucket.len()) || !safe(&c.bucket) || c.bucket.contains('/') {
        bail!("wagudesk.toml [backup] bucket: {:?} (a bucket name)", c.bucket);
    }
    if !safe(&c.prefix) || c.prefix.starts_with('/') || c.prefix.ends_with('/') || c.prefix.contains("..") {
        bail!("wagudesk.toml [backup] prefix: {:?}", c.prefix);
    }
    if !(c.endpoint.starts_with("https://") || c.endpoint.starts_with("http://")) || c.endpoint.contains(char::is_whitespace) {
        bail!("wagudesk.toml [backup] endpoint: {:?}", c.endpoint);
    }
    let t: Vec<&str> = c.time.split(':').collect();
    let ok = t.len() == 2
        && t.iter().all(|p| p.len() == 2 && p.chars().all(|c| c.is_ascii_digit()))
        && t[0].parse::<u32>().unwrap_or(99) < 24
        && t[1].parse::<u32>().unwrap_or(99) < 60;
    if !ok {
        bail!("wagudesk.toml [backup] time: {:?} (HH:MM)", c.time);
    }
    if c.keep_daily + c.keep_weekly + c.keep_monthly == 0 {
        bail!("wagudesk.toml [backup]: keep_daily, keep_weekly and keep_monthly all 0");
    }
    for r in &c.recipients {
        if !r.starts_with("age1") || r.contains(char::is_whitespace) {
            bail!("wagudesk.toml [backup] recipients: {r:?} is not an age recipient");
        }
    }
    Ok(())
}

struct Creds {
    access_key: String,
    secret_key: String,
}

/// The S3 keys: the environment (AWS_*), else gopass.
fn creds(ctx: &Ctx) -> Result<Creds> {
    let env = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
    if let (Some(a), Some(s)) = (env("AWS_ACCESS_KEY_ID"), env("AWS_SECRET_ACCESS_KEY")) {
        return Ok(Creds { access_key: a, secret_key: s });
    }
    let path = format!("{}/{}", ctx.cfg.gopass.prefix, ctx.cfg.backup.gopass);
    let full = crate::secrets::get_full(&path)
        .with_context(|| format!("no S3 keys: gopass {path} (fields access_key, secret_key)"))?;
    let field = |k: &str| {
        full.lines()
            .find_map(|l| l.strip_prefix(k)?.strip_prefix(':').map(|v| v.trim().to_string()))
            .filter(|v| !v.is_empty())
    };
    match (field("access_key"), field("secret_key")) {
        (Some(access_key), Some(secret_key)) => Ok(Creds { access_key, secret_key }),
        _ => bail!("gopass {path}: fields access_key and secret_key expected"),
    }
}

/// rclone's remote "wgd", BUCKET and PREFIX (for the tools image).
fn s3_vars(ctx: &Ctx, c: &Creds) -> Result<Vec<(&'static str, String)>> {
    let b = &ctx.cfg.backup;
    check_cfg(b)?;
    let v = vec![
        ("RCLONE_CONFIG_WGD_TYPE", "s3".to_string()),
        ("RCLONE_CONFIG_WGD_PROVIDER", "Ceph".into()),
        ("RCLONE_CONFIG_WGD_ENDPOINT", b.endpoint.clone()),
        ("RCLONE_CONFIG_WGD_REGION", b.region.clone()),
        ("RCLONE_CONFIG_WGD_FORCE_PATH_STYLE", "true".into()),
        // The bucket exists (made by the operator): no CreateBucket right needed.
        ("RCLONE_CONFIG_WGD_NO_CHECK_BUCKET", "true".into()),
        ("RCLONE_CONFIG_WGD_ACCESS_KEY_ID", c.access_key.clone()),
        ("RCLONE_CONFIG_WGD_SECRET_ACCESS_KEY", c.secret_key.clone()),
        ("BUCKET", b.bucket.clone()),
        ("PREFIX", b.prefix.clone()),
    ];
    for (k, val) in &v {
        if val.contains(['\n', '\r']) {
            bail!("{k}: a newline in the value");
        }
    }
    Ok(v)
}

/// A docker --env-file.
fn env_file(vars: &[(&str, String)]) -> String {
    vars.iter().map(|(k, v)| format!("{k}={v}\n")).collect()
}

/// The team's age recipients: its own key's public part (from the private
/// key in gopass, through stdin), then [backup] recipients.
fn recipients(ctx: &Ctx, id: &str) -> Result<String> {
    let key = secret_get_full(&ctx.secret(id, "age")).with_context(|| format!("{id}: no age key in gopass"))?;
    let public = run_out(Cmd::new("age-keygen").arg("-y").stdin(&key).quiet_stderr()).context("age-keygen -y")?;
    let public = public.trim();
    if !public.starts_with("age1") {
        bail!("{id}: age-keygen -y gave no recipient");
    }
    let mut out = format!("# {id}: the team's key (gopass {})\n{public}\n", ctx.secret(id, "age"));
    for r in &ctx.cfg.backup.recipients {
        out.push_str(&format!("{r}\n"));
    }
    Ok(out)
}

/// The tools image on the server: built here, shipped when it lacks it
/// (cp/src/images.rs), named `wagudesk-backup` there too (backup.sh,
/// restore.sh; the name keeps it from the prune of old tags).
fn ship_image(ctx: &Ctx) -> Result<()> {
    let refs = crate::images::deliver(ctx, crate::images::BACKUP)?;
    run(remote::ssh(ctx, &format!("docker tag '{}' {IMAGE}", refs[0].reference))).context("tag the backup image on the server")
}

/// The tools image here (built from stack/backup, cached).
fn build_local(ctx: &Ctx) -> Result<()> {
    run_out(Cmd::new("docker").args(["build", "-q", "-t", IMAGE]).arg(ctx.root.join("stack/backup")))
        .map(|_| ())
        .context("build the wagudesk-backup image")
}

/// `docker run` of the tools image with the S3 settings in its environment
/// (names on the command line, values through the environment).
fn tools(vars: &[(&'static str, String)]) -> Cmd {
    let mut c = Cmd::new("docker").args(["run", "--rm", "-i", "--network", "host"]);
    for (k, v) in vars {
        c = c.args(["-e", k]).env(k, v);
    }
    c.arg(IMAGE)
}

/// Backups of a team: (name, bytes), oldest first.
fn list_objects(vars: &[(&'static str, String)], id: &str) -> Result<Vec<(String, u64)>> {
    let out = run_out(tools(vars).args(["list", id]).null_stdin())?;
    Ok(out
        .lines()
        .filter_map(|l| {
            let (n, s) = l.split_once(' ')?;
            Some((n.to_string(), s.trim().parse().ok()?))
        })
        .collect())
}

fn human(b: u64) -> String {
    let mut v = b as f64;
    for u in ["B", "KiB", "MiB", "GiB"] {
        if v < 1024.0 {
            return format!("{v:.1} {u}");
        }
        v /= 1024.0;
    }
    format!("{v:.1} TiB")
}

/// "20261210T033012Z.tar.zst.age" -> "2026-12-10 03:30:12 UTC".
fn when(name: &str) -> String {
    let n = name.as_bytes();
    if n.len() < 16 {
        return name.into();
    }
    let s = |a: usize, b: usize| &name[a..b];
    format!("{}-{}-{} {}:{}:{} UTC", s(0, 4), s(4, 6), s(6, 8), s(9, 11), s(11, 13), s(13, 15))
}

/// Customers marked deployed (.data/customers/<id>/deployed), or, for a
/// local run, every customer here.
fn customers(ctx: &Ctx, deployed: bool) -> Result<Vec<String>> {
    let mut ids: Vec<String> = fs::read_dir(ctx.customers())?
        .filter_map(|e| e.ok())
        .filter(|e| e.path().join(if deployed { "deployed" } else { "customer.env" }).exists())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    ids.sort();
    Ok(ids)
}

/// A 0700 directory removed when dropped.
struct TempDir(PathBuf);
impl TempDir {
    fn new() -> Result<Self> {
        let p = std::env::temp_dir().join(format!("wgd-backup-{}", crate::util::random_hex(8)));
        fs::DirBuilder::new().mode(0o700).create(&p).with_context(|| format!("create {}", p.display()))?;
        Ok(TempDir(p))
    }
    fn write(&self, name: &str, content: &str) -> Result<PathBuf> {
        let p = self.0.join(name);
        let mut f = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&p)?;
        f.write_all(content.as_bytes())?;
        Ok(p)
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn conf_file(ctx: &Ctx, wgd_dir: &str) -> String {
    let b = &ctx.cfg.backup;
    format!(
        "# Written by `wgd backup install` (cp/src/backup.rs).\nWGD_DIR={wgd_dir}\nIMAGE={IMAGE}\nKEEP_DAILY={}\nKEEP_WEEKLY={}\nKEEP_MONTHLY={}\n",
        b.keep_daily, b.keep_weekly, b.keep_monthly
    )
}

/// A root-owned 0600 file in CONF on the server, from stdin.
fn put_root(ctx: &Ctx, rel: &str, content: &str) -> Result<()> {
    let p = format!("{CONF}/{rel}");
    run(remote::ssh(
        ctx,
        &format!(
            "sudo -n install -d -m 700 -o root -g root {CONF} {CONF}/keys && \
             sudo -n sh -c 'umask 077; cat > \"{p}.tmp\" && mv \"{p}.tmp\" \"{p}\"'"
        ),
    )
    .stdin(content))
    .with_context(|| format!("write {p} on the server"))
}

/// `wgd backup install`: the server's timer, settings, keys and image.
pub fn install(ctx: &Ctx) -> Result<()> {
    let b = &ctx.cfg.backup;
    if !b.enabled {
        bail!("wagudesk.toml [backup] enabled is not true");
    }
    check_cfg(b)?;
    let c = creds(ctx)?;
    let vars = s3_vars(ctx, &c)?;
    let ids = customers(ctx, true)?;
    if ids.is_empty() {
        bail!("no deployed customer");
    }
    let d = &ctx.cfg.deploy.dir;
    remote::rsync_app(ctx, false)?;
    ship_image(ctx)?;
    put_root(ctx, "backup.conf", &conf_file(ctx, d))?;
    put_root(ctx, "s3.env", &env_file(&vars))?;
    for id in &ids {
        put_root(ctx, &format!("keys/{id}"), &recipients(ctx, id)?)?;
    }
    // Keys of teams no longer deployed: no more backups (theirs stay in the
    // bucket until removed by hand).
    let keep: String = ids.iter().map(|i| format!(" ! -name '{i}'")).collect();
    let app = format!("{d}/app/stack/backup");
    run(remote::ssh(
        ctx,
        &format!(
            "set -e; sudo -n find {CONF}/keys -type f{keep} -delete; \
             sudo -n install -d -m 755 -o root -g root {LIB}; \
             sudo -n install -m 755 -o root -g root '{app}/backup.sh' '{app}/restore.sh' {LIB}/; \
             sudo -n install -m 644 -o root -g root '{app}/wagudesk-backup.service' /etc/systemd/system/; \
             sed 's/@TIME@/{}/' '{app}/wagudesk-backup.timer' | sudo -n tee /etc/systemd/system/wagudesk-backup.timer >/dev/null; \
             sudo -n systemctl daemon-reload; sudo -n systemctl enable --now --quiet wagudesk-backup.timer",
            b.time
        ),
    ))
    .context("install the backup timer")?;
    // The bucket answers with these keys (a listing, from the server).
    run(remote::ssh(
        ctx,
        &format!("sudo -n docker run --rm --network host --env-file {CONF}/s3.env {IMAGE} list '{}' >/dev/null", ids[0]),
    ))
    .context("S3: the bucket does not answer with these keys (endpoint, bucket, keys?)")?;
    println!(
        "backups: {} team(s) ({}), daily at {} (+ up to 20 min) to {}/{}{}; run now: wgd backup run --remote",
        ids.len(),
        ids.join(", "),
        b.time,
        b.endpoint,
        b.bucket,
        if b.prefix.is_empty() { String::new() } else { format!("/{}", b.prefix) }
    );
    Ok(())
}

/// `wgd backup run [<id>] [--remote]`: back up now (on the server, as the
/// timer does; else the local stacks, to the same bucket).
pub fn run_now(ctx: &Ctx, id: Option<&str>, remote_stack: bool) -> Result<()> {
    if let Some(id) = id {
        valid_id(id)?;
    }
    if remote_stack {
        return run(remote::ssh(
            ctx,
            &format!("sudo -n env WGD_BACKUP_CONF={CONF} {LIB}/backup.sh {}", id.unwrap_or("")),
        ))
        .context("backup on the server (installed? wgd backup install)");
    }
    let c = creds(ctx)?;
    let vars = s3_vars(ctx, &c)?;
    build_local(ctx)?;
    let ids = match id {
        Some(i) => vec![i.to_string()],
        None => customers(ctx, false)?,
    };
    let tmp = TempDir::new()?;
    tmp.write("backup.conf", &conf_file(ctx, &ctx.root.join(".data").display().to_string()))?;
    tmp.write("s3.env", &env_file(&vars))?;
    fs::DirBuilder::new().mode(0o700).create(tmp.0.join("keys"))?;
    for i in &ids {
        tmp.write(&format!("keys/{i}"), &recipients(ctx, i)?)?;
    }
    run(Cmd::new("bash")
        .arg(ctx.root.join("stack/backup/backup.sh"))
        .args(&ids)
        .env("WGD_BACKUP_CONF", &tmp.0))
}

/// The tools image to list or decrypt with: built here, or, on the server
/// (wgd-cp, which never builds), the one `backup install` shipped there.
fn tools_image(ctx: &Ctx) -> Result<()> {
    if ctx.cfg.server.local {
        return Ok(());
    }
    build_local(ctx)
}

/// A team's backups for the page (wgd-cp): name, time, size; newest first.
pub fn entries(ctx: &Ctx, id: &str) -> Result<Vec<serde_json::Value>> {
    valid_id(id)?;
    let c = creds(ctx)?;
    let vars = s3_vars(ctx, &c)?;
    tools_image(ctx)?;
    let mut all = list_objects(&vars, id)?;
    all.reverse();
    Ok(all.into_iter().map(|(n, s)| serde_json::json!({ "name": n, "when": when(&n), "bytes": s, "size": human(s) })).collect())
}

/// `wgd backup list <id>`.
pub fn list(ctx: &Ctx, id: &str) -> Result<()> {
    valid_id(id)?;
    let c = creds(ctx)?;
    let vars = s3_vars(ctx, &c)?;
    tools_image(ctx)?;
    let all = list_objects(&vars, id)?;
    if all.is_empty() {
        println!("{id}: no backup");
    }
    for (n, s) in &all {
        println!("{n}  {}  {:>10}", when(n), human(*s));
    }
    Ok(())
}

/// `wgd backup status`: the server's timer and its last runs.
pub fn status(ctx: &Ctx) -> Result<()> {
    run(remote::ssh(
        ctx,
        "systemctl list-timers wagudesk-backup.timer --no-pager | head -2; \
         echo; sudo -n journalctl -u wagudesk-backup.service --no-pager -o short-iso -n 20 | grep -E 'backup |Finished|Failed' || echo 'no run yet'",
    ))
}

/// The backup <which> of <id>: "latest", a name, or the start of exactly one name.
fn pick(all: &[(String, u64)], which: &str) -> Result<String> {
    if which == "latest" {
        return all.last().map(|(n, _)| n.clone()).context("no backup");
    }
    let m: Vec<&String> = all.iter().map(|(n, _)| n).filter(|n| n.starts_with(which)).collect();
    match m.as_slice() {
        [one] => Ok((*one).clone()),
        [] => bail!("no backup {which:?} (wgd backup list)"),
        _ => bail!("{which:?}: {} backups match ({}…)", m.len(), m[0]),
    }
}

pub struct RestoreArgs<'a> {
    pub id: &'a str,
    pub which: &'a str,
    pub to: Option<&'a Path>,
    pub apply: bool,
    pub remote: bool,
    pub identity: Option<&'a Path>,
}

/// `wgd backup restore`: decrypted here; to a directory and/or put in place.
pub fn restore(ctx: &Ctx, a: RestoreArgs) -> Result<()> {
    let id = a.id;
    valid_id(id)?;
    if a.to.is_none() && !a.apply {
        bail!("restore: --to <dir> (extract here) and/or --apply (put it in place; --remote: on the server)");
    }
    if a.remote && !a.apply {
        bail!("--remote goes with --apply");
    }
    if let Some(to) = a.to {
        if to.exists() && fs::read_dir(to)?.next().is_some() {
            bail!("{} is not empty", to.display());
        }
    }
    let c = creds(ctx)?;
    let vars = s3_vars(ctx, &c)?;
    tools_image(ctx)?;
    let name = pick(&list_objects(&vars, id)?, a.which)?;
    println!("{id}: backup {name} ({})", when(&name));

    let tmp = TempDir::new()?;
    let key_dir = tmp.0.join("key");
    fs::DirBuilder::new().mode(0o700).create(&key_dir)?;
    match a.identity {
        Some(p) => {
            fs::copy(p, key_dir.join("key")).with_context(|| format!("read {}", p.display()))?;
            fs::set_permissions(key_dir.join("key"), std::os::unix::fs::PermissionsExt::from_mode(0o600))?;
        }
        None => {
            let key = secret_get_full(&ctx.secret(id, "age")).with_context(|| format!("{id}: no age key in gopass"))?;
            let mut f = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(key_dir.join("key"))?;
            f.write_all(key.as_bytes())?;
        }
    }
    let plain = tmp.0.join("plain");
    fs::DirBuilder::new().mode(0o700).create(&plain)?;
    // Download | decrypt (tools image, the key mounted read-only) | tar here.
    let mut env_args = String::new();
    for (k, _) in &vars {
        env_args.push_str(&format!(" -e {k}"));
    }
    let mut pipeline = Cmd::new("bash")
        .args([
            "-c",
            &format!(
                "set -o pipefail; docker run --rm -i --network host{env_args} {IMAGE} get \"$ID\" \"$NAME\" </dev/null \
                 | docker run --rm -i --network none -v \"$KEYDIR:/k:ro\" --entrypoint sh {IMAGE} -c 'age -d -i /k/key | zstd -dq' \
                 | tar -C \"$PLAIN\" -xf -"
            ),
        ])
        .env("ID", id)
        .env("NAME", &name)
        .env("KEYDIR", &key_dir)
        .env("PLAIN", &plain);
    for (k, v) in &vars {
        pipeline = pipeline.env(k, v);
    }
    run(pipeline).context("download and decrypt (the team's key?)")?;
    fs::remove_dir_all(&key_dir)?;
    let manifest = fs::read_to_string(plain.join("MANIFEST")).context("not a wagudesk backup (no MANIFEST)")?;
    if !manifest.lines().any(|l| l == format!("customer={id}")) {
        bail!("this backup is not {id}'s");
    }
    for f in ["postgres.dump", "home.tar", "files.tar"] {
        if !plain.join(f).is_file() {
            bail!("not a wagudesk backup (no {f})");
        }
    }

    if let Some(to) = a.to {
        fs::DirBuilder::new().recursive(true).mode(0o700).create(to.join("files"))?;
        for f in ["MANIFEST", "postgres.dump", "home.tar"] {
            fs::copy(plain.join(f), to.join(f))?;
        }
        run(Cmd::new("tar").arg("-C").arg(to.join("files")).arg("-xf").arg(plain.join("files.tar")))?;
        println!(
            "{id}: extracted to {} (MANIFEST, postgres.dump: pg_restore; home.tar: the attach volume; files/: customers/{id}/)",
            to.display()
        );
    }

    if a.apply {
        let target = if a.remote && ctx.cfg.server.local {
            // On the server (wgd-cp): the scripts and the image are there already.
            let d = &ctx.cfg.deploy.dir;
            format!("sudo -n env WGD_DIR='{d}' IMAGE={IMAGE} bash '{d}/app/stack/backup/restore.sh' '{id}'")
        } else if a.remote {
            let d = &ctx.cfg.deploy.dir;
            remote::rsync_app(ctx, false)?;
            ship_image(ctx)?;
            format!(
                "ssh -o BatchMode=yes '{}' \"sudo -n env WGD_DIR='{d}' IMAGE={IMAGE} bash '{d}/app/stack/backup/restore.sh' '{id}'\"",
                ctx.cfg.deploy.ssh
            )
        } else {
            format!(
                "env WGD_DIR='{}' IMAGE={IMAGE} bash '{}' '{id}'",
                ctx.root.join(".data").display(),
                ctx.root.join("stack/backup/restore.sh").display()
            )
        };
        run(Cmd::new("bash")
            .args(["-c", &format!("set -o pipefail; tar -C \"$PLAIN\" -cf - MANIFEST postgres.dump home.tar files.tar | {target}")])
            .env("PLAIN", &plain))
        .context("restore")?;
        println!(
            "{id}: restored from {name}{}",
            if a.remote { " on the server" } else { " (local stack)" }
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all() -> Vec<(String, u64)> {
        ["20261208T033000Z.tar.zst.age", "20261209T033000Z.tar.zst.age", "20261210T033000Z.tar.zst.age"]
            .iter()
            .map(|n| (n.to_string(), 1))
            .collect()
    }

    #[test]
    fn picks_a_backup() {
        assert_eq!(pick(&all(), "latest").unwrap(), "20261210T033000Z.tar.zst.age");
        assert_eq!(pick(&all(), "20261209").unwrap(), "20261209T033000Z.tar.zst.age");
        assert!(pick(&all(), "202612").is_err(), "ambiguous");
        assert!(pick(&all(), "2025").is_err(), "none");
        assert!(pick(&[], "latest").is_err());
    }

    #[test]
    fn names_and_sizes() {
        assert_eq!(when("20261210T033012Z.tar.zst.age"), "2026-12-10 03:30:12 UTC");
        assert_eq!(human(512), "512.0 B");
        assert_eq!(human(6 * 1024 * 1024), "6.0 MiB");
    }

    #[test]
    fn checks_the_settings() {
        let ok = |s: &str| check_cfg(&toml::from_str::<BackupCfg>(s).unwrap());
        assert!(ok("bucket = \"wagudesk-backups\"").is_ok());
        assert!(ok("").is_err(), "no bucket");
        assert!(ok("bucket = \"a/b\"").is_err());
        assert!(ok("bucket = \"bkt\"\nprefix = \"/x\"").is_err());
        assert!(ok("bucket = \"bkt\"\nprefix = \"a/../b\"").is_err());
        assert!(ok("bucket = \"bkt\"\ntime = \"3:30\"").is_err());
        assert!(ok("bucket = \"bkt\"\ntime = \"24:00\"").is_err());
        assert!(ok("bucket = \"bkt\"\nrecipients = [\"ssh-ed25519 AAA\"]").is_err());
        assert!(ok("bucket = \"bkt\"\nkeep_daily = 0\nkeep_weekly = 0\nkeep_monthly = 0").is_err());
        let d = BackupCfg::default();
        assert_eq!((d.keep_daily, d.keep_weekly, d.keep_monthly, d.time.as_str()), (14, 8, 12, "03:30"));
        assert_eq!(d.endpoint, "https://s3.gva1.infomaniak.cloud");
    }

    #[test]
    fn env_file_refuses_newlines() {
        let c = Creds { access_key: "a".into(), secret_key: "b\nINJECT=1".into() };
        let cfg: crate::Config = toml::from_str(
            "[github]\norg=\"x\"\ntemplate_repo=\"x\"\nrepo_prefix=\"x\"\ntoken_gopass=\"x\"\n[llm]\nmodel=\"x\"\n\
             [stack]\nbase_port=1\n[gopass]\nprefix=\"x\"\n[public]\ndomain=\"x\"\n[deploy]\nssh=\"x\"\ndir=\"/x\"\n\
             [backup]\nbucket=\"bkt\"\n",
        )
        .unwrap();
        let ctx = Ctx { root: PathBuf::from("/x"), cfg, toml: String::new(), deployment: None };
        assert!(s3_vars(&ctx, &c).is_err());
    }
}
