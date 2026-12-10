//! Self-service on the team page and the superadmin page, through wgd-cp's
//! API (CP_URL with CP_KEY, from wgd-auth's address only;
//! cp/src/serve.rs): members (add, remove, role) and the team's own
//! OpenRouter key (BYOK). wgd-auth says who acts (the signed-in email);
//! wgd-cp checks the right again and runs the change as a task. The page
//! then shows the task, reloading itself every 2 s (meta refresh: the CSP
//! allows no script) until it ends.
//!
//! The forms carry the team page's signed token (team.rs), the superadmin
//! page's ones too (`from=admin`: back there). No text from the query is
//! shown: errors come back as fixed codes (`err=`).

use crate::team::{form_ok, team_admin};
use crate::ui::{self, esc};
use crate::{App, St, redirect};
use axum::extract::{Form, Path, State};
use axum::http::HeaderMap;
use axum::response::Response;
use serde::Deserialize;
use serde_json::{Value, json};

/// wgd-cp: (status, JSON).
pub(crate) async fn cp(app: &App, method: reqwest::Method, path: &str, body: Option<Value>) -> Result<(u16, Value), String> {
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

fn enc(s: &str) -> String {
    s.bytes()
        .map(|b| if b.is_ascii_alphanumeric() || b"-_.".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") })
        .collect()
}

/// The team as wgd-cp has it (members, BYOK, history, last task), or None.
pub(crate) async fn team(app: &App, id: &str, email: &str) -> Option<Value> {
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

/// The message of an `err=` code, or None (not one of these).
pub(crate) fn flash(code: &str, domains: &str) -> Option<String> {
    let m = match code {
        "busy" => "Un autre changement de l'équipe est en cours : attendez qu'il se termine.".to_string(),
        "denied" => "Ce changement est réservé aux administrateurs de l'équipe.".to_string(),
        "exists" => "Cette personne fait déjà partie de l'équipe.".to_string(),
        "domain" => format!("Seules les adresses {} peuvent rejoindre l'équipe.", esc(domains)),
        "lastadmin" => "C'est le dernier administrateur de l'équipe : nommez d'abord un autre administrateur.".to_string(),
        "email" => "Adresse e-mail invalide.".to_string(),
        "name" => "Le nom doit faire de 1 à 80 caractères.".to_string(),
        "login" => "Cet identifiant est déjà pris dans l'équipe.".to_string(),
        "same" => "Ce membre a déjà ce rôle.".to_string(),
        "key" => "Ce n'est pas une clé OpenRouter (elle commence par sk-or-).".to_string(),
        "nokey" => "L'équipe n'a pas de clé à elle.".to_string(),
        "cp" => "Le changement n'a pas pu être lancé : réessayez dans un instant.".to_string(),
        _ => return None,
    };
    Some(m)
}

fn back(id: &str, from: &str, q: &str) -> Response {
    let id: String = id.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
    if from == "admin" {
        redirect(&format!("/admin?team={id}&{q}"))
    } else {
        redirect(&format!("/team/{id}?{q}"))
    }
}

async fn act(app: &App, id: &str, from: &str, path: &str, body: Value) -> Response {
    match cp(app, reqwest::Method::POST, &format!("/v1/teams/{}{path}", enc(id)), Some(body)).await {
        Ok((202, v)) => back(id, from, &format!("task={}", v.get("task").and_then(Value::as_u64).unwrap_or(0))),
        Ok((code, v)) => back(id, from, &format!("err={}", code_of(code, &v))),
        Err(_) => back(id, from, "err=cp"),
    }
}

#[derive(Deserialize)]
pub struct AddForm {
    t: String,
    #[serde(default)]
    from: String,
    email: String,
    name: String,
    role: String,
}

pub async fn add(State(app): St, h: HeaderMap, Path(id): Path<String>, Form(f): Form<AddForm>) -> Response {
    let email = match team_admin(&app, &h, &id) {
        Ok(e) => e,
        Err(r) => return r,
    };
    if !form_ok(&app, &email, &id, &f.t) {
        return back(&id, &f.from, "err=expired");
    }
    tracing::info!(email, team = id, member = f.email, role = f.role, "manage: add member");
    act(&app, &id, &f.from, "/members", json!({ "by": email, "email": f.email.trim(), "name": f.name.trim(), "role": f.role })).await
}

#[derive(Deserialize)]
pub struct MemberForm {
    t: String,
    #[serde(default)]
    from: String,
    email: String,
    #[serde(default)]
    role: String,
}

pub async fn remove(State(app): St, h: HeaderMap, Path(id): Path<String>, Form(f): Form<MemberForm>) -> Response {
    let email = match team_admin(&app, &h, &id) {
        Ok(e) => e,
        Err(r) => return r,
    };
    if !form_ok(&app, &email, &id, &f.t) {
        return back(&id, &f.from, "err=expired");
    }
    tracing::info!(email, team = id, member = f.email, "manage: remove member");
    act(&app, &id, &f.from, "/members/remove", json!({ "by": email, "email": f.email })).await
}

pub async fn role(State(app): St, h: HeaderMap, Path(id): Path<String>, Form(f): Form<MemberForm>) -> Response {
    let email = match team_admin(&app, &h, &id) {
        Ok(e) => e,
        Err(r) => return r,
    };
    if !form_ok(&app, &email, &id, &f.t) {
        return back(&id, &f.from, "err=expired");
    }
    tracing::info!(email, team = id, member = f.email, role = f.role, "manage: change role");
    act(&app, &id, &f.from, "/members/role", json!({ "by": email, "email": f.email, "role": f.role })).await
}

#[derive(Deserialize)]
pub struct KeyForm {
    t: String,
    #[serde(default)]
    from: String,
    #[serde(default)]
    key: String,
}

pub async fn byok(State(app): St, h: HeaderMap, Path(id): Path<String>, Form(f): Form<KeyForm>) -> Response {
    let email = match team_admin(&app, &h, &id) {
        Ok(e) => e,
        Err(r) => return r,
    };
    if !form_ok(&app, &email, &id, &f.t) {
        return back(&id, &f.from, "err=expired");
    }
    // The key itself is never logged.
    tracing::info!(email, team = id, "manage: team key (BYOK) set");
    act(&app, &id, &f.from, "/byok", json!({ "by": email, "key": f.key.trim() })).await
}

pub async fn byok_remove(State(app): St, h: HeaderMap, Path(id): Path<String>, Form(f): Form<KeyForm>) -> Response {
    let email = match team_admin(&app, &h, &id) {
        Ok(e) => e,
        Err(r) => return r,
    };
    if !form_ok(&app, &email, &id, &f.t) {
        return back(&id, &f.from, "err=expired");
    }
    tracing::info!(email, team = id, "manage: team key (BYOK) removed");
    act(&app, &id, &f.from, "/byok/remove", json!({ "by": email })).await
}

const ACTIONS: [(&str, &str); 5] = [
    ("member.add", "Ajout d'un membre"),
    ("member.remove", "Retrait d'un membre"),
    ("member.role", "Changement de rôle"),
    ("byok.set", "Clé OpenRouter de l'équipe"),
    ("byok.remove", "Retour au crédit wagudesk"),
];

fn action_label(a: &str) -> &str {
    ACTIONS.iter().find(|(k, _)| *k == a).map(|(_, v)| *v).unwrap_or(a)
}

/// The team's last task, when it runs or was just asked (`task` of the
/// query): the banner, and whether the page reloads itself.
pub(crate) fn task_banner(data: &Value, asked: Option<u64>) -> (String, bool) {
    let Some(t) = data.get("task").filter(|t| !t.is_null()) else { return (String::new(), false) };
    let n = t.get("id").and_then(Value::as_u64).unwrap_or(0);
    let state = t.get("state").and_then(Value::as_str).unwrap_or("");
    let label = esc(action_label(t.get("action").and_then(Value::as_str).unwrap_or("")));
    match state {
        "running" => {
            let log: Vec<String> = t.get("log").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::trim).filter(|l| !l.is_empty()).map(esc).collect();
            let tail = log.iter().rev().take(4).rev().cloned().collect::<Vec<_>>().join("<br>");
            (
                format!(
                    "<div class=\"flash run\" role=\"status\"><span class=\"spin\" aria-hidden=\"true\"></span><span><b>{label} en cours…</b> La page se met à jour seule.{}</span></div>",
                    if tail.is_empty() { String::new() } else { format!("<small class=\"log\">{tail}</small>") }
                ),
                true,
            )
        }
        "done" if asked == Some(n) => (format!("<div class=\"flash\" role=\"status\">{}<span>{label} : fait, appliqué au chat de l'équipe.</span></div>", ui::ICON_CHECK_SM), false),
        "failed" if asked == Some(n) => {
            let e = t.get("error").and_then(Value::as_str).unwrap_or("");
            let why = if e.contains("OpenRouter") {
                "OpenRouter n'a pas accepté la clé : vérifiez-la (elle doit être active) et recommencez.".to_string()
            } else if e.contains("push refused") {
                "Le dépôt de l'équipe a changé entre-temps : rien n'a été modifié, recommencez.".to_string()
            } else {
                format!("Le changement a échoué : {}", esc(e))
            };
            (ui::alert(&format!("{label} : {why}")), false)
        }
        _ => (String::new(), false),
    }
}

fn when(secs: u64) -> String {
    crate::admin::when(secs)
}

/// The members (editable), the team's key, and the changes' history.
pub(crate) fn panels(id: &str, data: &Value, token: &str, from: &str) -> String {
    let ide = esc(id);
    let hidden = format!("<input type=\"hidden\" name=\"t\" value=\"{}\"><input type=\"hidden\" name=\"from\" value=\"{}\">", esc(token), esc(from));
    let members = data.get("members").and_then(Value::as_array).cloned().unwrap_or_default();
    let busy = data.pointer("/task/state").and_then(Value::as_str) == Some("running");
    let dis = if busy { " disabled" } else { "" };
    let s = |m: &Value, k: &str| m.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let admins = members.iter().filter(|m| s(m, "role") == "admin").count();
    let mut out = format!(
        "<section class=\"panel full\" id=\"membres\"><h2>Membres <span class=\"n\">{} · {admins} admin{}</span></h2><div class=\"tbl\"><table><thead><tr><th>Membre</th><th class=\"hide-sm\">Login</th><th>Rôle</th><th></th></tr></thead><tbody>",
        members.len(),
        if admins > 1 { "s" } else { "" }
    );
    for m in &members {
        let (email, name, role) = (s(m, "email"), s(m, "name"), s(m, "role"));
        let who = if name.is_empty() { esc(&email) } else { format!("{}<span>{}</span>", esc(&name), esc(&email)) };
        let other = if role == "admin" { "member" } else { "admin" };
        let last = role == "admin" && admins <= 1;
        let em = esc(&email);
        let role_form = format!(
            "<form method=\"post\" action=\"/team/{ide}/members/role\" class=\"mini\">{hidden}<input type=\"hidden\" name=\"email\" value=\"{em}\"><input type=\"hidden\" name=\"role\" value=\"{other}\"><button class=\"link\" type=\"submit\"{}>{}</button></form>",
            if last || busy { " disabled title=\"Le dernier administrateur reste administrateur\"" } else { "" },
            if role == "admin" { "Retirer admin" } else { "Rendre admin" },
        );
        let remove_form = format!(
            "<form method=\"post\" action=\"/team/{ide}/members/remove\" class=\"mini\">{hidden}<input type=\"hidden\" name=\"email\" value=\"{em}\"><button class=\"link danger\" type=\"submit\"{}>Retirer</button></form>",
            if last || busy { " disabled" } else { "" },
        );
        out.push_str(&format!(
            "<tr><td class=\"who\">{who}</td><td class=\"hide-sm\"><code>{}</code></td><td>{}</td><td class=\"acts\">{role_form}{remove_form}</td></tr>",
            esc(&s(m, "login")),
            if role == "admin" { "<span class=\"pill\">admin</span>" } else { "membre" },
        ));
    }
    out.push_str("</tbody></table></div>");
    out.push_str(&format!(
        "<form method=\"post\" action=\"/team/{ide}/members\" class=\"inline add\">{hidden}\
         <label class=\"grow\">E-mail<input type=\"email\" name=\"email\" required maxlength=\"254\" placeholder=\"prenom@{dom}\" autocomplete=\"off\"></label>\
         <label class=\"grow\">Nom<input type=\"text\" name=\"name\" required maxlength=\"80\" placeholder=\"Prénom Nom\" autocomplete=\"off\"></label>\
         <label>Rôle<select name=\"role\"><option value=\"member\">membre</option><option value=\"admin\">admin</option></select></label>\
         <button class=\"btn sm primary\" type=\"submit\"{dis}>Ajouter</button></form>\
         <p class=\"hint\">Adresses {doms} seulement. La personne se connecte ensuite avec ce compte ; le chat la reconnaît dans la minute.</p></section>",
        dom = esc(data.get("domains").and_then(Value::as_str).unwrap_or("").split(',').next().unwrap_or("").trim().trim_start_matches('@')),
        doms = esc(data.get("domains").and_then(Value::as_str).unwrap_or("")),
    ));

    if data.get("byok_possible").and_then(Value::as_bool) == Some(true) {
        if data.get("byok").and_then(Value::as_bool) == Some(true) {
            out.push_str(&format!(
                "<section class=\"panel\"><h2>Clé OpenRouter <span class=\"pill pos\">celle de l'équipe</span></h2>\
                 <p class=\"hint\">L'assistant utilise la clé OpenRouter de l'équipe : les dépenses sont sur son compte OpenRouter, sans crédit wagudesk ni limite fixée ici. La clé n'est jamais réaffichée.</p>\
                 <form method=\"post\" action=\"/team/{ide}/byok\" class=\"inline\">{hidden}<label class=\"grow\">Remplacer par<input type=\"password\" name=\"key\" required placeholder=\"sk-or-…\" autocomplete=\"off\" spellcheck=\"false\"></label><button class=\"btn sm\" type=\"submit\"{dis}>Remplacer</button></form>\
                 <form method=\"post\" action=\"/team/{ide}/byok/remove\" class=\"inline\">{hidden}<button class=\"btn sm\" type=\"submit\"{dis}>Revenir au crédit wagudesk</button></form></section>"
            ));
        } else {
            out.push_str(&format!(
                "<section class=\"panel\"><h2>Votre propre clé OpenRouter</h2>\
                 <p class=\"hint\">Pour payer l'IA directement à OpenRouter : l'assistant utilise alors la clé de l'équipe, sans crédit wagudesk (ni limite, ni packs). Elle est vérifiée auprès d'OpenRouter, gardée chiffrée et jamais réaffichée.</p>\
                 <form method=\"post\" action=\"/team/{ide}/byok\" class=\"inline\">{hidden}<label class=\"grow\">Clé OpenRouter<input type=\"password\" name=\"key\" required placeholder=\"sk-or-…\" autocomplete=\"off\" spellcheck=\"false\"></label><button class=\"btn sm primary\" type=\"submit\"{dis}>Utiliser cette clé</button></form></section>"
            ));
        }
    }

    let hist = data.get("history").and_then(Value::as_array).cloned().unwrap_or_default();
    out.push_str("<section class=\"panel full\"><h2>Changements de l'équipe</h2>");
    if hist.is_empty() {
        out.push_str("<p class=\"empty\">Les membres ajoutés ou retirés et les changements de clé s'afficheront ici.</p>");
    } else {
        out.push_str("<div class=\"tbl\"><table><thead><tr><th>Date</th><th>Changement</th><th class=\"hide-sm\">Par</th></tr></thead><tbody>");
        for h in &hist {
            let ok = h.get("ok").and_then(Value::as_bool) == Some(true);
            out.push_str(&format!(
                "<tr><td class=\"when\">{}</td><td>{} {}{}</td><td class=\"hide-sm\">{}</td></tr>",
                esc(&h.get("at").and_then(Value::as_u64).map(when).unwrap_or_default()),
                if ok { "<span class=\"pill pos\">fait</span>" } else { "<span class=\"pill grey\">échec</span>" },
                esc(action_label(h.get("action").and_then(Value::as_str).unwrap_or(""))),
                match h.get("detail").and_then(Value::as_str).filter(|d| !d.is_empty()) {
                    Some(d) if !d.starts_with("key") => format!(" · {}", esc(d)),
                    _ => String::new(),
                },
                esc(h.get("by").and_then(Value::as_str).unwrap_or("?")),
            ));
        }
        out.push_str("</tbody></table></div>");
    }
    out.push_str("</section>");
    out
}
