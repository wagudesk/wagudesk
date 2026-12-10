//! Stripe: extra credit is paid (but by wagudesk's superadmins).
//!
//! - A team gets a Stripe account (API v2 `/v2/core/accounts`, configured
//!   as a customer) the first time it pays; if Stripe refuses (Accounts v2
//!   not enabled), Checkout runs without one.
//! - A pack (wagudesk.toml [[llm.openrouter.packs]]: credit in USD, price in
//!   CHF) is bought through a Checkout Session (`/v1/checkout/sessions`:
//!   payments exist only in v1), valid one hour.
//! - Paid: Stripe's event destination (API v2, thin events, signed with
//!   STRIPE_WEBHOOK_SECRET) calls `/stripe/events`; the session is read
//!   back from Stripe (never trusted from the event) and credited once.
//!   Sessions still pending are also checked every 15 minutes (an event
//!   may be lost).

use anyhow::{Context, Result, bail};
use hmac::{Hmac, Mac};
use serde_json::Value;
use sha2::Sha256;
use std::time::Duration;

/// The API version sent with every request (v2 requires one).
pub const VERSION: &str = "2026-11-18.endive";

pub struct Stripe {
    pub api: String,
    pub key: String,
    pub webhook_secret: String,
    pub http: reqwest::Client,
}

impl Stripe {
    pub fn configured(&self) -> bool {
        !self.key.is_empty()
    }

    async fn send(&self, r: reqwest::RequestBuilder, what: &str) -> Result<Value> {
        let resp = r.bearer_auth(&self.key).header("Stripe-Version", VERSION).timeout(Duration::from_secs(20)).send().await.with_context(|| format!("Stripe {what}"))?;
        let code = resp.status();
        let v: Value = resp.json().await.unwrap_or(Value::Null);
        if !code.is_success() {
            let e = v.get("error").cloned().unwrap_or(Value::Null);
            bail!(
                "Stripe {what}: {code} {} {}",
                e.get("code").and_then(Value::as_str).unwrap_or(""),
                e.get("message").and_then(Value::as_str).unwrap_or("")
            );
        }
        Ok(v)
    }

    /// API v2: an account configured as a customer, for one team.
    pub async fn create_customer(&self, team: &str, name: &str, email: &str, idempotency: &str) -> Result<String> {
        let mut body = serde_json::json!({
            "display_name": name,
            "configuration": { "customer": {} },
            "metadata": { "wagudesk_team": team },
            "include": ["configuration.customer"],
        });
        if !email.is_empty() {
            body["contact_email"] = Value::from(email);
        }
        let v = self
            .send(self.http.post(format!("{}/v2/core/accounts", self.api)).header("Idempotency-Key", idempotency).json(&body), "create account")
            .await?;
        Ok(v.get("id").and_then(Value::as_str).context("Stripe account: no id")?.to_string())
    }

    /// API v1 (payments): a one-hour Checkout Session for one pack.
    pub async fn checkout(&self, form: &[(String, String)], idempotency: &str) -> Result<Value> {
        self.send(self.http.post(format!("{}/v1/checkout/sessions", self.api)).header("Idempotency-Key", idempotency).form(form), "checkout").await
    }

    pub async fn session(&self, id: &str) -> Result<Value> {
        if !id.starts_with("cs_") || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            bail!("not a Checkout Session id");
        }
        self.send(self.http.get(format!("{}/v1/checkout/sessions/{id}", self.api)), "session").await
    }

    /// `Stripe-Signature: t=<unix>,v1=<hex>[,v1=…]`: HMAC-SHA256 of
    /// "<t>.<body>" with the destination's signing secret, at most 5 min old.
    pub fn verify(&self, header: &str, body: &[u8], now: u64) -> Result<()> {
        if self.webhook_secret.is_empty() {
            bail!("no STRIPE_WEBHOOK_SECRET");
        }
        let mut t = None;
        let mut sigs = Vec::new();
        for part in header.split(',') {
            match part.trim().split_once('=') {
                Some(("t", v)) => t = v.parse::<u64>().ok(),
                Some(("v1", v)) => sigs.push(v.to_string()),
                _ => {}
            }
        }
        let t = t.context("no timestamp")?;
        if now.abs_diff(t) > 300 {
            bail!("timestamp too old");
        }
        for s in sigs {
            if let Ok(b) = hex::decode(&s) {
                let mut m = Hmac::<Sha256>::new_from_slice(self.webhook_secret.as_bytes())?;
                m.update(format!("{t}.").as_bytes());
                m.update(body);
                if m.verify_slice(&b).is_ok() {
                    return Ok(());
                }
            }
        }
        bail!("signature mismatch")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn signature() {
        let s = Stripe { api: String::new(), key: String::new(), webhook_secret: "whsec_test".into(), http: reqwest::Client::new() };
        let body = br#"{"id":"evt_1"}"#;
        let mut mac = Hmac::<Sha256>::new_from_slice(b"whsec_test").unwrap();
        mac.update(b"1000.");
        mac.update(body);
        let sig = hex::encode(mac.finalize().into_bytes());
        assert!(s.verify(&format!("t=1000,v1=00,v1={sig}"), body, 1100).is_ok());
        assert!(s.verify(&format!("t=1000,v1={sig}"), body, 2000).is_err(), "too old");
        assert!(s.verify(&format!("t=1000,v1={sig}"), b"{}", 1100).is_err(), "other body");
        assert!(s.verify("t=1000", body, 1100).is_err());
    }
}
