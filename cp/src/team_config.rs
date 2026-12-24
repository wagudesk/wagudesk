//! The sections of a team's customer.toml that only `wgd` or a hand edit
//! changed before (docs/developers/superadmin-parity.md): the assistant's
//! skills, the sign-in domains and the members' passwords, the mailboxes,
//! accounting, DNS, the browser's sites, the MQTT broker, the code
//! repositories of wagudesk's org. The same functions serve the CLI
//! (`wgd team-config <id> <section>`, the section's JSON on stdin) and
//! wgd-cp's API (cp/src/serve_config.rs runs that command as a task).
//!
//! - Each change: customer.toml by a commit (author: who acted; toml_edit,
//!   comments kept), pushed, then what must follow: the team deployed again
//!   (the stack reads these sections when it is deployed), or sync-users
//!   (the sign-in). One line in the team's history either way.
//! - Checked as wgd reads them when it deploys: the file parsed as
//!   CustomerFile, then the section's own checks (mail::check,
//!   dns::valid_zones, gh_app's names), plus what the agent would refuse
//!   (the browser's sites, the broker's address and topics).
//! - A member's password: kept where `wgd set-password` keeps it (the vault,
//!   <id>/login/<login>), then sync-users (wgd-auth's users.json, the
//!   gateway). Never printed, never in the history.

use anyhow::{anyhow, bail, Context, Result};
use serde_json::{json, Value};
use std::io::Read;
use toml_edit::{Array, DocumentMut, InlineTable, Item, Table};

use crate::{remote, secrets, team, Ctx, CustomerFile};

/// The sections changed by a commit (the password is apart: the vault).
pub const SECTIONS: [&str; 8] = ["agent", "signin", "mail", "compta", "dns", "browser", "mqtt", "repos"];

/// How the change is named in the history and the tasks.
pub fn action(section: &str) -> String {
    format!("config.{section}")
}

fn text<'a>(b: &'a Value, k: &str) -> &'a str {
    b.get(k).and_then(Value::as_str).unwrap_or("").trim()
}

/// A list of texts (trimmed, the empty ones left out).
fn strs(b: &Value, k: &str) -> Result<Vec<String>> {
    match b.get(k) {
        None | Some(Value::Null) => Ok(vec![]),
        Some(Value::Array(a)) => {
            let mut v = Vec::new();
            for x in a {
                let x = x.as_str().with_context(|| format!("{k}: a list of texts"))?.trim();
                if !x.is_empty() {
                    v.push(x.to_string());
                }
            }
            Ok(v)
        }
        Some(_) => bail!("{k}: a list of texts"),
    }
}

fn one_line(k: &str, v: &str, max: usize) -> Result<()> {
    if v.chars().count() > max || v.chars().any(|c| c.is_control()) {
        bail!("{k}: one line, {max} characters at most");
    }
    Ok(())
}

fn flag(b: &Value, k: &str, default: bool) -> Result<bool> {
    match b.get(k) {
        None | Some(Value::Null) => Ok(default),
        Some(Value::Bool(x)) => Ok(*x),
        Some(_) => bail!("{k}: true or false"),
    }
}

fn host_ok(h: &str) -> bool {
    !h.is_empty() && h.len() <= 253 && !h.starts_with(['.', '-']) && !h.ends_with(['.', '-']) && h.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
}

fn array(v: &[String]) -> Item {
    toml_edit::value(v.iter().map(String::as_str).collect::<Array>())
}

/// The top-level table `k`, made if missing.
fn table<'a>(doc: &'a mut DocumentMut, k: &str) -> Result<&'a mut Table> {
    if doc.get(k).is_none() {
        doc[k] = toml_edit::table();
    }
    doc[k].as_table_mut().with_context(|| format!("customer.toml: {k} is not a table"))
}

fn remove_key(doc: &mut DocumentMut, t: &str, k: &str) {
    if let Some(t) = doc.get_mut(t).and_then(|t| t.as_table_like_mut()) {
        t.remove(k);
    }
}

/// `[[<parent>.<k>]]`, made if missing.
fn tables<'a>(doc: &'a mut DocumentMut, parent: &str, k: &str) -> Result<&'a mut toml_edit::ArrayOfTables> {
    let p = table(doc, parent)?;
    p.set_implicit(true);
    if p.get(k).is_none() {
        p[k] = Item::ArrayOfTables(toml_edit::ArrayOfTables::new());
    }
    p[k].as_array_of_tables_mut().with_context(|| format!("customer.toml: {parent}.{k} is not [[{parent}.{k}]]"))
}

fn get_str(t: &Table, k: &str) -> String {
    t.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string()
}

/// customer.toml with section `section` changed as `b` says (formatting and
/// comments kept), and what changed in words; or why not.
pub fn edit(id: &str, text: &str, section: &str, b: &Value) -> Result<(String, String)> {
    let mut doc: DocumentMut = text.parse().context("customer.toml")?;
    let detail = match section {
        "agent" => agent(&mut doc, b)?,
        "signin" => signin(&mut doc, b)?,
        "mail" => mail(&mut doc, b)?,
        "compta" => compta(&mut doc, b)?,
        "dns" => dns(&mut doc, b)?,
        "browser" => browser(&mut doc, b)?,
        "mqtt" => mqtt(&mut doc, b)?,
        "repos" => repos(&mut doc, b)?,
        _ => bail!("section: {} or password", SECTIONS.join(", ")),
    };
    let out = doc.to_string();
    if out == text {
        bail!("nothing changes");
    }
    // As wgd reads it when it deploys the team.
    let cf: CustomerFile = toml::from_str(&out).map_err(|e| anyhow!("customer.toml after the change: {}", e.message()))?;
    if cf.customer.id != id {
        bail!("customer.toml is for {:?}", cf.customer.id);
    }
    match section {
        "mail" => crate::mail::check(&cf)?,
        "dns" => {
            crate::dns::valid_zones(&cf.dns)?;
        }
        _ => {}
    }
    Ok((out, detail))
}

// ---- the sections ---------------------------------------------------------

/// [agent] skills: off (the line removed, the default), catalog, import.
fn agent(doc: &mut DocumentMut, b: &Value) -> Result<String> {
    let m: crate::SkillsMode = serde_json::from_value(b.get("skills").cloned().unwrap_or(Value::Null)).map_err(|_| anyhow!("skills: off, catalog or import"))?;
    if m == crate::SkillsMode::Off {
        remove_key(doc, "agent", "skills");
        return Ok("skills off".into());
    }
    table(doc, "agent")?["skills"] = toml_edit::value(m.env());
    Ok(format!("skills {}", m.env()))
}

/// [customer] sso_domain: the team's usual domains (none: the line removed).
fn signin(doc: &mut DocumentMut, b: &Value) -> Result<String> {
    let mut v: Vec<String> = Vec::new();
    for d in strs(b, "domains")? {
        let d = d.trim_start_matches('@').to_ascii_lowercase();
        if !team::valid_email(&format!("x@{d}")) {
            bail!("domain {d:?}: e.g. atelier.ch");
        }
        if !v.contains(&d) {
            v.push(d);
        }
    }
    if v.len() > 10 {
        bail!("domains: 10 at most");
    }
    let c = table(doc, "customer")?;
    match v.len() {
        0 => {
            c.remove("sso_domain");
        }
        1 => c["sso_domain"] = toml_edit::value(v[0].as_str()),
        _ => c["sso_domain"] = array(&v),
    }
    Ok(if v.is_empty() { "domains: none".into() } else { format!("domains {}", v.join(", ")) })
}

/// A mail server of a mailbox (imap, smtp), or None when no host is given.
fn mail_server(k: &str, s: Option<&Value>) -> Result<Option<InlineTable>> {
    let Some(s) = s.filter(|s| !text(s, "host").is_empty()) else { return Ok(None) };
    let host = text(s, "host").to_ascii_lowercase();
    if !host_ok(&host) {
        bail!("mail account: {k} host {host:?}");
    }
    let port = match s.get("port") {
        Some(Value::Number(n)) => n.as_u64(),
        Some(Value::String(x)) => x.trim().parse().ok(),
        _ => None,
    };
    let Some(port) = port.filter(|p| (1..=65535).contains(p)) else { bail!("mail account: {k} port, 1 to 65535") };
    let security = if text(s, "security").is_empty() { "tls" } else { text(s, "security") };
    if !["tls", "starttls"].contains(&security) {
        bail!("mail account: {k} security {security:?} (tls or starttls)");
    }
    let mut t = InlineTable::new();
    t.insert("host", host.into());
    t.insert("port", (port as i64).into());
    t.insert("security", security.into());
    let user = text(s, "user");
    if !user.is_empty() {
        one_line(&format!("mail account: {k} user"), user, 254)?;
        t.insert("user", user.into());
    }
    Ok(Some(t))
}

/// One [[mail.accounts]] from the page's fields.
fn mail_table(a: &Value) -> Result<Table> {
    let id = text(a, "id");
    if id.is_empty() || id.len() > 40 || !id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "._-".contains(c)) {
        bail!("mail account {id:?}: id must be [a-z0-9._-], 40 at most");
    }
    let email = text(a, "email").to_ascii_lowercase();
    if !team::valid_email(&email) {
        bail!("mail account {id}: email {email:?}");
    }
    let mut t = Table::new();
    t["id"] = toml_edit::value(id);
    t["email"] = toml_edit::value(email);
    let name = text(a, "name");
    if !name.is_empty() {
        one_line(&format!("mail account {id}: name"), name, 80)?;
        t["name"] = toml_edit::value(name);
    }
    let owner = text(a, "owner");
    if !owner.is_empty() {
        t["owner"] = toml_edit::value(owner);
    }
    let provider = text(a, "provider").to_ascii_lowercase();
    if !provider.is_empty() {
        if !["infomaniak", "gmail"].contains(&provider.as_str()) {
            bail!("mail account {id}: provider {provider:?} (infomaniak, gmail, or give imap/smtp)");
        }
        t["provider"] = toml_edit::value(provider);
    }
    if let Some(s) = mail_server("imap", a.get("imap"))? {
        t["imap"] = toml_edit::value(s);
    }
    let send = flag(a, "send", true)?;
    if send {
        if let Some(s) = mail_server("smtp", a.get("smtp"))? {
            t["smtp"] = toml_edit::value(s);
        }
    } else {
        t["send"] = toml_edit::value(false);
    }
    let to = strs(a, "send_to")?;
    for x in &to {
        let ok = match x.strip_prefix('@') {
            Some(d) => team::valid_email(&format!("x@{d}")),
            None => team::valid_email(&x.to_ascii_lowercase()),
        };
        if !ok {
            bail!("mail account {id}: send_to {x:?} (an address or @domain)");
        }
    }
    if send && !to.is_empty() {
        t["send_to"] = array(&to.iter().map(|x| x.to_ascii_lowercase()).collect::<Vec<_>>());
    }
    Ok(t)
}

/// [[mail.accounts]]: {op: add|edit, account: {…}} or {op: remove, id}. The
/// id stays (the password is kept under it): remove and add again to rename.
fn mail(doc: &mut DocumentMut, b: &Value) -> Result<String> {
    let op = text(b, "op");
    if op == "remove" {
        let id = text(b, "id");
        let a = doc.get_mut("mail").and_then(|m| m.get_mut("accounts")).and_then(|a| a.as_array_of_tables_mut());
        let Some(a) = a else { bail!("no mailbox {id:?}") };
        let Some(i) = a.iter().position(|t| get_str(t, "id") == id) else { bail!("no mailbox {id:?}") };
        a.remove(i);
        return Ok(format!("mailbox {id} removed"));
    }
    if !["add", "edit"].contains(&op) {
        bail!("op: add, edit or remove");
    }
    let t = mail_table(b.get("account").context("account: the mailbox")?)?;
    let id = get_str(&t, "id");
    let email = get_str(&t, "email");
    let a = tables(doc, "mail", "accounts")?;
    let at = a.iter().position(|x| get_str(x, "id") == id);
    match (op, at) {
        ("add", Some(_)) => bail!("mail account {id}: twice"),
        ("add", None) => {
            a.push(t);
            Ok(format!("mailbox {id} ({email}) added"))
        }
        (_, None) => bail!("no mailbox {id:?}"),
        (_, Some(i)) => {
            let old = a.get_mut(i).unwrap();
            let decor = old.decor().clone();
            *old = t;
            *old.decor_mut() = decor;
            Ok(format!("mailbox {id} ({email}) changed"))
        }
    }
}

/// [compta] url: the team's Dolibarr (https), "" to remove it.
fn compta(doc: &mut DocumentMut, b: &Value) -> Result<String> {
    let url = text(b, "url").trim_end_matches('/');
    if url.is_empty() {
        remove_key(doc, "compta", "url");
        return Ok("Dolibarr address removed".into());
    }
    let host = url.strip_prefix("https://").map(|r| r.split(['/', ':', '?', '#']).next().unwrap_or("")).unwrap_or("");
    if url.len() > 300 || !host_ok(host) || !host.contains('.') || url.chars().any(|c| c.is_whitespace() || c.is_control() || "\"'<>\\".contains(c)) {
        bail!("compta url {url:?}: https://<the Dolibarr's address>");
    }
    table(doc, "compta")?["url"] = toml_edit::value(url);
    Ok(format!("Dolibarr {url}"))
}

/// [dns]: provider, zones, protected names ("*.x": everything under x).
fn dns(doc: &mut DocumentMut, b: &Value) -> Result<String> {
    let provider = if text(b, "provider").is_empty() { "infomaniak".to_string() } else { text(b, "provider").to_ascii_lowercase() };
    let norm = |v: Vec<String>| v.into_iter().map(|x| x.trim_end_matches('.').to_ascii_lowercase()).collect::<Vec<_>>();
    let zones = norm(strs(b, "zones")?);
    let protected = norm(strs(b, "protected")?);
    for p in &protected {
        if !host_ok(p.strip_prefix("*.").unwrap_or(p)) {
            bail!("[dns] protected {p:?}: a name, or *.<name> for everything under it");
        }
    }
    if zones.len() > 50 || protected.len() > 200 {
        bail!("[dns]: 50 zones and 200 protected names at most");
    }
    let t = table(doc, "dns")?;
    if provider != "infomaniak" || t.contains_key("provider") {
        t["provider"] = toml_edit::value(provider.as_str());
    }
    t["zones"] = array(&zones);
    if protected.is_empty() {
        t.remove("protected");
    } else {
        t["protected"] = array(&protected);
    }
    Ok(format!("zones {}; protected {}", if zones.is_empty() { "none".into() } else { zones.join(", ") }, if protected.is_empty() { "none".into() } else { protected.join(", ") }))
}

/// [browser] sites: "portail.example.ch" (that host) or "*.example.ch".
fn browser(doc: &mut DocumentMut, b: &Value) -> Result<String> {
    let mut sites: Vec<String> = Vec::new();
    for s in strs(b, "sites")? {
        let s = s.trim_end_matches('.').to_ascii_lowercase();
        let host = s.strip_prefix("*.").unwrap_or(&s);
        if !host_ok(host) || !host.contains('.') {
            bail!("browser site {s:?}: a host (portail.example.ch) or *.example.ch, no https:// nor path");
        }
        if !sites.contains(&s) {
            sites.push(s);
        }
    }
    if sites.len() > 50 {
        bail!("browser sites: 50 at most");
    }
    if sites.is_empty() {
        remove_key(doc, "browser", "sites");
    } else {
        table(doc, "browser")?["sites"] = array(&sites);
    }
    Ok(if sites.is_empty() { "browser sites: none".into() } else { format!("browser sites {}", sites.join(", ")) })
}

/// A broker on this machine or the stack's network (agent/src/mqtt.rs
/// local_host): plain mqtt:// allowed there only.
fn local_host(h: &str) -> bool {
    h == "localhost" || h.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback()) || (!h.contains('.') && !h.contains(':'))
}

/// The broker's address as the agent accepts it (agent/src/mqtt.rs
/// parse_config): mqtts://host[:port], mqtt:// only on this machine, no
/// credentials in it.
fn mqtt_url(u: &str) -> Result<()> {
    let bad = || anyhow!("mqtt url {u:?}: mqtts://<broker>[:port]");
    let (scheme, rest) = u.split_once("://").ok_or_else(bad)?;
    let tls = match scheme {
        "mqtts" => true,
        "mqtt" => false,
        _ => return Err(bad()),
    };
    let auth = rest.split(['/', '?', '#']).next().unwrap_or("");
    if auth.contains('@') {
        bail!("mqtt url: no credentials in the address (the user below, the password a team secret)");
    }
    let (host, port) = match auth.rsplit_once(':') {
        Some((h, p)) => (h, Some(p)),
        None => (auth, None),
    };
    if !host_ok(host) || port.is_some_and(|p| p.parse::<u16>().map_or(true, |p| p == 0)) {
        return Err(bad());
    }
    if !tls && !local_host(host) {
        bail!("mqtt url: {host} is reached over the internet: mqtts:// (TLS) only");
    }
    Ok(())
}

/// An MQTT topic or filter as the agent accepts it (agent/src/mqtt.rs
/// check_filter).
fn mqtt_topic(f: &str) -> Result<()> {
    if f.is_empty() || f.len() > 200 {
        bail!("mqtt topic {f:?}: 1 to 200 characters");
    }
    if f.starts_with('$') {
        bail!("mqtt topic {f:?}: the broker's own topics ($…) are not for devices");
    }
    if f.chars().any(|c| c.is_control() || c == ',') {
        bail!("mqtt topic {f:?}: no control character nor comma");
    }
    let levels: Vec<&str> = f.split('/').collect();
    for (i, l) in levels.iter().enumerate() {
        if l.contains('#') && (*l != "#" || i + 1 != levels.len()) {
            bail!("mqtt topic {f:?}: `#` is the last level on its own (capteurs/#)");
        }
        if l.contains('+') && *l != "+" {
            bail!("mqtt topic {f:?}: `+` is a level on its own (capteurs/+/porte)");
        }
    }
    Ok(())
}

/// [mqtt]: url, username, topics; all empty: the table removed.
fn mqtt(doc: &mut DocumentMut, b: &Value) -> Result<String> {
    let (url, user) = (text(b, "url"), text(b, "username"));
    let mut topics: Vec<String> = Vec::new();
    for t in strs(b, "topics")? {
        mqtt_topic(&t)?;
        if !topics.contains(&t) {
            topics.push(t);
        }
    }
    if url.is_empty() && user.is_empty() && topics.is_empty() {
        doc.remove("mqtt");
        return Ok("broker removed".into());
    }
    if url.is_empty() || topics.is_empty() {
        bail!("mqtt: the broker's address and at least one topic");
    }
    mqtt_url(url)?;
    one_line("mqtt username", user, 128)?;
    if topics.len() > 50 {
        bail!("mqtt topics: 50 at most");
    }
    let t = table(doc, "mqtt")?;
    t["url"] = toml_edit::value(url);
    if user.is_empty() {
        t.remove("username");
    } else {
        t["username"] = toml_edit::value(user);
    }
    t["topics"] = array(&topics);
    Ok(format!("broker {url}, topics {}", topics.join(", ")))
}

/// One [[git.repos]] of wagudesk's org from the page's fields.
fn repo_table(r: &Value) -> Result<Table> {
    let name = text(r, "name");
    if !crate::gh_app::valid_name(name) {
        bail!("name {name:?}: letters, digits, - and _ (40 at most; not workspace, not user-…)");
    }
    let github = text(r, "github");
    if !github.is_empty() && !crate::gh_app::valid_repo(github) {
        bail!("repository {github:?}");
    }
    let description = text(r, "description");
    one_line("description", description, 300)?;
    let branch = if text(r, "default_branch").is_empty() { "main" } else { text(r, "default_branch") };
    let protected = strs(r, "protected")?;
    if let Some(b) = std::iter::once(branch).chain(protected.iter().map(String::as_str)).find(|b| !crate::gh_app::valid_branch(b)) {
        bail!("branch {b:?}");
    }
    let writers = if text(r, "writers").is_empty() { "admin" } else { text(r, "writers") };
    if !["admin", "all"].contains(&writers) {
        bail!("writers: admin or all");
    }
    let mut t = Table::new();
    t["name"] = toml_edit::value(name);
    if !github.is_empty() && github != name {
        t["github"] = toml_edit::value(github);
    }
    if !description.is_empty() {
        t["description"] = toml_edit::value(description);
    }
    t["default_branch"] = toml_edit::value(branch);
    if !protected.is_empty() {
        t["protected"] = array(&protected);
    }
    t["writers"] = toml_edit::value(writers);
    if !flag(r, "create_branches", true)? {
        t["create_branches"] = toml_edit::value(false);
    }
    Ok(t)
}

/// [[git.repos]] of wagudesk's org (a deploy key each, made by the deploy):
/// {op: add|edit, repo: {…}} or {op: remove, name}. Those on the team's own
/// GitHub (`owner`) are its GitHub panel's (cp/src/gh_app.rs).
fn repos(doc: &mut DocumentMut, b: &Value) -> Result<String> {
    let op = text(b, "op");
    let theirs = |t: &Table| t.get("owner").and_then(|v| v.as_str()).is_some();
    if op == "remove" {
        let name = text(b, "name");
        let a = doc.get_mut("git").and_then(|g| g.get_mut("repos")).and_then(|r| r.as_array_of_tables_mut());
        let Some(a) = a else { bail!("no repository {name}") };
        let Some(i) = a.iter().position(|t| get_str(t, "name") == name) else { bail!("no repository {name}") };
        if theirs(a.get(i).unwrap()) {
            bail!("{name}: on the team's own GitHub (its GitHub panel)");
        }
        a.remove(i);
        return Ok(format!("repository {name} removed"));
    }
    if !["add", "edit"].contains(&op) {
        bail!("op: add, edit or remove");
    }
    let t = repo_table(b.get("repo").context("repo: the repository")?)?;
    let name = get_str(&t, "name");
    let gh = |t: &Table| {
        let g = get_str(t, "github");
        if g.is_empty() { get_str(t, "name") } else { g }
    };
    let gh_name = gh(&t);
    let a = tables(doc, "git", "repos")?;
    let at = a.iter().position(|x| get_str(x, "name") == name);
    let other = a.iter().enumerate().any(|(i, x)| Some(i) != at && !theirs(x) && gh(x).eq_ignore_ascii_case(&gh_name));
    if other {
        bail!("{gh_name} is already there");
    }
    match (op, at) {
        ("add", Some(_)) => bail!("a repository is already named {name}"),
        ("add", None) => {
            a.push(t);
            Ok(format!("repository {name} ({gh_name}) added"))
        }
        (_, None) => bail!("no repository {name}"),
        (_, Some(i)) => {
            let old = a.get_mut(i).unwrap();
            if theirs(old) {
                bail!("{name}: on the team's own GitHub (its GitHub panel)");
            }
            let decor = old.decor().clone();
            *old = t;
            *old.decor_mut() = decor;
            Ok(format!("repository {name} ({gh_name}) changed"))
        }
    }
}

// ---- passwords ------------------------------------------------------------

/// A password given for a member: one line, from MIN_PUBLIC_PASSWORD (a
/// deployed stack refuses shorter ones) to 200 characters.
pub fn valid_password(pw: &str) -> Result<()> {
    if pw.chars().count() < crate::MIN_PUBLIC_PASSWORD {
        bail!("password: {} characters at least", crate::MIN_PUBLIC_PASSWORD);
    }
    if pw.chars().count() > 200 || pw.chars().any(|c| c.is_control()) {
        bail!("password: one line, 200 characters at most");
    }
    Ok(())
}

/// `login` is one of the team's members.
pub fn member_login(ctx: &Ctx, id: &str, login: &str) -> Result<()> {
    let cf = ctx.customer_file(id)?;
    if login.is_empty() || !cf.users.iter().any(|u| u.login() == login) {
        bail!("no member with the login {login:?}");
    }
    Ok(())
}

/// The member's password kept (the vault), then sync-users; not applied:
/// the password as it was.
fn password(ctx: &Ctx, id: &str, login: &str, pw: &str, remote_stack: bool) -> Result<()> {
    member_login(ctx, id, login)?;
    valid_password(pw)?;
    let path = ctx.secret(id, &format!("login/{login}"));
    let before = secrets::get_full(&path).ok();
    secrets::put(&path, pw)?;
    println!("  {id}: the password of {login} kept (never shown again)");
    if !ctx.cfg.auth.password {
        println!("  wagudesk.toml [auth] password = false: wgd-auth offers no password sign-in for now");
    }
    if let Err(e) = crate::sync_users(ctx, id, remote_stack) {
        let _ = match &before {
            Some(v) => secrets::put(&path, v),
            None => secrets::remove(&path),
        };
        return Err(e.context("not applied: the password is back as it was"));
    }
    Ok(())
}

// ---- the command (wgd-cp's task) ------------------------------------------

/// `wgd team-config <id> <section>`: the section's JSON on stdin (for
/// `password`: {login, password, generated}); committed, applied, recorded.
pub fn cmd(ctx: &Ctx, id: &str, section: &str, by: &str, remote_stack: bool) -> Result<()> {
    let mut input = String::new();
    std::io::stdin().read_to_string(&mut input)?;
    let b: Value = serde_json::from_str(&input).context("stdin: the section as JSON")?;
    if section == "password" {
        let login = text(&b, "login").to_string();
        let how = if b.get("generated").and_then(Value::as_bool) == Some(true) { "generated" } else { "set" };
        // Not trimmed: a password may end with a space.
        let pw = b.get("password").and_then(Value::as_str).unwrap_or("");
        let r = password(ctx, id, &login, pw, remote_stack);
        team::record(ctx, id, by, "config.password", &format!("password of {login} {how}"), r.as_ref().map(|_| ()).map_err(|e| format!("{e:#}")));
        return r;
    }
    let mut detail = section.to_string();
    let r = apply(ctx, id, section, &b, by, remote_stack, &mut detail);
    team::record(ctx, id, by, &action(section), &detail, r.as_ref().map(|_| ()).map_err(|e| format!("{e:#}")));
    r
}

fn apply(ctx: &Ctx, id: &str, section: &str, b: &Value, by: &str, remote_stack: bool, detail: &mut String) -> Result<()> {
    if !SECTIONS.contains(&section) {
        bail!("section: {} or password", SECTIONS.join(", "));
    }
    // Checked on the file as it is (a clear error at once), again after the pull.
    let now = std::fs::read_to_string(ctx.ws(id).join("customer.toml")).context("customer.toml")?;
    *detail = edit(id, &now, section, b)?.1;
    team::commit_customer(ctx, id, by, &format!("{section}: {detail}"), |t| edit(id, t, section, b).map(|x| x.0))?;
    // A mailbox gone: its password with it (a mailbox added again later
    // under the same id must not find an old one).
    if section == "mail" && text(b, "op") == "remove" {
        let path = ctx.mail_password_path(id, text(b, "id"));
        if secrets::exists(&path) {
            secrets::remove(&path)?;
            println!("  {id}: the password of mailbox {} removed", text(b, "id"));
        }
    }
    match section {
        "signin" => crate::sync_users(ctx, id, remote_stack),
        _ if remote_stack => {
            let images = team::server_images(ctx, id)?;
            remote::deploy(ctx, id, false, false, images.as_deref())
        }
        _ => {
            println!("  local stack: `wgd up {id}` applies it");
            Ok(())
        }
    }
}

// ---- what the page shows --------------------------------------------------

/// Every section's current values (never a secret: whether it is set).
pub fn view(ctx: &Ctx, id: &str) -> Result<Value> {
    let cf = ctx.customer_file(id)?;
    let domains = match &cf.customer.sso_domain {
        crate::Domains::One(d) => vec![d.clone()],
        crate::Domains::Many(v) => v.clone(),
    };
    let members: Vec<Value> = cf
        .users
        .iter()
        .map(|u| {
            let login = u.login();
            json!({ "login": login, "email": u.email.to_lowercase(), "name": u.name, "password": secrets::exists(&ctx.secret(id, &format!("login/{login}"))) })
        })
        .collect();
    let accounts: Vec<Value> = cf
        .mail
        .accounts
        .iter()
        .map(|a| {
            json!({ "id": a.id, "email": a.email, "name": a.name, "owner": a.owner, "provider": a.provider, "imap": a.imap, "smtp": a.smtp,
                    "send": a.send, "send_to": a.send_to, "password": secrets::exists(&ctx.mail_password_path(id, &a.id)) })
        })
        .collect();
    let models: Vec<Value> = ctx.cfg.llm.openrouter.as_ref().map(|o| o.models.iter().map(|m| json!({ "name": m.name, "label": m.label })).collect()).unwrap_or_default();
    let repos: Vec<&crate::GitRepo> = cf.git.repos.iter().filter(|r| r.owner.is_none()).collect();
    Ok(json!({
        "settings": { "memory": cf.agent.memory.as_str(), "llm_fallback": cf.llm.fallback, "models": models },
        "agent": { "skills": match cf.agent.skills { crate::SkillsMode::Off => "off", m => m.env() } },
        "signin": { "domains": domains, "members": members, "password_signin": ctx.cfg.auth.password, "min": crate::MIN_PUBLIC_PASSWORD },
        "mail": { "accounts": accounts, "logins": cf.users.iter().map(|u| u.login()).collect::<Vec<_>>() },
        "compta": { "url": cf.compta.url },
        "dns": { "provider": cf.dns.provider, "zones": cf.dns.zones, "protected": cf.dns.protected },
        "browser": { "sites": cf.browser.sites },
        "mqtt": { "url": cf.mqtt.url, "username": cf.mqtt.username, "topics": cf.mqtt.topics },
        "repos": { "list": repos, "org": ctx.cfg.github.org, "theirs": cf.git.repos.len() - repos.len() },
        "modules": { "mail": cf.modules.mail, "compta": cf.modules.compta, "dns": cf.modules.dns, "browser": cf.modules.browser, "mqtt": cf.modules.mqtt },
    }))
}

#[cfg(test)]
mod tests {
    use super::edit;
    use serde_json::json;

    const CT: &str = "# Acme\n[customer]\nid = \"acme\"\nname = \"Acme\" # the name\n\n[[users]]\nemail = \"ana@acme.test\"\nname = \"Ana\"\nrole = \"admin\"\n\n[modules]\nmail = true\n";

    #[test]
    fn skills_and_domains() {
        let (t, d) = edit("acme", CT, "agent", &json!({ "skills": "catalog" })).unwrap();
        assert!(t.contains("[agent]\nskills = \"catalog\"") && t.starts_with("# Acme") && d == "skills catalog");
        assert!(edit("acme", CT, "agent", &json!({ "skills": "on" })).is_err());
        assert_eq!(edit("acme", CT, "agent", &json!({ "skills": "off" })).unwrap_err().to_string(), "nothing changes");
        let (t, _) = edit("acme", CT, "signin", &json!({ "domains": ["@Acme.test", "acme.ch"] })).unwrap();
        assert!(t.contains("sso_domain = [\"acme.test\", \"acme.ch\"]") && t.contains("name = \"Acme\" # the name"));
        let (t, _) = edit("acme", &t, "signin", &json!({ "domains": ["acme.test"] })).unwrap();
        assert!(t.contains("sso_domain = \"acme.test\""));
        assert!(edit("acme", CT, "signin", &json!({ "domains": ["nodot"] })).is_err());
    }

    #[test]
    fn mailboxes() {
        let a = json!({ "op": "add", "account": { "id": "contact", "email": "Contact@acme.test", "provider": "infomaniak", "send_to": ["@acme.test"] } });
        let (t, _) = edit("acme", CT, "mail", &a).unwrap();
        assert!(t.contains("[[mail.accounts]]\nid = \"contact\"\nemail = \"contact@acme.test\"\nprovider = \"infomaniak\"\nsend_to = [\"@acme.test\"]"), "{t}");
        assert!(edit("acme", &t, "mail", &a).unwrap_err().to_string().contains("twice"));
        // No provider, no imap: what mail::check refuses.
        let e = edit("acme", CT, "mail", &json!({ "op": "add", "account": { "id": "x", "email": "x@acme.test" } })).unwrap_err();
        assert!(e.to_string().contains("no provider and no imap"), "{e}");
        let own = json!({ "op": "edit", "account": { "id": "contact", "email": "c@acme.test", "owner": "nobody", "imap": { "host": "imap.acme.test", "port": 993 }, "send": false } });
        assert!(edit("acme", &t, "mail", &own).unwrap_err().to_string().contains("not a user's login"));
        let ok = json!({ "op": "edit", "account": { "id": "contact", "email": "c@acme.test", "owner": "ana", "imap": { "host": "imap.acme.test", "port": 993 }, "send": false } });
        let (t2, _) = edit("acme", &t, "mail", &ok).unwrap();
        assert!(t2.contains("imap = { host = \"imap.acme.test\", port = 993, security = \"tls\" }\nsend = false"), "{t2}");
        let (t3, _) = edit("acme", &t2, "mail", &json!({ "op": "remove", "id": "contact" })).unwrap();
        assert!(!t3.contains("contact"));
    }

    #[test]
    fn connections() {
        let (t, _) = edit("acme", CT, "compta", &json!({ "url": "https://compta.acme.test/" })).unwrap();
        assert!(t.contains("[compta]\nurl = \"https://compta.acme.test\""));
        assert!(edit("acme", CT, "compta", &json!({ "url": "http://compta.acme.test" })).is_err());
        let (t, _) = edit("acme", CT, "dns", &json!({ "zones": ["Acme.test."], "protected": ["www.acme.test", "*.mail.acme.test"] })).unwrap();
        assert!(t.contains("zones = [\"acme.test\"]\nprotected = [\"www.acme.test\", \"*.mail.acme.test\"]"), "{t}");
        assert!(edit("acme", CT, "dns", &json!({ "provider": "ovh", "zones": ["acme.test"] })).unwrap_err().to_string().contains("only infomaniak"));
        assert!(edit("acme", CT, "dns", &json!({ "zones": ["bad zone"] })).is_err());
        let (t, _) = edit("acme", CT, "browser", &json!({ "sites": ["Portail.example.ch", "*.intra.example"] })).unwrap();
        assert!(t.contains("sites = [\"portail.example.ch\", \"*.intra.example\"]"));
        assert!(edit("acme", CT, "browser", &json!({ "sites": ["https://x.ch/login"] })).is_err());
        let (t, _) = edit("acme", CT, "mqtt", &json!({ "url": "mqtts://broker.acme.test:8883", "username": "wgd", "topics": ["capteurs/+/temp", "porte/#"] })).unwrap();
        assert!(t.contains("[mqtt]\nurl = \"mqtts://broker.acme.test:8883\"\nusername = \"wgd\"\ntopics = [\"capteurs/+/temp\", \"porte/#\"]"), "{t}");
        assert!(edit("acme", CT, "mqtt", &json!({ "url": "mqtt://broker.acme.test", "topics": ["a"] })).unwrap_err().to_string().contains("TLS"));
        assert!(edit("acme", CT, "mqtt", &json!({ "url": "mqtts://u:p@broker.acme.test", "topics": ["a"] })).is_err());
        assert!(edit("acme", CT, "mqtt", &json!({ "url": "mqtts://b.acme.test", "topics": ["a/#/b"] })).is_err());
        let (t2, _) = edit("acme", &t, "mqtt", &json!({})).unwrap();
        assert!(!t2.contains("[mqtt]"));
    }

    #[test]
    fn repositories() {
        let own = format!("{CT}\n[github]\ninstallation = 7\naccount = \"acme-gh\"\n\n[[git.repos]]\nname = \"app\"\nowner = \"acme-gh\"\ngithub = \"App\"\n");
        let add = json!({ "op": "add", "repo": { "name": "tools", "github": "acme-tools", "default_branch": "trunk", "protected": ["release"], "writers": "all", "create_branches": false } });
        let (t, _) = edit("acme", &own, "repos", &add).unwrap();
        assert!(t.contains("[[git.repos]]\nname = \"tools\"\ngithub = \"acme-tools\"\ndefault_branch = \"trunk\"\nprotected = [\"release\"]\nwriters = \"all\"\ncreate_branches = false"), "{t}");
        assert!(edit("acme", &t, "repos", &add).is_err());
        assert!(edit("acme", &t, "repos", &json!({ "op": "remove", "name": "app" })).unwrap_err().to_string().contains("own GitHub"));
        assert!(edit("acme", &t, "repos", &json!({ "op": "edit", "repo": { "name": "app" } })).unwrap_err().to_string().contains("own GitHub"));
        let (t2, _) = edit("acme", &t, "repos", &json!({ "op": "edit", "repo": { "name": "tools", "github": "acme-tools", "writers": "admin" } })).unwrap();
        assert!(t2.contains("name = \"tools\"\ngithub = \"acme-tools\"\ndefault_branch = \"main\"\nwriters = \"admin\""), "{t2}");
        assert!(edit("acme", &t, "repos", &json!({ "op": "add", "repo": { "name": "x", "default_branch": "a..b" } })).is_err());
        let (t3, _) = edit("acme", &t2, "repos", &json!({ "op": "remove", "name": "tools" })).unwrap();
        assert!(!t3.contains("tools") && t3.contains("name = \"app\""));
    }

    #[test]
    fn passwords() {
        assert!(super::valid_password("short").is_err());
        assert!(super::valid_password(&"x".repeat(16)).is_ok());
        assert!(super::valid_password(&format!("{}\n", "x".repeat(16))).is_err());
    }
}
