//! wgd-shot — the server's page renderer (issue #3): a PNG of a page of one
//! of a team's live sites, as a visitor's browser shows it (JavaScript on),
//! for that team's mcp-site (`page_screenshot`). One per server, beside
//! wgd-auth (stack/auth/compose.yml, profile `shot`), joined to the network
//! of each team that has the module (customer.toml [modules] shot) at
//! <net>.252 (cp/src/shot.rs).
//!
//! Heavy only while it works: this process is small; Chromium (headless) is
//! started for one page and killed right after (its whole process group),
//! one page at a time (the others wait, then 503), within SHOT_TIMEOUT and
//! the container's memory cap. Each page gets a new empty profile (no
//! cookies, no storage, no cache kept), removed after.
//!
//! Only the team's sites: POST /shot with `Authorization: Bearer <the
//! team's key>` (SHA-256 in SHOT_CONFIG, re-read on each request:
//! {"teams": {"<id>": {"key_sha256": "…", "hosts": ["<id>.<domain>", …]}}})
//! and {url, width, height}; the URL must be https://<one of its hosts>/….
//! Chromium goes out only through a proxy in this process (127.0.0.1, a
//! port per page, loopback not bypassed): it opens tunnels (CONNECT) to the
//! team's hosts on 443 only and refuses everything else (other hosts, IP
//! addresses, plain HTTP), so a site's scripts reach nothing but the team's
//! sites, never the networks this container is on. What was refused comes
//! back in `x-shot-notes`. SHOT_CONNECT (host:port, optional) connects there
//! for every allowed host instead of resolving it (as mcp-site's
//! SITE_CONNECT); SHOT_INSECURE_TLS=1 (tests only) accepts any certificate.

use anyhow::{Context, Result, anyhow, bail};
use axum::{
    Json, Router,
    extract::State,
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Semaphore;

/// The viewport a caller may ask for.
pub const WIDTH: (u32, u32) = (320, 1920);
pub const HEIGHT: (u32, u32) = (200, 2400);
/// How long a page waits for the one being rendered.
const QUEUE_WAIT: Duration = Duration::from_secs(60);
/// What a PNG may weigh at most (a 1920 x 2400 page is far below).
const MAX_PNG: u64 = 20 << 20;

#[derive(Deserialize, Default)]
struct Config {
    #[serde(default)]
    teams: HashMap<String, Team>,
}

#[derive(Deserialize, Clone)]
struct Team {
    key_sha256: String,
    #[serde(default)]
    hosts: Vec<String>,
}

#[derive(Clone)]
struct App {
    one: Arc<Semaphore>,
    chromium: String,
    connect: Option<String>,
    timeout: Duration,
    budget_ms: u64,
    insecure: bool,
    no_sandbox: bool,
}

fn config_file() -> String {
    std::env::var("SHOT_CONFIG").unwrap_or_else(|_| "/etc/wgd-shot/config.json".into())
}

/// The team whose key this is (fail closed: no file, bad file, no match).
fn team_of(headers: &HeaderMap) -> Option<(String, Team)> {
    let bearer = headers.get(header::AUTHORIZATION)?.to_str().ok()?.strip_prefix("Bearer ")?.trim();
    if bearer.is_empty() {
        return None;
    }
    let digest = hex::encode(Sha256::digest(bearer.as_bytes()));
    let cfg: Config = std::fs::read_to_string(config_file()).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    cfg.teams.into_iter().find(|(_, t)| !t.key_sha256.is_empty() && t.key_sha256.eq_ignore_ascii_case(&digest))
}

/// The host of an https URL on the default port, lowercase; anything else
/// (another scheme or port, user info, odd characters) is refused.
pub fn https_host(url: &str) -> Result<String> {
    let rest = url.strip_prefix("https://").ok_or_else(|| anyhow!("only https:// addresses"))?;
    if url.len() > 2048 || url.chars().any(|c| !c.is_ascii() || c.is_ascii_control() || c == ' ' || c == '\\') {
        bail!("bad address");
    }
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let auth = &rest[..end];
    let host = match auth.rsplit_once(':') {
        Some((h, "443")) => h,
        Some(_) => bail!("only the default port"),
        None => auth,
    };
    let host = host.to_ascii_lowercase();
    if host.is_empty() || !host.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-') || host.starts_with('.') || host.ends_with('.') {
        bail!("bad host `{host}`");
    }
    Ok(host)
}

#[derive(Deserialize)]
struct ShotReq {
    url: String,
    #[serde(default = "default_width")]
    width: u32,
    #[serde(default = "default_height")]
    height: u32,
}
fn default_width() -> u32 {
    1280
}
fn default_height() -> u32 {
    800
}

fn err(code: StatusCode, msg: impl Into<String>) -> Response {
    (code, msg.into()).into_response()
}

async fn shot(State(app): State<App>, headers: HeaderMap, Json(r): Json<ShotReq>) -> Response {
    let Some((id, team)) = team_of(&headers) else {
        tracing::warn!("rejected an unknown key");
        return err(StatusCode::UNAUTHORIZED, "unknown key");
    };
    let host = match https_host(&r.url) {
        Ok(h) => h,
        Err(e) => return err(StatusCode::BAD_REQUEST, format!("{e}")),
    };
    let hosts: HashSet<String> = team.hosts.iter().map(|h| h.trim().to_ascii_lowercase()).filter(|h| !h.is_empty()).collect();
    if !hosts.contains(&host) {
        tracing::warn!(team = %id, %host, "not one of the team's sites");
        return err(StatusCode::FORBIDDEN, format!("{host} is not one of the team's sites"));
    }
    if !(WIDTH.0..=WIDTH.1).contains(&r.width) || !(HEIGHT.0..=HEIGHT.1).contains(&r.height) {
        return err(StatusCode::BAD_REQUEST, format!("width {}..{}, height {}..{}", WIDTH.0, WIDTH.1, HEIGHT.0, HEIGHT.1));
    }
    let Ok(Ok(_permit)) = tokio::time::timeout(QUEUE_WAIT, app.one.clone().acquire_owned()).await else {
        return err(StatusCode::SERVICE_UNAVAILABLE, "the renderer is busy with other pages: try again in a minute");
    };
    let t0 = Instant::now();
    match render(&app, &r.url, r.width, r.height, hosts).await {
        Ok((png, notes)) => {
            tracing::info!(team = %id, url = %r.url, width = r.width, height = r.height, bytes = png.len(), ms = t0.elapsed().as_millis() as u64, "shot");
            let notes: String = notes.join(", ").chars().filter(|c| c.is_ascii_graphic() || *c == ' ').take(1000).collect();
            ([(header::CONTENT_TYPE, "image/png".to_string()), (header::HeaderName::from_static("x-shot-notes"), notes)], png).into_response()
        }
        Err(e) => {
            tracing::warn!(team = %id, url = %r.url, "shot failed: {e:#}");
            let code = if format!("{e}").contains("timed out") { StatusCode::GATEWAY_TIMEOUT } else { StatusCode::INTERNAL_SERVER_ERROR };
            err(code, format!("{e:#}"))
        }
    }
}

fn random_hex(n: usize) -> String {
    use std::io::Read;
    let mut b = vec![0u8; n];
    std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut b)).expect("/dev/urandom");
    hex::encode(b)
}

/// What the proxy saw: hosts refused, hosts it could not reach.
#[derive(Default)]
struct Seen {
    refused: BTreeSet<String>,
    unreachable: BTreeSet<String>,
}

/// One page: the proxy, Chromium with a new profile, the PNG.
async fn render(app: &App, url: &str, w: u32, h: u32, hosts: HashSet<String>) -> Result<(Vec<u8>, Vec<String>)> {
    let dir = std::env::temp_dir().join(format!("wgd-shot-{}", random_hex(8)));
    std::fs::create_dir(&dir).context("temporary directory")?;
    let out = async {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let port = listener.local_addr()?.port();
        let seen = Arc::new(Mutex::new(Seen::default()));
        let proxy = tokio::spawn(serve_proxy(listener, Arc::new(hosts), app.connect.clone(), seen.clone()));
        let png = dir.join("page.png");
        let res = run_chromium(app, url, w, h, port, &dir, &png).await;
        proxy.abort();
        res?;
        let meta = std::fs::metadata(&png).context("Chromium wrote no image")?;
        if meta.len() > MAX_PNG {
            bail!("image too large");
        }
        let bytes = std::fs::read(&png)?;
        if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            bail!("Chromium wrote no PNG");
        }
        let s = seen.lock().unwrap_or_else(|e| e.into_inner());
        let mut notes = Vec::new();
        if !s.unreachable.is_empty() {
            notes.push(format!("unreachable: {}", s.unreachable.iter().cloned().collect::<Vec<_>>().join(" ")));
        }
        if !s.refused.is_empty() {
            notes.push(format!("refused (not the team's sites): {}", s.refused.iter().take(20).cloned().collect::<Vec<_>>().join(" ")));
        }
        Ok((bytes, notes))
    }
    .await;
    let _ = std::fs::remove_dir_all(&dir);
    out
}

async fn run_chromium(app: &App, url: &str, w: u32, h: u32, port: u16, dir: &Path, png: &Path) -> Result<()> {
    let mut args: Vec<String> = vec![
        "--headless".into(),
        "--disable-gpu".into(),
        "--no-first-run".into(),
        "--no-default-browser-check".into(),
        "--incognito".into(),
        format!("--user-data-dir={}", dir.join("profile").display()),
        format!("--disk-cache-dir={}", dir.join("cache").display()),
        // Every request through the proxy, loopback included.
        format!("--proxy-server=http://127.0.0.1:{port}"),
        "--proxy-bypass-list=<-loopback>".into(),
        "--force-webrtc-ip-handling-policy=disable_non_proxied_udp".into(),
        "--disable-background-networking".into(),
        "--disable-component-update".into(),
        "--disable-sync".into(),
        "--disable-extensions".into(),
        "--disable-default-apps".into(),
        "--no-pings".into(),
        "--mute-audio".into(),
        "--disable-features=Translate,MediaRouter,DialMediaRouteProvider,OptimizationHints,OptimizationGuideModelDownloading,InterestFeedContentSuggestions,AutofillServerCommunication,CertificateTransparencyComponentUpdater,NetworkTimeServiceQuerying".into(),
        "--disable-client-side-phishing-detection".into(),
        "--disable-domain-reliability".into(),
        "--disable-breakpad".into(),
        "--metrics-recording-only".into(),
        "--no-service-autorun".into(),
        "--safebrowsing-disable-auto-update".into(),
        // Memory: one renderer, /tmp rather than a small /dev/shm.
        "--renderer-process-limit=1".into(),
        "--disable-dev-shm-usage".into(),
        "--js-flags=--max-old-space-size=256".into(),
        "--hide-scrollbars".into(),
        format!("--window-size={w},{h}"),
        // Scripts and timers run this long (virtual time) before the shot.
        format!("--virtual-time-budget={}", app.budget_ms),
        format!("--screenshot={}", png.display()),
    ];
    if app.no_sandbox {
        // In the container (no user namespaces): the container is the sandbox.
        args.push("--no-sandbox".into());
    }
    if app.insecure {
        args.push("--ignore-certificate-errors".into());
    }
    args.push(url.to_string());
    let mut cmd = tokio::process::Command::new(&app.chromium);
    cmd.args(&args)
        .env("HOME", dir)
        .env("XDG_CONFIG_HOME", dir.join("xdg"))
        .env("XDG_CACHE_HOME", dir.join("xdg"))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    // Its own process group: killed whole (renderer, GPU, zygote), always.
    cmd.as_std_mut().process_group(0);
    let mut child = cmd.spawn().with_context(|| format!("cannot start Chromium ({})", app.chromium))?;
    let pgid = child.id().map(|p| p as i32);
    let mut stderr = child.stderr.take();
    let err_text = tokio::spawn(async move {
        let mut s = Vec::new();
        if let Some(e) = stderr.as_mut() {
            let _ = e.take(64 * 1024).read_to_end(&mut s).await;
        }
        String::from_utf8_lossy(&s).into_owned()
    });
    let waited = tokio::time::timeout(app.timeout, child.wait()).await;
    if let Some(g) = pgid {
        // SAFETY: a signal to the process group made above.
        unsafe { libc::killpg(g, libc::SIGKILL) };
    }
    let _ = child.wait().await;
    let status = match waited {
        Ok(s) => s?,
        Err(_) => bail!("the page timed out ({} s)", app.timeout.as_secs()),
    };
    if !status.success() || !png.exists() {
        let e = err_text.await.unwrap_or_default();
        let last: Vec<&str> = e.lines().filter(|l| !l.contains("dbus")).rev().take(3).collect();
        bail!("Chromium failed ({status}): {}", last.into_iter().rev().collect::<Vec<_>>().join(" | "));
    }
    Ok(())
}

async fn serve_proxy(l: TcpListener, hosts: Arc<HashSet<String>>, connect: Option<String>, seen: Arc<Mutex<Seen>>) {
    let mut conns = tokio::task::JoinSet::new();
    while let Ok((s, _)) = l.accept().await {
        conns.spawn(tunnel(s, hosts.clone(), connect.clone(), seen.clone()));
    }
}

/// Hosts Chromium calls by itself (sign-in, time, updates), whatever the
/// flags: refused like any other, not listed in the notes.
const CHROMIUM_OWN: &[&str] = &[
    "accounts.google.com",
    "www.google.com",
    "clients1.google.com",
    "clients2.google.com",
    "update.googleapis.com",
    "optimizationguide-pa.googleapis.com",
    "content-autofill.googleapis.com",
    "safebrowsingohttpgateway.googleapis.com",
    "www.googleapis.com",
];

/// Is `target` (host:port of a CONNECT) one of the team's hosts on 443?
pub fn allowed(target: &str, hosts: &HashSet<String>) -> Option<String> {
    let (h, p) = target.rsplit_once(':')?;
    let h = h.to_ascii_lowercase();
    (p == "443" && hosts.contains(&h)).then_some(h)
}

async fn tunnel(mut s: TcpStream, hosts: Arc<HashSet<String>>, connect: Option<String>, seen: Arc<Mutex<Seen>>) {
    // The request head (CONNECT host:port HTTP/1.1 ... \r\n\r\n).
    let mut head = Vec::with_capacity(1024);
    let mut buf = [0u8; 1024];
    let end = loop {
        match tokio::time::timeout(Duration::from_secs(10), s.read(&mut buf)).await {
            Ok(Ok(n)) if n > 0 => head.extend_from_slice(&buf[..n]),
            _ => return,
        }
        if let Some(i) = head.windows(4).position(|w| w == b"\r\n\r\n") {
            break i + 4;
        }
        if head.len() > 16 * 1024 {
            return;
        }
    };
    let line = String::from_utf8_lossy(&head[..head.iter().position(|&b| b == b'\r').unwrap_or(0)]).into_owned();
    let mut parts = line.split(' ');
    let (method, target) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
    let ok = if method == "CONNECT" { allowed(target, &hosts) } else { None };
    tracing::debug!(%method, %target, allowed = ok.is_some(), "proxy");
    let Some(host) = ok else {
        // Shown to the model: the host only, cleaned.
        let who = if method == "CONNECT" { target.rsplit_once(':').map_or(target, |(h, _)| h) } else { target.split("://").nth(1).unwrap_or(target).split(['/', ':']).next().unwrap_or("") };
        let who: String = who.chars().filter(|c| c.is_ascii_alphanumeric() || ".-[]:".contains(*c)).take(80).collect();
        // Chromium's own calls (refused too) are not the page's.
        if !CHROMIUM_OWN.contains(&who.as_str()) {
            seen.lock().unwrap_or_else(|e| e.into_inner()).refused.insert(if method == "CONNECT" { who } else { format!("http://{who}") });
        }
        let _ = s.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
        return;
    };
    let to = connect.clone().unwrap_or_else(|| format!("{host}:443"));
    let up = match tokio::time::timeout(Duration::from_secs(10), TcpStream::connect(&to)).await {
        Ok(Ok(u)) => u,
        _ => {
            seen.lock().unwrap_or_else(|e| e.into_inner()).unreachable.insert(host);
            let _ = s.write_all(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
            return;
        }
    };
    let mut up = up;
    if s.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n").await.is_err() {
        return;
    }
    if head.len() > end && up.write_all(&head[end..]).await.is_err() {
        return;
    }
    let _ = tokio::io::copy_bidirectional(&mut s, &mut up).await;
}

fn env_flag(k: &str) -> bool {
    matches!(std::env::var(k).as_deref(), Ok("1" | "true" | "on" | "yes"))
}

#[tokio::main]
pub async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();
    let num = |k: &str, d: u64| std::env::var(k).ok().and_then(|v| v.parse::<u64>().ok()).unwrap_or(d);
    let app = App {
        one: Arc::new(Semaphore::new(1)),
        chromium: std::env::var("CHROMIUM").ok().filter(|c| !c.is_empty()).unwrap_or_else(|| "chromium".into()),
        connect: std::env::var("SHOT_CONNECT").ok().filter(|c| !c.is_empty()),
        timeout: Duration::from_secs(num("SHOT_TIMEOUT", 30)),
        budget_ms: num("SHOT_BUDGET_MS", 5000),
        insecure: env_flag("SHOT_INSECURE_TLS"),
        no_sandbox: env_flag("SHOT_NO_SANDBOX"),
    };
    if app.insecure {
        tracing::warn!("SHOT_INSECURE_TLS: any certificate accepted (tests only)");
    }
    let listen = std::env::var("LISTEN").unwrap_or_else(|_| "0.0.0.0:8000".into());
    let r = Router::new()
        .route("/health", get(|| async { "ok" }))
        .route("/shot", post(shot))
        .with_state(app);
    let l = TcpListener::bind(&listen).await?;
    tracing::info!("wgd-shot listening on http://{listen} (config {})", config_file());
    axum::serve(l, r).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts_of_urls() {
        assert_eq!(https_host("https://Atelier.desk.example/a/?b=1").unwrap(), "atelier.desk.example");
        assert_eq!(https_host("https://atelier.desk.example:443").unwrap(), "atelier.desk.example");
        for bad in ["http://a.example/", "https://a.example:8443/", "https://u@a.example/", "https://127.0.0.1:80/", "https://a .example/", "file:///etc/passwd", "https://[::1]/", "https:///x"] {
            assert!(https_host(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn tunnels_to_the_team_only() {
        let h: HashSet<String> = ["atelier.desk.example".to_string()].into();
        assert_eq!(allowed("Atelier.desk.example:443", &h).as_deref(), Some("atelier.desk.example"));
        for bad in ["atelier.desk.example:80", "atelier.desk.example:8443", "other.example:443", "127.0.0.1:443", "[::1]:443", "atelier.desk.example"] {
            assert!(allowed(bad, &h).is_none(), "{bad}");
        }
    }
}
