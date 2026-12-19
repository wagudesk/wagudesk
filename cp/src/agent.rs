//! wgd-agent (docs/AGENT.md), the team's own agent server and its chat page.
//!
//! Its files (AGENT_DIR = <customer>/agent, 0600: the bearers):
//! - members.json: [{login, email, name, role, bearer}], the team's users
//!   with their MCP bearer (gopass <id>/mcp/<login>, `wgd connect-mcp`);
//! - tools.json: the stack's MCP servers by their names on its network,
//!   per module (the code workspace and the memory: the agent's own,
//!   agent/src/vm, agent/src/memory.rs), and `issues_repo` (wagudesk.toml
//!   [github] issues_repo: where improvement notes are published);
//! - github.token (on the server only): the GitHub App's token for draft
//!   pull requests, written and renewed by cp/src/gh_app.rs (`renew_agent`)
//!   when the team's installation has the permissions; absent otherwise.
//!
//! Its env: AGENT_GATEWAY_KEY (gopass <id>/agent-gateway-key, made once:
//! the gateway adds it, the agent checks it), AGENT_DIR, AGENT_MEMORY_CARDS
//! (customer.toml [agent] memory = "cards": "cards", else empty; docs/MEMORY.md §12),
//! AGENT_API_TOKENS (customer.toml [modules] api: on, else off; the
//! members' personal API tokens, docs/BACKLOG.md 19).

use crate::util::{secret_get, secret_put, random_hex, write_private_replace};
use crate::Ctx;
use anyhow::Result;
use serde_json::json;
use std::fs;

impl Ctx {
    pub fn agent_dir(&self, id: &str) -> std::path::PathBuf {
        self.cdir(id).join("agent")
    }

    /// AGENT_GATEWAY_KEY, AGENT_DIR for compose.
    pub fn agent_env(&self, id: &str) -> Result<Vec<(&'static str, String)>> {
        let path = self.secret(id, "agent-gateway-key");
        let key = match secret_get(&path) {
            Ok(k) if k.len() >= 32 => k,
            _ => {
                let k = random_hex(32);
                secret_put(&path, &k)?;
                k
            }
        };
        Ok(vec![
            ("AGENT_GATEWAY_KEY", key),
            ("AGENT_DIR", self.agent_dir(id).display().to_string()),
            ("AGENT_MEMORY_CARDS", memory_env(self.memory(id)?).into()),
            ("AGENT_API_TOKENS", if self.api_tokens(id)? { "on" } else { "off" }.into()),
        ])
    }

    /// customer.toml [modules] api: the members' personal API tokens
    /// (agent/src/tokens.rs); off when there is no workspace yet.
    pub fn api_tokens(&self, id: &str) -> Result<bool> {
        if !self.ws(id).join("customer.toml").exists() {
            return Ok(false);
        }
        Ok(self.customer_file(id)?.modules.api)
    }

    /// customer.toml [agent] memory (files when there is no workspace yet;
    /// a value that is neither files nor cards: an error, nothing deployed).
    pub fn memory(&self, id: &str) -> Result<crate::MemoryMode> {
        if !self.ws(id).join("customer.toml").exists() {
            return Ok(crate::MemoryMode::Files);
        }
        Ok(self.customer_file(id)?.agent.memory)
    }

    /// members.json and tools.json (contents).
    pub fn agent_files(&self, id: &str) -> Result<(String, String)> {
        let cf = self.customer_file(id)?;
        let mut members = Vec::new();
        for u in &cf.users {
            let login = u.login();
            // No bearer yet (`wgd connect-mcp` makes them): no tools for them.
            let bearer = secret_get(&self.secret(id, &format!("mcp/{login}"))).ok().filter(|b| b.starts_with("wmcp_")).unwrap_or_default();
            members.push(json!({ "login": login, "email": u.email, "name": u.name, "role": u.role, "bearer": bearer }));
        }
        let server = |name: &str, host: &str| json!({ "name": name, "url": format!("http://{host}:8000/mcp") });
        // The code workspace (module `code`) is the agent's own (AGENT_VM).
        let mut servers = vec![server("site", "mcp-site"), server("git", "mcp-git")];
        if cf.modules.compta {
            servers.push(server("compta", "mcp-compta"));
        }
        if cf.modules.mail {
            servers.push(server("mail", "mcp-mail"));
        }
        if cf.modules.dns {
            servers.push(server("dns", "mcp-dns"));
        }
        if self.cfg.llm.openrouter.is_some() {
            servers.push(server("llm", "mcp-llm"));
        }
        // No "ask": the agent's default gate rules (agent/src/tools.rs); a
        // team's admins change theirs on the page « Confirmations ».
        let mut tools = json!({ "servers": servers });
        if let Some(r) = self.cfg.github.issues_repo.as_deref().filter(|r| !r.trim().is_empty()) {
            tools["issues_repo"] = json!(r.trim());
        }
        Ok((serde_json::to_string_pretty(&members)? + "\n", serde_json::to_string_pretty(&tools)? + "\n"))
    }

    /// The files in AGENT_DIR, for a local stack.
    pub fn write_agent_files(&self, id: &str) -> Result<()> {
        let dir = self.agent_dir(id);
        fs::create_dir_all(&dir)?;
        let (members, tools) = self.agent_files(id)?;
        write_private_replace(&dir.join("members.json"), &members)?;
        write_private_replace(&dir.join("tools.json"), &tools)?;
        Ok(())
    }

    /// The files on the server (over ssh stdin, 0600).
    pub fn push_agent_files(&self, id: &str) -> Result<()> {
        let (members, tools) = self.agent_files(id)?;
        crate::remote::put_private(self, &format!("customers/{id}/agent/members.json"), &members)?;
        crate::remote::put_private(self, &format!("customers/{id}/agent/tools.json"), &tools)?;
        Ok(())
    }
}

/// AGENT_MEMORY_CARDS for wgd-agent (agent/src/cards.rs `enabled`): "cards",
/// or empty (files, the agent as before).
pub fn memory_env(m: crate::MemoryMode) -> &'static str {
    match m {
        crate::MemoryMode::Cards => "cards",
        crate::MemoryMode::Files => "",
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn memory_flag() {
        assert_eq!(super::memory_env(crate::MemoryMode::Cards), "cards");
        assert_eq!(super::memory_env(crate::MemoryMode::Files), "");
        // No [agent]: files.
        let cf: crate::CustomerFile = toml::from_str("[customer]\nid = \"x\"\nname = \"X\"\n").unwrap();
        assert_eq!(cf.agent.memory, crate::MemoryMode::Files);
        let cf: crate::CustomerFile = toml::from_str("[customer]\nid = \"x\"\nname = \"X\"\n[agent]\nmemory = \"cards\"\n").unwrap();
        assert_eq!(super::memory_env(cf.agent.memory), "cards");
    }

    #[test]
    fn api_module() {
        // Personal API tokens: off unless [modules] api = true.
        let cf: crate::CustomerFile = toml::from_str("[customer]\nid = \"x\"\nname = \"X\"\n").unwrap();
        assert!(!cf.modules.api);
        let cf: crate::CustomerFile = toml::from_str("[customer]\nid = \"x\"\nname = \"X\"\n[modules]\napi = true\n").unwrap();
        assert!(cf.modules.api && cf.modules.code);
        assert!(crate::team::MODULES.contains(&"api"));
        let s = crate::team::Settings { modules: vec![("api".into(), true)], ..Default::default() };
        assert!(crate::team::edit_settings("[customer]\nid = \"x\"\nname = \"X\"\n", &s).unwrap().contains("api = true"));
    }
}
