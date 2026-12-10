//! The code workspace's access to the team's repositories (mcp-git).
//!
//! In the VM, `http://git.internal/r/<repo>` is mcp-git's git over HTTP:
//! `/etc/hosts` maps `git.internal` to GIT_INTERNAL_IP (TEST-NET-1, never
//! routed) and the WISP relay serves a CONNECT to it on port 80 itself
//! (wisp::Internal), with a TCP pipe to mcp-git (GIT_ADDR): nothing else of
//! the stack's network is reachable. Every request needs a token mcp-git
//! issued for that user and repository (`vm_git_clone` asks for it with
//! the stack's INTERNAL_KEY); the push rules are mcp-git's.

use super::wisp::{Internal, Serving};
use serde_json::{Value, json};
use std::time::Duration;

pub const GIT_HOST: &str = "git.internal";
pub const GIT_INTERNAL_IP: &str = "192.0.2.81";

/// mcp-git's address in the stack (host:port), from GIT_URL.
pub fn git_addr() -> Option<String> {
    let url = std::env::var("GIT_URL").ok().filter(|u| !u.is_empty())?;
    let rest = url.strip_prefix("http://")?;
    Some(rest.trim_end_matches('/').to_string())
}

pub struct GitRoute {
    pub addr: String,
}

impl Internal for GitRoute {
    fn route(&self, host: &str, port: u16) -> Option<Option<Box<dyn FnOnce(tokio::io::DuplexStream) -> Serving + Send>>> {
        if host != GIT_INTERNAL_IP && !host.eq_ignore_ascii_case(GIT_HOST) {
            return None;
        }
        if port != 80 {
            return Some(None);
        }
        let addr = self.addr.clone();
        Some(Some(Box::new(move |mut guest: tokio::io::DuplexStream| -> Serving {
            Box::pin(async move {
                match tokio::time::timeout(Duration::from_secs(10), tokio::net::TcpStream::connect(&addr)).await {
                    Ok(Ok(mut up)) => {
                        let _ = tokio::io::copy_bidirectional(&mut guest, &mut up).await;
                    }
                    _ => tracing::warn!(%addr, "git.internal: mcp-git unreachable"),
                }
            })
        })))
    }
}

/// A token of mcp-git for this user and repository (8 hours).
pub async fn token(login: &str, email: &str, role: &str, repo: &str) -> Result<String, String> {
    let base = std::env::var("GIT_URL").map_err(|_| "the team's repositories are not connected here (no GIT_URL)".to_string())?;
    let key = std::env::var("INTERNAL_KEY").unwrap_or_default();
    let r = reqwest::Client::new()
        .post(format!("{}/internal/token", base.trim_end_matches('/')))
        .header("x-wgd-internal-key", key)
        .timeout(Duration::from_secs(20))
        .json(&json!({ "who": { "login": login, "email": email, "role": role }, "repos": [repo] }))
        .send()
        .await
        .map_err(|e| format!("mcp-git unreachable: {e}"))?;
    let status = r.status();
    let body = r.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(body.trim().to_string());
    }
    let v: Value = serde_json::from_str(&body).map_err(|e| e.to_string())?;
    v.get("token").and_then(Value::as_str).map(str::to_string).ok_or_else(|| "no token from mcp-git".into())
}
