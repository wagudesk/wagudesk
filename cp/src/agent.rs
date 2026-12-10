//! wgd-agent (docs/AGENT.md), the team's own agent server, next to IronClaw
//! at /v2/ of the chat while both run (customer.toml [modules] agent).
//!
//! Its files (AGENT_DIR = <customer>/agent, 0600: the bearers):
//! - members.json: [{login, email, name, role, bearer}], the team's users
//!   with their MCP bearer (gopass <id>/mcp/<login>, `wgd connect-mcp`);
//! - tools.json: the stack's MCP servers by their names on its network,
//!   per module, the same names as the extensions IronClaw registers (the
//!   code workspace: the agent's own, agent/src/vm).
//!
//! Its env: AGENT (on|off, for the gateway), AGENT_GATEWAY_KEY (gopass
//! <id>/agent-gateway-key, made once: the gateway adds it, the agent
//! checks it), AGENT_DIR.

use crate::util::{gopass_get, gopass_put, random_hex, write_private_replace};
use crate::Ctx;
use anyhow::Result;
use serde_json::json;
use std::fs;

impl Ctx {
    pub fn agent_dir(&self, id: &str) -> std::path::PathBuf {
        self.cdir(id).join("agent")
    }

    /// AGENT, AGENT_GATEWAY_KEY, AGENT_DIR for compose.
    pub fn agent_env(&self, id: &str) -> Result<Vec<(&'static str, String)>> {
        let on = self.customer_file(id).map(|cf| cf.modules.agent).unwrap_or(true);
        let path = self.secret(id, "agent-gateway-key");
        let key = match gopass_get(&path) {
            Ok(k) if k.len() >= 32 => k,
            _ => {
                let k = random_hex(32);
                gopass_put(&path, &k)?;
                k
            }
        };
        Ok(vec![("AGENT", if on { "on" } else { "off" }.into()), ("AGENT_GATEWAY_KEY", key), ("AGENT_DIR", self.agent_dir(id).display().to_string())])
    }

    /// members.json and tools.json (contents).
    pub fn agent_files(&self, id: &str) -> Result<(String, String)> {
        let cf = self.customer_file(id)?;
        let mut members = Vec::new();
        for u in &cf.users {
            let login = u.login();
            // No bearer yet (`wgd connect-mcp` makes them): no tools for them.
            let bearer = gopass_get(&self.secret(id, &format!("mcp/{login}"))).ok().filter(|b| b.starts_with("wmcp_")).unwrap_or_default();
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
        // No "ask": the agent's default gate rules (agent/src/tools.rs).
        Ok((serde_json::to_string_pretty(&members)? + "\n", serde_json::to_string_pretty(&json!({ "servers": servers }))? + "\n"))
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
