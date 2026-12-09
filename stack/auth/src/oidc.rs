//! OpenID Connect, authorization code with PKCE (S256), the client's secret
//! in the token request. The user comes from the userinfo endpoint, called
//! with the access token this server just got from the provider over TLS:
//! no ID token to verify. Endpoints from the provider's discovery document.

use anyhow::{Context, Result, anyhow, bail};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tokio::sync::OnceCell;

#[derive(Deserialize, Clone)]
pub struct ProviderConfig {
    /// In URLs: /start/<id>, /callback/<id>.
    pub id: String,
    /// On the button.
    pub name: String,
    /// e.g. https://login.infomaniak.com, https://accounts.google.com
    pub issuer: String,
    pub client_id: String,
    pub client_secret: String,
}

#[derive(Deserialize)]
struct Discovery {
    authorization_endpoint: String,
    token_endpoint: String,
    userinfo_endpoint: String,
}

pub struct Provider {
    pub cfg: ProviderConfig,
    disco: OnceCell<Discovery>,
}

#[derive(Debug)]
pub struct User {
    pub email: String,
    pub name: String,
}

pub fn challenge(verifier: &str) -> String {
    crate::token::b64(&Sha256::digest(verifier.as_bytes()))
}

impl Provider {
    pub fn new(cfg: ProviderConfig) -> Self {
        Self { cfg, disco: OnceCell::new() }
    }

    async fn disco(&self, http: &reqwest::Client) -> Result<&Discovery> {
        self.disco
            .get_or_try_init(|| async {
                let url = format!("{}/.well-known/openid-configuration", self.cfg.issuer.trim_end_matches('/'));
                let d: Discovery = http.get(&url).send().await?.error_for_status()?.json().await.with_context(|| format!("discovery {url}"))?;
                anyhow::Ok(d)
            })
            .await
    }

    pub async fn authorize_url(&self, http: &reqwest::Client, redirect_uri: &str, state: &str, verifier: &str, nonce: &str) -> Result<String> {
        let d = self.disco(http).await?;
        let mut u = url::Url::parse(&d.authorization_endpoint)?;
        {
            let mut q = u.query_pairs_mut();
            q.append_pair("response_type", "code")
                .append_pair("client_id", &self.cfg.client_id)
                .append_pair("redirect_uri", redirect_uri)
                .append_pair("scope", "openid email profile")
                .append_pair("state", state)
                .append_pair("nonce", nonce)
                .append_pair("code_challenge", &challenge(verifier))
                .append_pair("code_challenge_method", "S256");
            // Google: let the person pick the account (several are common).
            if self.cfg.issuer.contains("accounts.google.com") {
                q.append_pair("prompt", "select_account");
            }
        }
        Ok(u.into())
    }

    /// Code -> access token -> userinfo. Only a verified email is accepted.
    pub async fn user(&self, http: &reqwest::Client, redirect_uri: &str, code: &str, verifier: &str) -> Result<User> {
        let d = self.disco(http).await?;
        #[derive(Deserialize)]
        struct Tok {
            access_token: String,
        }
        let r = http
            .post(&d.token_endpoint)
            .form(&[
                ("grant_type", "authorization_code"),
                ("code", code),
                ("redirect_uri", redirect_uri),
                ("client_id", &self.cfg.client_id),
                ("client_secret", &self.cfg.client_secret),
                ("code_verifier", verifier),
            ])
            .send()
            .await?;
        if !r.status().is_success() {
            let s = r.status();
            let body = r.text().await.unwrap_or_default();
            bail!("token endpoint: {s} {}", body.chars().take(300).collect::<String>());
        }
        let tok: Tok = r.json().await.context("token response")?;
        let info: serde_json::Value = http
            .get(&d.userinfo_endpoint)
            .bearer_auth(&tok.access_token)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await
            .context("userinfo")?;
        let email = info["email"].as_str().ok_or_else(|| anyhow!("no email in userinfo"))?.trim().to_lowercase();
        // Some providers send "true" as a string.
        let verified = match &info["email_verified"] {
            serde_json::Value::Bool(b) => *b,
            serde_json::Value::String(s) => s == "true",
            _ => false,
        };
        if !verified {
            bail!("email {email} not verified by {}", self.cfg.id);
        }
        let name = info["name"].as_str().unwrap_or("").trim().to_string();
        Ok(User { email, name })
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn pkce_s256() {
        // RFC 7636, appendix B.
        assert_eq!(super::challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
    }
}
