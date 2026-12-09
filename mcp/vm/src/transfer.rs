//! Archives between the code workspace and the site editor (mcp-site),
//! inside the stack's network, with the shared INTERNAL_KEY (set by wgd).
//!
//! - `vm_export_tar`: the user's page packs a folder of the VM; the archive
//!   is kept here for EXPORT_TTL, for that user only, and fetched by
//!   mcp-site's `load_from_vm` at `GET /internal/export/<id>` (key + the
//!   same user in `X-Wgd-User`).
//! - `vm_import_site`: the site (or a proposal) from mcp-site's
//!   `GET /internal/site.tgz`, unpacked in the VM.

use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
};
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// At most, compressed, either way (it crosses the browser and the bridge).
pub const MAX_TGZ: usize = 5 * 1024 * 1024;
const EXPORT_TTL: Duration = Duration::from_secs(30 * 60);
const PER_USER: usize = 5;

struct Export {
    login: String,
    bytes: Vec<u8>,
    at: Instant,
}

#[derive(Default)]
pub struct Exports {
    all: Mutex<HashMap<String, Export>>,
}

impl Exports {
    /// Keep an archive for this user; returns its id.
    pub fn put(&self, login: &str, bytes: Vec<u8>) -> String {
        let mut all = self.all.lock().unwrap_or_else(|e| e.into_inner());
        all.retain(|_, e| e.at.elapsed() < EXPORT_TTL);
        // The user's oldest go first.
        loop {
            let mine: Vec<(String, Instant)> = all.iter().filter(|(_, e)| e.login == login).map(|(k, e)| (k.clone(), e.at)).collect();
            if mine.len() < PER_USER {
                break;
            }
            if let Some((k, _)) = mine.into_iter().min_by_key(|(_, at)| *at) {
                all.remove(&k);
            }
        }
        let id = random_id();
        all.insert(id.clone(), Export { login: login.to_string(), bytes, at: Instant::now() });
        id
    }
    fn get(&self, id: &str, login: &str) -> Option<Vec<u8>> {
        let all = self.all.lock().unwrap_or_else(|e| e.into_inner());
        all.get(id).filter(|e| e.login == login && e.at.elapsed() < EXPORT_TTL).map(|e| e.bytes.clone())
    }
}

fn random_id() -> String {
    use std::io::Read;
    let mut b = [0u8; 12];
    std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut b)).expect("/dev/urandom");
    hex::encode(b)
}

fn key() -> Option<String> {
    std::env::var("INTERNAL_KEY").ok().filter(|k| k.len() >= 32)
}

fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// mcp-site fetches an export, as the user who made it.
pub async fn export(State(st): State<super::AppState>, Path(id): Path<String>, headers: HeaderMap) -> Response {
    let got = headers.get("x-wgd-internal-key").and_then(|v| v.to_str().ok()).unwrap_or("");
    if !key().is_some_and(|k| same(got, &k)) {
        return (StatusCode::FORBIDDEN, "internal only").into_response();
    }
    let login = headers.get("x-wgd-user").and_then(|v| v.to_str().ok()).unwrap_or("");
    match st.exports.get(&id, login) {
        Some(bytes) => ([(header::CONTENT_TYPE, "application/gzip")], bytes).into_response(),
        None => (StatusCode::NOT_FOUND, "unknown or expired export (they last 30 minutes, for the user who made them): run vm_export_tar again").into_response(),
    }
}

/// The site (main, or a proposal) as a .tar.gz, from mcp-site.
pub async fn site_tgz(login: &str, proposal: Option<&str>) -> Result<Vec<u8>, String> {
    let Some(k) = key() else {
        return Err("the site cannot be loaded here (no internal key on this stack): ask the operator".into());
    };
    let base = std::env::var("SITE_MCP_URL").unwrap_or_else(|_| "http://mcp-site:8000".into());
    let http = reqwest::Client::builder().timeout(Duration::from_secs(120)).build().map_err(|e| e.to_string())?;
    let r = http
        .get(format!("{}/internal/site.tgz", base.trim_end_matches('/')))
        .query(&[("proposal", proposal.unwrap_or("main"))])
        .header("x-wgd-internal-key", k)
        .header("x-wgd-user", login)
        .send()
        .await
        .map_err(|e| format!("the site server cannot be reached: {}", e.without_url()))?;
    let status = r.status();
    let body = r.bytes().await.map_err(|e| e.without_url().to_string())?;
    if !status.is_success() {
        return Err(String::from_utf8_lossy(&body).trim().to_string());
    }
    Ok(body.to_vec())
}

/// Files in a .tar.gz (and their total size), or why it is not one.
pub fn summary(tgz: &[u8]) -> Result<(usize, u64), String> {
    let mut ar = tar::Archive::new(flate2::read::GzDecoder::new(tgz));
    let (mut n, mut size) = (0, 0);
    for e in ar.entries().map_err(|e| format!("not a .tar.gz: {e}"))? {
        let e = e.map_err(|e| format!("damaged archive: {e}"))?;
        if e.header().entry_type().is_file() {
            n += 1;
            size += e.size();
        }
    }
    Ok((n, size))
}
