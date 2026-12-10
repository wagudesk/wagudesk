//! The superadmin page (`/admin`): wagudesk's superadmins only ([auth]
//! superadmins, signed in here). A panel on the left lists the teams (with
//! their credit at a glance and totals); one team at a time on the right
//! (`/admin?team=<id>`, the first by default): links, AI credit, model,
//! payments, members (the users file) and history (wgd-llm's admin API,
//! LLM_URL with LLM_ADMIN_KEY, on wgd-auth's own network). Two actions: give
//! extra credit (free), change the team's model. Forms carry a signed token
//! (kind "admin", bound to the signed-in email, one hour); after each
//! action, back to the team with a fixed message (no text from the query is
//! shown).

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

/// Free credit buttons (USD); any other amount in the field next to them.
const QUICK: [u32; 3] = [5, 10, 25];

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

fn usd(x: f64) -> String {
    format!("{x:.2} $")
}

/// "2026-12-10 14:05 UTC" from a Unix time.
pub(crate) fn when(secs: u64) -> String {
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

/// "2026-12" -> "décembre 2026".
fn month_fr(ym: &str) -> String {
    const M: [&str; 12] = ["janvier", "février", "mars", "avril", "mai", "juin", "juillet", "août", "septembre", "octobre", "novembre", "décembre"];
    match ym.split_once('-').and_then(|(y, m)| Some((y, m.parse::<usize>().ok()?))) {
        Some((y, m)) if (1..=12).contains(&m) => format!("{} {y}", M[m - 1]),
        _ => ym.to_string(),
    }
}

fn history_row(h: &Value) -> String {
    let at = h.get("at").and_then(Value::as_u64).map(when).unwrap_or_default();
    let by = h.get("by").and_then(Value::as_str).unwrap_or("?");
    let what = if let Some(m) = h.get("model").and_then(Value::as_str) {
        format!("<span class=\"pill grey\">modèle</span> → <b>{}</b>", esc(m))
    } else if let Some(c) = h.get("credit_usd").and_then(Value::as_f64) {
        match h.get("paid_chf").and_then(Value::as_f64) {
            Some(chf) => format!("<span class=\"pill pos\">achat</span> <b>+{}</b> · pack {}, {chf:.2} CHF", usd(c), esc(h.get("pack").and_then(Value::as_str).unwrap_or("?"))),
            None => format!("<span class=\"pill\">offert</span> <b>+{}</b>", usd(c)),
        }
    } else {
        "?".into()
    };
    format!("<tr><td class=\"when\">{}</td><td>{what}</td><td class=\"hide-sm\">{}</td></tr>", esc(&at), esc(by))
}

/// Credit level: "ok", "low" (under a quarter), "out", or "na" (unknown).
fn level(t: &Value) -> &'static str {
    let (Some(limit), Some(left)) = (t.get("limit").and_then(Value::as_f64), t.get("remaining").and_then(Value::as_f64)) else { return "na" };
    if left <= 0.005 {
        "out"
    } else if limit > 0.0 && left / limit < 0.25 {
        "low"
    } else {
        "ok"
    }
}

/// The site and MCP hosts from the chat's (chat-<id>.<domain>).
fn sibling(origin: &str, prefix: &str) -> Option<String> {
    let rest = origin.strip_prefix("https://chat-")?;
    Some(format!("https://{prefix}{rest}"))
}

#[derive(Deserialize, Default)]
pub struct Flash {
    #[serde(default)]
    team: String,
    #[serde(default)]
    ok: String,
    #[serde(default)]
    err: String,
    #[serde(default)]
    task: Option<u64>,
}

pub async fn page(State(app): St, h: HeaderMap, Query(q): Query<Flash>) -> Response {
    let email = match superadmin(&app, &h) {
        Ok(e) => e,
        Err(r) => return r,
    };
    let users = app.users.get();
    let token = app.signer.sign("admin", &AdminToken { e: email.clone(), exp: now() + 3600 });
    let data = llm(&app, reqwest::Method::GET, "/v1/admin/teams", None).await;
    let (teams, models, max) = match &data {
        Ok(v) => (
            v.get("teams").cloned().unwrap_or(Value::Null),
            v.get("models").and_then(Value::as_array).cloned().unwrap_or_default(),
            v.get("max_credit_usd").and_then(Value::as_f64).unwrap_or(50.0),
        ),
        Err(_) => (Value::Null, Vec::new(), 50.0),
    };
    let selected = if users.customers.contains_key(&q.team) { Some(q.team.as_str()) } else { users.customers.keys().next().map(String::as_str) };

    // ---- left panel: the teams, then totals ----
    let mut side = format!("<nav class=\"side\" aria-label=\"Équipes\"><h2>Équipes <span>{}</span></h2>", users.customers.len());
    let (mut used, mut left, mut chf, mut members) = (0.0, 0.0, 0.0, 0);
    for (id, c) in &users.customers {
        let t = teams.get(id).unwrap_or(&Value::Null);
        let g = |k: &str| t.get(k).and_then(Value::as_f64);
        used += g("used_month").unwrap_or(0.0);
        left += g("remaining").unwrap_or(0.0);
        chf += g("paid_chf_total").unwrap_or(0.0);
        members += c.users.len();
        let on = selected == Some(id.as_str());
        let lv = level(t);
        let sub = match g("remaining") {
            Some(r) => format!("{} restants", usd(r)),
            None => "crédit inconnu".into(),
        };
        side.push_str(&format!(
            "<a class=\"si{on}\" href=\"/admin?team={ide}\"{cur}><span class=\"ini\" aria-hidden=\"true\">{ini}</span><span class=\"txt\"><b>{name}</b><span><i class=\"dot {lv}\" aria-hidden=\"true\"></i>{sub}</span></span></a>",
            on = if on { " on" } else { "" },
            cur = if on { " aria-current=\"page\"" } else { "" },
            ide = esc(id),
            ini = esc(&ui::initial(&c.name)),
            name = esc(&c.name),
        ));
    }
    side.push_str(&format!(
        "<div class=\"tot\"><h2>Total</h2><div>Utilisé ce mois<b>{}</b></div><div>Crédit restant<b>{}</b></div><div>Ventes Stripe<b>{chf:.2} CHF</b></div><div>Membres<b>{members}</b></div></div></nav>",
        usd(used),
        usd(left),
    ));

    // ---- the selected team ----
    let mut main = String::from("<div class=\"main\">");
    match q.ok.as_str() {
        "credit" => main.push_str(&format!("<div class=\"flash\" role=\"status\">{}<span>Crédit offert.</span></div>", ui::ICON_CHECK_SM)),
        "model" => main.push_str(&format!("<div class=\"flash\" role=\"status\">{}<span>Modèle changé : il s'applique dès le prochain message.</span></div>", ui::ICON_CHECK_SM)),
        _ => {}
    }
    // The selected team as wgd-cp has it (members, BYOK), its last task.
    let cp = match selected {
        Some(id) if app.cp.is_some() => crate::manage::team(&app, id, &email).await,
        _ => None,
    };
    let (banner, refresh) = cp.as_ref().map(|d| crate::manage::task_banner(d, q.task)).unwrap_or_default();
    main.push_str(&banner);
    let domains = cp.as_ref().and_then(|d| d.get("domains")).and_then(Value::as_str).unwrap_or("").to_string();
    match q.err.as_str() {
        "" => {}
        e if crate::manage::flash(e, &domains).is_some() => main.push_str(&ui::alert(&crate::manage::flash(e, &domains).unwrap_or_default())),
        "expired" => main.push_str(&ui::alert("Le formulaire a expiré : rechargez la page et recommencez.")),
        "amount" => main.push_str(&ui::alert(&format!("Montant invalide : de 1 à {max:.0} $."))),
        _ => main.push_str(&ui::alert("L'action n'a pas abouti (wgd-llm) : rien n'a changé, ou le changement suivra dans les 15 minutes. Voir les logs de wgd-llm.")),
    }
    if let Err(e) = &data {
        main.push_str(&ui::alert(&format!("Crédit IA indisponible : {}.", esc(e))));
    }
    match selected.and_then(|id| users.customers.get(id).map(|c| (id, c))) {
        None => main.push_str("<h1>Administration</h1><p class=\"lede\" style=\"margin:0\">Aucune équipe déployée.</p>"),
        Some((id, c)) => {
            let t = teams.get(id).cloned().unwrap_or(Value::Null);
            let manage = cp.as_ref().map(|d| crate::manage::panels(id, d, &crate::team::sign(&app, &email, id), "admin"));
            team_view(&mut main, id, c, &t, &models, max, &token, Mode::Super, manage);
        }
    }
    main.push_str("</div>");

    let card = format!("<div class=\"adm\">{side}{main}</div>");
    let foot = format!("<p class=\"foot\"><a href=\"/\">Vos espaces</a> · Connecté·e : {} · <a href=\"/logout\">Se déconnecter</a></p>", esc(&email));
    ui::page_full(StatusCode::OK, "Administration", &card, &foot, "", true, refresh.then_some(2))
}

/// Who looks at a team: wagudesk's superadmin (/admin) or one of the
/// team's admins (/team/<id>, team.rs).
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Mode {
    Super,
    Team,
}

/// `manage`: the members, the team's key and its changes (manage.rs, when
/// wgd-cp is there): in place of the read-only members.
#[allow(clippy::too_many_arguments)]
pub(crate) fn team_view(out: &mut String, id: &str, c: &crate::Customer, t: &Value, models: &[Value], max: f64, token: &str, mode: Mode, manage: Option<String>) {
    let base = match mode {
        Mode::Super => "/admin".to_string(),
        Mode::Team => format!("/team/{}", esc(id)),
    };
    let f = |k: &str| t.get(k).and_then(Value::as_f64);
    let o = c.origin.trim_end_matches('/');
    let mut chips = format!("<a class=\"chip\" href=\"{}/\">Chat {}</a>", esc(o), ui::ICON_EXT);
    if let Some(site) = sibling(o, "") {
        chips.push_str(&format!("<a class=\"chip\" href=\"{}/\">Site {}</a>", esc(&site), ui::ICON_EXT));
    }
    if mode == Mode::Super {
        chips.push_str(&format!("<a class=\"chip\" href=\"/team/{}\">Page d'équipe</a>", esc(id)));
    }
    // "décembre" (this month's name; the year goes without saying).
    let month = t.get("month").and_then(Value::as_str).map(month_fr).and_then(|m| m.split(' ').next().map(str::to_string)).unwrap_or_else(|| "ce mois".into());
    out.push_str(&format!(
        "<header class=\"head\"><span class=\"ini\" aria-hidden=\"true\">{ini}</span><div><h1>{name}</h1><div class=\"sub\"><code>{ide}</code><span>·</span><span>{host}</span></div></div><div class=\"chips\">{chips}</div></header>",
        ini = esc(&ui::initial(&c.name)),
        name = esc(&c.name),
        ide = esc(id),
        host = esc(o.trim_start_matches("https://")),
    ));

    let ide = esc(id);
    let tok = esc(token);
    let hidden = format!("<input type=\"hidden\" name=\"t\" value=\"{tok}\"><input type=\"hidden\" name=\"team\" value=\"{ide}\">");
    let mut panels = String::new();

    if let Some(limit) = f("limit") {
        let remaining = f("remaining").unwrap_or(0.0);
        let ratio = if limit > 0.0 { (remaining / limit).clamp(0.0, 1.0) } else { 0.0 };
        out.push_str(&format!(
            "<div class=\"stats\"><div><span>Crédit restant</span><b class=\"lv-{lv}\">{}</b><i class=\"gauge\"><i style=\"width:{}%\"></i></i><small>sur {} ce mois</small></div>\
             <div><span>Utilisé en {month}</span><b>{}</b><small>forfait mensuel {}</small></div>\
             <div><span>Crédit en plus</span><b>{}</b><small>gardé jusqu'à épuisement</small></div>\
             <div><span>Dépensé au total</span><b>{}</b><small>depuis la création de l'équipe</small></div></div>",
            usd(remaining),
            (ratio * 100.0).round(),
            usd(limit),
            usd(f("used_month").unwrap_or(0.0)),
            usd(f("monthly_usd").unwrap_or(0.0)),
            usd(f("extra_left").unwrap_or(0.0)),
            usd(f("used_total").unwrap_or(0.0)),
            lv = level(t),
        ));

        // Credit: given (superadmin) or bought (team admin).
        match mode {
            Mode::Super => {
                let quick: String = QUICK
                    .iter()
                    .map(|n| format!("<form method=\"post\" action=\"/admin/credit\" class=\"inline\">{hidden}<input type=\"hidden\" name=\"usd\" value=\"{n}\"><button class=\"btn sm\" type=\"submit\">+{n} $</button></form>"))
                    .collect();
                panels.push_str(&format!(
                    "<section class=\"panel\"><h2>Offrir du crédit</h2><p class=\"hint\">Gratuit pour l'équipe : ajouté au crédit en plus, gardé jusqu'à épuisement (de 1 à {max:.0} $).</p>\
                     <div class=\"row quick\">{quick}</div>\
                     <form method=\"post\" action=\"/admin/credit\" class=\"inline\">{hidden}<label>Autre montant ($)<input type=\"number\" name=\"usd\" min=\"1\" max=\"{max:.0}\" step=\"1\" placeholder=\"15\" required></label><button class=\"btn sm primary\" type=\"submit\">Offrir</button></form></section>"
                ));
            }
            Mode::Team => {
                let packs = t.get("packs").and_then(Value::as_array).cloned().unwrap_or_default();
                let mut p = String::from("<section class=\"panel\"><h2>Acheter du crédit</h2><p class=\"hint\">Paiement par carte (Stripe). Le crédit s'ajoute au crédit en plus dès que le paiement est confirmé, et reste jusqu'à épuisement.</p>");
                if packs.is_empty() {
                    p.push_str("<p class=\"empty\">Aucun pack en vente pour l'instant.</p>");
                } else {
                    p.push_str("<div class=\"packs\">");
                    for k in &packs {
                        let name = k.get("name").and_then(Value::as_str).unwrap_or("");
                        p.push_str(&format!(
                            "<form method=\"post\" action=\"/team/{ide}/buy\">{hidden}<input type=\"hidden\" name=\"pack\" value=\"{}\"><button class=\"pack\" type=\"submit\"><b>{}</b><span>{:.2} CHF</span></button></form>",
                            esc(name),
                            usd(k.get("credit_usd").and_then(Value::as_f64).unwrap_or(0.0)),
                            k.get("price_chf").and_then(Value::as_f64).unwrap_or(0.0),
                        ));
                    }
                    p.push_str("</div>");
                }
                p.push_str("</section>");
                panels.push_str(&p);
            }
        }

        // Model.
        let current = t.pointer("/model/name").and_then(Value::as_str).unwrap_or("");
        let cur = models.iter().find(|m| m.get("name").and_then(Value::as_str) == Some(current));
        let s = |m: Option<&Value>, k: &str| m.and_then(|m| m.get(k)).and_then(Value::as_str).unwrap_or("").to_string();
        let mut tags = format!("<span class=\"tag\">{}</span>", esc(&s(cur, "model")));
        for p in cur.and_then(|m| m.get("providers")).and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
            tags.push_str(&format!("<span class=\"tag\">via {}</span>", esc(p)));
        }
        if cur.and_then(|m| m.get("reasoning")).and_then(Value::as_bool) == Some(true) {
            tags.push_str("<span class=\"tag\">raisonnement</span>");
        }
        let options: String = models
            .iter()
            .map(|m| {
                let n = m.get("name").and_then(Value::as_str).unwrap_or("");
                format!("<option value=\"{}\"{}>{}</option>", esc(n), if n == current { " selected" } else { "" }, esc(m.get("label").and_then(Value::as_str).unwrap_or(n)))
            })
            .collect();
        panels.push_str(&format!(
            "<section class=\"panel\"><h2>Modèle</h2><p class=\"mname\">{label}</p><p class=\"mnote\">{note}</p><div class=\"tags\">{tags}</div>\
             <form method=\"post\" action=\"{base}/model\" class=\"inline\">{hidden}<label class=\"grow\">Changer pour<select name=\"name\">{options}</select></label><button class=\"btn sm\" type=\"submit\">Changer</button></form></section>",
            label = esc(t.pointer("/model/label").and_then(Value::as_str).unwrap_or("?")),
            note = esc(&s(cur, "note")),
        ));

        // Payments.
        let pending = t.get("pending").and_then(Value::as_array).cloned().unwrap_or_default();
        let mut pay = match mode {
            Mode::Super => format!(
                "<section class=\"panel full\"><h2>Paiements <span class=\"n\">{}</span></h2><div class=\"kv\"><div><span>Ventes</span><b>{:.2} CHF</b></div><div><span>Crédit acheté</span><b>{}</b></div><div><span>Crédit offert</span><b>{}</b></div></div>",
                if t.get("stripe_account").and_then(Value::as_bool) == Some(true) { "client Stripe créé" } else { "pas encore de client Stripe" },
                f("paid_chf_total").unwrap_or(0.0),
                usd(f("bought_usd_total").unwrap_or(0.0)),
                usd(f("given_usd_total").unwrap_or(0.0)),
            ),
            Mode::Team => format!(
                "<section class=\"panel full\"><h2>Achats</h2><div class=\"kv\"><div><span>Payé</span><b>{:.2} CHF</b></div><div><span>Crédit acheté</span><b>{}</b></div><div><span>Offert par wagudesk</span><b>{}</b></div></div>",
                f("paid_chf_total").unwrap_or(0.0),
                usd(f("bought_usd_total").unwrap_or(0.0)),
                usd(f("given_usd_total").unwrap_or(0.0)),
            ),
        };
        if pending.is_empty() {
            pay.push_str(&format!("<p class=\"empty\">{} achat(s) réglé(s), aucun paiement en attente.</p>", t.get("paid_count").and_then(Value::as_u64).unwrap_or(0)));
        } else {
            pay.push_str("<div class=\"tbl\"><table><thead><tr><th>En attente depuis</th><th>Pack</th><th>Par</th></tr></thead><tbody>");
            for p in &pending {
                pay.push_str(&format!(
                    "<tr><td class=\"when\">{}</td><td>{}</td><td>{}</td></tr>",
                    esc(&p.get("created").and_then(Value::as_u64).map(when).unwrap_or_default()),
                    esc(p.get("pack").and_then(Value::as_str).unwrap_or("?")),
                    esc(p.get("by").and_then(Value::as_str).unwrap_or("?")),
                ));
            }
            pay.push_str("</tbody></table></div>");
        }
        pay.push_str("</section>");
        panels.push_str(&pay);
    } else if t.get("byok").and_then(Value::as_bool) == Some(true) {
        out.push_str("<div class=\"stats one\"><div><span>Crédit IA</span><b>Clé de l'équipe</b><small>l'IA est payée sur le compte OpenRouter de l'équipe</small></div></div>");
    } else if !t.is_null() {
        out.push_str(&ui::alert("Crédit IA indisponible pour cette équipe (OpenRouter injoignable)."));
    }

    if let Some(m) = manage {
        panels.push_str(&m);
    } else {
    // Members.
    let admins = c.users.iter().filter(|m| m.role == "admin").count();
    let pw = c.users.iter().filter(|m| !m.password_hash.is_empty()).count();
    let mut mem = format!(
        "<section class=\"panel full\"><h2>Membres <span class=\"n\">{} · {admins} admin{} · {pw} avec mot de passe</span></h2><div class=\"tbl\"><table><thead><tr><th>Membre</th><th>Login</th><th>Rôle</th><th class=\"hide-sm\">Mot de passe</th></tr></thead><tbody>",
        c.users.len(),
        if admins > 1 { "s" } else { "" },
    );
    for m in &c.users {
        let who = if m.name.is_empty() { esc(&m.email) } else { format!("{}<span>{}</span>", esc(&m.name), esc(&m.email)) };
        mem.push_str(&format!(
            "<tr><td class=\"who\">{who}</td><td><code>{}</code></td><td>{}</td><td class=\"hide-sm\">{}</td></tr>",
            esc(&m.login),
            if m.role == "admin" { "<span class=\"pill\">admin</span>" } else { "membre" },
            if m.password_hash.is_empty() { "—" } else { "oui" }
        ));
    }
    mem.push_str("</tbody></table></div></section>");
    panels.push_str(&mem);
    }

    // History.
    let hist = t.get("history").and_then(Value::as_array).cloned().unwrap_or_default();
    panels.push_str("<section class=\"panel full\"><h2>Historique</h2>");
    if hist.is_empty() {
        panels.push_str("<p class=\"empty\">Rien pour l'instant : les achats, le crédit offert et les changements de modèle s'afficheront ici.</p>");
    } else {
        panels.push_str("<div class=\"tbl\"><table><thead><tr><th>Date</th><th>Événement</th><th class=\"hide-sm\">Par</th></tr></thead><tbody>");
        for h in &hist {
            panels.push_str(&history_row(h));
        }
        panels.push_str("</tbody></table></div>");
    }
    panels.push_str("</section>");
    out.push_str(&format!("<div class=\"panels\">{panels}</div>"));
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
    let id: String = team.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
    redirect(&format!("/admin?team={id}&{flash}"))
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
