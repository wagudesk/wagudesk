//! wgd-auth: the one sign-in of every customer's chat.
//!
//! Public, at AUTH_PUBLIC_URL (auth.<domain>): the sign-in page (one button
//! per OpenID Connect provider: Infomaniak, Google; and, for a team, its
//! own logins and passwords: bcrypt hashes from wgd, at most 5 failures per
//! login in 15 min), the provider's return, the user's teams, sign-out.
//! Its own session: cookie `wgd_sso`, host-only. Pages: ui.rs.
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
//! AUTH_BRAND (the assistant's name), AUTH_LISTEN; LLM_URL and LLM_ADMIN_KEY
//! (wgd-llm's admin API, for the superadmin page `/admin`: admin.rs); CP_URL
//! and CP_KEY (wgd-cp's API: members and BYOK on both pages, manage.rs).

mod admin;
mod manage;
mod team;
mod oidc;
mod token;
mod ui;

use anyhow::{Context, Result, bail};
use axum::Router;
use axum::extract::{Form, Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;
use token::{Expiring, Signer, now, random};
use ui::esc;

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
    /// Password failures per team/login: (count, since).
    fails: Mutex<HashMap<String, (u32, u64)>>,
    /// bcrypt of a random string (cost as wgd's): checked when the login is
    /// unknown, so both cases take the same time.
    dummy: String,
    /// wgd-llm's admin API (LLM_URL, LLM_ADMIN_KEY): the superadmin page.
    llm: Option<(String, String)>,
    /// wgd-cp's API (CP_URL, CP_KEY): members and BYOK (manage.rs).
    cp: Option<(String, String)>,
}
type St = State<Arc<App>>;

#[tokio::main]
async fn main() -> Result<()> {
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
    });
    let n = app.users.get().customers.len();
    tracing::info!("{} provider(s), {n} customer(s), public {}", app.providers.len(), app.public);
    let router = Router::new()
        .route("/", get(home))
        .route("/login", get(login))
        .route("/password", post(password))
        .route("/assets/{name}", get(assets))
        .route("/start/{provider}", get(start))
        .route("/callback/{provider}", get(callback))
        .route("/go", get(go))
        .route("/logout", get(logout))
        .route("/admin", get(admin::page))
        .route("/admin/credit", post(admin::credit))
        .route("/admin/model", post(admin::model))
        .route("/team/{id}", get(team::page))
        .route("/team/{id}/buy", post(team::buy))
        .route("/team/{id}/model", post(team::model))
        .route("/team/{id}/members", post(manage::add))
        .route("/team/{id}/members/remove", post(manage::remove))
        .route("/team/{id}/members/role", post(manage::role))
        .route("/team/{id}/byok", post(manage::byok))
        .route("/team/{id}/byok/remove", post(manage::byok_remove))
        .route("/health", get(|| async { "ok" }))
        .route("/verify", get(verify))
        .route("/__wgd/auth/callback", get(host_callback))
        .route("/__wgd/auth/logout", get(host_logout))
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

fn redirect(to: &str) -> Response {
    let mut r = StatusCode::FOUND.into_response();
    r.headers_mut().insert(header::LOCATION, HeaderValue::from_str(to).unwrap_or(HeaderValue::from_static("/")));
    r.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    r
}

fn enc(s: &str) -> String {
    url::form_urlencoded::byte_serialize(s.as_bytes()).collect()
}

fn session(app: &App, h: &HeaderMap) -> Option<Sso> {
    app.signer.verify("sso", &cookie(h, SSO_COOKIE)?)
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

// ---------- public pages (auth.<domain>) ----------

async fn assets(Path(name): Path<String>) -> Response {
    ui::asset(&name)
}

async fn home(State(app): St, h: HeaderMap) -> Response {
    let Some(s) = session(&app, &h) else { return redirect("/login") };
    let users = app.users.get();
    let superadmin = users.is_superadmin(&s.e);
    let mine = |c: &Customer| c.users.iter().any(|m| m.email.eq_ignore_ascii_case(&s.e));
    let teams: Vec<_> = users.customers.values().filter(|c| mine(c)).collect();
    let mut card = format!("<h1>Bonjour {}</h1>", esc(&first_name(&s)));
    if teams.is_empty() {
        card.push_str("<p class=\"lede\">Ce compte n'est encore dans aucune équipe.</p>");
        card.push_str(&ui::account(&s.n, &s.e));
        card.push_str("<p class=\"lede\" style=\"margin:0\">Demandez à l'administrateur de votre équipe de vous ajouter avec cette adresse e-mail.</p>");
    } else {
        card.push_str(&format!("<p class=\"lede\">Où voulez-vous retrouver {} ?</p><div class=\"teams\">", esc(&app.brand)));
        for c in &teams {
            let o = c.origin.trim_end_matches('/');
            card.push_str(&ui::team_link(&format!("{o}/"), &c.name, &host_of(o), false));
        }
        card.push_str("</div>");
        // The teams this account manages: their team page.
        let managed: Vec<_> = users
            .customers
            .iter()
            .filter(|(_, c)| c.users.iter().any(|m| m.role == "admin" && m.email.eq_ignore_ascii_case(&s.e)))
            .collect();
        if !managed.is_empty() {
            card.push_str("<div class=\"section\">Administration de l'équipe</div><div class=\"teams\">");
            for (id, c) in managed {
                card.push_str(&ui::manage_link(id, &c.name));
            }
            card.push_str("</div>");
        }
    }
    // Superadmin: every team (a team's chat still needs an account there).
    if superadmin {
        let others: Vec<_> = users.customers.values().filter(|c| !mine(c)).collect();
        card.push_str("<div class=\"section\">Toutes les équipes <span class=\"badge\">Superadmin</span></div><div class=\"teams\">");
        card.push_str(&ui::admin_link(users.customers.len()));
        if others.is_empty() {
            card.push_str("<p class=\"lede\" style=\"margin:0\">Aucune autre équipe.</p>");
        }
        for c in others {
            let o = c.origin.trim_end_matches('/');
            card.push_str(&ui::team_link(&format!("{o}/"), &c.name, "Pas de compte dans cette équipe", true));
        }
        card.push_str("</div>");
    }
    let foot = format!("<p class=\"foot\">Connecté·e : {} · <a href=\"/logout\">Se déconnecter</a></p>", esc(&s.e));
    ui::page(StatusCode::OK, "Vos espaces", &card, &foot)
}

/// The sign-in page. `error`: "1" (a provider), "password", "throttled".
async fn login(State(app): St, h: HeaderMap, Query(q): Query<Rd>) -> Response {
    let users = app.users.get();
    let target = users.by_url(&q.rd);
    let rd = if target.is_some() { q.rd.clone() } else { String::new() };
    if q.error.is_empty() && session(&app, &h).is_some() {
        return redirect(&if rd.is_empty() { "/".into() } else { format!("/go?rd={}", enc(&rd)) });
    }
    login_page(&app, target.map(|(id, c, _)| (id, c)), &rd, &q.error, "")
}

fn login_page(app: &App, team: Option<(&str, &Customer)>, rd: &str, error: &str, typed_login: &str) -> Response {
    let mut card = String::from("<h1>Connexion</h1>");
    match team {
        Some((_, c)) => card.push_str(&format!("<p class=\"lede\">Accédez à l'espace de <span class=\"team\">{}</span></p>", esc(&c.name))),
        None => card.push_str("<p class=\"lede\">Accédez à l'espace de votre équipe.</p>"),
    }
    match error {
        "" => {}
        "password" => card.push_str(&ui::alert("Identifiant ou mot de passe incorrect.")),
        "throttled" => card.push_str(&ui::alert("Trop d'essais pour cet identifiant. Réessayez dans quelques minutes.")),
        _ => card.push_str(&ui::alert("La connexion n'a pas abouti. Réessayez ; si le problème continue, prévenez l'administrateur de votre équipe.")),
    }
    card.push_str("<div class=\"stack\">");
    for (i, p) in app.providers.iter().enumerate() {
        card.push_str(&format!(
            "<a class=\"btn{}\" href=\"/start/{}?rd={}\">{}<span>Continuer avec {}</span></a>",
            if i == 0 { " primary" } else { "" },
            esc(&p.cfg.id),
            esc(&enc(rd)),
            ui::provider_mark(&p.cfg.id),
            esc(&p.cfg.name)
        ));
    }
    card.push_str("</div>");
    // The team's own logins and passwords (only for a given team: logins are per team).
    if let Some((_, c)) = team.filter(|(_, c)| c.users.iter().any(|m| !m.password_hash.is_empty())) {
        let open = matches!(error, "password" | "throttled");
        let form = app.signer.sign("form", &FormToken { c: c.origin.clone(), exp: now() + STATE_TTL });
        card.push_str(&format!(
            r#"<div class="divider">ou</div><details{open}><summary>Identifiant et mot de passe {chev}</summary>
<form method="post" action="/password"><input type="hidden" name="rd" value="{rd}"><input type="hidden" name="t" value="{form}">
<label>Identifiant<input name="login" autocomplete="username" autocapitalize="none" spellcheck="false" required value="{login}"{focus}></label>
<label>Mot de passe<input name="password" type="password" autocomplete="current-password" required{focus_pw}></label>
<button class="btn ink" type="submit">Se connecter</button></form></details>"#,
            open = if open { " open" } else { "" },
            chev = ui::ICON_CHEVRON,
            rd = esc(rd),
            form = esc(&form),
            login = esc(typed_login),
            focus = if open && typed_login.is_empty() { " autofocus" } else { "" },
            focus_pw = if open && !typed_login.is_empty() { " autofocus" } else { "" },
        ));
    }
    let foot = "<p class=\"note\">Seuls votre nom et votre e-mail sont utilisés.</p>";
    let status = if error.is_empty() { StatusCode::OK } else { StatusCode::UNAUTHORIZED };
    // The password form ends on the team's chat (redirects after the submit).
    let form_to = team.map(|(_, c)| c.origin.trim_end_matches('/').to_string()).unwrap_or_default();
    ui::page_to(status, "Connexion", &card, foot, &form_to)
}

#[derive(Serialize, Deserialize)]
struct FormToken {
    /// The team's chat origin the form was made for.
    c: String,
    exp: u64,
}
expiring!(FormToken);

#[derive(Deserialize)]
struct PasswordForm {
    #[serde(default)]
    rd: String,
    #[serde(default)]
    t: String,
    #[serde(default)]
    login: String,
    #[serde(default)]
    password: String,
}

const MAX_FAILS: u32 = 5;
const FAIL_WINDOW: u64 = 15 * 60;

/// The team's login (or email) and password (bcrypt, from wgd): signed in
/// here, then back to the chat like after a provider. 5 failures for a
/// login within 15 minutes: refused until the window ends.
async fn password(State(app): St, Form(f): Form<PasswordForm>) -> Response {
    let users = app.users.get();
    let Some((id, c, _)) = users.by_url(&f.rd) else { return redirect("/login?error=1") };
    if app.signer.verify::<FormToken>("form", &f.t).is_none_or(|t| t.c != c.origin) {
        return redirect(&format!("/login?rd={}&error=1", enc(&f.rd)));
    }
    let typed = f.login.trim().to_string();
    let key = format!("{id}/{}", typed.to_lowercase());
    {
        let mut fails = app.fails.lock().unwrap();
        let n = now();
        fails.retain(|_, (_, since)| n - *since < FAIL_WINDOW);
        if fails.get(&key).is_some_and(|(k, _)| *k >= MAX_FAILS) {
            tracing::warn!("{id}: password sign-in throttled for {typed:?}");
            return login_page(&app, Some((id, c)), &f.rd, "throttled", &typed);
        }
    }
    let m = c.users.iter().find(|m| !m.password_hash.is_empty() && (m.login.eq_ignore_ascii_case(&typed) || m.email.eq_ignore_ascii_case(&typed)));
    // Same work whether the login exists or not.
    let hash = m.map(|m| m.password_hash.clone()).unwrap_or_else(|| app.dummy.clone());
    let pw = f.password.clone();
    let ok = tokio::task::spawn_blocking(move || bcrypt::verify(pw, &hash).unwrap_or(false)).await.unwrap_or(false) && m.is_some();
    let Some(m) = m.filter(|_| ok) else {
        let mut fails = app.fails.lock().unwrap();
        let e = fails.entry(key).or_insert((0, now()));
        e.0 += 1;
        tracing::info!("{id}: wrong password for {typed:?} ({})", e.0);
        drop(fails);
        return login_page(&app, Some((id, c)), &f.rd, "password", &typed);
    };
    app.fails.lock().unwrap().remove(&key);
    tracing::info!("signed in with a password: {id}/{}", m.login);
    let sso = Sso { e: m.email.to_lowercase(), n: m.name.clone(), exp: now() + SSO_TTL };
    let mut r = redirect(&format!("/go?rd={}", enc(&f.rd)));
    r.headers_mut().append(header::SET_COOKIE, set_cookie(SSO_COOKIE, &app.signer.sign("sso", &sso), "/", SSO_TTL, app.secure));
    r
}


async fn start(State(app): St, Path(pid): Path<String>, Query(q): Query<Rd>) -> Response {
    let Some(p) = app.providers.iter().find(|p| p.cfg.id == pid) else {
        return ui::page(
            StatusCode::NOT_FOUND,
            "Introuvable",
            &format!("<div class=\"state no\">{}</div><h1>Introuvable</h1><p class=\"lede\">Ce moyen de connexion n'existe pas.</p><a class=\"btn\" href=\"/login\">Retour à la connexion</a>", ui::ICON_WARN),
            "",
        );
    };
    let rd = if app.users.get().by_url(&q.rd).is_some() { q.rd } else { String::new() };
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
            ui::page(
                StatusCode::BAD_GATEWAY,
                "Connexion indisponible",
                &format!(
                    "<div class=\"state no\">{}</div><h1>{} ne répond pas</h1><p class=\"lede\">La connexion avec {} est momentanément indisponible. Réessayez dans un instant, ou choisissez un autre moyen.</p><a class=\"btn primary\" href=\"/login?rd={}\">Retour à la connexion</a>",
                    ui::ICON_WARN,
                    esc(&p.cfg.name),
                    esc(&p.cfg.name),
                    esc(&enc(&rd))
                ),
                "",
            )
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
    let sso = Sso { e: user.email, n: user.name, exp: now() + SSO_TTL };
    let mut r = redirect(&if st.rd.is_empty() { "/".into() } else { format!("/go?rd={}", enc(&st.rd)) });
    r.headers_mut().append(header::SET_COOKIE, set_cookie(SSO_COOKIE, &app.signer.sign("sso", &sso), "/", SSO_TTL, app.secure));
    r.headers_mut().append(header::SET_COOKIE, clear);
    r
}

/// Signed in here: back to the chat with a ticket, if this person is on its team.
async fn go(State(app): St, h: HeaderMap, Query(q): Query<Rd>) -> Response {
    let Some(s) = session(&app, &h) else { return redirect(&format!("/login?rd={}", enc(&q.rd))) };
    let users = app.users.get();
    let Some((id, c, path)) = users.by_url(&q.rd) else { return redirect("/") };
    if users.member(id, &s.e).is_none() {
        tracing::info!("refused: {} is not on {id}", s.e);
        let card = format!(
            "<div class=\"state no\">{lock}</div><h1>Pas d'accès</h1><p class=\"lede\">Ce compte n'a pas accès à <span class=\"team\">{team}</span></p>{acc}\
             <p class=\"lede\">Demandez à un administrateur de l'équipe de vous ajouter avec cette adresse e-mail, ou utilisez un autre compte.</p>\
             <a class=\"btn primary\" href=\"/logout?rd={rd}&amp;switch=1\">Utiliser un autre compte</a>",
            lock = ui::ICON_LOCK,
            team = esc(&c.name),
            acc = ui::account(&s.n, &s.e),
            rd = esc(&enc(&q.rd)),
        );
        return ui::page(StatusCode::FORBIDDEN, "Pas d'accès", &card, "<p class=\"foot\"><a href=\"/\">Vos espaces</a></p>");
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

async fn logout(State(app): St, Query(q): Query<LogoutQ>) -> Response {
    let users = app.users.get();
    let team = users.by_url(&q.rd);
    let again = if team.is_some() { format!("/login?rd={}", enc(&q.rd)) } else { "/login".into() };
    let mut r = if q.switch.is_empty() {
        let card = format!(
            "<div class=\"state ok\">{}</div><h1>Vous êtes déconnecté·e</h1><p class=\"lede\">À bientôt{} !</p><a class=\"btn primary\" href=\"{}\">Se reconnecter</a>",
            ui::ICON_CHECK,
            team.map(|(_, c, _)| format!(" sur l'espace de {}", esc(&c.name))).unwrap_or_default(),
            esc(&again)
        );
        ui::page(StatusCode::OK, "Déconnecté·e", &card, "")
    } else {
        redirect(&again)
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
    let ok = cookie(&h, HOST_COOKIE)
        .and_then(|v| app.signer.verify::<HostSession>("host", &v))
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
    let s = HostSession { c: cid, e: t.e, exp: now() + HOST_TTL };
    let path = if q.rd.starts_with('/') && !q.rd.starts_with("//") && !q.rd.starts_with("/\\") { q.rd } else { "/".into() };
    let mut r = redirect(&path);
    r.headers_mut().append(header::SET_COOKIE, set_cookie(HOST_COOKIE, &app.signer.sign("host", &s), "/", HOST_TTL, c.origin.starts_with("https://")));
    r
}

async fn host_logout(State(app): St, h: HeaderMap) -> Response {
    let users = app.users.get();
    let origin = customer(&h).and_then(|id| users.customers.get(&id)).map(|c| c.origin.trim_end_matches('/').to_string());
    let rd = origin.as_deref().map(|o| format!("?rd={}", enc(&format!("{o}/")))).unwrap_or_default();
    let mut r = redirect(&format!("{}/logout{rd}", app.public));
    r.headers_mut().append(header::SET_COOKIE, set_cookie(HOST_COOKIE, "", "/", 0, origin.is_some_and(|o| o.starts_with("https://"))));
    r
}
