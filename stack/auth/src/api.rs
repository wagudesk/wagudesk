//! The JSON API of the pages (ui/auth, a SvelteKit app served by web.rs).
//! Same rights as before: the signed-in email (cookie `wgd_sso`) decides;
//! wgd-llm (LLM_URL, LLM_ADMIN_KEY) and wgd-cp (CP_URL, CP_KEY) only trust
//! wgd-auth. Every POST carries a signed token in `X-Wgd-Token` (from the
//! GET of its page, bound to the email, and to the team on a team: one
//! hour) and a JSON body (no cross-site form can send one). Errors are
//! fixed codes (`{"error": "<code>"}`): the pages hold the messages.
//!
//! - `GET /api/me`: the signed-in account, its teams, the teams it manages,
//!   every team for a superadmin.
//! - `GET /api/login?rd=`: the sign-in's providers, the team of `rd` and, if
//!   it has passwords, the form's token; `POST /api/password`.
//! - `GET /api/team/<id>`, `POST /api/team/<id>/<action>` (buy, model,
//!   members, members/remove, members/role, members/github, byok,
//!   byok/remove): the team's
//!   admins and the superadmins.
//! - `GET /api/admin?team=`, `POST /api/admin/{credit,model}`: superadmins.

use crate::token::{Expiring, now};
use crate::{App, Customer, FormToken, MAX_FAILS, FAIL_WINDOW, SSO_COOKIE, SSO_TTL, St, Sso, enc, first_name, host_of, session, set_cookie};
use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// Where Stripe's payment page lives: the only place `buy` sends to.
const STRIPE: &str = "https://checkout.stripe.com";

fn ok(v: Value) -> Response {
    reply(StatusCode::OK, v)
}

fn reply(status: StatusCode, v: Value) -> Response {
    let mut r = (status, Json(v)).into_response();
    r.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    r
}

fn err(status: u16, code: &str) -> Response {
    reply(StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_REQUEST), json!({ "error": code }))
}

fn token(h: &HeaderMap) -> &str {
    h.get("x-wgd-token").and_then(|v| v.to_str().ok()).unwrap_or("")
}

fn s(b: &Value, k: &str) -> String {
    b.get(k).and_then(Value::as_str).unwrap_or("").trim().to_string()
}

// ---------- signed tokens of the pages ----------

#[derive(Serialize, Deserialize)]
struct TeamToken {
    e: String,
    t: String,
    exp: u64,
}
#[derive(Serialize, Deserialize)]
struct AdminToken {
    e: String,
    exp: u64,
}
impl Expiring for TeamToken {
    fn exp(&self) -> u64 {
        self.exp
    }
}
impl Expiring for AdminToken {
    fn exp(&self) -> u64 {
        self.exp
    }
}

fn team_token(app: &App, email: &str, id: &str) -> String {
    app.signer.sign("team", &TeamToken { e: email.to_string(), t: id.to_string(), exp: now() + 3600 })
}

fn team_token_ok(app: &App, email: &str, id: &str, t: &str) -> bool {
    app.signer.verify::<TeamToken>("team", t).is_some_and(|x| x.e.eq_ignore_ascii_case(email) && x.t == id)
}

// ---------- the account ----------

pub async fn me(State(app): St, h: HeaderMap) -> Response {
    let Some(s) = session(&app, &h) else { return err(401, "signin") };
    let users = app.users.get();
    let mine = |c: &Customer| c.users.iter().any(|m| m.email.eq_ignore_ascii_case(&s.e));
    let tile = |id: &str, c: &Customer| {
        let o = c.origin.trim_end_matches('/');
        json!({ "id": id, "name": c.name, "url": format!("{o}/"), "host": host_of(o) })
    };
    let teams: Vec<Value> = users.customers.iter().filter(|(_, c)| mine(c)).map(|(id, c)| tile(id, c)).collect();
    let managed: Vec<Value> = users
        .customers
        .iter()
        .filter(|(_, c)| c.users.iter().any(|m| m.role == "admin" && m.email.eq_ignore_ascii_case(&s.e)))
        .map(|(id, c)| json!({ "id": id, "name": c.name }))
        .collect();
    let superadmin = users.is_superadmin(&s.e);
    let others: Vec<Value> = if superadmin { users.customers.iter().filter(|(_, c)| !mine(c)).map(|(id, c)| tile(id, c)).collect() } else { Vec::new() };
    ok(json!({
        "email": s.e, "name": s.n, "first": first_name(&s), "brand": app.brand,
        "teams": teams, "managed": managed, "superadmin": superadmin, "others": others, "count": users.customers.len(),
    }))
}

// ---------- sign-in ----------

#[derive(Deserialize)]
pub struct RdQ {
    #[serde(default)]
    rd: String,
}

/// What the sign-in page shows: the providers, the team of `rd` (else
/// none: `rd` is then dropped) and its password form's token.
pub async fn login(State(app): St, h: HeaderMap, Query(q): Query<RdQ>) -> Response {
    let users = app.users.get();
    let target = users.by_url(&q.rd);
    let password = target.as_ref().filter(|(_, c, _)| c.users.iter().any(|m| !m.password_hash.is_empty())).map(|(_, c, _)| {
        app.signer.sign("form", &FormToken { c: c.origin.clone(), exp: now() + crate::STATE_TTL })
    });
    let providers: Vec<Value> = app.providers.iter().map(|p| json!({ "id": p.cfg.id, "name": p.cfg.name })).collect();
    let me = session(&app, &h).map(|s| json!({ "email": s.e, "name": s.n }));
    ok(json!({
        "rd": if target.is_some() { q.rd.as_str() } else { "" },
        "team": target.as_ref().map(|(_, c, _)| c.name.clone()),
        "providers": providers,
        "password": password,
        "me": me,
    }))
}

#[derive(Deserialize)]
pub struct PasswordBody {
    #[serde(default)]
    rd: String,
    #[serde(default)]
    t: String,
    #[serde(default)]
    login: String,
    #[serde(default)]
    password: String,
}

/// The team's login (or email) and password (bcrypt, from wgd): signed in
/// here, then `/go` back to the chat like after a provider. 5 failures for
/// a login within 15 minutes: refused until the window ends.
pub async fn password(State(app): St, Json(f): Json<PasswordBody>) -> Response {
    let users = app.users.get();
    let Some((id, c, _)) = users.by_url(&f.rd) else { return err(400, "form") };
    if app.signer.verify::<FormToken>("form", &f.t).is_none_or(|t| t.c != c.origin) {
        return err(400, "form");
    }
    let typed = f.login.trim().to_string();
    let key = format!("{id}/{}", typed.to_lowercase());
    {
        let mut fails = app.fails.lock().unwrap();
        let n = now();
        fails.retain(|_, (_, since)| n - *since < FAIL_WINDOW);
        if fails.get(&key).is_some_and(|(k, _)| *k >= MAX_FAILS) {
            tracing::warn!("{id}: password sign-in throttled for {typed:?}");
            return err(429, "throttled");
        }
    }
    let m = c.users.iter().find(|m| !m.password_hash.is_empty() && (m.login.eq_ignore_ascii_case(&typed) || m.email.eq_ignore_ascii_case(&typed)));
    // Same work whether the login exists or not.
    let hash = m.map(|m| m.password_hash.clone()).unwrap_or_else(|| app.dummy.clone());
    let pw = f.password.clone();
    let good = tokio::task::spawn_blocking(move || bcrypt::verify(pw, &hash).unwrap_or(false)).await.unwrap_or(false) && m.is_some();
    let Some(m) = m.filter(|_| good) else {
        let mut fails = app.fails.lock().unwrap();
        let e = fails.entry(key).or_insert((0, now()));
        e.0 += 1;
        tracing::info!("{id}: wrong password for {typed:?} ({})", e.0);
        return err(401, "password");
    };
    app.fails.lock().unwrap().remove(&key);
    tracing::info!("signed in with a password: {id}/{}", m.login);
    let sso = Sso { e: m.email.to_lowercase(), n: m.name.clone(), exp: now() + SSO_TTL };
    let mut r = ok(json!({ "to": format!("/go?rd={}", enc(&f.rd)) }));
    r.headers_mut().append(header::SET_COOKIE, set_cookie(SSO_COOKIE, &app.signer.sign("sso", &sso), "/", SSO_TTL, app.secure));
    r
}

// ---------- upstreams ----------

pub(crate) async fn llm(app: &App, method: reqwest::Method, path: &str, body: Option<Value>) -> Result<Value, String> {
    let Some((url, key)) = &app.llm else { return Err("wgd-llm n'est pas configuré".into()) };
    let mut r = app.http.request(method, format!("{url}{path}")).header("x-wgd-admin-key", key);
    if let Some(b) = body {
        r = r.json(&b);
    }
    let resp = r.send().await.map_err(|e| {
        tracing::warn!("wgd-llm: {e}");
        "wgd-llm injoignable".to_string()
    })?;
    let code = resp.status();
    let v: Value = resp.json().await.unwrap_or(Value::Null);
    if !code.is_success() {
        tracing::warn!("wgd-llm {path}: {code} {v}");
        return Err(v.get("error").and_then(Value::as_str).unwrap_or("erreur de wgd-llm").to_string());
    }
    Ok(v)
}

/// wgd-cp: (status, JSON).
async fn cp(app: &App, method: reqwest::Method, path: &str, body: Option<Value>) -> Result<(u16, Value), String> {
    let Some((url, key)) = &app.cp else { return Err("wgd-cp n'est pas configuré".into()) };
    let mut r = app.http.request(method, format!("{url}{path}")).header("x-wgd-cp-key", key);
    if let Some(b) = body {
        r = r.json(&b);
    }
    let resp = r.send().await.map_err(|e| {
        tracing::warn!("wgd-cp: {e}");
        "wgd-cp injoignable".to_string()
    })?;
    let code = resp.status().as_u16();
    let v: Value = resp.json().await.unwrap_or(Value::Null);
    if code >= 400 {
        tracing::warn!("wgd-cp {path}: {code} {v}");
    }
    Ok((code, v))
}

/// The team as wgd-cp has it (members, BYOK, history, last task), or None.
async fn cp_team(app: &App, id: &str, email: &str) -> Option<Value> {
    match cp(app, reqwest::Method::GET, &format!("/v1/teams/{}?by={}", enc(id), enc(email)), None).await {
        Ok((200, v)) => Some(v),
        _ => None,
    }
}

/// wgd-cp's refusal as a fixed code (its message is not shown as is).
fn code_of(status: u16, v: &Value) -> &'static str {
    let m = v.get("error").and_then(Value::as_str).unwrap_or("");
    match status {
        409 => "busy",
        403 => "denied",
        422 if m.contains("GitHub account") && m.contains("not found") => "ghuser",
        422 if m.contains("hyphens") => "ghlogin",
        422 if m.contains("no GitHub account") => "noghaccount",
        422 if m.contains("already a member") => "exists",
        422 if m.contains("signs in with") => "domain",
        422 if m.contains("last admin") => "lastadmin",
        422 if m.contains("invalid email") => "email",
        422 if m.starts_with("name") => "name",
        422 if m.contains("taken") => "login",
        422 if m.contains("is already") => "same",
        422 if m.contains("OpenRouter key") => "key",
        422 if m.contains("own") => "nokey",
        _ => "cp",
    }
}

async fn cp_act(app: &App, id: &str, path: &str, body: Value) -> Response {
    match cp(app, reqwest::Method::POST, &format!("/v1/teams/{}{path}", enc(id)), Some(body)).await {
        Ok((202, v)) => reply(StatusCode::ACCEPTED, json!({ "task": v.get("task").and_then(Value::as_u64).unwrap_or(0) })),
        Ok((code, v)) => {
            let c = code_of(code, &v);
            err(if c == "cp" { 502 } else { code }, c)
        }
        Err(_) => err(502, "cp"),
    }
}

// ---------- a team (its page, and the selected team of /admin) ----------

/// The site's host from the chat's (chat-<id>.<domain>).
fn sibling(origin: &str) -> Option<String> {
    Some(format!("https://{}", origin.strip_prefix("https://chat-")?))
}

/// What both pages show of a team. `llm`: the team as wgd-llm has it;
/// `cp`: as wgd-cp has it (None: unreachable, or not set up).
fn team_view(app: &App, id: &str, c: &Customer, email: &str, llm: Value, cp: Option<Value>) -> Value {
    let o = c.origin.trim_end_matches('/');
    let members: Vec<Value> = c
        .users
        .iter()
        .map(|m| json!({ "email": m.email, "login": m.login, "role": m.role, "name": m.name, "password": !m.password_hash.is_empty() }))
        .collect();
    json!({
        "id": id, "name": c.name, "chat": format!("{o}/"), "site": sibling(o).map(|s| format!("{s}/")), "host": o.trim_start_matches("https://"),
        "members": members,
        "token": team_token(app, email, id),
        "llm": llm,
        "cp_on": app.cp.is_some(),
        "cp": cp,
    })
}

/// The signed-in email when it may manage team `id`, or the refusal.
fn team_admin(app: &App, h: &HeaderMap, id: &str) -> Result<String, Response> {
    let Some(s) = session(app, h) else { return Err(err(401, "signin")) };
    let users = app.users.get();
    let Some(c) = users.customers.get(id) else { return Err(err(404, "unknown")) };
    if users.is_superadmin(&s.e) {
        return Ok(s.e);
    }
    match c.users.iter().find(|m| m.email.eq_ignore_ascii_case(&s.e)) {
        Some(m) if m.role == "admin" => Ok(s.e),
        Some(_) => {
            tracing::info!(email = s.e, team = id, "team page refused: member, not admin");
            Err(err(403, "member"))
        }
        None => {
            tracing::warn!(email = s.e, team = id, "team page refused: not in the team");
            Err(err(403, "outsider"))
        }
    }
}

pub async fn team(State(app): St, h: HeaderMap, Path(id): Path<String>) -> Response {
    let email = match team_admin(&app, &h, &id) {
        Ok(e) => e,
        Err(r) => return r,
    };
    let users = app.users.get();
    let c = &users.customers[&id];
    let path = format!("/v1/admin/teams?team={}", enc(&id));
    let (data, cp) = tokio::join!(llm(&app, reqwest::Method::GET, &path, None), async {
        if app.cp.is_some() { cp_team(&app, &id, &email).await } else { None }
    });
    let l = match data {
        Ok(v) => json!({
            "team": v.pointer(&format!("/teams/{id}")).cloned().unwrap_or(Value::Null),
            "models": v.get("models").cloned().unwrap_or(json!([])),
            "max": v.get("max_credit_usd").and_then(Value::as_f64).unwrap_or(50.0),
        }),
        Err(e) => json!({ "error": e }),
    };
    let mut v = team_view(&app, &id, c, &email, l, cp);
    v["email"] = json!(email);
    ok(v)
}

pub async fn team_act(State(app): St, h: HeaderMap, Path((id, action)): Path<(String, String)>, Json(b): Json<Value>) -> Response {
    let email = match team_admin(&app, &h, &id) {
        Ok(e) => e,
        Err(r) => return r,
    };
    if !team_token_ok(&app, &email, &id, token(&h)) {
        return err(403, "expired");
    }
    match action.as_str() {
        "buy" => {
            let pack = s(&b, "pack");
            tracing::info!(email, team = id, pack, "team page: buy");
            let body = json!({ "team": id, "pack": pack, "by": email, "email": email, "back": format!("{}/team/{id}?ok=back", app.public) });
            match llm(&app, reqwest::Method::POST, "/v1/admin/checkout", Some(body)).await {
                Ok(v) => match v.get("url").and_then(Value::as_str) {
                    Some(u) if u.starts_with(&format!("{STRIPE}/")) => ok(json!({ "url": u })),
                    _ => {
                        tracing::warn!(team = id, "checkout: no Stripe URL in {v}");
                        err(502, "pay")
                    }
                },
                Err(e) if e.starts_with("payments are not set up") => err(409, "payoff"),
                Err(_) => err(502, "pay"),
            }
        }
        "model" => {
            let name = s(&b, "name");
            tracing::info!(email, team = id, model = name, "team page: change model");
            match llm(&app, reqwest::Method::POST, "/v1/admin/model", Some(json!({ "team": id, "name": name, "by": email }))).await {
                Ok(_) => ok(json!({ "ok": true })),
                Err(_) => err(502, "llm"),
            }
        }
        "members" => {
            tracing::info!(email, team = id, member = s(&b, "email"), role = s(&b, "role"), "manage: add member");
            cp_act(&app, &id, "/members", json!({ "by": email, "email": s(&b, "email"), "name": s(&b, "name"), "role": s(&b, "role"), "github": s(&b, "github") })).await
        }
        "members/remove" => {
            tracing::info!(email, team = id, member = s(&b, "email"), "manage: remove member");
            cp_act(&app, &id, "/members/remove", json!({ "by": email, "email": s(&b, "email") })).await
        }
        "members/role" => {
            tracing::info!(email, team = id, member = s(&b, "email"), role = s(&b, "role"), "manage: change role");
            cp_act(&app, &id, "/members/role", json!({ "by": email, "email": s(&b, "email"), "role": s(&b, "role") })).await
        }
        "members/github" => {
            tracing::info!(email, team = id, member = s(&b, "email"), github = s(&b, "github"), "manage: GitHub account");
            cp_act(&app, &id, "/members/github", json!({ "by": email, "email": s(&b, "email"), "github": s(&b, "github") })).await
        }
        "byok" => {
            // The key itself is never logged.
            tracing::info!(email, team = id, "manage: team key (BYOK) set");
            cp_act(&app, &id, "/byok", json!({ "by": email, "key": s(&b, "key") })).await
        }
        "byok/remove" => {
            tracing::info!(email, team = id, "manage: team key (BYOK) removed");
            cp_act(&app, &id, "/byok/remove", json!({ "by": email })).await
        }
        _ => err(404, "action"),
    }
}

// ---------- superadmin ----------

fn superadmin(app: &App, h: &HeaderMap) -> Result<String, Response> {
    let Some(s) = session(app, h) else { return Err(err(401, "signin")) };
    if !app.users.get().is_superadmin(&s.e) {
        tracing::warn!(email = s.e, "admin page refused: not a superadmin");
        return Err(err(403, "superadmin"));
    }
    Ok(s.e)
}

#[derive(Deserialize)]
pub struct AdminQ {
    #[serde(default)]
    team: String,
}

/// Every team (name, members, credit at a glance) and the selected one in
/// full (`team`, else the first).
pub async fn admin(State(app): St, h: HeaderMap, Query(q): Query<AdminQ>) -> Response {
    let email = match superadmin(&app, &h) {
        Ok(e) => e,
        Err(r) => return r,
    };
    let users = app.users.get();
    let selected = if users.customers.contains_key(&q.team) { Some(q.team.clone()) } else { users.customers.keys().next().cloned() };
    let (data, cp) = tokio::join!(llm(&app, reqwest::Method::GET, "/v1/admin/teams", None), async {
        match &selected {
            Some(id) if app.cp.is_some() => cp_team(&app, id, &email).await,
            _ => None,
        }
    });
    let (teams, models, max, error) = match &data {
        Ok(v) => (
            v.get("teams").cloned().unwrap_or(Value::Null),
            v.get("models").cloned().unwrap_or(json!([])),
            v.get("max_credit_usd").and_then(Value::as_f64).unwrap_or(50.0),
            None,
        ),
        Err(e) => (Value::Null, json!([]), 50.0, Some(e.clone())),
    };
    let list: Vec<Value> = users
        .customers
        .iter()
        .map(|(id, c)| {
            let t = teams.get(id).unwrap_or(&Value::Null);
            json!({
                "id": id, "name": c.name, "members": c.users.len(),
                "limit": t.get("limit"), "remaining": t.get("remaining"), "used_month": t.get("used_month"),
                "paid_chf_total": t.get("paid_chf_total"), "byok": t.get("byok"),
            })
        })
        .collect();
    let team = selected.as_ref().and_then(|id| users.customers.get(id).map(|c| (id, c))).map(|(id, c)| {
        let l = match &error {
            None => json!({ "team": teams.get(id).cloned().unwrap_or(Value::Null), "models": models, "max": max }),
            Some(e) => json!({ "error": e }),
        };
        team_view(&app, id, c, &email, l, cp)
    });
    ok(json!({
        "email": email,
        "token": app.signer.sign("admin", &AdminToken { e: email.clone(), exp: now() + 3600 }),
        "teams": list, "llm_error": error, "max": max,
        "team": team,
    }))
}

pub async fn admin_act(State(app): St, h: HeaderMap, Path(action): Path<String>, Json(b): Json<Value>) -> Response {
    let email = match superadmin(&app, &h) {
        Ok(e) => e,
        Err(r) => return r,
    };
    if app.signer.verify::<AdminToken>("admin", token(&h)).is_none_or(|x| !x.e.eq_ignore_ascii_case(&email)) {
        return err(403, "expired");
    }
    let team = s(&b, "team");
    if !app.users.get().customers.contains_key(&team) {
        return err(404, "unknown");
    }
    match action.as_str() {
        "credit" => {
            let usd = match b.get("usd") {
                Some(Value::Number(n)) => n.as_f64(),
                Some(Value::String(x)) => x.trim().replace(',', ".").parse::<f64>().ok(),
                _ => None,
            };
            let Some(usd) = usd else { return err(422, "amount") };
            tracing::info!(email, team, usd, "superadmin page: give credit");
            match llm(&app, reqwest::Method::POST, "/v1/admin/credit", Some(json!({ "team": team, "usd": usd, "by": email }))).await {
                Ok(_) => ok(json!({ "ok": true })),
                Err(e) if e.starts_with("usd:") => err(422, "amount"),
                Err(_) => err(502, "llm"),
            }
        }
        "model" => {
            let name = s(&b, "name");
            tracing::info!(email, team, model = name, "superadmin page: change model");
            match llm(&app, reqwest::Method::POST, "/v1/admin/model", Some(json!({ "team": team, "name": name, "by": email }))).await {
                Ok(_) => ok(json!({ "ok": true })),
                Err(_) => err(502, "llm"),
            }
        }
        _ => err(404, "action"),
    }
}
