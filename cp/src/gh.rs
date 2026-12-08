//! GitHub REST: the org's repos (fine-grained PAT scoped to the org).

use anyhow::{bail, Result};
use serde_json::{json, Value};
use std::time::Duration;

pub struct Github {
    pub org: String,
    token: String,
}

const API: &str = "https://api.github.com";

impl Github {
    pub fn new(org: &str, token: String) -> Result<Self> {
        Ok(Github { org: org.to_string(), token })
    }
    pub fn token(&self) -> &str {
        &self.token
    }
    pub fn remote(&self, repo: &str) -> String {
        format!("https://github.com/{}/{repo}.git", self.org)
    }
    fn req(&self, method: &str, path: &str) -> ureq::Request {
        ureq::request(method, &format!("{API}{path}"))
            .set("Authorization", &format!("Bearer {}", self.token))
            .set("Accept", "application/vnd.github+json")
            .set("X-GitHub-Api-Version", "2022-11-28")
            .set("User-Agent", "wagudesk-wgd")
    }
    fn send(&self, method: &str, path: &str, body: Option<Value>) -> Result<(u16, Value)> {
        let r = self.req(method, path);
        let res = match body {
            Some(b) => r.send_json(b),
            None => r.call(),
        };
        match res {
            Ok(resp) => {
                let code = resp.status();
                let v = resp.into_json().unwrap_or(Value::Null);
                Ok((code, v))
            }
            Err(ureq::Error::Status(code, resp)) => Ok((code, resp.into_json().unwrap_or(Value::Null))),
            Err(e) => Err(e.into()),
        }
    }
    fn expect(&self, method: &str, path: &str, body: Option<Value>, ok: &[u16]) -> Result<Value> {
        let (code, v) = self.send(method, path, body)?;
        if !ok.contains(&code) {
            let detail = v.get("errors").map(|e| format!(" {e}")).unwrap_or_default();
            bail!("GitHub {method} {path}: {code} {}{detail}", v.get("message").and_then(Value::as_str).unwrap_or(""));
        }
        Ok(v)
    }
    pub fn repo_exists(&self, repo: &str) -> Result<bool> {
        let (code, _) = self.send("GET", &format!("/repos/{}/{repo}", self.org), None)?;
        Ok(code == 200)
    }
    pub fn create_repo(&self, repo: &str, description: &str, template: bool) -> Result<()> {
        self.expect(
            "POST",
            &format!("/orgs/{}/repos", self.org),
            Some(json!({"name": repo, "description": description, "private": true, "is_template": template,
                        "has_issues": false, "has_wiki": false, "has_projects": false})),
            &[201],
        )?;
        Ok(())
    }
    pub fn set_template(&self, repo: &str) -> Result<()> {
        self.expect("PATCH", &format!("/repos/{}/{repo}", self.org), Some(json!({"is_template": true})), &[200])?;
        Ok(())
    }
    pub fn generate_from_template(&self, template: &str, repo: &str, description: &str) -> Result<()> {
        self.expect(
            "POST",
            &format!("/repos/{}/{template}/generate", self.org),
            Some(json!({"owner": self.org, "name": repo, "description": description, "private": true})),
            &[201],
        )?;
        Ok(())
    }
    /// Generation is asynchronous: wait until the new repo has a commit.
    pub fn wait_for_commits(&self, repo: &str) -> Result<()> {
        for _ in 0..30 {
            let (code, _) = self.send("GET", &format!("/repos/{}/{repo}/commits?per_page=1", self.org), None)?;
            if code == 200 {
                return Ok(());
            }
            std::thread::sleep(Duration::from_secs(2));
        }
        bail!("{}/{repo}: still empty after 60 s", self.org)
    }
}

impl Github {
    /// SSH URL of a repo of the org (deploy keys work over SSH only).
    pub fn ssh_remote(&self, repo: &str) -> String {
        format!("git@github.com:{}/{repo}.git", self.org)
    }
    /// Add a deploy key with write access to one repo (the token needs the
    /// repo's Administration: write permission).
    pub fn add_deploy_key(&self, repo: &str, title: &str, public_key: &str) -> Result<()> {
        self.expect(
            "POST",
            &format!("/repos/{}/{repo}/keys", self.org),
            Some(json!({"title": title, "key": public_key.trim(), "read_only": false})),
            &[201],
        )?;
        Ok(())
    }
}
