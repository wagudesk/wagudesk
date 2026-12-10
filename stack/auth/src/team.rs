//! The team page (`/team/<id>`): for the team's admins (role "admin" in the
//! users file) and wagudesk's superadmins. AI credit, buying a pack
//! (Stripe Checkout, back here), the model, purchases, members (read only)
//! and history, from wgd-llm's admin API: wgd-auth checks who may act for
//! the team, wgd-llm only trusts wgd-auth (admin key, its address). Forms
//! carry a signed token (kind "team", bound to the email and the team, one
//! hour). Members (not admins) get a page that says who to ask.

use crate::admin::{Mode, llm, team_view};
use crate::manage;
use crate::ui::{self, esc};
use crate::{App, St, redirect, session};
use axum::extract::{Form, Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use crate::token::{Expiring, now};

/// Where Stripe's payment page lives (the form-action of this page).
const STRIPE: &str = "https://checkout.stripe.com";

#[derive(Serialize, Deserialize)]
struct TeamToken {
    e: String,
    t: String,
    exp: u64,
}
impl Expiring for TeamToken {
    fn exp(&self) -> u64 {
        self.exp
    }
}

fn refuse(status: StatusCode, title: &str, msg: &str) -> Response {
    ui::page(
        status,
        title,
        &format!("<div class=\"state no\">{}</div><h1>{}</h1><p class=\"lede\" style=\"margin:0\">{msg}</p>", ui::ICON_LOCK, esc(title)),
        "<p class=\"foot\"><a href=\"/\">Retour</a></p>",
    )
}

/// The signed-in email when it may manage team `id`, or the page instead.
pub(crate) fn team_admin(app: &App, h: &HeaderMap, id: &str) -> Result<String, Response> {
    let Some(s) = session(app, h) else { return Err(redirect("/login")) };
    let users = app.users.get();
    let Some(c) = users.customers.get(id) else {
        return Err(refuse(StatusCode::NOT_FOUND, "Équipe inconnue", "Cette équipe n'existe pas."));
    };
    if users.is_superadmin(&s.e) {
        return Ok(s.e);
    }
    match c.users.iter().find(|m| m.email.eq_ignore_ascii_case(&s.e)) {
        Some(m) if m.role == "admin" => Ok(s.e),
        Some(_) => {
            tracing::info!(email = s.e, team = id, "team page refused: member, not admin");
            Err(refuse(StatusCode::FORBIDDEN, "Réservé aux administrateurs", "Cette page est réservée aux administrateurs de l'équipe : demandez-leur d'acheter du crédit ou de changer de modèle."))
        }
        None => {
            tracing::warn!(email = s.e, team = id, "team page refused: not in the team");
            Err(refuse(StatusCode::FORBIDDEN, "Accès refusé", "Ce compte ne fait pas partie de cette équipe."))
        }
    }
}

pub(crate) fn form_ok(app: &App, email: &str, id: &str, t: &str) -> bool {
    app.signer.verify::<TeamToken>("team", t).is_some_and(|x| x.e.eq_ignore_ascii_case(email) && x.t == id)
}

fn back(id: &str, flash: &str) -> Response {
    let id: String = id.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
    redirect(&format!("/team/{id}?{flash}"))
}

/// The team page's form token (also on the superadmin page's member forms).
pub(crate) fn sign(app: &App, email: &str, id: &str) -> String {
    app.signer.sign("team", &TeamToken { e: email.to_string(), t: id.to_string(), exp: now() + 3600 })
}

#[derive(Deserialize, Default)]
pub struct Flash {
    #[serde(default)]
    ok: String,
    #[serde(default)]
    err: String,
    #[serde(default)]
    task: Option<u64>,
}

pub async fn page(State(app): St, h: HeaderMap, Path(id): Path<String>, Query(q): Query<Flash>) -> Response {
    let email = match team_admin(&app, &h, &id) {
        Ok(e) => e,
        Err(r) => return r,
    };
    let users = app.users.get();
    let c = &users.customers[&id];
    let token = sign(&app, &email, &id);
    let data = llm(&app, reqwest::Method::GET, &format!("/v1/admin/teams?team={id}"), None).await;
    let cp = if app.cp.is_some() { manage::team(&app, &id, &email).await } else { None };
    let mut main = String::from("<div class=\"main\">");
    let (banner, refresh) = cp.as_ref().map(|d| manage::task_banner(d, q.task)).unwrap_or_default();
    main.push_str(&banner);
    if app.cp.is_some() && cp.is_none() {
        main.push_str(&ui::alert("La gestion des membres est momentanément indisponible."));
    }
    match q.ok.as_str() {
        "model" => main.push_str(&format!("<div class=\"flash\" role=\"status\">{}<span>Modèle changé : il s'applique dès le prochain message.</span></div>", ui::ICON_CHECK_SM)),
        "back" => main.push_str(&format!(
            "<div class=\"flash\" role=\"status\">{}<span>Retour de Stripe. Si le paiement est passé, le crédit s'ajoute ici dans quelques secondes (rechargez la page).</span></div>",
            ui::ICON_CHECK_SM
        )),
        _ => {}
    }
    let domains = cp.as_ref().and_then(|d| d.get("domains")).and_then(Value::as_str).unwrap_or("").to_string();
    match q.err.as_str() {
        "" => {}
        e if manage::flash(e, &domains).is_some() => main.push_str(&ui::alert(&manage::flash(e, &domains).unwrap_or_default())),
        "expired" => main.push_str(&ui::alert("Le formulaire a expiré : rechargez la page et recommencez.")),
        "payoff" => main.push_str(&ui::alert("Le paiement en ligne n'est pas encore ouvert. Réessayez plus tard ou écrivez à wagudesk.")),
        "pay" => main.push_str(&ui::alert("La page de paiement n'a pas pu s'ouvrir : rien n'a été débité. Réessayez dans un instant.")),
        _ => main.push_str(&ui::alert("Le changement n'a pas abouti : réessayez dans un instant.")),
    }
    let (t, models, max) = match &data {
        Ok(v) => (
            v.pointer(&format!("/teams/{id}")).cloned().unwrap_or(Value::Null),
            v.get("models").and_then(Value::as_array).cloned().unwrap_or_default(),
            v.get("max_credit_usd").and_then(Value::as_f64).unwrap_or(50.0),
        ),
        Err(_) => {
            main.push_str(&ui::alert("Le crédit IA est momentanément indisponible."));
            (Value::Null, Vec::new(), 50.0)
        }
    };
    let manage = cp.as_ref().map(|d| manage::panels(&id, d, &token, "team"));
    team_view(&mut main, &id, c, &t, &models, max, &token, Mode::Team, manage);
    main.push_str("</div>");
    let card = format!("<div class=\"solo\">{main}</div>");
    let foot = format!("<p class=\"foot\"><a href=\"/\">Vos espaces</a> · Connecté·e : {} · <a href=\"/logout\">Se déconnecter</a></p>", esc(&email));
    ui::page_full(StatusCode::OK, &c.name, &card, &foot, STRIPE, true, refresh.then_some(2))
}

#[derive(Deserialize)]
pub struct BuyForm {
    t: String,
    pack: String,
}

/// A pack: a Stripe Checkout page (one hour), back here afterwards.
pub async fn buy(State(app): St, h: HeaderMap, Path(id): Path<String>, Form(f): Form<BuyForm>) -> Response {
    let email = match team_admin(&app, &h, &id) {
        Ok(e) => e,
        Err(r) => return r,
    };
    if !form_ok(&app, &email, &id, &f.t) {
        return back(&id, "err=expired");
    }
    tracing::info!(email, team = id, pack = f.pack, "team page: buy");
    let body = json!({ "team": id, "pack": f.pack, "by": email, "email": email, "back": format!("{}/team/{id}?ok=back", app.public) });
    match llm(&app, reqwest::Method::POST, "/v1/admin/checkout", Some(body)).await {
        Ok(v) => match v.get("url").and_then(Value::as_str) {
            Some(u) if u.starts_with(&format!("{STRIPE}/")) => redirect(u),
            _ => {
                tracing::warn!(team = id, "checkout: no Stripe URL in {v}");
                back(&id, "err=pay")
            }
        },
        Err(e) if e.starts_with("payments are not set up") => back(&id, "err=payoff"),
        Err(_) => back(&id, "err=pay"),
    }
}

#[derive(Deserialize)]
pub struct ModelForm {
    t: String,
    name: String,
}

pub async fn model(State(app): St, h: HeaderMap, Path(id): Path<String>, Form(f): Form<ModelForm>) -> Response {
    let email = match team_admin(&app, &h, &id) {
        Ok(e) => e,
        Err(r) => return r,
    };
    if !form_ok(&app, &email, &id, &f.t) {
        return back(&id, "err=expired");
    }
    tracing::info!(email, team = id, model = f.name, "team page: change model");
    match llm(&app, reqwest::Method::POST, "/v1/admin/model", Some(json!({ "team": id, "name": f.name, "by": email }))).await {
        Ok(_) => back(&id, "ok=model"),
        Err(_) => back(&id, "err=llm"),
    }
}
