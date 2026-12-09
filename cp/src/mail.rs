//! Mail (module `mail`): the team's mailboxes through mcp-mail (IMAP, SMTP).
//!
//! customer.toml [[mail.accounts]]: one per mailbox, shared by the team or
//! personal (`owner` = a user's login: only they see it). `provider` fills
//! in the servers (infomaniak, gmail); `imap` / `smtp` set them for any
//! other provider. Passwords (an app password for Gmail): gopass
//! <prefix>/<id>/mail/<account id>, set with `wgd mail-password`. mcp-mail
//! gets the resolved accounts with their passwords in MAIL_ACCOUNTS (base64
//! of JSON, in secrets.env when deployed); a mailbox without a password is
//! left out, with a warning.

use crate::util::{gopass_get, gopass_put};
use crate::{CustomerFile, Ctx};
use anyhow::{anyhow, bail, Result};
use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// customer.toml [mail].
#[derive(Deserialize, Default)]
pub struct MailSettings {
    #[serde(default)]
    pub accounts: Vec<MailAccount>,
}

#[derive(Deserialize, Serialize, Clone)]
pub struct Server {
    pub host: String,
    pub port: u16,
    /// tls (993, 465) | starttls (143, 587).
    #[serde(default = "tls")]
    pub security: String,
    /// Sign-in name when it is not the address.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
}
fn tls() -> String {
    "tls".into()
}

#[derive(Deserialize, Clone)]
pub struct MailAccount {
    /// Its name for the assistant ("contact", a login…): [a-z0-9._-].
    pub id: String,
    pub email: String,
    /// Display name on what is sent ("Wagu Sàrl").
    #[serde(default)]
    pub name: Option<String>,
    /// A user's login: their personal mailbox. None: the team's.
    #[serde(default)]
    pub owner: Option<String>,
    /// infomaniak | gmail (servers filled in); none: give imap (and smtp).
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub imap: Option<Server>,
    #[serde(default)]
    pub smtp: Option<Server>,
    /// false: read and drafts only.
    #[serde(default = "yes")]
    pub send: bool,
    /// If set, only to these addresses or "@domain"s.
    #[serde(default)]
    pub send_to: Vec<String>,
}
fn yes() -> bool {
    true
}

fn server(host: &str, port: u16) -> Server {
    Server { host: host.into(), port, security: "tls".into(), user: None }
}

impl MailAccount {
    /// IMAP, SMTP (if it sends) and whether to put a copy in Sent (Gmail
    /// files what goes through its SMTP itself).
    fn servers(&self) -> Result<(Server, Option<Server>, bool)> {
        let (imap, smtp, copy) = match self.provider.as_deref().map(str::to_ascii_lowercase).as_deref() {
            Some("infomaniak") => (Some(server("mail.infomaniak.com", 993)), Some(server("mail.infomaniak.com", 465)), true),
            Some("gmail" | "google") => (Some(server("imap.gmail.com", 993)), Some(server("smtp.gmail.com", 465)), false),
            Some(p) => bail!("mail account {}: unknown provider {p:?} (infomaniak, gmail, or give imap/smtp)", self.id),
            None => (None, None, true),
        };
        let imap = self.imap.clone().or(imap).ok_or_else(|| anyhow!("mail account {}: no provider and no imap server", self.id))?;
        let smtp = if self.send { self.smtp.clone().or(smtp) } else { None };
        if self.send && smtp.is_none() {
            bail!("mail account {}: send = true but no smtp server (or send = false)", self.id);
        }
        for s in std::iter::once(&imap).chain(smtp.iter()) {
            if !matches!(s.security.as_str(), "tls" | "starttls") {
                bail!("mail account {}: security {:?} (tls or starttls)", self.id, s.security);
            }
        }
        Ok((imap, smtp, copy))
    }
}

fn check(cf: &CustomerFile) -> Result<()> {
    let logins: Vec<String> = cf.users.iter().map(|u| u.login()).collect();
    let mut seen = std::collections::HashSet::new();
    for a in &cf.mail.accounts {
        if a.id.is_empty() || !a.id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "._-".contains(c)) {
            bail!("mail account {:?}: id must be [a-z0-9._-]", a.id);
        }
        if !seen.insert(a.id.clone()) {
            bail!("mail account {}: twice", a.id);
        }
        if !a.email.contains('@') {
            bail!("mail account {}: email {:?}", a.id, a.email);
        }
        if let Some(o) = &a.owner {
            if !logins.contains(o) {
                bail!("mail account {}: owner {o:?} is not a user's login ({})", a.id, logins.join(", "));
            }
        }
        a.servers()?;
    }
    Ok(())
}

impl Ctx {
    fn mail_password_path(&self, id: &str, account: &str) -> String {
        self.secret(id, &format!("mail/{account}"))
    }

    /// mcp-mail: MAIL_IP (.16 of the customer's network); the secret apart:
    /// MAIL_ACCOUNTS (empty when the module is off or has no mailbox).
    pub fn mail_env(&self, id: &str) -> Result<(Vec<(&'static str, String)>, String)> {
        let gw = crate::read_env_var(&self.env_file(id), "GATEWAY_IP")?;
        let (net, _) = gw.rsplit_once('.').ok_or_else(|| anyhow!("GATEWAY_IP {gw:?}"))?;
        let vars = vec![("MAIL_IP", format!("{net}.16"))];
        let Ok(cf) = self.customer_file(id) else { return Ok((vars, String::new())) };
        if !cf.modules.mail || cf.mail.accounts.is_empty() {
            return Ok((vars, String::new()));
        }
        check(&cf)?;
        let mut out: Vec<Value> = Vec::new();
        for a in &cf.mail.accounts {
            let (imap, smtp, copy) = a.servers()?;
            let Ok(pw) = gopass_get(&self.mail_password_path(id, &a.id)) else {
                println!("  mail: {} left out (no password: wgd mail-password {id} {})", a.id, a.id);
                continue;
            };
            out.push(json!({
                "id": a.id, "email": a.email, "name": a.name, "owner": a.owner,
                "imap": imap, "smtp": smtp, "password": pw, "sent_copy": copy, "send_to": a.send_to,
            }));
        }
        let accounts = if out.is_empty() { String::new() } else { base64::engine::general_purpose::STANDARD.encode(serde_json::to_vec(&out)?) };
        Ok((vars, accounts))
    }

    pub fn mail_mcp_endpoint(&self, id: &str) -> String {
        format!("https://mcp-{id}.{}/mail/mcp", self.cfg.public.domain)
    }
}

/// `wgd mail-password <id> <account>`: the password on stdin, into gopass.
pub fn set_password(ctx: &Ctx, id: &str, account: &str) -> Result<()> {
    let cf = ctx.customer_file(id)?;
    let a = cf
        .mail
        .accounts
        .iter()
        .find(|a| a.id == account)
        .ok_or_else(|| anyhow!("no [[mail.accounts]] {account:?} in customer.toml ({})", cf.mail.accounts.iter().map(|a| a.id.as_str()).collect::<Vec<_>>().join(", ")))?;
    let mut pw = String::new();
    std::io::stdin().read_line(&mut pw)?;
    let pw = pw.trim_end_matches(['\n', '\r']);
    if pw.is_empty() {
        bail!("empty password (pass it on stdin)");
    }
    let path = ctx.mail_password_path(id, account);
    gopass_put(&path, pw)?;
    println!("password of {} ({}) in gopass {path}; apply: wgd up {id} or wgd deploy {id}", a.id, a.email);
    Ok(())
}
