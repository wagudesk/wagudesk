//! IronClaw WebChat v2 admin API (operator token).

use anyhow::{bail, Context, Result};
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::{Duration, Instant};

use crate::util::{run_out, Cmd};

pub struct Api {
    base: String,
    token: String,
}

#[derive(Deserialize, Debug)]
pub struct User {
    pub user_id: String,
    pub email: Option<String>,
    pub role: String,
}

impl Api {
    /// The container's bridge IP when reachable (works where the host's
    /// loopback is not, e.g. in a sandbox), else 127.0.0.1:<port>.
    pub fn locate(container: &str, port: &str, token: String) -> Result<Self> {
        let ip = run_out(
            Cmd::new("docker")
                .args(["inspect", "-f", "{{range .NetworkSettings.Networks}}{{.IPAddress}} {{end}}", container])
                .quiet_stderr(),
        )
        .unwrap_or_default();
        if let Some(ip) = ip.split_whitespace().next() {
            let base = format!("http://{ip}:3000");
            if ureq::get(&format!("{base}/api/health")).timeout(Duration::from_secs(2)).call().is_ok() {
                return Ok(Api { base, token });
            }
        }
        Ok(Api { base: format!("http://127.0.0.1:{port}"), token })
    }
    /// An explicit base URL (e.g. an SSH tunnel to a deployed stack).
    pub fn at(base: &str, token: String) -> Self {
        Api { base: base.to_string(), token }
    }
    /// The same instance, as another user (their IronClaw API token).
    pub fn with_token(&self, token: String) -> Self {
        Api { base: self.base.clone(), token }
    }
    fn url(&self, p: &str) -> String {
        format!("{}/api/webchat/v2{p}", self.base)
    }
    fn send(&self, method: &str, p: &str, body: Option<Value>) -> Result<(u16, String)> {
        let r = ureq::request(method, &self.url(p))
            .set("Authorization", &format!("Bearer {}", self.token))
            .timeout(Duration::from_secs(30));
        let res = match body {
            Some(b) => r.send_json(b),
            None => r.call(),
        };
        match res {
            Ok(resp) => Ok((resp.status(), resp.into_string()?)),
            Err(ureq::Error::Status(c, resp)) => Ok((c, resp.into_string().unwrap_or_default())),
            Err(e) => Err(e.into()),
        }
    }
    pub fn health(&self) -> String {
        match ureq::get(&format!("{}/api/health", self.base)).timeout(Duration::from_secs(3)).call() {
            Ok(_) => match self.send("GET", "/admin/users", None) {
                Ok((200, _)) => "ready".into(),
                Ok((503, _)) => "starting".into(),
                Ok((c, _)) => format!("http {c}"),
                Err(_) => "unreachable".into(),
            },
            Err(_) => "down".into(),
        }
    }
    pub fn wait_ready(&self, max: Duration) -> Result<()> {
        let t = Instant::now();
        while t.elapsed() < max {
            if self.health() == "ready" {
                return Ok(());
            }
            std::thread::sleep(Duration::from_secs(3));
        }
        bail!("IronClaw not ready after {} s (docker compose logs ironclaw)", max.as_secs())
    }
    pub fn list_users(&self) -> Result<Vec<User>> {
        let (c, b) = self.send("GET", "/admin/users", None)?;
        if c != 200 {
            bail!("list users: {c} {b}");
        }
        #[derive(Deserialize)]
        struct L {
            users: Vec<User>,
        }
        Ok(serde_json::from_str::<L>(&b)?.users)
    }
    /// -> (user_id, api_token). The token is shown once by IronClaw.
    pub fn create_user(&self, email: &str, name: &str, role: &str) -> Result<(String, String)> {
        let (c, b) = self.send("POST", "/admin/users", Some(json!({"email": email, "display_name": name, "role": role})))?;
        if c != 200 && c != 201 {
            bail!("create user {email}: {c} {}", b.chars().take(200).collect::<String>());
        }
        let v: Value = serde_json::from_str(&b)?;
        let id = v["user"]["user_id"].as_str().context("no user_id")?.to_string();
        let tok = v["api_token"].as_str().context("no api_token")?.to_string();
        Ok((id, tok))
    }
    pub fn set_role(&self, user_id: &str, role: &str) -> Result<()> {
        let (c, b) = self.send("PUT", &format!("/admin/users/{user_id}/role"), Some(json!({"role": role})))?;
        if !(200..300).contains(&c) {
            bail!("set role {user_id}: {c} {}", b.chars().take(200).collect::<String>());
        }
        Ok(())
    }

    fn client_action_id() -> String {
        crate::util::random_hex(16)
    }
    /// Register a hosted MCP server for the calling user (bearer auth).
    pub fn register_hosted_mcp(&self, id: &str, name: &str, endpoint: &str) -> Result<()> {
        let (c, b) = self.send(
            "POST",
            "/extensions/register-hosted-mcp",
            Some(json!({"desired_id": id, "desired_name": name, "endpoint": endpoint, "auth_selection": {"kind": "bearer"}})),
        )?;
        if !(200..300).contains(&c) {
            bail!("{c} {}", b.chars().take(200).collect::<String>());
        }
        Ok(())
    }
    pub fn install_extension(&self, id: &str) -> Result<()> {
        let (c, b) = self.send(
            "POST",
            "/extensions/install",
            Some(json!({"package_ref": {"kind": "extension", "id": id}, "client_action_id": Self::client_action_id()})),
        )?;
        if !(200..300).contains(&c) {
            bail!("install {id}: {c} {}", b.chars().take(200).collect::<String>());
        }
        Ok(())
    }
    /// -> the extension's phase after the action (e.g. "active", "setup_needed").
    pub fn extension_setup(&self, id: &str, action: &str, payload: Value) -> Result<String> {
        let (c, b) = self.send(
            "POST",
            &format!("/extensions/{id}/setup"),
            Some(json!({"client_action_id": Self::client_action_id(), "action": action, "payload": payload})),
        )?;
        if !(200..300).contains(&c) {
            bail!("{c} {}", b.chars().take(200).collect::<String>());
        }
        let v: Value = serde_json::from_str(&b).unwrap_or(Value::Null);
        Ok(v["phase"].as_str().unwrap_or("?").to_string())
    }
}
