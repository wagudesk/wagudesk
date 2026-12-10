//! The superadmin page (`/admin`): wagudesk's superadmins only ([auth]
//! superadmins, signed in here). Every team: members (the users file),
//! AI credit, model, payments and history (wgd-llm's admin API, LLM_URL
//! with LLM_ADMIN_KEY, on wgd-auth's own network); two actions: give extra
//! credit (free), change the team's model. Forms carry a signed token
//! (kind "admin", bound to the signed-in email, one hour); after each
//! action, back to the page with a fixed message (no text from the query
//! is shown).

use crate::ui::{self, esc};
use crate::{App, St, redirect, session};
use axum::extract::{Form, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use crate::token::{Expiring, now};

#[derive(Serialize, Deserialize)]
struct AdminToken {
    e: String,
    exp: u64,
}
impl Expiring for AdminToken {
    fn exp(&self) -> u64 {
        self.exp
    }
}

/// The signed-in superadmin's email, or the page to show instead.
fn superadmin(app: &App, h: &HeaderMap) -> Result<String, Response> {
    let Some(s) = session(app, h) else { return Err(redirect("/login")) };
    if !app.users.get().is_superadmin(&s.e) {
        tracing::warn!(email = s.e, "admin page refused: not a superadmin");
        return Err(ui::page(
            StatusCode::FORBIDDEN,
            "Accès refusé",
            &format!("<div class=\"state no\">{}</div><h1>Accès refusé</h1><p class=\"lede\" style=\"margin:0\">Cette page est réservée aux superadmins de wagudesk.</p>", ui::ICON_LOCK),
            "<p class=\"foot\"><a href=\"/\">Retour</a></p>",
        ));
    }
    Ok(s.e)
}

async fn llm(app: &App, method: reqwest::Method, path: &str, body: Option<Value>) -> Result<Value, String> {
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

fn usd(x: f64) -> String {
    format!("{x:.2} $")
}

/// "2026-12-10 14:05 UTC" from a Unix time.
fn when(secs: u64) -> String {
    let z = (secs / 86400) as i64 + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    let s = secs % 86400;
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02} UTC", s / 3600, (s % 3600) / 60)
}

fn history_line(h: &Value) -> String {
    let at = h.get("at").and_then(Value::as_u64).map(when).unwrap_or_default();
    let by = h.get("by").and_then(Value::as_str).unwrap_or("?");
    let what = if let Some(m) = h.get("model").and_then(Value::as_str) {
        format!("modèle → <b>{}</b>", esc(m))
    } else if let Some(c) = h.get("credit_usd").and_then(Value::as_f64) {
        match h.get("paid_chf").and_then(Value::as_f64) {
            Some(chf) => format!("<b>+{}</b> acheté (pack {}, {chf:.2} CHF)", usd(c), esc(h.get("pack").and_then(Value::as_str).unwrap_or("?"))),
            None => format!("<b>+{}</b> offert", usd(c)),
        }
    } else {
        "?".into()
    };
    format!("<li><span class=\"when\">{}</span> {what} <span class=\"by\">par {}</span></li>", esc(&at), esc(by))
}

#[derive(Deserialize, Default)]
pub struct Flash {
    #[serde(default)]
    ok: String,
    #[serde(default)]
    err: String,
}

pub async fn page(State(app): St, h: HeaderMap, Query(q): Query<Flash>) -> Response {
    let email = match superadmin(&app, &h) {
        Ok(e) => e,
        Err(r) => return r,
    };
    let users = app.users.get();
    let token = app.signer.sign("admin", &AdminToken { e: email.clone(), exp: now() + 3600 });
    let data = llm(&app, reqwest::Method::GET, "/v1/admin/teams", None).await;
    let mut card = String::from("<h1>Administration</h1><p class=\"lede\">Toutes les équipes : membres, crédit IA, modèle et paiements.</p>");
    match q.ok.as_str() {
        "credit" => card.push_str(&format!("<div class=\"flash\" role=\"status\">{}<span>Crédit offert.</span></div>", ui::ICON_CHECK_SM)),
        "model" => card.push_str(&format!("<div class=\"flash\" role=\"status\">{}<span>Modèle changé : il s'applique dès le prochain message.</span></div>", ui::ICON_CHECK_SM)),
        _ => {}
    }
    match q.err.as_str() {
        "" => {}
        "expired" => card.push_str(&ui::alert("Le formulaire a expiré : rechargez la page et recommencez.")),
        "amount" => card.push_str(&ui::alert("Montant invalide.")),
        _ => card.push_str(&ui::alert("L'action n'a pas abouti (wgd-llm) : rien n'a changé, ou le changement suivra dans les 15 minutes. Voir les logs de wgd-llm.")),
    }
    let (teams, models, max) = match &data {
        Ok(v) => (
            v.get("teams").cloned().unwrap_or(Value::Null),
            v.get("models").and_then(Value::as_array).cloned().unwrap_or_default(),
            v.get("max_credit_usd").and_then(Value::as_f64).unwrap_or(50.0),
        ),
        Err(e) => {
            card.push_str(&ui::alert(&format!("Crédit IA indisponible : {}.", esc(e))));
            (Value::Null, Vec::new(), 50.0)
        }
    };
    if users.customers.is_empty() {
        card.push_str("<p class=\"lede\" style=\"margin:0\">Aucune équipe déployée.</p>");
    }
    for (id, c) in &users.customers {
        let t = teams.get(id).cloned().unwrap_or(Value::Null);
        let f = |k: &str| t.get(k).and_then(Value::as_f64);
        let o = c.origin.trim_end_matches('/');
        card.push_str(&format!(
            "<section class=\"org\" id=\"t-{ide}\"><header><span class=\"ini\" aria-hidden=\"true\">{ini}</span><div class=\"txt\"><b>{name}</b><span>{ide} · <a class=\"link\" href=\"{o}/\">{host}</a></span></div></header>",
            ide = esc(id),
            ini = esc(&ui::initial(&c.name)),
            name = esc(&c.name),
            o = esc(o),
            host = esc(o.trim_start_matches("https://")),
        ));
        // AI credit.
        if let Some(limit) = f("limit") {
            let left = f("remaining").unwrap_or(0.0);
            let ratio = if limit > 0.0 { (left / limit).clamp(0.0, 1.0) } else { 0.0 };
            let level = if left <= 0.005 { "out" } else if ratio < 0.25 { "low" } else { "ok" };
            let model = t.pointer("/model/label").and_then(Value::as_str).unwrap_or("?");
            card.push_str(&format!(
                "<div class=\"stats\"><div><span>Crédit restant</span><b class=\"lv-{level}\">{}</b><i class=\"gauge\"><i style=\"width:{}%\"></i></i><small>sur {} ce mois</small></div>\
                 <div><span>Utilisé ce mois</span><b>{}</b><small>mensuel {}</small></div>\
                 <div><span>Crédit en plus</span><b>{}</b><small>gardé jusqu'à épuisement</small></div>\
                 <div><span>Modèle</span><b class=\"small\">{}</b><small>{} paiement(s), {} en attente</small></div></div>",
                usd(left),
                (ratio * 100.0).round(),
                usd(limit),
                usd(f("used_month").unwrap_or(0.0)),
                usd(f("monthly_usd").unwrap_or(0.0)),
                usd(f("extra_left").unwrap_or(0.0)),
                esc(model),
                t.get("paid_count").and_then(Value::as_u64).unwrap_or(0),
                t.get("pending_payments").and_then(Value::as_u64).unwrap_or(0),
            ));
            // Actions.
            let current = t.pointer("/model/name").and_then(Value::as_str).unwrap_or("");
            let options: String = models
                .iter()
                .map(|m| {
                    let n = m.get("name").and_then(Value::as_str).unwrap_or("");
                    format!("<option value=\"{}\"{}>{}</option>", esc(n), if n == current { " selected" } else { "" }, esc(m.get("label").and_then(Value::as_str).unwrap_or(n)))
                })
                .collect();
            card.push_str(&format!(
                "<div class=\"acts\"><form method=\"post\" action=\"/admin/credit\" class=\"inline\"><input type=\"hidden\" name=\"t\" value=\"{tok}\"><input type=\"hidden\" name=\"team\" value=\"{ide}\">\
                 <label>Offrir du crédit ($)<input type=\"number\" name=\"usd\" min=\"1\" max=\"{max}\" step=\"1\" value=\"10\" required></label><button class=\"btn\" type=\"submit\">Offrir</button></form>\
                 <form method=\"post\" action=\"/admin/model\" class=\"inline\"><input type=\"hidden\" name=\"t\" value=\"{tok}\"><input type=\"hidden\" name=\"team\" value=\"{ide}\">\
                 <label>Modèle<select name=\"name\">{options}</select></label><button class=\"btn\" type=\"submit\">Changer</button></form></div>",
                tok = esc(&token),
                ide = esc(id),
            ));
        } else if !t.is_null() {
            card.push_str(&ui::alert("Crédit IA indisponible pour cette équipe (OpenRouter injoignable)."));
        }
        // Members.
        card.push_str("<div class=\"tbl\"><table><thead><tr><th>Membre</th><th>Login</th><th>Rôle</th><th>Mot de passe</th></tr></thead><tbody>");
        for m in &c.users {
            let who = if m.name.is_empty() { esc(&m.email) } else { format!("{}<span>{}</span>", esc(&m.name), esc(&m.email)) };
            card.push_str(&format!(
                "<tr><td class=\"who\">{who}</td><td><code>{}</code></td><td>{}</td><td>{}</td></tr>",
                esc(&m.login),
                if m.role == "admin" { "<span class=\"pill\">admin</span>" } else { "membre" },
                if m.password_hash.is_empty() { "—" } else { "oui" }
            ));
        }
        card.push_str("</tbody></table></div>");
        // History.
        let hist = t.get("history").and_then(Value::as_array).cloned().unwrap_or_default();
        if !hist.is_empty() {
            card.push_str(&format!("<details class=\"hist\"><summary>Historique ({}) {}</summary><ul>", hist.len(), ui::ICON_CHEVRON));
            for h in hist.iter().take(10) {
                card.push_str(&history_line(h));
            }
            card.push_str("</ul></details>");
        }
        card.push_str("</section>");
    }
    let foot = format!("<p class=\"foot\"><a href=\"/\">Vos espaces</a> · Connecté·e : {} · <a href=\"/logout\">Se déconnecter</a></p>", esc(&email));
    ui::page_wide(StatusCode::OK, "Administration", &card, &foot)
}

#[derive(Deserialize)]
pub struct CreditForm {
    t: String,
    team: String,
    usd: String,
}

#[derive(Deserialize)]
pub struct ModelForm {
    t: String,
    team: String,
    name: String,
}

fn form_ok(app: &App, email: &str, t: &str) -> bool {
    app.signer.verify::<AdminToken>("admin", t).is_some_and(|x| x.e.eq_ignore_ascii_case(email))
}

fn back(team: &str, flash: &str) -> Response {
    let anchor: String = team.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
    redirect(&format!("/admin?{flash}#t-{anchor}"))
}

pub async fn credit(State(app): St, h: HeaderMap, Form(f): Form<CreditForm>) -> Response {
    let email = match superadmin(&app, &h) {
        Ok(e) => e,
        Err(r) => return r,
    };
    if !form_ok(&app, &email, &f.t) {
        return back(&f.team, "err=expired");
    }
    let Ok(usd) = f.usd.trim().replace(',', ".").parse::<f64>() else { return back(&f.team, "err=amount") };
    tracing::info!(email, team = f.team, usd, "superadmin page: give credit");
    match llm(&app, reqwest::Method::POST, "/v1/admin/credit", Some(json!({ "team": f.team, "usd": usd, "by": email }))).await {
        Ok(_) => back(&f.team, "ok=credit"),
        Err(e) if e.starts_with("usd:") => back(&f.team, "err=amount"),
        Err(_) => back(&f.team, "err=llm"),
    }
}

pub async fn model(State(app): St, h: HeaderMap, Form(f): Form<ModelForm>) -> Response {
    let email = match superadmin(&app, &h) {
        Ok(e) => e,
        Err(r) => return r,
    };
    if !form_ok(&app, &email, &f.t) {
        return back(&f.team, "err=expired");
    }
    tracing::info!(email, team = f.team, model = f.name, "superadmin page: change model");
    match llm(&app, reqwest::Method::POST, "/v1/admin/model", Some(json!({ "team": f.team, "name": f.name, "by": email }))).await {
        Ok(_) => back(&f.team, "ok=model"),
        Err(_) => back(&f.team, "err=llm"),
    }
}
