//! GitHub REST: the org's repos (fine-grained PAT scoped to the org).

use anyhow::{bail, Result};
use serde_json::{json, Value};
use std::time::Duration;

pub struct Github {
    pub org: String,
    token: String,
}

const API: &str = "https://api.github.com";

/// The API's base: WGD_GITHUB_API for tests (a fake GitHub), else GitHub's.
fn api() -> String {
    std::env::var("WGD_GITHUB_API").ok().filter(|u| !u.is_empty()).unwrap_or_else(|| API.to_string())
}

/// github.com itself (OAuth): WGD_GITHUB_WEB for tests.
pub fn web() -> String {
    std::env::var("WGD_GITHUB_WEB").ok().filter(|u| !u.is_empty()).unwrap_or_else(|| "https://github.com".to_string())
}

impl Github {
    pub fn new(org: &str, token: String) -> Result<Self> {
        Ok(Github { org: org.to_string(), token })
    }
    pub fn token(&self) -> &str {
        &self.token
    }
    /// The repo's git URL (WGD_GITHUB_GIT: another base, for tests).
    pub fn remote(&self, repo: &str) -> String {
        let base = std::env::var("WGD_GITHUB_GIT").ok().filter(|u| !u.is_empty()).unwrap_or_else(|| "https://github.com".into());
        format!("{base}/{}/{repo}.git", self.org)
    }
    fn req(&self, method: &str, path: &str) -> ureq::Request {
        ureq::request(method, &format!("{}{path}", api()))
            .timeout(Duration::from_secs(20))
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
    pub(crate) fn expect(&self, method: &str, path: &str, body: Option<Value>, ok: &[u16]) -> Result<Value> {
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

    // ---- a repo's collaborators (members' GitHub accounts, gh_sync.rs) ----

    /// Logins of the repo's direct collaborators (not the org's owners).
    pub fn collaborators(&self, repo: &str) -> Result<Vec<String>> {
        let v = self.expect("GET", &format!("/repos/{}/{repo}/collaborators?affiliation=direct&per_page=100", self.org), None, &[200])?;
        Ok(logins(&v, "/login"))
    }
    /// Pending invitations: (id, login).
    pub fn invitations(&self, repo: &str) -> Result<Vec<(u64, String)>> {
        let v = self.expect("GET", &format!("/repos/{}/{repo}/invitations?per_page=100", self.org), None, &[200])?;
        Ok(v.as_array()
            .into_iter()
            .flatten()
            .filter_map(|i| Some((i.get("id")?.as_u64()?, i.pointer("/invitee/login")?.as_str()?.to_lowercase())))
            .collect())
    }
    /// Invite `login` with write access (push). True when GitHub sent an
    /// invitation (201); false when the account already had access (204: an
    /// org owner, a collaborator).
    pub fn invite(&self, repo: &str, login: &str) -> Result<bool> {
        let path = format!("/repos/{}/{repo}/collaborators/{login}", self.org);
        let (code, v) = self.send("PUT", &path, Some(json!({ "permission": "push" })))?;
        match code {
            201 => Ok(true),
            204 => Ok(false),
            _ => bail!("GitHub PUT {path}: {code} {}", v.get("message").and_then(Value::as_str).unwrap_or("")),
        }
    }
    pub fn remove_collaborator(&self, repo: &str, login: &str) -> Result<()> {
        self.expect("DELETE", &format!("/repos/{}/{repo}/collaborators/{login}", self.org), None, &[204, 404])?;
        Ok(())
    }
    pub fn cancel_invitation(&self, repo: &str, id: u64) -> Result<()> {
        self.expect("DELETE", &format!("/repos/{}/{repo}/invitations/{id}", self.org), None, &[204, 404])?;
        Ok(())
    }
    /// Does this GitHub account exist?
    pub fn user_exists(&self, login: &str) -> Result<bool> {
        let (code, _) = self.send("GET", &format!("/users/{login}"), None)?;
        Ok(code == 200)
    }
}

impl Github {
    // ---- self-hosted Actions runners (cp/src/ci.rs) ----

    /// A runner registration or removal token (`kind`: "registration-token"
    /// or "remove-token"; the token needs the repository's Administration:
    /// write). Never printed.
    pub fn runner_token(&self, repo: &str, kind: &str) -> Result<String> {
        let v = self.expect("POST", &format!("/repos/{}/{repo}/actions/runners/{kind}", self.org), None, &[201])?;
        match v.get("token").and_then(Value::as_str) {
            Some(t) if !t.is_empty() && !t.contains(char::is_whitespace) => Ok(t.to_string()),
            _ => bail!("GitHub {kind}: no token in the answer"),
        }
    }
    /// The repository's self-hosted runners (id, name, status, busy, labels).
    pub fn runners(&self, repo: &str) -> Result<Vec<Value>> {
        let v = self.expect("GET", &format!("/repos/{}/{repo}/actions/runners?per_page=100", self.org), None, &[200])?;
        Ok(v.get("runners").and_then(Value::as_array).cloned().unwrap_or_default())
    }
    pub fn delete_runner(&self, repo: &str, id: u64) -> Result<()> {
        self.expect("DELETE", &format!("/repos/{}/{repo}/actions/runners/{id}", self.org), None, &[204, 404])?;
        Ok(())
    }
}

fn logins(v: &Value, ptr: &str) -> Vec<String> {
    v.as_array().into_iter().flatten().filter_map(|x| x.pointer(ptr)?.as_str().map(str::to_lowercase)).collect()
}
