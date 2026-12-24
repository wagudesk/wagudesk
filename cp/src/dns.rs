//! DNS (module `dns`): the customer's zones through mcp-dns.
//!
//! customer.toml [dns]: `provider` ("infomaniak"), `zones` (the domains
//! the assistant may manage: the provider's token may see more), and
//! `protected` (names nobody changes from the assistant; "*.x" for all
//! under x). wagudesk's own domain ([public] domain, and everything under
//! it) is always protected when it is in one of the zones. The provider's
//! API token: gopass <prefix>/<id>/dns/<provider> (`wgd dns-token`).

use crate::util::{secret_get, secret_put};
use crate::Ctx;
use anyhow::{anyhow, bail, Result};
use serde::Deserialize;

/// customer.toml [dns].
#[derive(Deserialize, Default)]
pub struct DnsSettings {
    #[serde(default = "infomaniak")]
    pub provider: String,
    #[serde(default)]
    pub zones: Vec<String>,
    #[serde(default)]
    pub protected: Vec<String>,
}
fn infomaniak() -> String {
    "infomaniak".into()
}

impl Ctx {
    pub(crate) fn dns_token_path(&self, id: &str, provider: &str) -> String {
        self.secret(id, &format!("dns/{provider}"))
    }

    /// mcp-dns: DNS_IP (.17 of the customer's network), DNS_PROVIDER,
    /// DNS_ZONES, DNS_PROTECTED; the secret apart: DNS_TOKEN (empty when the
    /// module is off).
    pub fn dns_env(&self, id: &str) -> Result<(Vec<(&'static str, String)>, String)> {
        let gw = crate::read_env_var(&self.env_file(id), "GATEWAY_IP")?;
        let (net, _) = gw.rsplit_once('.').ok_or_else(|| anyhow!("GATEWAY_IP {gw:?}"))?;
        let mut vars = vec![("DNS_IP", format!("{net}.17"))];
        let cf = self.customer_file(id).ok();
        let Some(cf) = cf.filter(|cf| cf.modules.dns && !cf.dns.zones.is_empty()) else {
            vars.extend([("DNS_PROVIDER", "infomaniak".into()), ("DNS_ZONES", String::new()), ("DNS_PROTECTED", String::new())]);
            return Ok((vars, String::new()));
        };
        let d = &cf.dns;
        let zones = valid_zones(d)?;
        let mut protected: Vec<String> = d.protected.iter().map(|p| p.trim().trim_end_matches('.').to_ascii_lowercase()).collect();
        let own = self.cfg.public.domain.to_ascii_lowercase();
        if zones.iter().any(|z| own == *z || own.ends_with(&format!(".{z}"))) {
            for p in [own.clone(), format!("*.{own}")] {
                if !protected.contains(&p) {
                    protected.push(p);
                }
            }
        }
        let token = match secret_get(&self.dns_token_path(id, &d.provider)) {
            Ok(t) => t,
            Err(_) => {
                println!("  dns: no token (wgd dns-token {id}): the tools answer \"not connected\"");
                String::new()
            }
        };
        vars.extend([("DNS_PROVIDER", d.provider.clone()), ("DNS_ZONES", zones.join(",")), ("DNS_PROTECTED", protected.join(","))]);
        Ok((vars, token))
    }
}

/// [dns] as wgd deploys it: the provider (infomaniak only for now) and the
/// zones, normalised (lower case, no final dot), or why not.
pub(crate) fn valid_zones(d: &DnsSettings) -> Result<Vec<String>> {
    if d.provider != "infomaniak" {
        bail!("[dns] provider {:?}: only infomaniak for now", d.provider);
    }
    let zones: Vec<String> = d.zones.iter().map(|z| z.trim().trim_end_matches('.').to_ascii_lowercase()).collect();
    for z in &zones {
        if z.is_empty() || !z.contains('.') || !z.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-') {
            bail!("[dns] zone {z:?}");
        }
    }
    Ok(zones)
}

/// `wgd dns-token <id>`: the provider's API token on stdin, into gopass.
pub fn set_token(ctx: &Ctx, id: &str) -> Result<()> {
    let cf = ctx.customer_file(id)?;
    let mut t = String::new();
    std::io::stdin().read_line(&mut t)?;
    let t = t.trim();
    if t.is_empty() {
        bail!("empty token (pass it on stdin)");
    }
    let path = ctx.dns_token_path(id, &cf.dns.provider);
    secret_put(&path, t)?;
    println!("{} token in gopass {path}; apply: wgd up {id} or wgd deploy {id}", cf.dns.provider);
    Ok(())
}
