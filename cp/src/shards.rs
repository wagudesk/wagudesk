//! Which of wagudesk's binaries go in which image (a "shard"):
//! stack/shards.toml. `wgd images gen` writes from it build/Dockerfile (one
//! Cargo build per shard, from the one workspace), its .dockerignore and
//! stack/images.yml (one variable per shard, WGD_IMAGE_<SHARD>; each
//! service takes its shard's image and runs its binary). The stacks
//! (compose.yml, auth/compose.yml) `extends` images.yml: they do not change
//! when the shards do. `--check`: the written files are up to date (tests).
//!
//! `mode` (shards.toml): how binaries and images are cut.
//! - normal: one binary per service, the images as [shard.*] group them;
//! - split:  one binary and one image per service (Kubernetes);
//! - shards: one binary per shard (all its services), the images as normal;
//! - single: one binary (`wagudesk`) and one image for everything.
//! A binary that holds several services is a crate written in build/bins/
//! (`wgd images gen`) calling each service's library `main`; it runs as
//! one of them through its name (links named after them, as busybox) or
//! `<binary> <service> [args]`. Commands, hooks and `docker exec` do not
//! change between the modes.
//!
//! A part is what a binary needs in its image besides itself (git, hugo,
//! a UI, the VM's disk…): defined here (PARTS), named in shards.toml.

use anyhow::{bail, Context, Result};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

pub const FILE: &str = "stack/shards.toml";
pub const DOCKERFILE: &str = "build/Dockerfile";
/// The binaries that hold several services (mode shards, single): crates.
const BINS_DIR: &str = "build/bins";
/// Their binary when everything is in one (mode single).
const SINGLE: &str = "wagudesk";

#[derive(Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    #[default]
    Normal,
    Split,
    Shards,
    Single,
}
const IGNORE: &str = "build/Dockerfile.dockerignore";
const IMAGES_YML: &str = "stack/images.yml";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    #[serde(default)]
    mode: Mode,
    bin: BTreeMap<String, Bin>,
    #[serde(default)]
    shard: BTreeMap<String, ShardDef>,
    #[serde(default)]
    other: BTreeMap<String, Other>,
    host: Host,
}

#[derive(Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Bin {
    /// The compose service that runs it (images.yml).
    pub service: String,
    /// What it is built from, besides the workspace's Cargo files (its tag).
    pub srcs: Vec<String>,
    #[serde(default)]
    pub parts: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ShardDef {
    bins: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Other {
    /// Its build context (from the repo root), with its own Dockerfile there.
    context: String,
    /// Another Dockerfile, relative to the context (e.g. a context at the
    /// root for files of several directories).
    #[serde(default)]
    dockerfile: Option<String>,
    /// What its tag hashes (default: the context).
    #[serde(default)]
    srcs: Option<Vec<String>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Host {
    /// Built for the server itself (not an image): `--target host-<bin>`.
    bins: Vec<String>,
}

/// An image: its name (wagudesk/<name>), its variable, what its tag hashes,
/// the services it runs.
#[derive(Clone, Debug)]
pub struct Image {
    pub name: String,
    pub env: String,
    pub srcs: Vec<String>,
    pub services: Vec<String>,
    /// Its binaries (empty: another image, `context`).
    pub bins: Vec<String>,
    pub context: Option<String>,
    /// Its Dockerfile, relative to the context (None: the context's own).
    pub dockerfile: Option<String>,
    /// The one binary that holds its services (mode shards, single).
    pub multicall: Option<String>,
}

pub struct Shards {
    pub images: Vec<Image>,
    pub mode: Mode,
    bins: BTreeMap<String, Bin>,
    host: Host,
}

/// The files every Rust image is built from (its tag).
const COMMON: &[&str] = &["Cargo.toml", "Cargo.lock", DOCKERFILE, FILE];

fn env_name(shard: &str) -> String {
    format!("WGD_IMAGE_{}", shard.to_uppercase().replace('-', "_"))
}

fn valid(name: &str) -> bool {
    !name.is_empty() && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-') && !name.starts_with('-')
}

/// The workspace's members (Cargo.toml at the root).
fn members(root: &Path) -> Result<Vec<String>> {
    let text = fs::read_to_string(root.join("Cargo.toml")).context("Cargo.toml (the workspace)")?;
    let v: toml::Value = toml::from_str(&text).context("Cargo.toml")?;
    let m = v.get("workspace").and_then(|w| w.get("members")).and_then(|m| m.as_array()).context("Cargo.toml: no [workspace] members")?;
    Ok(m.iter().filter_map(|x| x.as_str().map(String::from)).collect())
}

pub fn load(root: &Path) -> Result<Shards> {
    let text = fs::read_to_string(root.join(FILE)).with_context(|| FILE.to_string())?;
    let f: File = toml::from_str(&text).with_context(|| FILE.to_string())?;
    for (n, b) in &f.bin {
        for p in &b.parts {
            if !PARTS.iter().any(|x| x.name == p) {
                bail!("{FILE}: bin {n}: no part {p:?} (parts: {})", PARTS.iter().map(|x| x.name).collect::<Vec<_>>().join(", "));
            }
        }
    }
    let groups: Vec<(String, Vec<String>)> = match f.mode {
        Mode::Split => f.bin.iter().map(|(n, b)| (b.service.clone(), vec![n.clone()])).collect(),
        Mode::Normal | Mode::Shards => f.shard.iter().map(|(n, s)| (n.clone(), s.bins.clone())).collect(),
        // [shard.*]'s order (the same as normal's, all together).
        Mode::Single => vec![("app".to_string(), f.shard.values().flat_map(|s| s.bins.clone()).collect())],
    };
    let mut images = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for (name, bins) in groups {
        if !valid(&name) {
            bail!("{FILE}: shard name {name:?}: lowercase letters, digits, -");
        }
        let mut srcs: Vec<String> = COMMON.iter().map(|s| s.to_string()).collect();
        let mut services = Vec::new();
        for b in &bins {
            let bin = f.bin.get(b).with_context(|| format!("{FILE}: shard {name}: no [bin.{b}]"))?;
            if !seen.insert(b.clone()) {
                bail!("{FILE}: {b} in two shards");
            }
            srcs.extend(bin.srcs.iter().cloned());
            services.push(bin.service.clone());
        }
        let multicall = match f.mode {
            Mode::Shards => Some(format!("{SINGLE}-{name}")),
            Mode::Single => Some(SINGLE.to_string()),
            Mode::Normal | Mode::Split => None,
        };
        if let Some(m) = &multicall {
            srcs.push(format!("{BINS_DIR}/{m}"));
        }
        srcs.sort();
        srcs.dedup();
        images.push(Image { env: env_name(&name), name, srcs, services, bins, context: None, dockerfile: None, multicall });
    }
    if let Some(b) = f.bin.keys().find(|b| !seen.contains(*b)) {
        bail!("{FILE}: {b} in no shard");
    }
    for (name, o) in &f.other {
        if images.iter().any(|i| &i.name == name) {
            bail!("{FILE}: {name} twice");
        }
        let srcs = o.srcs.clone().unwrap_or_else(|| vec![o.context.clone()]);
        images.push(Image { env: env_name(name), name: name.clone(), srcs, services: vec![name.clone()], bins: vec![], context: Some(o.context.clone()), dockerfile: o.dockerfile.clone(), multicall: None });
    }
    Ok(Shards { images, bins: f.bin, host: f.host, mode: f.mode })
}

impl Shards {
    /// The image a service runs.
    pub fn of_service(&self, service: &str) -> Option<&Image> {
        self.images.iter().find(|i| i.services.iter().any(|s| s == service))
    }

    /// The images of these services, in shards.toml's order, each once.
    pub fn for_services(&self, services: &[&str]) -> Result<Vec<Image>> {
        let mut out: Vec<Image> = Vec::new();
        for s in services {
            let i = self.of_service(s).with_context(|| format!("{FILE}: no image runs {s}"))?;
            if !out.iter().any(|o| o.name == i.name) {
                out.push(i.clone());
            }
        }
        Ok(out)
    }
}

/// What a binary may need in its image besides itself.
struct Part {
    name: &'static str,
    /// Build stages it takes from (written once, before the shards).
    stages: &'static str,
    apk: &'static str,
    /// Shell run as root once the packages are in (user `app` exists).
    run: &'static str,
    /// COPY and ENV lines.
    files: &'static str,
    /// What its COPY lines take from the repository outside the workspace's
    /// crates (let in by the .dockerignore).
    paths: &'static [&'static str],
}

const PARTS: &[Part] = &[
    Part {
        name: "git",
        stages: "",
        apk: "git openssh-client",
        run: "mkdir -p /repos /etc/mcp-site /etc/mcp-git/hooks && chown app /repos \\
 # GitHub's published host key (api.github.com/meta), pinned: no TOFU.
 && echo 'github.com ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl' > /etc/mcp-site/known_hosts \\
 && cp /etc/mcp-site/known_hosts /etc/mcp-git/known_hosts \\
 && printf '#!/bin/sh\\nexec /usr/local/bin/mcp-git hook pre-receive\\n' > /etc/mcp-git/hooks/pre-receive \\
 && printf '#!/bin/sh\\nexec /usr/local/bin/mcp-git hook post-receive\\n' > /etc/mcp-git/hooks/post-receive \\
 && chmod 755 /etc/mcp-git/hooks/* \\
 && git config --system safe.directory '*' \\
 && git config --system uploadpack.allowAnySHA1InWant false",
        files: "",
        paths: &[],
    },
    Part {
        name: "hugo",
        stages: "# hugo for mcp-site (the team's site), pinned per architecture.
FROM alpine:3.20 AS hugo-amd64
ARG HUGO_VERSION=0.170.0
ADD --checksum=sha256:0930754ec22ad2dd1a252f8c31a5e57faccc9d15f1c3d381ddafcb96eeb8aef0 \\
    https://github.com/gohugoio/hugo/releases/download/v${HUGO_VERSION}/hugo_${HUGO_VERSION}_linux-amd64.tar.gz /tmp/hugo.tgz
FROM alpine:3.20 AS hugo-arm64
ARG HUGO_VERSION=0.170.0
ADD --checksum=sha256:4ec3acd12ac17dbffb34fa453d3630dc0926a2314c8cd4964a550cfa9a4dbc73 \\
    https://github.com/gohugoio/hugo/releases/download/v${HUGO_VERSION}/hugo_${HUGO_VERSION}_linux-arm64.tar.gz /tmp/hugo.tgz
FROM hugo-${TARGETARCH} AS hugo
RUN tar -xzf /tmp/hugo.tgz -C /usr/local/bin hugo
",
        apk: "",
        run: "",
        files: "COPY --from=hugo /usr/local/bin/hugo /usr/local/bin/hugo
COPY mcp/site/hugo-lock.toml /etc/mcp-site/hugo-lock.toml",
        paths: &[],
    },
    Part {
        name: "auth-ui",
        stages: "",
        apk: "",
        run: "",
        files: "COPY --from=ui-auth /ui/auth/build /usr/share/wgd-auth/ui",
        paths: &[],
    },
    Part {
        // wgd-auth's state (the signed-out cookies, revoked.rs): the
        // directory is the app's, so the volume is too when Docker first fills it.
        name: "auth-state",
        stages: "",
        apk: "",
        run: "mkdir -p /var/lib/wgd-auth && chown app /var/lib/wgd-auth",
        files: "",
        paths: &[],
    },
    Part {
        name: "llm-state",
        stages: "",
        apk: "",
        run: "mkdir -p /var/lib/wgd-llm && chown app /var/lib/wgd-llm",
        files: "",
        paths: &[],
    },
    Part {
        name: "chat-ui",
        stages: "",
        apk: "",
        run: "",
        files: "COPY --from=ui-chat /ui/build /srv/ui
ENV AGENT_UI_DIR=/srv/ui",
        paths: &[],
    },
    Part {
        name: "agent",
        stages: "",
        apk: "",
        // Chat images for mcp-site's image_read go in /attach (the stack's
        // `attach` volume): the directory is the agent's, so the volume is
        // too when Docker first fills it.
        run: "mkdir /attach && chown app:app /attach",
        files: "ENV AGENT_LISTEN=0.0.0.0:3000",
        paths: &[],
    },
    Part {
        // wgd-shot (the page renderer): headless Chromium and fonts.
        name: "chromium",
        stages: "",
        apk: "chromium font-dejavu font-liberation",
        run: "mkdir -p /etc/wgd-shot && (command -v chromium >/dev/null || ln -s /usr/bin/chromium-browser /usr/bin/chromium)",
        // No user namespaces in the container: it is Chromium's sandbox
        // (compose: no capabilities, read-only, memory capped).
        files: "ENV CHROMIUM=/usr/bin/chromium SHOT_NO_SANDBOX=1 SHOT_CONFIG=/etc/wgd-shot/config.json",
        paths: &[],
    },
    Part {
        name: "skills",
        stages: "",
        apk: "",
        run: "",
        // wagudesk's common skills, for every team (memory.rs).
        files: "COPY stack/skills/ /srv/skills/
ENV AGENT_SKILLS_DIR=/srv/skills",
        paths: &["stack/skills"],
    },
    Part {
        name: "vm",
        stages: "# The code workspace's VM: erofs-utils, to build its disk.
FROM alpine:3.24 AS erofs
ADD --checksum=sha256:7d135aa2550326a5acf20f53c518aea5a8900015ce50700044e40f818c31dd80 \\
    https://git.kernel.org/pub/scm/linux/kernel/git/xiang/erofs-utils.git/snapshot/erofs-utils-1.9.4.tar.gz /tmp/erofs.tgz
RUN apk add --no-cache build-base autoconf automake libtool pkgconf zstd-dev lz4-dev util-linux-dev zlib-dev \\
 && tar -xzf /tmp/erofs.tgz -C /tmp && cd /tmp/erofs-utils-1.9.4 \\
 && ./autogen.sh >/dev/null && ./configure -q --with-libzstd --disable-fuse \\
 && make -s -j\"$(nproc)\" && make -s install

# The VM's disk: unkernel's official Alpine image plus development tools.
# apk installs the aarch64 packages into the unpacked root from here (x86)
# without running anything aarch64 (--no-scripts): no emulation.
FROM erofs AS vm-disk
ADD --checksum=sha256:b7f5c84d35dbcb999a8b59e57928fc3411e5f153d7cbf8422dd8efee60da15af \\
    https://github.com/pithings/unkernel/releases/download/v0.3.0-261130-3ef745b/alpine.erofs /tmp/alpine.erofs
ARG PACKAGES=\"bash git openssh-client-default ripgrep hugo less nano\"
RUN r=/rootfs && mkdir -p $r \\
 && fsck.erofs --extract=$r --preserve /tmp/alpine.erofs \\
 && (grep -q /community $r/etc/apk/repositories || sed -n 's|/main$|/community|p' $r/etc/apk/repositories >> $r/etc/apk/repositories) \\
 && apk --root $r --arch aarch64 --no-scripts --no-cache --keys-dir $r/etc/apk/keys \\
        --repositories-file $r/etc/apk/repositories add $PACKAGES \\
 && mkfs.erofs -L kwroot -zzstd -Efragments,dedupe -T0 /alpine-dev.erofs $r >/dev/null

# The frame's libraries: unkernel (Linux in WebAssembly, the browser host) and xterm.
FROM alpine:3.20 AS vm-assets
ADD --checksum=sha256:5c1c7de2663a6ef5a66ac527c8e5eb6cbc2b815f0f5d8d08a0f6275dab77ee90 \\
    https://registry.npmjs.org/unkernel/-/unkernel-0.3.0-261130-3ef745b.tgz /tmp/unkernel.tgz
ADD --checksum=sha256:e164b2d2da739ca1b2d16bb62c09e41be967008acecefc071d3d06a211c20184 \\
    https://registry.npmjs.org/@xterm/xterm/-/xterm-6.1.0-beta.340.tgz /tmp/xterm.tgz
RUN mkdir -p /srv/vm/unkernel /srv/vm/xterm /tmp/u /tmp/x \\
 && tar -xzf /tmp/unkernel.tgz -C /tmp/u && cp -r /tmp/u/package/dist/. /srv/vm/unkernel/ \\
 && tar -xzf /tmp/xterm.tgz -C /tmp/x && cp /tmp/x/package/lib/xterm.mjs /tmp/x/package/css/xterm.css /srv/vm/xterm/
",
        apk: "",
        run: "",
        files: "COPY --from=vm-assets /srv/vm /srv/vm
COPY --from=vm-disk /alpine-dev.erofs /srv/vm/alpine-dev.erofs
COPY agent/vm-web/ /srv/vm/
ENV AGENT_VM_DIR=/srv/vm",
        paths: &[],
    },
];

fn part(name: &str) -> &'static Part {
    PARTS.iter().find(|p| p.name == name).expect("checked at load")
}

const HEAD: &str = "# GENERATED by `wgd images gen` from stack/shards.toml (cp/src/shards.rs):
# do not edit; change shards.toml (or the parts in shards.rs), then gen.
# Context: the repository's root (only what Dockerfile.dockerignore lets in).
";

const UI: &str = "# The pages: ui/ (SvelteKit), built once for the shards that take them.
FROM oven/bun:1-alpine AS ui
WORKDIR /ui
COPY ui/package.json ui/bun.lock ./
RUN bun install --frozen-lockfile
COPY ui/ .
FROM ui AS ui-chat
ARG UI_BASE=\"\"
RUN UI_BASE=\"$UI_BASE\" bun run build
FROM ui AS ui-auth
RUN bun run build:auth
";

/// The Rust workspace, every member (cargo loads them all); a shard's stage
/// builds only its binaries. One target cache per architecture.
fn rust_base(members: &[String]) -> String {
    let mut s = String::from(
        "# Rust: the workspace (static musl binaries); dev profile with --debug.
FROM rust:1-alpine AS rust
RUN apk add --no-cache musl-dev cmake make perl g++ linux-headers
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
",
    );
    for m in members {
        s.push_str(&format!("COPY {m}/ {m}/\n"));
    }
    s
}

/// A shard's binaries in /out: its own (`bins`), or one that holds them all
/// (`multicall`) with a link named after each.
fn rust_stage(name: &str, bins: &[String], multicall: Option<&str>) -> String {
    if let Some(m) = multicall {
        return format!(
            "FROM rust AS rust-{name}
ARG PROFILE=release
ARG TARGETARCH
RUN --mount=type=cache,id=wagudesk-cargo-registry,target=/usr/local/cargo/registry,sharing=locked \\
    --mount=type=cache,id=wagudesk-target-${{TARGETARCH}},target=/src/target,sharing=locked \\
    set -e; CARGO_PROFILE_DEV_DEBUG=0 cargo build --profile \"$PROFILE\" -p {m}; \\
    out=\"target/$([ \"$PROFILE\" = dev ] && echo debug || echo \"$PROFILE\")\"; mkdir -p /out; \\
    cp \"$out/{m}\" /out/; for b in {}; do ln -s {m} \"/out/$b\"; done
",
            bins.join(" ")
        );
    }
    let p: Vec<String> = bins.iter().map(|b| format!("-p {b}")).collect();
    format!(
        "FROM rust AS rust-{name}
ARG PROFILE=release
ARG TARGETARCH
RUN --mount=type=cache,id=wagudesk-cargo-registry,target=/usr/local/cargo/registry,sharing=locked \\
    --mount=type=cache,id=wagudesk-target-${{TARGETARCH}},target=/src/target,sharing=locked \\
    set -e; CARGO_PROFILE_DEV_DEBUG=0 cargo build --profile \"$PROFILE\" {}; \\
    out=\"target/$([ \"$PROFILE\" = dev ] && echo debug || echo \"$PROFILE\")\"; mkdir -p /out; \\
    for b in {}; do cp \"$out/$b\" /out/; done
",
        p.join(" "),
        bins.join(" ")
    )
}

impl Shards {
    fn parts_of(&self, img: &Image) -> Vec<&'static Part> {
        let mut out: Vec<&'static Part> = Vec::new();
        for b in &img.bins {
            for p in &self.bins[b].parts {
                let p = part(p);
                if !out.iter().any(|x| x.name == p.name) {
                    out.push(p);
                }
            }
        }
        // shards.rs's order: the Dockerfile does not depend on the bins' order.
        out.sort_by_key(|p| PARTS.iter().position(|x| x.name == p.name));
        out
    }

    pub fn dockerfile(&self, members: &[String]) -> String {
        let mut s = String::from(HEAD);
        s.push('\n');
        s.push_str(&rust_base(members));
        let rust: Vec<&Image> = self.images.iter().filter(|i| !i.bins.is_empty()).collect();
        let used: Vec<&'static Part> = {
            let mut v: Vec<&'static Part> = Vec::new();
            for i in &rust {
                for p in self.parts_of(i) {
                    if !v.iter().any(|x| x.name == p.name) {
                        v.push(p);
                    }
                }
            }
            v.sort_by_key(|p| PARTS.iter().position(|x| x.name == p.name));
            v
        };
        if used.iter().any(|p| p.files.contains("--from=ui-")) {
            s.push('\n');
            s.push_str(UI);
        }
        for p in used.iter().filter(|p| !p.stages.is_empty()) {
            s.push('\n');
            s.push_str(p.stages);
        }
        // The server's own binaries: `docker build --target host-<bin> --output`.
        for b in &self.host.bins {
            s.push_str(&format!("\n# {b} for the server itself (not an image).\n"));
            s.push_str(&rust_stage(&format!("host-{b}"), std::slice::from_ref(b), None));
            s.push_str(&format!("FROM scratch AS host-{b}\nCOPY --from=rust-host-{b} /out/{b} /{b}\n"));
        }
        for i in &rust {
            let parts = self.parts_of(i);
            s.push_str(&format!("\n# ---- shard {}: {}\n", i.name, i.bins.join(", ")));
            s.push_str(&rust_stage(&i.name, &i.bins, i.multicall.as_deref()));
            let apk: Vec<&str> = parts.iter().map(|p| p.apk).filter(|a| !a.is_empty()).collect();
            s.push_str(&format!("FROM alpine:3.20 AS shard-{}\n", i.name));
            s.push_str(&format!("RUN apk add --no-cache tini ca-certificates{}{} \\\n && adduser -D -u 1000 app", if apk.is_empty() { "" } else { " " }, apk.join(" ")));
            for p in parts.iter().filter(|p| !p.run.is_empty()) {
                s.push_str(&format!(" \\\n && {}", p.run));
            }
            s.push('\n');
            s.push_str(&format!("COPY --from=rust-{} /out/ /usr/local/bin/\n", i.name));
            for p in parts.iter().filter(|p| !p.files.is_empty()) {
                s.push_str(p.files);
                s.push('\n');
            }
            s.push_str("USER app\nENTRYPOINT [\"/sbin/tini\", \"--\"]\n");
        }
        s
    }

    pub fn dockerignore(&self, members: &[String]) -> String {
        let mut s = String::from("# GENERATED by `wgd images gen` (cp/src/shards.rs): build/Dockerfile's context.\n*\n!Cargo.toml\n!Cargo.lock\n");
        for m in members {
            s.push_str(&format!("!{m}\n"));
        }
        for p in PARTS.iter().flat_map(|p| p.paths) {
            s.push_str(&format!("!{p}\n"));
        }
        s.push_str("!build/bins\n!ui\n**/target\n**/node_modules\nui/build\nui/auth/build\nui/.svelte-kit\nui/auth/.svelte-kit\n");
        s
    }

    pub fn images_yml(&self) -> String {
        let mut s = String::from(
            "# GENERATED by `wgd images gen` from stack/shards.toml (cp/src/shards.rs):
# do not edit. wagudesk's own images: how each is built and its name; the
# stacks (compose.yml, auth/compose.yml) take their services from here with
# `extends`. `wgd deploy` builds them on the operator's machine with
# content tags (WGD_IMAGE_<SHARD>: wagudesk/<shard>:<hash of its sources
# and the platform>, cp/src/images.rs) for the server's platform, and
# ships the ones the server lacks: the server never builds. `--debug`:
# Rust in the dev profile (WGD_PROFILE=dev, tags ending in -debug).
# Without WGD_IMAGE_* (a local `wgd up`): wagudesk/<shard>:local.
name: wagudesk-images

services:
",
        );
        for i in &self.images {
            let anchor = format!("img-{}", i.name);
            let build = match &i.context {
                Some(c) => match &i.dockerfile {
                    Some(d) => format!("    build:\n      context: ../{c}\n      dockerfile: {d}\n"),
                    None => format!("    build: ../{c}\n"),
                },
                None => format!(
                    "    build:\n      context: ..\n      dockerfile: {DOCKERFILE}\n      target: shard-{}\n      args:\n        PROFILE: ${{WGD_PROFILE:-release}}\n",
                    i.name
                ),
            };
            let own = i.services.iter().any(|x| x == &i.name);
            s.push_str(&format!("  # {}: {}\n", i.name, if i.bins.is_empty() { i.dockerfile.as_ref().map_or_else(|| format!("{} (its own Dockerfile)", i.context.as_deref().unwrap_or("")), |d| format!("{d} (from {})", i.context.as_deref().unwrap_or(""))) } else { i.bins.join(", ") }));
            s.push_str(&format!("  {}: &{anchor}\n    image: ${{{}:-wagudesk/{}:local}}\n{build}", i.name, i.env, i.name));
            if own {
                if let Some(b) = self.bin_of(&i.name) {
                    s.push_str(&format!("    command: [\"/usr/local/bin/{b}\"]\n"));
                }
            }
            for svc in i.services.iter().filter(|x| *x != &i.name) {
                let b = self.bin_of(svc).expect("a service of a bin");
                s.push_str(&format!("  {svc}:\n    <<: *{anchor}\n    command: [\"/usr/local/bin/{b}\"]\n"));
            }
        }
        s
    }

    fn bin_of(&self, service: &str) -> Option<&str> {
        self.bins.iter().find(|(_, b)| b.service == service).map(|(n, _)| n.as_str())
    }
}

/// `wgd images gen [--check]`.
pub fn gen(root: &Path, check: bool) -> Result<()> {
    let sh = load(root)?;
    // The workspace's members: only here (the server has stack/, not the workspace).
    let members = members(root)?;
    // The workspace: its crates, and the binaries of this mode (build/bins/<m>).
    let wanted: Vec<String> = sh.images.iter().filter_map(|i| i.multicall.clone()).collect();
    let mut members: Vec<String> = members.into_iter().filter(|m| !m.starts_with(&format!("{BINS_DIR}/"))).collect();
    members.extend(wanted.iter().map(|m| format!("{BINS_DIR}/{m}")));
    let mut files: Vec<(String, String)> = vec![
        ("Cargo.toml".into(), cargo_toml(root, &members)?),
        (DOCKERFILE.into(), sh.dockerfile(&members)),
        (IGNORE.into(), sh.dockerignore(&members)),
        (IMAGES_YML.into(), sh.images_yml()),
    ];
    for i in sh.images.iter() {
        if let Some(m) = &i.multicall {
            files.push((format!("{BINS_DIR}/{m}/Cargo.toml"), multicall_toml(m, &i.bins)));
            files.push((format!("{BINS_DIR}/{m}/src/main.rs"), multicall_main(m, &i.bins)));
        }
    }
    let mut stale = Vec::new();
    // Those of another mode.
    if let Ok(rd) = fs::read_dir(root.join(BINS_DIR)) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if !wanted.contains(&n) {
                if check {
                    stale.push(format!("{BINS_DIR}/{n} (to remove)"));
                } else {
                    fs::remove_dir_all(e.path())?;
                    println!("removed: {BINS_DIR}/{n}");
                }
            }
        }
        // empty: gone too (git keeps no empty directory)
        if !check && wanted.is_empty() {
            let _ = fs::remove_dir(root.join(BINS_DIR));
        }
    }
    for (path, text) in &files {
        let p = root.join(path);
        if fs::read_to_string(&p).ok().as_deref() == Some(text.as_str()) {
            continue;
        }
        if check {
            stale.push(path.clone());
        } else {
            if let Some(d) = p.parent() {
                fs::create_dir_all(d)?;
            }
            fs::write(&p, text)?;
            println!("written: {path}");
        }
    }
    if check && !stale.is_empty() {
        bail!("not up to date with {FILE}: {} (wgd images gen)", stale.join(", "));
    }
    println!("mode {:?}", sh.mode);
    for i in &sh.images {
        let how = match &i.multicall {
            Some(m) => format!("  (one binary: {m})"),
            None => String::new(),
        };
        println!("{:<10} {:<22} {}{how}", i.name, i.env, i.services.join(" "));
    }
    Ok(())
}

/// The root Cargo.toml with these members (the rest as it is).
fn cargo_toml(root: &Path, members: &[String]) -> Result<String> {
    let text = fs::read_to_string(root.join("Cargo.toml"))?;
    let mut doc: toml_edit::DocumentMut = text.parse().context("Cargo.toml")?;
    let arr = doc["workspace"]["members"].as_array_mut().context("Cargo.toml: no [workspace] members")?;
    let same = arr.iter().filter_map(|v| v.as_str()).eq(members.iter().map(String::as_str));
    if same {
        return Ok(text);
    }
    arr.retain(|v| v.as_str().is_some_and(|s| !s.starts_with(&format!("{BINS_DIR}/"))));
    for m in members.iter().filter(|m| m.starts_with(&format!("{BINS_DIR}/"))) {
        arr.push(m.as_str());
    }
    for v in arr.iter_mut() {
        v.decor_mut().set_prefix("\n    ");
    }
    arr.set_trailing("\n");
    arr.set_trailing_comma(true);
    Ok(doc.to_string())
}

/// A binary that holds several services: its Cargo.toml.
fn multicall_toml(name: &str, bins: &[String]) -> String {
    let mut s = format!(
        "# GENERATED by `wgd images gen` from stack/shards.toml (cp/src/shards.rs).\n[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2021\"\npublish = false\n\n[dependencies]\n"
    );
    for b in bins {
        s.push_str(&format!("{b} = {{ path = \"../../../{}\" }}\n", crate_dir(b)));
    }
    s
}

/// Where a binary's crate is (its package name = the bin's name).
fn crate_dir(bin: &str) -> String {
    match bin {
        "wgd-agent" => "agent".into(),
        "wgd-auth" => "stack/auth".into(),
        "wgd-llm" => "stack/llm".into(),
        b => match b.strip_prefix("mcp-") {
            Some(n) => format!("mcp/{n}"),
            None => b.into(),
        },
    }
}

/// Its main: the service named by argv[0] (a link), or `<it> <service> …`.
fn multicall_main(name: &str, bins: &[String]) -> String {
    let arms: String = bins.iter().map(|b| format!("        \"{b}\" => {}::main().report(),\n", b.replace('-', "_"))).collect();
    let names: Vec<String> = bins.iter().map(|b| format!("\"{b}\"")).collect();
    format!(
        "//! GENERATED by `wgd images gen` from stack/shards.toml (cp/src/shards.rs):
//! one binary for {list}. Run as one of them through its name (a link
//! named after it, as busybox) or `{name} <name> [args]`.
use std::os::unix::process::CommandExt;
use std::process::{{Command, ExitCode, Termination}};

const NAMES: &[&str] = &[{names}];

fn run(name: &str) -> Option<ExitCode> {{
    Some(match name {{
{arms}        _ => return None,
    }})
}}

fn main() -> ExitCode {{
    let mut args = std::env::args_os();
    let argv0 = args.next().unwrap_or_default();
    let me = std::path::Path::new(&argv0).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if let Some(code) = run(&me) {{
        return code;
    }}
    // `{name} <name> [args]`: again as <name> (argv[0] its name, its own arguments).
    match args.next().map(|a| a.to_string_lossy().into_owned()) {{
        Some(n) if NAMES.contains(&n.as_str()) => {{
            let exe = std::env::current_exe().unwrap_or_else(|_| \"/proc/self/exe\".into());
            let err = Command::new(exe).arg0(&n).args(args).exec();
            eprintln!(\"{{me}}: {{err}}\");
            ExitCode::FAILURE
        }}
        _ => {{
            eprintln!(\"{{me}}: one binary for {{}}: run it as one of them (a link named after it) or `{{me}} <name> [args]`\", NAMES.join(\", \"));
            ExitCode::from(2)
        }}
    }}
}}
",
        list = bins.join(", "),
        names = names.join(", "),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root() -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf()
    }

    #[test]
    fn generated_files_are_up_to_date() {
        gen(&root(), true).unwrap();
    }

    #[test]
    fn every_service_has_one_image() {
        let sh = load(&root()).unwrap();
        for s in crate::images::CUSTOMER.iter().chain(crate::images::AUTH).chain(crate::images::LLM).chain(crate::images::SHOT).chain(crate::images::BACKUP) {
            assert!(sh.of_service(s).is_some(), "{s}");
        }
    }

    /// shards.toml with another mode, loaded from a copy.
    fn with_mode(mode: &str) -> Shards {
        let text = fs::read_to_string(root().join(FILE)).unwrap().replacen("mode = \"normal\"", &format!("mode = \"{mode}\""), 1);
        assert!(text.contains(&format!("mode = \"{mode}\"")));
        let dir = std::env::temp_dir().join(format!("wgd-shards-{}-{mode}", std::process::id()));
        fs::create_dir_all(dir.join("stack")).unwrap();
        fs::write(dir.join(FILE), text).unwrap();
        let sh = load(&dir).unwrap();
        let _ = fs::remove_dir_all(&dir);
        sh
    }

    #[test]
    fn shards_gives_one_binary_per_shard() {
        let sh = with_mode("shards");
        let mcp = sh.images.iter().find(|i| i.name == "mcp").unwrap();
        assert_eq!(mcp.multicall.as_deref(), Some("wagudesk-mcp"));
        assert!(mcp.srcs.contains(&"build/bins/wagudesk-mcp".to_string()));
        // gen's members: the crates and build/bins/<binary>.
        let mut m = members(&root()).unwrap();
        m.push("build/bins/wagudesk-mcp".into());
        let df = sh.dockerfile(&m);
        assert!(df.contains("-p wagudesk-mcp;"));
        assert!(df.contains("for b in mcp-site mcp-git mcp-compta mcp-mail mcp-dns mcp-llm; do ln -s wagudesk-mcp \"/out/$b\"; done"));
        assert!(df.contains("COPY build/bins/wagudesk-mcp/ build/bins/wagudesk-mcp/\n"));
        // The services and their commands do not change.
        assert!(sh.images_yml().contains("  mcp-git:\n    <<: *img-mcp\n    command: [\"/usr/local/bin/mcp-git\"]\n"));
        let main = multicall_main("wagudesk-mcp", &mcp.bins);
        assert!(main.contains("\"mcp-git\" => mcp_git::main().report(),"));
        assert!(multicall_toml("wagudesk-mcp", &mcp.bins).contains("mcp-site = { path = \"../../../mcp/site\" }"));
    }

    #[test]
    fn single_gives_one_binary_one_image() {
        let sh = with_mode("single");
        let rust: Vec<&Image> = sh.images.iter().filter(|i| !i.bins.is_empty()).collect();
        assert_eq!(rust.len(), 1);
        assert_eq!(rust[0].name, "app");
        assert_eq!(rust[0].bins.len(), sh.bins.len());
        assert_eq!(rust[0].multicall.as_deref(), Some("wagudesk"));
        for svc in crate::images::CUSTOMER.iter().chain(crate::images::AUTH).chain(crate::images::LLM) {
            // Not Rust (its own Dockerfile, e.g. vm-runner): an image of its own.
            let i = sh.of_service(svc).unwrap();
            assert!(i.name == "app" || (i.bins.is_empty() && i.context.is_some()), "{svc}");
        }
        let df = sh.dockerfile(&members(&root()).unwrap());
        // Every part in the one image.
        for p in ["/usr/share/wgd-auth/ui", "/srv/vm/alpine-dev.erofs", "/usr/local/bin/hugo", "/var/lib/wgd-llm"] {
            assert!(df.contains(p), "{p}");
        }
        assert_eq!(crate_dir("wgd-agent"), "agent");
        assert_eq!(crate_dir("wgd-llm"), "stack/llm");
    }

    #[test]
    fn split_gives_one_image_per_bin() {
        let sh = with_mode("split");
        let rust: Vec<&Image> = sh.images.iter().filter(|i| !i.bins.is_empty()).collect();
        assert_eq!(rust.len(), sh.bins.len());
        assert!(rust.iter().all(|i| i.bins.len() == 1 && i.services == vec![i.name.clone()]));
        let yml = sh.images_yml();
        assert!(yml.contains("  agent: &img-agent\n    image: ${WGD_IMAGE_AGENT:-wagudesk/agent:local}"));
        assert!(yml.contains("  mcp-git: &img-mcp-git\n"));
        let df = sh.dockerfile(&members(&root()).unwrap());
        assert!(df.contains("FROM alpine:3.20 AS shard-mcp-git\n"));
        assert!(df.contains("cargo build --profile \"$PROFILE\" -p mcp-git;"));
    }
}
