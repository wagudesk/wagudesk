//! The documentation site, `docs.<domain>` (wagudesk.toml `[docs] enabled`).
//!
//! The documentation is written once, in the repository's `docs/`; the site
//! (`docs-site/`, Astro Starlight) reads it and is built here, never on the
//! server (as the images): `npm ci` and `npm run build` in `docs-site/`, then
//! `dist/` rsynced to `<dir>/docs/site/` and served by the public edge as
//! static files. `wgd docs` does it; `wgd release` runs it as a step when
//! `docs/` or `docs-site/` changed since the last release.

use anyhow::{bail, Context, Result};
use serde::Deserialize;

use crate::util::{run, Cmd};
use crate::Ctx;

/// wagudesk.toml [docs].
#[derive(Deserialize, Default)]
pub struct DocsCfg {
    /// Serve the documentation site at docs.<domain>.
    #[serde(default)]
    pub enabled: bool,
}

/// Where the built site lives on the server, under [deploy] dir.
const REMOTE: &str = "docs/site";

/// The public address.
pub fn url(ctx: &Ctx) -> String {
    format!("https://docs.{}/", ctx.cfg.public.domain)
}

/// The edge's block for docs.<domain> ("" when off). Static files only; the
/// site loads nothing from elsewhere (mermaid is vendored), so 'self' is
/// enough. Starlight's inline theme script needs 'unsafe-inline', its search
/// (pagefind) WebAssembly 'wasm-unsafe-eval'.
pub fn edge_block(ctx: &Ctx) -> String {
    if !ctx.cfg.docs.enabled {
        return String::new();
    }
    format!(
        "\ndocs.{dom} {{\n\
         \theader Content-Security-Policy \"default-src 'self'; script-src 'self' 'unsafe-inline' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; frame-ancestors 'none'; base-uri 'none'; form-action 'none'\"\n\
         \theader X-Content-Type-Options nosniff\n\
         \troot * {dir}/{REMOTE}\n\
         \tencode gzip\n\
         \tfile_server\n\
         \thandle_errors 404 {{\n\
         \t\trewrite * /404.html\n\
         \t\tfile_server\n\
         \t}}\n\
         }}\n",
        dom = ctx.cfg.public.domain,
        dir = ctx.cfg.deploy.dir,
    )
}

/// Build the site here (docs-site/dist).
fn build(ctx: &Ctx) -> Result<()> {
    let site = ctx.root.join("docs-site");
    if !site.join("package.json").exists() {
        bail!("{}: no documentation site here", site.display());
    }
    run(Cmd::new("npm").args(["ci", "--no-fund", "--no-audit"]).cwd(&site)).context("npm ci in docs-site (node from `nix develop`)")?;
    run(Cmd::new("npm").args(["run", "build"]).cwd(&site)).context("npm run build in docs-site")
}

/// `wgd docs`: build, ship, add docs.<domain> to the edge, check it answers.
pub fn publish(ctx: &Ctx, dry_run: bool) -> Result<String> {
    // On the server only as a step of the CI runner's release (release.rs).
    if ctx.cfg.server.local && !crate::release::server_mode() {
        bail!("wgd docs runs on the operator's machine (the site is built here)");
    }
    if !ctx.cfg.docs.enabled {
        bail!("[docs] enabled is not set in wagudesk.toml");
    }
    build(ctx)?;
    let dist = ctx.root.join("docs-site/dist");
    let pages = walk_html(&dist);
    if dry_run {
        return Ok(format!("built {pages} pages (dry run: nothing sent)"));
    }
    crate::remote::ensure_dir(ctx, REMOTE)?;
    crate::remote::rsync(ctx, &format!("{}/", dist.display()), &format!("{REMOTE}/"), &["--chmod=D755,F644"])?;
    crate::remote::push_edge(ctx)?;
    let code = crate::release::wait_status(&url(ctx), 60, |c| c == 200).context("the documentation site")?;
    Ok(format!("{pages} pages at {} ({code})", url(ctx)))
}

fn walk_html(dir: &std::path::Path) -> usize {
    let Ok(rd) = std::fs::read_dir(dir) else { return 0 };
    rd.filter_map(|e| e.ok())
        .map(|e| {
            let p = e.path();
            if p.is_dir() {
                walk_html(&p)
            } else {
                usize::from(p.extension().is_some_and(|x| x == "html"))
            }
        })
        .sum()
}

