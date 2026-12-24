//! wgd-auth: the one sign-in of every customer's chat.
//!
//! Public, at AUTH_PUBLIC_URL (auth.<domain>): the sign-in page (one button
//! per OpenID Connect provider: Infomaniak, Google; and, for a team, its
//! own logins and passwords: bcrypt hashes from wgd, at most 5 failures per
//! account in 15 min, its login and email together), the provider's return, the user's teams, sign-out.
//! Its own session: cookie `wgd_sso`, host-only. Pages: ui/auth (SvelteKit,
//! web.rs) on a JSON API (api.rs).
//!
//! Each customer's gateway (Caddy) reaches it on the customer's Docker
//! network and sets X-Wgd-Customer (never the browser's):
//! - `/verify` (forward_auth, every signed-in request): the chat's own
//!   cookie `wgd_session` (host-only on chat-<id>), signed for this customer;
//!   the email must still be a user of the team (users file, re-read when it
//!   changes): 200 with X-Wgd-User (the login); else a page load goes to the
//!   sign-in, anything else gets 401.
//! - `/__wgd/auth/callback?ticket&rd`: the hand-off after a sign-in. The
//!   ticket (60 s, once) comes from `/go` on the sign-in's host: no cookie
//!   is shared between hosts (customers' sites run their own scripts on
//!   sibling hosts).
//! - `/__wgd/auth/logout`: the chat's cookie cleared, then the sign-in's.
//!
//! Env: AUTH_PUBLIC_URL, AUTH_KEY (hex, >= 32 bytes), AUTH_PROVIDERS (base64
//! of a JSON list {id, name, issuer, client_id, client_secret}),
//! AUTH_USERS_FILE (written by `wgd`: {customers: {<id>: {name, origin,
//! users: [{email, login, role, name, password_hash}]}}, superadmins}),
//! AUTH_BRAND (the assistant's name), AUTH_LISTEN, AUTH_UI_DIR (the built
//! pages); LLM_URL and LLM_ADMIN_KEY
//! (wgd-llm's admin API: credit and model on both pages); CP_URL
//! and CP_KEY (wgd-cp's API: members and BYOK on both pages).

mod api;
mod api_ops;
mod oidc;
mod revoked;
mod token;
mod web;

use anyhow::{Context, Result, bail};
use axum::Router;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;
use token::{Expiring, Signer, now, random};

const SSO_COOKIE: &str = "wgd_sso";
const STATE_COOKIE: &str = "wgd_oidc";
const HOST_COOKIE: &str = "wgd_session";
const SSO_TTL: u64 = 30 * 86400;
const HOST_TTL: u64 = 14 * 86400;
const TICKET_TTL: u64 = 60;
const STATE_TTL: u64 = 600;

// ---------- the team's users (written by wgd) ----------

#[derive(Deserialize, Default)]
struct UsersFile {
    #[serde(default)]
    customers: BTreeMap<String, Customer>,
    /// wagudesk's own operators (wagudesk.toml [auth] superadmins): every
    /// team on the home page, and the superadmin page (admin.rs).
    #[serde(default)]
    superadmins: Vec<String>,
}
#[derive(Deserialize)]
struct Customer {
    name: String,
    /// The chat's origin, e.g. https://chat-wagulu.desk.wagu.lu
    origin: String,
    #[serde(default)]
    users: Vec<Member>,
}
#[derive(Deserialize)]
struct Member {
    email: String,
    login: String,
    #[serde(default)]
    role: String,
    #[serde(default)]
    name: String,
    /// bcrypt; empty: no password sign-in for this user.
    #[serde(default)]
    password_hash: String,
}

struct Users {
    path: String,
    cache: Mutex<(Option<SystemTime>, Arc<UsersFile>)>,
}

impl Users {
    /// The file as it is now (read again when its mtime changes; a broken
    /// file keeps the last good one).
    fn get(&self) -> Arc<UsersFile> {
        let mtime = std::fs::metadata(&self.path).and_then(|m| m.modified()).ok();
        let mut c = self.cache.lock().unwrap();
        if mtime != c.0 {
            match std::fs::read(&self.path).map_err(anyhow::Error::from).and_then(|b| Ok(serde_json::from_slice::<UsersFile>(&b)?)) {
                Ok(f) => *c = (mtime, Arc::new(f)),
                Err(e) => tracing::warn!("users file {}: {e:#}", self.path),
            }
        }
        c.1.clone()
    }
}

impl UsersFile {
    fn is_superadmin(&self, email: &str) -> bool {
        self.superadmins.iter().any(|e| e.eq_ignore_ascii_case(email))
    }
    fn member(&self, customer: &str, email: &str) -> Option<&Member> {
        self.customers.get(customer)?.users.iter().find(|m| m.email.eq_ignore_ascii_case(email))
    }
    /// The customer whose chat is at this URL's origin, and the URL's path.
    fn by_url(&self, rd: &str) -> Option<(&str, &Customer, String)> {
        let u = url::Url::parse(rd).ok()?;
        let origin = u.origin().ascii_serialization();
        let (id, c) = self.customers.iter().find(|(_, c)| c.origin.trim_end_matches('/') == origin)?;
        let mut path = u.path().to_string();
        if let Some(q) = u.query() {
            path.push('?');
            path.push_str(q);
        }
        Some((id, c, path))
    }
}

// ---------- signed values ----------

#[derive(Serialize, Deserialize)]
struct Sso {
    e: String,
    n: String,
    /// Random: two sign-ins in the same second are two sessions, signed out
    /// one at a time (revoked.rs). Empty in cookies signed before it.
    #[serde(default)]
    j: String,
    exp: u64,
}
#[derive(Serialize, Deserialize)]
struct Ticket {
    c: String,
    e: String,
    j: String,
    exp: u64,
}
#[derive(Serialize, Deserialize)]
struct HostSession {
    c: String,
    e: String,
    /// As Sso's.
    #[serde(default)]
    j: String,
    exp: u64,
}
#[derive(Serialize, Deserialize)]
struct OidcState {
    p: String,
    s: String,
    v: String,
    rd: String,
    exp: u64,
}
macro_rules! expiring {
    ($($t:ty),*) => { $(impl Expiring for $t { fn exp(&self) -> u64 { self.exp } })* };
}
expiring!(Sso, Ticket, HostSession, OidcState);

// ---------- state ----------

struct App {
    public: String,
    secure: bool,
    brand: String,
    signer: Signer,
    providers: Vec<oidc::Provider>,
    users: Users,
    http: reqwest::Client,
    /// Tickets already used (jti -> exp): each works once.
    used: Mutex<HashMap<String, u64>>,
    /// Password failures per team/account (api.rs `fail_key`): (count, since).
    fails: Mutex<HashMap<String, (u32, u64)>>,
    /// bcrypt of a random string (cost as wgd's): checked when the login is
    /// unknown, so both cases take the same time.
    dummy: String,
    /// wgd-llm's admin API (LLM_URL, LLM_ADMIN_KEY): the superadmin page.
    llm: Option<(String, String)>,
    /// wgd-cp's API (CP_URL, CP_KEY): members and BYOK.
    cp: Option<(String, String)>,
    /// The pages (AUTH_UI_DIR).
    web: web::Web,
    /// Signed-out cookies, refused until they expire (AUTH_STATE_DIR).
    revoked: revoked::Revoked,
}
type St = State<Arc<App>>;

#[tokio::main]
pub async fn main() -> Result<()> {
    tracing_subscriber::fmt().with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into())).init();
    let env = |k: &str| std::env::var(k).with_context(|| format!("{k} not set"));
    let public = env("AUTH_PUBLIC_URL")?.trim_end_matches('/').to_string();
    let key = hex::decode(env("AUTH_KEY")?.trim()).context("AUTH_KEY: hex")?;
    if key.len() < 32 {
        bail!("AUTH_KEY: at least 32 bytes");
    }
    use base64::Engine;
    let providers: Vec<oidc::ProviderConfig> =
        serde_json::from_slice(&base64::engine::general_purpose::STANDARD.decode(env("AUTH_PROVIDERS")?.trim()).context("AUTH_PROVIDERS: base64")?)
            .context("AUTH_PROVIDERS: JSON")?;
    if providers.is_empty() {
        bail!("AUTH_PROVIDERS: no provider");
    }
    let app = Arc::new(App {
        secure: public.starts_with("https://"),
        public,
        brand: std::env::var("AUTH_BRAND").unwrap_or_else(|_| "Wagu".into()),
        signer: Signer::new(&key),
        providers: providers.into_iter().map(oidc::Provider::new).collect(),
        users: Users { path: std::env::var("AUTH_USERS_FILE").unwrap_or_else(|_| "/etc/wgd-auth/users.json".into()), cache: Mutex::new((None, Arc::default())) },
        http: reqwest::Client::builder().timeout(std::time::Duration::from_secs(15)).build()?,
        used: Mutex::new(HashMap::new()),
        fails: Mutex::new(HashMap::new()),
        dummy: bcrypt::hash(random(16), 11)?,
        llm: match (std::env::var("LLM_URL"), std::env::var("LLM_ADMIN_KEY")) {
            (Ok(u), Ok(k)) if !u.is_empty() && k.len() >= 32 => Some((u.trim_end_matches('/').to_string(), k)),
            _ => None,
        },
        cp: match (std::env::var("CP_URL"), std::env::var("CP_KEY")) {
            (Ok(u), Ok(k)) if !u.is_empty() && k.len() >= 32 => Some((u.trim_end_matches('/').to_string(), k)),
            _ => None,
        },
        web: web::Web::load(&std::env::var("AUTH_UI_DIR").unwrap_or_else(|_| "/usr/share/wgd-auth/ui".into())),
        revoked: revoked::Revoked::load(&std::env::var("AUTH_STATE_DIR").unwrap_or_else(|_| "/var/lib/wgd-auth".into())),
    });
    let n = app.users.get().customers.len();
    tracing::info!("{} provider(s), {n} customer(s), public {}", app.providers.len(), app.public);
    let router = Router::new()
        .route("/", get(home))
        .route("/login", get(login))
        .route("/admin", get(signed_in))
        .route("/team/{id}", get(signed_in))
        .route("/start/{provider}", get(start))
        .route("/callback/{provider}", get(callback))
        .route("/go", get(go))
        .route("/logout", get(logout))
        .route("/api/me", get(api::me))
        .route("/api/login", get(api::login))
        .route("/api/password", post(api::password))
        .route("/api/team/{id}", get(api::team))
        .route("/api/team/{id}/github/repos", get(api::github_repos))
        .route("/api/team/{id}/ai/models", get(api::ai_models))
        .route("/api/team/{id}/config", get(api::config::get))
        .route("/api/team/{id}/config/{section}", post(api::config::post))
        .route("/api/team/{id}/{*action}", post(api::team_act))
        .route("/github/callback", get(api::github_callback))
        .route("/api/admin", get(api::admin))
        .route("/api/admin/{action}", post(api::admin_act))
        .route("/api/ops/{id}/{what}", get(api_ops::get))
        .route("/health", get(|| async { "ok" }))
        .route("/health/cp", get(api::health_cp))
        .route("/verify", get(verify))
        .route("/__wgd/auth/callback", get(host_callback))
        .route("/__wgd/auth/logout", get(host_logout))
        .fallback(files)
        .with_state(app);
    let listen = std::env::var("AUTH_LISTEN").unwrap_or_else(|_| "0.0.0.0:8000".into());
    let l = tokio::net::TcpListener::bind(&listen).await?;
    tracing::info!("listening on {listen}");
    axum::serve(l, router).await?;
    Ok(())
}

// ---------- helpers ----------

fn cookie(h: &HeaderMap, name: &str) -> Option<String> {
    h.get_all(header::COOKIE).iter().filter_map(|v| v.to_str().ok()).flat_map(|v| v.split(';')).find_map(|kv| {
        let (k, v) = kv.trim().split_once('=')?;
        (k == name).then(|| v.to_string())
    })
}

fn set_cookie(name: &str, value: &str, path: &str, max_age: u64, secure: bool) -> HeaderValue {
    let sec = if secure { "; Secure" } else { "" };
    HeaderValue::from_str(&format!("{name}={value}; Path={path}; Max-Age={max_age}; HttpOnly; SameSite=Lax{sec}")).expect("cookie")
}

pub(crate) fn redirect(to: &str) -> Response {
    let mut r = StatusCode::FOUND.into_response();
    r.headers_mut().insert(header::LOCATION, HeaderValue::from_str(to).unwrap_or(HeaderValue::from_static("/")));
    r.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    r
}

fn enc(s: &str) -> String {
    url::form_urlencoded::byte_serialize(s.as_bytes()).collect()
}

fn session(app: &App, h: &HeaderMap) -> Option<Sso> {
    signed(app, h, SSO_COOKIE, "sso").map(|(s, _)| s)
}

/// A cookie's signed value, unless it was signed out (revoked.rs), with
/// the cookie itself.
fn signed<T: serde::de::DeserializeOwned + Expiring>(app: &App, h: &HeaderMap, name: &str, kind: &str) -> Option<(T, String)> {
    let c = cookie(h, name)?;
    let v = app.signer.verify(kind, &c)?;
    (!app.revoked.is_revoked(kind, &c)).then_some((v, c))
}

/// The chat's host name, for a team's tile.
fn host_of(origin: &str) -> String {
    url::Url::parse(origin).ok().and_then(|u| u.host_str().map(String::from)).unwrap_or_else(|| origin.to_string())
}

/// A first name for "Bonjour": the name's first word, else the email's local part.
fn first_name(s: &Sso) -> String {
    let n = s.n.split_whitespace().next().unwrap_or("");
    if !n.is_empty() {
        // "ESTEBAN" -> "Esteban"; "Marie-Ève" stays.
        if n.chars().any(|c| c.is_lowercase()) {
            return n.to_string();
        }
        let lower = n.to_lowercase();
        let mut c = lower.chars();
        return c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default();
    }
    let local = s.e.split('@').next().unwrap_or("");
    let mut c = local.split(['.', '_', '-']).next().unwrap_or(local).chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

#[derive(Deserialize)]
struct Rd {
    #[serde(default)]
    rd: String,
    #[serde(default)]
    error: String,
}

// ---------- the pages' shell (auth.<domain>) ----------
//
// The pages themselves are ui/auth (web.rs) with their data from api.rs.
// What must happen before a page shows stays here: no session, to the
// sign-in; signed in on the sign-in, straight on.

async fn home(State(app): St, h: HeaderMap) -> Response {
    if session(&app, &h).is_none() {
        return redirect("/login");
    }
    app.web.shell(StatusCode::OK)
}

/// The sign-in page. `error` (shown by the page): "1" (a provider), "down"
/// (with `p`: the provider did not answer).
async fn login(State(app): St, h: HeaderMap, Query(q): Query<Rd>) -> Response {
    let rd = if app.users.get().by_url(&q.rd).is_some() { q.rd.clone() } else { String::new() };
    if q.error.is_empty() && session(&app, &h).is_some() {
        return redirect(&if rd.is_empty() { "/".into() } else { format!("/go?rd={}", enc(&rd)) });
    }
    app.web.shell(StatusCode::OK)
}

/// The team page and the superadmin page: signed in first (the rights are
/// checked by their API).
async fn signed_in(State(app): St, h: HeaderMap) -> Response {
    if session(&app, &h).is_none() {
        return redirect("/login");
    }
    app.web.shell(StatusCode::OK)
}

async fn files(State(app): St, uri: Uri) -> Response {
    app.web.file(&uri)
}

#[derive(Serialize, Deserialize)]
struct FormToken {
    /// The team's chat origin the password form was made for.
    c: String,
    exp: u64,
}
expiring!(FormToken);

const MAX_FAILS: u32 = 5;
const FAIL_WINDOW: u64 = 15 * 60;

async fn start(State(app): St, Path(pid): Path<String>, Query(q): Query<Rd>) -> Response {
    let rd = if app.users.get().by_url(&q.rd).is_some() { q.rd } else { String::new() };
    let Some(p) = app.providers.iter().find(|p| p.cfg.id == pid) else { return redirect(&format!("/login?rd={}&error=1", enc(&rd))) };
    let st = OidcState { p: pid.clone(), s: random(24), v: random(48), rd: rd.clone(), exp: now() + STATE_TTL };
    let redirect_uri = format!("{}/callback/{pid}", app.public);
    match p.authorize_url(&app.http, &redirect_uri, &st.s, &st.v, &random(16)).await {
        Ok(to) => {
            let mut r = redirect(&to);
            r.headers_mut().append(header::SET_COOKIE, set_cookie(STATE_COOKIE, &app.signer.sign("state", &st), "/callback", STATE_TTL, app.secure));
            r
        }
        Err(e) => {
            tracing::error!("{pid}: {e:#}");
            redirect(&format!("/login?rd={}&error=down&p={}", enc(&rd), enc(&pid)))
        }
    }
}

#[derive(Deserialize)]
struct Cb {
    #[serde(default)]
    code: String,
    #[serde(default)]
    state: String,
    #[serde(default)]
    error: String,
}

async fn callback(State(app): St, Path(pid): Path<String>, h: HeaderMap, Query(q): Query<Cb>) -> Response {
    let st: Option<OidcState> = cookie(&h, STATE_COOKIE).and_then(|c| app.signer.verify("state", &c));
    let clear = set_cookie(STATE_COOKIE, "", "/callback", 0, app.secure);
    let back = st.as_ref().map(|s| s.rd.clone()).unwrap_or_default();
    let fail = |why: &str| {
        tracing::warn!("callback {pid}: {why}");
        let to = if back.is_empty() { "/login?error=1".to_string() } else { format!("/login?rd={}&error=1", enc(&back)) };
        let mut r = redirect(&to);
        r.headers_mut().append(header::SET_COOKIE, clear.clone());
        r
    };
    let Some(st) = st else { return fail("no or expired state cookie") };
    if st.p != pid || st.s != q.state {
        return fail("state mismatch");
    }
    if !q.error.is_empty() || q.code.is_empty() {
        return fail(&format!("provider error {:?}", q.error));
    }
    let Some(p) = app.providers.iter().find(|p| p.cfg.id == pid) else { return fail("unknown provider") };
    let user = match p.user(&app.http, &format!("{}/callback/{pid}", app.public), &q.code, &st.v).await {
        Ok(u) => u,
        Err(e) => return fail(&format!("{e:#}")),
    };
    tracing::info!("signed in: {} ({pid})", user.email);
    let sso = Sso { e: user.email, n: user.name, j: random(9), exp: now() + SSO_TTL };
    let mut r = redirect(&if st.rd.is_empty() { "/".into() } else { format!("/go?rd={}", enc(&st.rd)) });
    r.headers_mut().append(header::SET_COOKIE, set_cookie(SSO_COOKIE, &app.signer.sign("sso", &sso), "/", SSO_TTL, app.secure));
    r.headers_mut().append(header::SET_COOKIE, clear);
    r
}

/// Signed in here: back to the chat with a ticket, if this person is on its team.

/// Signed in here: back to the chat with a ticket, if this person is on its
/// team (else the page says so: "Pas d'accès").
async fn go(State(app): St, h: HeaderMap, Query(q): Query<Rd>) -> Response {
    let Some(s) = session(&app, &h) else { return redirect(&format!("/login?rd={}", enc(&q.rd))) };
    let users = app.users.get();
    let Some((id, c, path)) = users.by_url(&q.rd) else { return redirect("/") };
    if users.member(id, &s.e).is_none() {
        tracing::info!("refused: {} is not on {id}", s.e);
        return app.web.shell(StatusCode::FORBIDDEN);
    }
    let t = Ticket { c: id.to_string(), e: s.e, j: random(16), exp: now() + TICKET_TTL };
    let path = if path.starts_with('/') && !path.starts_with("//") && !path.starts_with("/__wgd/auth/") { path } else { "/".into() };
    redirect(&format!("{}/__wgd/auth/callback?ticket={}&rd={}", c.origin.trim_end_matches('/'), enc(&app.signer.sign("ticket", &t)), enc(&path)))
}

#[derive(Deserialize)]
struct LogoutQ {
    #[serde(default)]
    rd: String,
    /// "Utiliser un autre compte": straight back to the sign-in.
    #[serde(default)]
    switch: String,
}

/// Signed out; the page says so (or, to switch accounts, the sign-in).
async fn logout(State(app): St, h: HeaderMap, Query(q): Query<LogoutQ>) -> Response {
    // This sign-in no longer works, even from a copy of the cookie.
    if let Some((s, c)) = signed::<Sso>(&app, &h, SSO_COOKIE, "sso") {
        app.revoked.revoke("sso", &c, s.exp);
        tracing::info!("signed out: {}", s.e);
    }
    let mut r = if q.switch.is_empty() {
        app.web.shell(StatusCode::OK)
    } else if app.users.get().by_url(&q.rd).is_some() {
        redirect(&format!("/login?rd={}", enc(&q.rd)))
    } else {
        redirect("/login")
    };
    r.headers_mut().append(header::SET_COOKIE, set_cookie(SSO_COOKIE, "", "/", 0, app.secure));
    r
}

// ---------- from a gateway (X-Wgd-Customer) ----------

fn customer(h: &HeaderMap) -> Option<String> {
    h.get("x-wgd-customer").and_then(|v| v.to_str().ok()).filter(|s| !s.is_empty()).map(String::from)
}

async fn verify(State(app): St, h: HeaderMap) -> Response {
    let Some(cid) = customer(&h) else { return (StatusCode::BAD_REQUEST, "no customer").into_response() };
    let users = app.users.get();
    let Some(c) = users.customers.get(&cid) else { return (StatusCode::FORBIDDEN, "unknown customer").into_response() };
    let ok = signed::<HostSession>(&app, &h, HOST_COOKIE, "host")
        .map(|(s, _)| s)
        .filter(|s| s.c == cid)
        .and_then(|s| users.member(&cid, &s.e));
    if let Some(m) = ok {
        let mut r = StatusCode::OK.into_response();
        if let Ok(v) = HeaderValue::from_str(&m.login) {
            r.headers_mut().insert("X-Wgd-User", v);
        }
        if let Ok(v) = HeaderValue::from_str(&m.role) {
            r.headers_mut().insert("X-Wgd-Role", v);
        }
        return r;
    }
    // A page load goes to the sign-in; scripts' requests get a 401.
    let get = h.get("x-forwarded-method").and_then(|v| v.to_str().ok()).unwrap_or("GET") == "GET";
    let html = h.get(header::ACCEPT).and_then(|v| v.to_str().ok()).is_some_and(|a| a.contains("text/html"));
    if get && html {
        let uri = h.get("x-forwarded-uri").and_then(|v| v.to_str().ok()).filter(|u| u.starts_with('/') && !u.starts_with("//")).unwrap_or("/");
        let rd = format!("{}{uri}", c.origin.trim_end_matches('/'));
        return redirect(&format!("{}/login?rd={}", app.public, enc(&rd)));
    }
    let mut r = (StatusCode::UNAUTHORIZED, "sign-in required").into_response();
    r.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    r
}

#[derive(Deserialize)]
struct HostCb {
    #[serde(default)]
    ticket: String,
    #[serde(default)]
    rd: String,
}

async fn host_callback(State(app): St, h: HeaderMap, Query(q): Query<HostCb>) -> Response {
    let Some(cid) = customer(&h) else { return (StatusCode::BAD_REQUEST, "no customer").into_response() };
    let users = app.users.get();
    let Some(c) = users.customers.get(&cid) else { return (StatusCode::FORBIDDEN, "unknown customer").into_response() };
    let t = app.signer.verify::<Ticket>("ticket", &q.ticket).filter(|t| t.c == cid);
    let fresh = t.as_ref().is_some_and(|t| {
        let mut used = app.used.lock().unwrap();
        let n = now();
        used.retain(|_, exp| *exp > n);
        used.insert(t.j.clone(), t.exp).is_none()
    });
    let Some(t) = t.filter(|_| fresh) else {
        tracing::warn!("{cid}: bad, expired or reused ticket");
        return redirect(&format!("{}/login?rd={}", app.public, enc(&format!("{}/", c.origin.trim_end_matches('/')))));
    };
    if users.member(&cid, &t.e).is_none() {
        return redirect(&format!("{}/go?rd={}", app.public, enc(&format!("{}/", c.origin.trim_end_matches('/')))));
    }
    let s = HostSession { c: cid, e: t.e, j: random(9), exp: now() + HOST_TTL };
    let path = if q.rd.starts_with('/') && !q.rd.starts_with("//") && !q.rd.starts_with("/\\") { q.rd } else { "/".into() };
    let mut r = redirect(&path);
    r.headers_mut().append(header::SET_COOKIE, set_cookie(HOST_COOKIE, &app.signer.sign("host", &s), "/", HOST_TTL, c.origin.starts_with("https://")));
    r
}

async fn host_logout(State(app): St, h: HeaderMap) -> Response {
    let users = app.users.get();
    let origin = customer(&h).and_then(|id| users.customers.get(&id)).map(|c| c.origin.trim_end_matches('/').to_string());
    let rd = origin.as_deref().map(|o| format!("?rd={}", enc(&format!("{o}/")))).unwrap_or_default();
    // The chat's session no longer works, even from a copy of the cookie;
    // then the sign-in's own (`/logout`).
    if let Some((s, c)) = signed::<HostSession>(&app, &h, HOST_COOKIE, "host") {
        app.revoked.revoke("host", &c, s.exp);
        tracing::info!("signed out of {}: {}", s.c, s.e);
    }
    let mut r = redirect(&format!("{}/logout{rd}", app.public));
    r.headers_mut().append(header::SET_COOKIE, set_cookie(HOST_COOKIE, "", "/", 0, origin.is_some_and(|o| o.starts_with("https://"))));
    r
}
