//! page_screenshot (issue #3): a picture of a page of one of the team's live
//! sites, as a visitor's browser shows it, at the size asked; read only, no
//! proposal. The address is built here as for page_check (audit::page_url:
//! the team's own sites only); the rendering is the server's renderer's
//! (wgd-shot, stack/shot: headless Chromium, one per server, shared by the
//! teams that have the module), reached at SHOT_URL with the team's key
//! SHOT_KEY. Without both (module `shot` off, the default) the tool is not
//! offered at all.
//!
//! The PNG is kept in WORK_DIR/shots/<random>.png, given to the model as
//! /screenshots/<name>.png: image_read reads it (the model never gets the
//! image itself; the team's model may not read images). Kept a day, at
//! most KEEP files.

use anyhow::{Context, Result, anyhow, bail};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// How many screenshots are kept (the oldest go first), and how long.
const KEEP: usize = 30;
const KEEP_FOR: Duration = Duration::from_secs(24 * 3600);
/// Chromium's own limit is the renderer's (SHOT_TIMEOUT); plus the queue.
const TIMEOUT: Duration = Duration::from_secs(120);
const MAX_PNG: u64 = 20 << 20;
/// The prefix the model sees (and gives back to image_read).
pub const PREFIX: &str = "/screenshots/";

/// The renderer's address and the team's key, when the module is on.
pub fn service() -> Option<(String, String)> {
    let url = std::env::var("SHOT_URL").ok().filter(|u| !u.trim().is_empty())?;
    let key = std::env::var("SHOT_KEY").ok().filter(|k| !k.trim().is_empty())?;
    Some((url.trim().trim_end_matches('/').to_string(), key.trim().to_string()))
}

/// The PNG of `url` at width x height, with the renderer's notes (hosts it
/// refused or could not reach).
pub fn take(url: &str, width: u32, height: u32) -> Result<(Vec<u8>, String)> {
    let (base, key) = service().ok_or_else(|| anyhow!("screenshots are not enabled for this team"))?;
    let res = ureq::post(&format!("{base}/shot"))
        .set("Authorization", &format!("Bearer {key}"))
        .timeout(TIMEOUT)
        .send_json(serde_json::json!({ "url": url, "width": width, "height": height }));
    let r = match res {
        Ok(r) => r,
        Err(ureq::Error::Status(code, r)) => {
            let why = r.into_string().unwrap_or_default();
            let why: String = why.chars().take(500).collect();
            bail!("the page renderer refused ({code}): {why}")
        }
        Err(e) => bail!("the page renderer is unreachable: {e}"),
    };
    let notes = r.header("x-shot-notes").unwrap_or("").to_string();
    let mut png = Vec::new();
    r.into_reader().take(MAX_PNG + 1).read_to_end(&mut png).context("the renderer's answer")?;
    if png.len() as u64 > MAX_PNG || !png.starts_with(b"\x89PNG\r\n\x1a\n") {
        bail!("the page renderer sent no usable image");
    }
    Ok((png, notes))
}

fn dir(work: &Path) -> PathBuf {
    work.join("shots")
}

/// Keep the PNG; its path for the model (/screenshots/<name>.png).
pub fn save(work: &Path, png: &[u8]) -> Result<String> {
    let d = dir(work);
    std::fs::create_dir_all(&d)?;
    prune(&d);
    let name = format!("{}.png", crate::repo::random_hex(12));
    let tmp = d.join(format!(".{name}"));
    std::fs::write(&tmp, png)?;
    std::fs::rename(&tmp, d.join(&name))?;
    Ok(format!("{PREFIX}{name}"))
}

/// Older than KEEP_FOR, or beyond the KEEP newest: removed.
fn prune(d: &Path) {
    let Ok(rd) = std::fs::read_dir(d) else { return };
    let mut files: Vec<(SystemTime, PathBuf)> = rd
        .flatten()
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    files.sort_by(|a, b| b.0.cmp(&a.0));
    let now = SystemTime::now();
    for (i, (t, p)) in files.into_iter().enumerate() {
        if i + 1 >= KEEP || now.duration_since(t).unwrap_or_default() > KEEP_FOR {
            let _ = std::fs::remove_file(p);
        }
    }
}

/// The file behind a /screenshots/<name>.png path (image_read), None when
/// `path` is not one.
pub fn file(work: &Path, path: &str) -> Result<Option<PathBuf>> {
    let p = path.trim();
    let Some(name) = p.strip_prefix(PREFIX).or_else(|| p.strip_prefix("screenshots/")) else {
        return Ok(None);
    };
    let stem = name.strip_suffix(".png").unwrap_or("");
    if stem.is_empty() || !stem.chars().all(|c| c.is_ascii_hexdigit()) {
        bail!("invalid screenshot path `{path}`");
    }
    let f = dir(work).join(name);
    if !f.is_file() {
        bail!("no screenshot `{path}` (screenshots are kept a day: take it again with page_screenshot)");
    }
    Ok(Some(f))
}

/// Width and height from a PNG's header.
pub fn size(png: &[u8]) -> Option<(u32, u32)> {
    let w = u32::from_be_bytes(png.get(16..20)?.try_into().ok()?);
    let h = u32::from_be_bytes(png.get(20..24)?.try_into().ok()?);
    Some((w, h))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kept_and_found() {
        let w = std::env::temp_dir().join(format!("shot-test-{}", crate::repo::random_hex(4)));
        let png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\x03\x20\0\0\x02\x58rest";
        let p = save(&w, png).unwrap();
        assert!(p.starts_with(PREFIX) && p.ends_with(".png"), "{p}");
        assert_eq!(std::fs::read(file(&w, &p).unwrap().unwrap()).unwrap(), png);
        assert_eq!(size(png), Some((800, 600)));
        assert!(file(&w, "/images/a.png").unwrap().is_none());
        for bad in ["/screenshots/../x.png", "/screenshots/abc", "/screenshots/a/b.png", "/screenshots/.png"] {
            assert!(file(&w, bad).is_err(), "{bad}");
        }
        assert!(file(&w, "/screenshots/0123abcd.png").unwrap_err().to_string().contains("no screenshot"));
        for _ in 0..KEEP + 5 {
            save(&w, png).unwrap();
        }
        assert!(std::fs::read_dir(dir(&w)).unwrap().count() <= KEEP);
        let _ = std::fs::remove_dir_all(&w);
    }
}
