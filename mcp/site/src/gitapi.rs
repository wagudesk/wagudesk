//! mcp-git's internal API, as mcp-site uses it: the workspace repository
//! (GIT_REPO, default "workspace") is there; a proposal is its branch
//! `wagu/<id>`, the live site its default branch `main`. Blocking calls
//! (the site's operations run off the async threads).
//!
//! Every commit made here goes through the repository's check, which is
//! mcp-site's own /internal/check (internal.rs): the build must pass.

use anyhow::{Result, anyhow, bail};
use serde::Deserialize;
use serde_json::{Value, json};
use std::time::Duration;

pub struct Git {
    base: String,
    repo: String,
    key: String,
}

#[derive(Deserialize, Clone)]
pub struct LogEntry {
    pub commit: String,
    pub date: String,
    pub author: String,
    pub subject: String,
    #[serde(default)]
    pub parents: Vec<String>,
}

#[derive(Deserialize)]
pub struct Changed {
    pub status: String,
    pub path: String,
}

/// Who acts, as mcp-git records it (commit author).
pub struct Author<'a> {
    pub login: &'a str,
    pub email: &'a str,
    pub role: &'a str,
}

fn env_or(k: &str, d: &str) -> String {
    std::env::var(k).ok().filter(|v| !v.is_empty()).unwrap_or_else(|| d.to_string())
}

impl Git {
    pub fn from_env() -> Git {
        Git {
            base: env_or("GIT_URL", "http://mcp-git:8000").trim_end_matches('/').to_string(),
            repo: env_or("GIT_REPO", "workspace"),
            key: std::env::var("INTERNAL_KEY").unwrap_or_default(),
        }
    }

    fn url(&self, what: &str) -> String {
        format!("{}/internal/{what}", self.base)
    }

    fn get(&self, what: &str, q: &[(&str, &str)]) -> Result<Option<ureq::Response>> {
        let mut r = ureq::get(&self.url(what)).timeout(Duration::from_secs(120)).set("x-wgd-internal-key", &self.key).query("repo", &self.repo);
        for (k, v) in q {
            r = r.query(k, v);
        }
        match r.call() {
            Ok(resp) => Ok(Some(resp)),
            Err(ureq::Error::Status(404, _)) => Ok(None),
            Err(ureq::Error::Status(_, resp)) => bail!("{}", resp.into_string().unwrap_or_default().trim()),
            Err(e) => bail!("the code repositories server (mcp-git) cannot be reached: {e}"),
        }
    }

    fn post(&self, what: &str, mut body: Value) -> Result<Value> {
        body["repo"] = json!(self.repo);
        // Commits wait for the site's check (a Hugo build): generous.
        let r = ureq::post(&self.url(what)).timeout(Duration::from_secs(600)).set("x-wgd-internal-key", &self.key).send_json(body);
        match r {
            Ok(resp) => Ok(resp.into_json()?),
            Err(ureq::Error::Status(_, resp)) => bail!("{}", resp.into_string().unwrap_or_default().trim()),
            Err(e) => bail!("the code repositories server (mcp-git) cannot be reached: {e}"),
        }
    }

    fn who(a: &Author) -> Value {
        json!({ "login": a.login, "email": a.email, "role": a.role })
    }

    /// A branch or commit as a full commit id (None: no such revision).
    pub fn rev(&self, rev: &str) -> Result<Option<String>> {
        Ok(match self.get("rev", &[("rev", rev)])? {
            Some(r) => Some(r.into_string()?.trim().to_string()),
            None => None,
        })
    }

    pub fn must_rev(&self, rev: &str) -> Result<String> {
        self.rev(rev)?.ok_or_else(|| anyhow!("no branch or commit `{rev}` in the workspace"))
    }

    /// `git archive` of `path` at a commit (.tar.gz).
    pub fn archive(&self, commit: &str, path: &str) -> Result<Vec<u8>> {
        let r = self.get("archive", &[("rev", commit), ("path", path)])?.ok_or_else(|| anyhow!("no archive for {commit}"))?;
        let mut buf = Vec::new();
        std::io::Read::read_to_end(&mut r.into_reader().take(512 << 20), &mut buf)?;
        Ok(buf)
    }

    pub fn changes(&self, from: &str, to: &str) -> Result<Vec<Changed>> {
        Ok(self.get("changes", &[("from", from), ("to", to)])?.ok_or_else(|| anyhow!("no changes"))?.into_json()?)
    }

    pub fn merge_base(&self, a: &str, b: &str) -> Result<Option<String>> {
        Ok(match self.get("merge-base", &[("from", a), ("to", b)])? {
            Some(r) => Some(r.into_string()?.trim().to_string()),
            None => None,
        })
    }

    pub fn log(&self, rev: &str, first_parent: bool, n: u32) -> Result<Vec<LogEntry>> {
        let n = n.to_string();
        let fp = if first_parent { "true" } else { "false" };
        Ok(self.get("log", &[("rev", rev), ("first_parent", fp), ("n", &n)])?.ok_or_else(|| anyhow!("no log"))?.into_json()?)
    }

    /// The commits touching `path` (a folder of the repository).
    pub fn log_path(&self, rev: &str, first_parent: bool, n: u32, path: &str) -> Result<Vec<LogEntry>> {
        let n = n.to_string();
        let fp = if first_parent { "true" } else { "false" };
        Ok(self.get("log", &[("rev", rev), ("first_parent", fp), ("n", &n), ("path", path)])?.ok_or_else(|| anyhow!("no log"))?.into_json()?)
    }

    /// Commits in `b` not in `a`.
    pub fn log_range(&self, a: &str, b: &str, n: u32) -> Result<Vec<LogEntry>> {
        let n = n.to_string();
        let range = format!("{a}..{b}");
        Ok(self.get("log", &[("range", &range), ("n", &n)])?.ok_or_else(|| anyhow!("no log"))?.into_json()?)
    }

    pub fn branch(&self, name: &str, from: &str) -> Result<String> {
        let v = self.post("branch", json!({ "name": name, "from": from }))?;
        Ok(v["commit"].as_str().unwrap_or_default().to_string())
    }

    pub fn branch_delete(&self, name: &str) -> Result<()> {
        self.post("branch-delete", json!({ "name": name })).map(|_| ())
    }

    /// One commit on `branch` (only if it is still at `expect`): path ->
    /// Some(text) or None (delete). None: nothing changed. A refusal of the
    /// site's check is an error with its reason.
    pub fn commit(&self, branch: &str, expect: &str, who: &Author, message: &str, changes: &[(String, Option<String>)]) -> Result<Option<String>> {
        let ch: Vec<Value> = changes.iter().map(|(p, c)| json!({ "path": p, "content": c })).collect();
        let v = self.post("commit", json!({ "branch": branch, "expect": expect, "who": Self::who(who), "message": message, "changes": ch }))?;
        Ok(v["commit"].as_str().map(str::to_string))
    }

    /// One commit adding one binary file on `branch` (only if it is still
    /// at `expect`), sent in base64 (photo_upload). Checked as any commit.
    pub fn commit_bytes(&self, branch: &str, expect: &str, who: &Author, message: &str, path: &str, bytes: &[u8]) -> Result<Option<String>> {
        use base64::Engine;
        let ch = json!([{ "path": path, "content_base64": base64::engine::general_purpose::STANDARD.encode(bytes) }]);
        let v = self.post("commit", json!({ "branch": branch, "expect": expect, "who": Self::who(who), "message": message, "changes": ch }))?;
        Ok(v["commit"].as_str().map(str::to_string))
    }

    /// A merge commit of `branch` into `into` (not applied).
    pub fn merge(&self, branch: &str, into: &str, who: &Author, message: &str) -> Result<String> {
        let v = self.post("merge", json!({ "branch": branch, "into": into, "who": Self::who(who), "message": message }))?;
        Ok(v["commit"].as_str().unwrap_or_default().to_string())
    }

    /// Move `branch` from `expect` to `commit`; the note says if GitHub has it.
    pub fn update(&self, branch: &str, commit: &str, expect: &str) -> Result<String> {
        let v = self.post("update", json!({ "branch": branch, "commit": commit, "expect": expect }))?;
        Ok(v["note"].as_str().unwrap_or_default().to_string())
    }

    pub fn revert(&self, branch: &str, target: &str, who: &Author, message: &str) -> Result<String> {
        let v = self.post("revert", json!({ "branch": branch, "target": target, "who": Self::who(who), "message": message }))?;
        Ok(v["commit"].as_str().unwrap_or_default().to_string())
    }
}

use std::io::Read as _;
