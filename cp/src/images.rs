//! wagudesk's own images (stack/images.yml, written from stack/shards.toml:
//! cp/src/shards.rs): built here, on the operator's machine, and shipped to
//! the server, which never builds.
//!
//! - Name: `wagudesk/<shard>:<tag>`, the tag a hash of what the image is built
//!   from (git trees of its sources and stack/images.yml, uncommitted changes
//!   and untracked files in them, the platform). An image whose sources did
//!   not change keeps its tag from one commit to the next: not rebuilt, not
//!   shipped again, shared by every customer of the server. `-dirty`: built
//!   from uncommitted changes.
//! - Platform: the server's ([deploy] platform, else what its Docker says),
//!   built with DOCKER_DEFAULT_PLATFORM (another architecture than this
//!   machine's needs QEMU binfmt, and is slow).
//! - Ship: the server is asked which tags it has; the others go in one
//!   stream (layers shared between them sent once):
//!   `docker save | zstd | ssh docker load` (gzip when either side has no
//!   zstd). No registry: nothing more to run or secure on the server, no
//!   second copy of every layer on its small disk.
//! - Prune: per image on the server, the tags in use by a container, the
//!   ones just deployed and the newest [deploy] keep_images others stay;
//!   images of the former on-server builds (`wagudesk-<project>-<service>`)
//!   and the former one-per-server MCP images (`wagudesk/mcp-<name>`) go
//!   once no container uses them.
//! - Server mode (the CI runner's release on the server itself,
//!   cp/src/release.rs): built in the server's own Docker, nothing shipped.

use anyhow::{bail, Context, Result};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::time::Instant;

use crate::remote;
use crate::util::{run, run_out, Cmd};
use crate::Ctx;

pub use crate::shards::Image;

/// The services of a customer's stack (stack/compose.yml) that run our
/// images; their images: the shards that hold them (stack/shards.toml).
pub const CUSTOMER: &[&str] = &["mcp-site", "mcp-git", "mcp-compta", "mcp-mail", "mcp-dns", "mcp-llm", "agent", "vm-runner"];
/// The server's sign-in and LLM keys (stack/auth/compose.yml).
pub const AUTH: &[&str] = &["auth"];
pub const LLM: &[&str] = &["llm"];
/// The page renderer (wgd-shot, cp/src/shot.rs), beside them.
pub const SHOT: &[&str] = &["shot"];
/// The backups' tools, known on the server as `wagudesk-backup` too
/// (backup.sh, restore.sh).
pub const BACKUP: &[&str] = &["backup"];

/// `--debug`: the Rust binaries built in the dev profile (minutes less on
/// each build; slower, bigger); their tags end in `-debug`.
static DEBUG: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn set_debug(on: bool) {
    DEBUG.store(on, std::sync::atomic::Ordering::Relaxed);
}

fn debug() -> bool {
    DEBUG.load(std::sync::atomic::Ordering::Relaxed)
}

/// An image with its tag for one platform.
pub struct Ref {
    pub image: Image,
    pub reference: String,
}

/// Where images go: the server's platform, its zstd.
pub struct Target {
    pub platform: String,
    pub zstd: bool,
    /// Not asked (dry run): nothing known about the server.
    pub offline: bool,
}

/// The images of these services.
fn images(ctx: &Ctx, services: &[&str]) -> Result<Vec<Image>> {
    crate::shards::load(&ctx.root)?.for_services(services)
}

fn all_images(ctx: &Ctx) -> Result<Vec<Image>> {
    Ok(crate::shards::load(&ctx.root)?.images)
}

/// os/arch of a Docker engine (`docker version`), e.g. linux/amd64.
const ENGINE_PLATFORM: &str = "docker version -f '{{.Server.Os}}/{{.Server.Arch}}'";

pub fn local_platform() -> Result<String> {
    let out = run_out(Cmd::new("sh").args(["-c", ENGINE_PLATFORM]))?;
    Ok(out.trim().to_string())
}

/// The server's platform and zstd, in one SSH call; checked against
/// [deploy] platform when set.
pub fn server_target(ctx: &Ctx) -> Result<Target> {
    let out = run_out(remote::ssh(ctx, &format!("{ENGINE_PLATFORM}; command -v zstd >/dev/null && echo zstd || echo nozstd")))
        .context("the server's Docker (docker version)")?;
    let mut lines = out.lines();
    let platform = lines.next().unwrap_or_default().trim().to_string();
    let zstd = lines.next().map(str::trim) == Some("zstd");
    let want = &ctx.cfg.deploy.platform;
    if !want.is_empty() && *want != platform {
        bail!("the server's Docker is {platform}, wagudesk.toml [deploy] platform says {want}");
    }
    if !platform.starts_with("linux/") {
        bail!("the server's Docker answered {platform:?}");
    }
    Ok(Target { platform, zstd, offline: false })
}

/// For a dry run: nothing asked to the server ([deploy] platform, else
/// this machine's).
pub fn offline_target(ctx: &Ctx) -> Result<Target> {
    let platform = if ctx.cfg.deploy.platform.is_empty() {
        let p = local_platform()?;
        println!("  [deploy] platform not set: assuming this machine's ({p}); a real deploy asks the server");
        p
    } else {
        ctx.cfg.deploy.platform.clone()
    };
    Ok(Target { platform, zstd: true, offline: true })
}

fn git(ctx: &Ctx, args: &[&str]) -> Cmd {
    Cmd::new("git").arg("-C").arg(&ctx.root).args(args.iter().copied())
}

/// The tag of an image: what it is built from, for this platform.
fn tag(ctx: &Ctx, img: &Image, platform: &str) -> Result<String> {
    let mut h = Sha256::new();
    h.update(platform.as_bytes());
    let mut paths: Vec<&str> = img.srcs.iter().map(String::as_str).collect();
    paths.push("stack/images.yml");
    let dirty = hash_paths(ctx, &mut h, &paths)?;
    if debug() {
        h.update(b"\0profile=dev");
    }
    let hex = hex::encode(h.finalize());
    Ok(format!("{}{}{}", &hex[..12], if dirty { "-dirty" } else { "" }, if debug() { "-debug" } else { "" }))
}

/// What these paths are (from the repo root), committed and not: a hash
/// (`wgd release`: what a step was deployed from).
pub fn sources_hash(ctx: &Ctx, paths: &[&str]) -> Result<String> {
    let mut h = Sha256::new();
    hash_paths(ctx, &mut h, paths)?;
    Ok(hex::encode(h.finalize()))
}

/// Into `h`: the paths' committed trees, and their uncommitted changes and
/// untracked files; true when there are such changes.
fn hash_paths(ctx: &Ctx, h: &mut Sha256, paths: &[&str]) -> Result<bool> {
    for p in paths {
        // The committed tree (or blob); none for a path not committed yet.
        let obj = run_out(git(ctx, &["rev-parse", &format!("HEAD:{p}")]).quiet_stderr()).unwrap_or_default();
        h.update(format!("\0{p}\0{}", obj.trim()).as_bytes());
    }
    let mut args = vec!["status", "--porcelain=v1", "-z", "--untracked-files=all", "--"];
    args.extend(paths.iter().copied());
    let status = run_out(git(ctx, &args))?;
    let dirty = !status.is_empty();
    if dirty {
        let mut args = vec!["diff", "HEAD", "--binary", "--"];
        args.extend(paths.iter().copied());
        h.update(run_out(git(ctx, &args))?.as_bytes());
        for e in status.split('\0').filter(|e| e.starts_with("?? ")) {
            let p = &e[3..];
            h.update(format!("\0?{p}\0").as_bytes());
            h.update(fs::read(ctx.root.join(p)).unwrap_or_default());
        }
    }
    Ok(dirty)
}

/// The images of `services`, with their tags for the platform.
pub fn refs(ctx: &Ctx, platform: &str, services: &[&str]) -> Result<Vec<Ref>> {
    refs_of(ctx, platform, images(ctx, services)?)
}

fn refs_of(ctx: &Ctx, platform: &str, imgs: Vec<Image>) -> Result<Vec<Ref>> {
    imgs.into_iter()
        .map(|image| {
            let reference = format!("wagudesk/{}:{}", image.name, tag(ctx, &image, platform)?);
            Ok(Ref { image, reference })
        })
        .collect()
}

/// `WGD_IMAGE_<SHARD>=<reference>` for compose.
pub fn env(refs: &[Ref]) -> Vec<(String, String)> {
    refs.iter().map(|r| (r.image.env.clone(), r.reference.clone())).collect()
}

/// The refs of `services` from `WGD_IMAGE_*=<reference>` (spaces or commas
/// between), as `env` gives them: every image must be there.
pub fn refs_from_env(ctx: &Ctx, list: &str, services: &[&str]) -> Result<Vec<Ref>> {
    let mut out = Vec::new();
    for image in images(ctx, services)? {
        let reference = list
            .split(|c: char| c == ',' || c.is_whitespace())
            .find_map(|kv| kv.strip_prefix(image.env.as_str())?.strip_prefix('='))
            .with_context(|| format!("no {} in the images given", image.env))?;
        if !reference.starts_with(&format!("wagudesk/{}:", image.name)) || reference.contains(|c: char| c == '\'' || c.is_whitespace()) {
            bail!("{}: not a wagudesk/{} image: {reference:?}", image.env, image.name);
        }
        out.push(Ref { image, reference: reference.to_string() });
    }
    Ok(out)
}

/// On the server (wgd-cp): every image is there (shipped beforehand).
pub fn check_present(ctx: &Ctx, refs: &[Ref]) -> Result<()> {
    let present = remote_present(ctx, refs)?;
    let missing: Vec<&str> = refs.iter().filter(|r| !present.contains(&r.reference)).map(|r| r.reference.as_str()).collect();
    if !missing.is_empty() {
        bail!("images not on the server: {} (ship them from the operator's machine: wgd images ship)", missing.join(" "));
    }
    println!("  {} image(s) present", refs.len());
    Ok(())
}

fn local_inspect(reference: &str, format: &str) -> Option<String> {
    run_out(Cmd::new("docker").args(["image", "inspect", "-f", format, reference]).quiet_stderr())
        .ok()
        .map(|s| s.trim().to_string())
}

/// Build here the images not built yet (a tag is its sources: an existing
/// one is up to date), for the platform.
pub fn build(ctx: &Ctx, platform: &str, refs: &[Ref]) -> Result<()> {
    let todo: Vec<&Ref> = refs.iter().filter(|r| local_inspect(&r.reference, "{{.Id}}").is_none()).collect();
    for r in refs.iter().filter(|r| !todo.iter().any(|t| t.reference == r.reference)) {
        println!("  {} (built)", r.reference);
    }
    if !todo.is_empty() {
        for r in &todo {
            println!("  {} (building for {platform})", r.reference);
        }
        let mut c = Cmd::new("docker")
            .args(["compose", "-f"])
            .arg(ctx.root.join("stack/images.yml"))
            .arg("build")
            .args(todo.iter().map(|r| r.image.name.as_str()))
            .env("DOCKER_DEFAULT_PLATFORM", platform)
            .env("WGD_PROFILE", if debug() { "dev" } else { "release" });
        for (k, v) in env(refs) {
            c = c.env(&k, v);
        }
        let local = local_platform().unwrap_or_default();
        run(c).with_context(|| {
            if local == platform {
                format!("build the images for {platform}")
            } else {
                format!(
                    "build the images for {platform} on {local}: another architecture needs QEMU \
                     (docker run --privileged --rm tonistiigi/binfmt --install all)"
                )
            }
        })?;
    }
    for r in refs {
        let p = local_inspect(&r.reference, "{{.Os}}/{{.Architecture}}")
            .with_context(|| format!("{}: not built", r.reference))?;
        // Variants (linux/arm64/v8) are not compared.
        if !platform.starts_with(&p) {
            bail!("{} is {p}, not {platform}: remove it (docker image rm {}) and deploy again", r.reference, r.reference);
        }
    }
    Ok(())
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

/// The references the server already has (one SSH call).
fn remote_present(ctx: &Ctx, refs: &[Ref]) -> Result<Vec<String>> {
    let list: Vec<String> = refs.iter().map(|r| format!("'{}'", r.reference)).collect();
    let out = run_out(remote::ssh(
        ctx,
        &format!("for r in {}; do docker image inspect \"$r\" >/dev/null 2>&1 && echo \"$r\"; done; true", list.join(" ")),
    ))?;
    Ok(out.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect())
}

fn has_local(program: &str) -> bool {
    Command::new("sh")
        .args(["-c", &format!("command -v {program}")])
        .stdout(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// Ship to the server the images it does not have. Dry run: nothing leaves
/// this machine; the stream is made and counted (what would be sent).
pub fn ship(ctx: &Ctx, target: &Target, refs: &[Ref], dry_run: bool) -> Result<()> {
    // This machine is the server (the CI runner's release, release.rs):
    // the images were built in its own Docker.
    if ctx.cfg.server.local {
        println!("  built in this server's Docker: nothing to ship");
        return Ok(());
    }
    let present = if target.offline { Vec::new() } else { remote_present(ctx, refs)? };
    let missing: Vec<&Ref> = refs.iter().filter(|r| !present.contains(&r.reference)).collect();
    for r in refs {
        let size = local_inspect(&r.reference, "{{.Size}}").and_then(|s| s.parse().ok()).unwrap_or(0);
        let state = if present.contains(&r.reference) {
            "on the server"
        } else if target.offline {
            "to send (server not asked)"
        } else {
            "to send"
        };
        println!("  {} {} ({})", r.reference, state, human(size));
    }
    if missing.is_empty() {
        println!("  nothing to send");
        return Ok(());
    }
    let zstd = target.zstd && has_local("zstd");
    let (pack, unpack): (&[&str], &str) =
        if zstd { (&["zstd", "-q", "-T0", "-3", "-c"], "zstd -dcq") } else { (&["gzip", "-1", "-c"], "gzip -dc") };
    let load = format!("{unpack} | docker load -q");
    let t0 = Instant::now();
    let mut save = Command::new("docker")
        .arg("save")
        .args(missing.iter().map(|r| r.reference.as_str()))
        .stdout(Stdio::piped())
        .spawn()
        .context("docker save")?;
    let mut packer = Command::new(pack[0])
        .args(&pack[1..])
        .stdin(save.stdout.take().unwrap())
        .stdout(Stdio::piped())
        .spawn()
        .with_context(|| format!("spawn {}", pack[0]))?;
    let mut sink = if dry_run {
        None
    } else {
        Some(
            Command::new("ssh")
                .args(["-o", "BatchMode=yes", &ctx.cfg.deploy.ssh, &load])
                .stdin(Stdio::piped())
                .spawn()
                .context("ssh docker load")?,
        )
    };
    let mut src = packer.stdout.take().unwrap();
    let mut buf = vec![0u8; 1 << 20];
    let mut sent: u64 = 0;
    {
        let mut dst = sink.as_mut().map(|c| c.stdin.take().unwrap());
        loop {
            let n = src.read(&mut buf)?;
            if n == 0 {
                break;
            }
            if let Some(d) = dst.as_mut() {
                d.write_all(&buf[..n]).context("ssh docker load: stream cut")?;
            }
            sent += n as u64;
        }
    } // stdin closed: docker load finishes.
    if !save.wait()?.success() {
        bail!("docker save failed");
    }
    if !packer.wait()?.success() {
        bail!("{} failed", pack[0]);
    }
    if let Some(mut c) = sink {
        if !c.wait()?.success() {
            bail!("docker load on the server failed");
        }
    }
    let secs = t0.elapsed().as_secs_f64();
    let names: Vec<&str> = missing.iter().map(|r| r.image.name.as_str()).collect();
    if dry_run {
        println!(
            "  dry run: would send {} ({}, {}) to {}: ssh {} '{load}'  [stream made in {secs:.1} s]",
            human(sent),
            names.join(" "),
            pack[0],
            ctx.cfg.deploy.ssh,
            ctx.cfg.deploy.ssh
        );
    } else {
        println!("  sent {} ({}, {}) in {secs:.1} s", human(sent), names.join(" "), pack[0]);
    }
    Ok(())
}

/// The images of `names` built here and on the server (target asked once).
pub fn deliver(ctx: &Ctx, names: &[&str]) -> Result<Vec<Ref>> {
    let target = server_target(ctx)?;
    let refs = refs(ctx, &target.platform, names)?;
    build(ctx, &target.platform, &refs)?;
    ship(ctx, &target, &refs, false)?;
    Ok(refs)
}

/// The server's cleanup script: per wagudesk/<name>, `keep` tags besides
/// the current ones and those a container uses (docker refuses to remove
/// them); the former on-server builds, once unused.
fn prune_script(keep: usize, current: &[Ref], known: &[String], dry_run: bool) -> String {
    let cur: Vec<&str> = current.iter().map(|r| r.reference.as_str()).collect();
    let cur = cur.join("\n");
    let known: Vec<String> = known.iter().map(|n| format!("wagudesk/{n}")).collect();
    let known = known.join(" ");
    let from = keep + 1;
    let rm =if dry_run { "echo \"  would remove $ref (unless in use)\"" } else { "docker image rm \"$ref\" >/dev/null 2>&1 && echo \"  removed $ref\"" };
    format!(
        "cur='{cur}'\n\
         docker image ls --filter 'reference=wagudesk/*' --format '{{{{.Repository}}}}' | sort -u | while read -r repo; do\n\
         \t# a former shard (stack/shards.toml changed): every tag, once unused\n\
         \tcase ' {known} ' in *\" $repo \"*) from={from};; *) from=1;; esac\n\
         \tdocker image ls --format '{{{{.Repository}}}}:{{{{.Tag}}}}' \"$repo\" | grep -v ':<none>$' | grep -vxF \"$cur\" | tail -n +$from | while read -r ref; do\n\
         \t\t{rm} || true\n\
         \tdone\n\
         done\n\
         docker image ls --format '{{{{.Repository}}}}:{{{{.Tag}}}}' | grep -E '^(wagudesk-[a-z0-9-]+-(agent|ironclaw|mcp-[a-z]+|auth|llm)|wagudesk/mcp-[a-z]+):' | while read -r ref; do\n\
         \t{rm} || true\n\
         done\n\
         true"
    )
}

/// Old wagudesk images off the server (`current`: just deployed, kept).
pub fn prune(ctx: &Ctx, current: &[Ref], dry_run: bool) -> Result<()> {
    let known: Vec<String> = all_images(ctx)?.into_iter().map(|i| i.name).collect();
    let script = prune_script(ctx.cfg.deploy.keep_images, current, &known, dry_run);
    if dry_run {
        println!("  dry run: on the server, keep {} older tag(s) per image:\n{}", ctx.cfg.deploy.keep_images, indent(&script));
        return Ok(());
    }
    run(remote::ssh(ctx, &script)).context("prune old images on the server")
}

fn indent(s: &str) -> String {
    s.lines().map(|l| format!("    | {l}\n")).collect()
}

/// `wgd images build|ship|prune`.
pub fn cmd_build(ctx: &Ctx, platform: Option<String>) -> Result<()> {
    let platform = match platform {
        Some(p) => p,
        None => offline_target(ctx)?.platform,
    };
    let refs = refs_of(ctx, &platform, all_images(ctx)?)?;
    build(ctx, &platform, &refs)?;
    for r in &refs {
        let size = local_inspect(&r.reference, "{{.Size}}").and_then(|s| s.parse().ok()).unwrap_or(0);
        println!("{}={}  ({})", r.image.env, r.reference, human(size));
    }
    Ok(())
}

pub fn cmd_ship(ctx: &Ctx, dry_run: bool) -> Result<()> {
    let mut t = crate::util::Phases::new(3);
    t.next("server", "the server's platform");
    let target = if dry_run { offline_target(ctx)? } else { server_target(ctx)? };
    println!("  platform {}", target.platform);
    let refs = refs_of(ctx, &target.platform, all_images(ctx)?)?;
    t.next("build", "build (here)");
    build(ctx, &target.platform, &refs)?;
    t.next("ship", if dry_run { "ship (dry run: nothing sent)" } else { "ship" });
    ship(ctx, &target, &refs, dry_run)?;
    t.finish();
    Ok(())
}

pub fn cmd_prune(ctx: &Ctx, dry_run: bool) -> Result<()> {
    // Nothing current: the tags in use by containers stay anyway.
    prune(ctx, &[], dry_run)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prune_keeps_current_and_n() {
        let image = Image { name: "agent".into(), env: "WGD_IMAGE_AGENT".into(), srcs: vec![], services: vec![], bins: vec![], context: None, dockerfile: None, multicall: None };
        let r = Ref { image, reference: "wagudesk/agent:abc".into() };
        let s = prune_script(2, &[r], &["agent".into(), "mcp".into()], false);
        assert!(s.contains("cur='wagudesk/agent:abc'"));
        assert!(s.contains("case ' wagudesk/agent wagudesk/mcp ' in *\" $repo \"*) from=3;; *) from=1;; esac"));
        assert!(s.contains("tail -n +$from"));
        assert!(s.contains("--format '{{.Repository}}:{{.Tag}}'"));
        assert!(s.contains("|wagudesk/mcp-[a-z]+):"));
    }
}
