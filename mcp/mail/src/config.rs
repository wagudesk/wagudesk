//! The mailboxes, from MAIL_ACCOUNTS (base64 of a JSON list, written by wgd
//! from customer.toml [[mail.accounts]] and the passwords in gopass):
//! hosts already resolved (provider presets are wgd's).

use base64::Engine;
use serde::Deserialize;

#[derive(Deserialize, Clone, Copy, Debug, PartialEq, Default)]
#[serde(rename_all = "lowercase")]
pub enum Security {
    /// TLS from the start (993, 465).
    #[default]
    Tls,
    /// Plain, then STARTTLS (143, 587).
    Starttls,
    /// Plain text: tests only.
    None,
}

#[derive(Deserialize, Clone, Debug)]
pub struct Server {
    pub host: String,
    pub port: u16,
    #[serde(default)]
    pub security: Security,
    /// Sign-in name, when not the address.
    #[serde(default)]
    pub user: Option<String>,
}

#[derive(Deserialize, Clone, Debug)]
pub struct Account {
    /// Short name the tools use ("contact", "esteban").
    pub id: String,
    pub email: String,
    /// Display name on sent mail.
    #[serde(default)]
    pub name: Option<String>,
    /// Personal mailbox of this login (only they see it); none: the team's.
    #[serde(default)]
    pub owner: Option<String>,
    pub imap: Server,
    /// None: read and drafts only.
    #[serde(default)]
    pub smtp: Option<Server>,
    pub password: String,
    /// Put a copy of what is sent in the Sent folder (Gmail does it itself).
    #[serde(default = "yes")]
    pub sent_copy: bool,
    /// If set, sending only to these addresses or @domains.
    #[serde(default)]
    pub send_to: Vec<String>,
}
fn yes() -> bool {
    true
}

impl Account {
    pub fn imap_user(&self) -> &str {
        self.imap.user.as_deref().unwrap_or(&self.email)
    }
    pub fn smtp_user(&self) -> &str {
        self.smtp.as_ref().and_then(|s| s.user.as_deref()).unwrap_or(&self.email)
    }
    pub fn visible_to(&self, login: &str) -> bool {
        self.owner.as_deref().is_none_or(|o| o == login)
    }
    /// The recipient is allowed by `send_to` (empty: anyone).
    pub fn may_send_to(&self, addr: &str) -> bool {
        if self.send_to.is_empty() {
            return true;
        }
        let a = addr.trim().to_ascii_lowercase();
        let a = a.rsplit_once('<').map(|(_, r)| r.trim_end_matches('>').to_string()).unwrap_or(a);
        self.send_to.iter().any(|r| {
            let r = r.to_ascii_lowercase();
            if let Some(dom) = r.strip_prefix('@') { a.ends_with(&format!("@{dom}")) } else { a == r }
        })
    }
}

pub fn load() -> Result<Vec<Account>, String> {
    let raw = std::env::var("MAIL_ACCOUNTS").unwrap_or_default();
    if raw.trim().is_empty() {
        return Ok(Vec::new());
    }
    let json = base64::engine::general_purpose::STANDARD.decode(raw.trim()).map_err(|e| format!("MAIL_ACCOUNTS: not base64: {e}"))?;
    serde_json::from_slice(&json).map_err(|e| format!("MAIL_ACCOUNTS: {e}"))
}
