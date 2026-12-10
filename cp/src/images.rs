//! wagudesk's own images (stack/images.yml): built here, on the operator's
//! machine, and shipped to the server, which never builds.
//!
//! - Name: `wagudesk/<name>:<tag>`, the tag a hash of what the image is built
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
//!   go once no container uses them.

use anyhow::{bail, Context, Result};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::time::Instant;

use crate::remote;
use crate::util::{run, run_out, Cmd};
use crate::Ctx;

/// An image of stack/images.yml: its service there, the variable the
/// stacks read its name from, the paths (from the repo root) it is built
/// from (its context, extra contexts, Dockerfile).
pub struct Image {
    pub name: &'static str,
    pub env: &'static str,
    srcs: &'static [&'static str],
}

pub const IMAGES: &[Image] = &[
    Image { name: "mcp-site", env: "WGD_IMAGE_MCP_SITE", srcs: &["mcp/site"] },
    Image { name: "mcp-git", env: "WGD_IMAGE_MCP_GIT", srcs: &["mcp/git"] },
    Image { name: "mcp-compta", env: "WGD_IMAGE_MCP_COMPTA", srcs: &["mcp/compta"] },
    Image { name: "mcp-mail", env: "WGD_IMAGE_MCP_MAIL", srcs: &["mcp/mail"] },
    Image { name: "mcp-dns", env: "WGD_IMAGE_MCP_DNS", srcs: &["mcp/dns"] },
    Image { name: "mcp-llm", env: "WGD_IMAGE_MCP_LLM", srcs: &["mcp/llm"] },
    Image { name: "agent", env: "WGD_IMAGE_AGENT", srcs: &["agent", "ui"] },
    // Context stack/, but only these (auth/Dockerfile.dockerignore).
    Image { name: "auth", env: "WGD_IMAGE_AUTH", srcs: &["stack/auth", "stack/brand"] },
    Image { name: "llm", env: "WGD_IMAGE_LLM", srcs: &["stack/llm"] },
    Image { name: "backup", env: "WGD_IMAGE_BACKUP", srcs: &["stack/backup"] },
];

/// A customer's stack (stack/compose.yml).
pub const CUSTOMER: &[&str] = &["mcp-site", "mcp-git", "mcp-compta", "mcp-mail", "mcp-dns", "mcp-llm", "agent"];
/// The server's sign-in and LLM keys (stack/auth/compose.yml).
pub const AUTH: &[&str] = &["auth"];
pub const LLM: &[&str] = &["llm"];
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
    pub image: &'static Image,
    pub reference: String,
}

/// Where images go: the server's platform, its zstd.
pub struct Target {
    pub platform: String,
    pub zstd: bool,
    /// Not asked (dry run): nothing known about the server.
    pub offline: bool,
}

fn image(name: &str) -> &'static Image {
    IMAGES.iter().find(|i| i.name == name).expect("an image of IMAGES")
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
    let mut paths: Vec<&str> = img.srcs.to_vec();
    paths.push("stack/images.yml");
    for p in &paths {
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
    if debug() {
        h.update(b"\0profile=dev");
    }
    let hex = hex::encode(h.finalize());
    Ok(format!("{}{}{}", &hex[..12], if dirty { "-dirty" } else { "" }, if debug() { "-debug" } else { "" }))
}

pub fn refs(ctx: &Ctx, platform: &str, names: &[&str]) -> Result<Vec<Ref>> {
    names
        .iter()
        .map(|n| {
            let image = image(n);
            Ok(Ref { image, reference: format!("wagudesk/{}:{}", image.name, tag(ctx, image, platform)?) })
        })
        .collect()
}

/// `WGD_IMAGE_*=<reference>` for compose.
pub fn env(refs: &[Ref]) -> Vec<(&'static str, String)> {
    refs.iter().map(|r| (r.image.env, r.reference.clone())).collect()
}

/// The refs of `names` from `WGD_IMAGE_*=<reference>` (spaces or commas
/// between), as `env` gives them: every name must be there.
pub fn refs_from_env(list: &str, names: &[&str]) -> Result<Vec<Ref>> {
    let mut out = Vec::new();
    for n in names {
        let image = image(n);
        let reference = list
            .split(|c: char| c == ',' || c.is_whitespace())
            .find_map(|kv| kv.strip_prefix(image.env)?.strip_prefix('='))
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
            .args(todo.iter().map(|r| r.image.name))
            .env("DOCKER_DEFAULT_PLATFORM", platform)
            .env("WGD_PROFILE", if debug() { "dev" } else { "release" });
        for (k, v) in env(refs) {
            c = c.env(k, v);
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
    let names: Vec<&str> = missing.iter().map(|r| r.image.name).collect();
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
fn prune_script(keep: usize, current: &[Ref], dry_run: bool) -> String {
    let cur: Vec<&str> = current.iter().map(|r| r.reference.as_str()).collect();
    let cur = cur.join("\n");
    let from = keep + 1;
    let rm =if dry_run { "echo \"  would remove $ref (unless in use)\"" } else { "docker image rm \"$ref\" >/dev/null 2>&1 && echo \"  removed $ref\"" };
    format!(
        "cur='{cur}'\n\
         docker image ls --filter 'reference=wagudesk/*' --format '{{{{.Repository}}}}' | sort -u | while read -r repo; do\n\
         \tdocker image ls --format '{{{{.Repository}}}}:{{{{.Tag}}}}' \"$repo\" | grep -v ':<none>$' | grep -vxF \"$cur\" | tail -n +{from} | while read -r ref; do\n\
         \t\t{rm} || true\n\
         \tdone\n\
         done\n\
         docker image ls --format '{{{{.Repository}}}}:{{{{.Tag}}}}' | grep -E '^wagudesk-[a-z0-9-]+-(agent|ironclaw|mcp-[a-z]+|auth|llm):' | while read -r ref; do\n\
         \t{rm} || true\n\
         done\n\
         true"
    )
}

/// Old wagudesk images off the server (`current`: just deployed, kept).
pub fn prune(ctx: &Ctx, current: &[Ref], dry_run: bool) -> Result<()> {
    let script = prune_script(ctx.cfg.deploy.keep_images, current, dry_run);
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
    let all: Vec<&str> = IMAGES.iter().map(|i| i.name).collect();
    let refs = refs(ctx, &platform, &all)?;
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
    let all: Vec<&str> = IMAGES.iter().map(|i| i.name).collect();
    let refs = refs(ctx, &target.platform, &all)?;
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
    fn every_name_is_an_image() {
        for n in CUSTOMER.iter().chain(AUTH).chain(LLM).chain(BACKUP) {
            image(n);
        }
    }

    #[test]
    fn prune_keeps_current_and_n() {
        let r = Ref { image: image("agent"), reference: "wagudesk/agent:abc".into() };
        let s = prune_script(2, &[r], false);
        assert!(s.contains("cur='wagudesk/agent:abc'"));
        assert!(s.contains("tail -n +3"));
        assert!(s.contains("--format '{{.Repository}}:{{.Tag}}'"));
    }
}
