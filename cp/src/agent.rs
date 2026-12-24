//! wgd-agent (docs/PROJECT.md §4, Agent container), the team's own agent server and its chat page.
//!
//! Its files (AGENT_DIR = <customer>/agent, 0600: the bearers):
//! - members.json: [{login, email, name, role, bearer}], the team's users
//!   with their MCP bearer (gopass <id>/mcp/<login>, `wgd connect-mcp`);
//! - tools.json: the stack's MCP servers by their names on its network,
//!   per module (the code workspace and the memory: the agent's own,
//!   agent/src/vm, agent/src/memory.rs), and `issues_repo` (wagudesk.toml
//!   [github] issues_repo: where improvement notes are published), and
//!   `procedures: true` with customer.toml [modules] procedures (and mail
//!   and compta: agent/src/procedure.rs);
//!   `routines: true` with customer.toml [modules] routines
//!   (agent/src/routine.rs), and `trajectories: true` with
//!   [modules] trajectories (agent/src/trajectory.rs);
//! - github.token (on the server only): the GitHub App's token for draft
//!   pull requests, written and renewed by cp/src/gh_app.rs (`renew_agent`)
//!   when the team's installation has the permissions; absent otherwise.
//!
//! Its env: AGENT_GATEWAY_KEY (gopass <id>/agent-gateway-key, made once:
//! the gateway adds it, the agent checks it), AGENT_DIR, AGENT_MEMORY_CARDS
//! (customer.toml [agent] memory = "cards": "cards", else empty; docs/MEMORY.md §12). And
//! TELEGRAM_BOT_TOKEN (secrets.env on the server): the team's bot
//! (`wgd team-secret <id> set telegram`, gopass <id>/telegram-bot-token),
//! given only with customer.toml [modules] telegram; empty: no Telegram.
//! AGENT_API_TOKENS (customer.toml [modules] api: on, else off; the
//! members' personal API tokens, docs/BACKLOG.md 19).
//! AGENT_DEVELOP (customer.toml [agent] develop = true: on, else off; the
//! merge from the chat, docs/developers/self-development.md).
//! AGENT_MQTT_URL, AGENT_MQTT_USERNAME, AGENT_MQTT_TOPICS (customer.toml
//! [mqtt], with [modules] mqtt) and MQTT_PASSWORD (secrets.env: `wgd
//! team-secret <id> set mqtt`, gopass <id>/mqtt-password): the team's
//! broker, read only (agent/src/mqtt.rs); empty: no MQTT.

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
        let mqtt = self.mqtt(id)?;
        Ok(vec![
            ("AGENT_GATEWAY_KEY", key),
            ("AGENT_DIR", self.agent_dir(id).display().to_string()),
            ("AGENT_MEMORY_CARDS", memory_env(self.memory(id)?).into()),
            ("AGENT_BROWSER_SITES", self.browser_sites(id)?),
            ("AGENT_SKILLS", self.skills(id)?.env().into()),
            ("AGENT_API_TOKENS", if self.api_tokens(id)? { "on" } else { "off" }.into()),
            ("AGENT_DEVELOP", if self.develop(id)? { "on" } else { "off" }.into()),
            ("AGENT_MQTT_URL", mqtt.0),
            ("AGENT_MQTT_USERNAME", mqtt.1),
            ("AGENT_MQTT_TOPICS", mqtt.2),
        ])
    }

    /// AGENT_MQTT_URL, _USERNAME, _TOPICS: customer.toml [mqtt] when
    /// [modules] mqtt is on, else empty (agent/src/mqtt.rs: off).
    pub fn mqtt(&self, id: &str) -> Result<(String, String, String)> {
        if !self.ws(id).join("customer.toml").exists() {
            return Ok(Default::default());
        }
        let cf = self.customer_file(id)?;
        Ok(mqtt_env(cf.modules.mqtt, &cf.mqtt))
    }

    /// The broker's password when [modules] mqtt is on and it is set; else
    /// empty.
    pub fn mqtt_password(&self, id: &str) -> String {
        let on = self.customer_file(id).is_ok_and(|cf| cf.modules.mqtt);
        if !on {
            return String::new();
        }
        secret_get(&self.secret(id, "mqtt-password")).unwrap_or_default().trim().to_string()
    }

    /// AGENT_BROWSER_SITES: customer.toml [browser] sites when [modules]
    /// browser is on (comma-separated), else empty: the interactive browser
    /// off (agent/src/browser.rs, docs/BACKLOG.md 12).
    pub fn browser_sites(&self, id: &str) -> Result<String> {
        if !self.ws(id).join("customer.toml").exists() {
            return Ok(String::new());
        }
        let cf = self.customer_file(id)?;
        Ok(browser_env(cf.modules.browser, &cf.browser.sites))
    }

    /// customer.toml [agent] skills (off when there is no workspace yet).
    pub fn skills(&self, id: &str) -> Result<crate::SkillsMode> {
        if !self.ws(id).join("customer.toml").exists() {
            return Ok(crate::SkillsMode::Off);
        }
        Ok(self.customer_file(id)?.agent.skills)
    }

    /// The bot's token when [modules] telegram is on and it is set; else
    /// empty (agent/src/telegram.rs: off).
    pub fn telegram_token(&self, id: &str) -> String {
        let on = self.customer_file(id).is_ok_and(|cf| cf.modules.telegram);
        if !on {
            return String::new();
        }
        secret_get(&self.secret(id, "telegram-bot-token")).unwrap_or_default().trim().to_string()
    }

    /// customer.toml [modules] api: the members' personal API tokens
    /// (agent/src/tokens.rs); off when there is no workspace yet.
    pub fn api_tokens(&self, id: &str) -> Result<bool> {
        if !self.ws(id).join("customer.toml").exists() {
            return Ok(false);
        }
        Ok(self.customer_file(id)?.modules.api)
    }

    /// customer.toml [agent] develop: the assistant works on wagudesk
    /// itself (agent/src/merge.rs); off when there is no workspace yet.
    pub fn develop(&self, id: &str) -> Result<bool> {
        if !self.ws(id).join("customer.toml").exists() {
            return Ok(false);
        }
        Ok(self.customer_file(id)?.agent.develop)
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
        // Procedures in several steps (agent/src/procedure.rs): only with
        // the two modules they use; absent, off.
        if cf.modules.procedures && cf.modules.mail && cf.modules.compta {
            tools["procedures"] = json!(true);
        }
        // Routines without the model (agent/src/routine.rs): absent, off.
        if cf.modules.routines {
            tools["routines"] = json!(true);
        }
        // The export of trajectories (agent/src/trajectory.rs): absent, off.
        if cf.modules.trajectories {
            tools["trajectories"] = json!(true);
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

/// The allowed sites as the agent reads them: off, or none listed: empty.
pub fn browser_env(on: bool, sites: &[String]) -> String {
    if !on {
        return String::new();
    }
    sites.iter().map(|s| s.trim()).filter(|s| !s.is_empty() && !s.contains(',')).collect::<Vec<_>>().join(",")
}

/// The broker as the agent reads it: off, no address or no topic: all empty.
pub fn mqtt_env(on: bool, s: &crate::MqttSettings) -> (String, String, String) {
    let topics = s.topics.iter().map(|t| t.trim()).filter(|t| !t.is_empty() && !t.contains(',')).collect::<Vec<_>>().join(",");
    if !on || s.url.trim().is_empty() || topics.is_empty() {
        return Default::default();
    }
    (s.url.trim().to_string(), s.username.trim().to_string(), topics)
}

#[cfg(test)]
mod tests {
    #[test]
    fn mqtt_flag() {
        let s = crate::MqttSettings { url: " mqtts://broker.example.ch ".into(), username: "wgd".into(), topics: vec!["capteurs/porte".into(), " capteurs/+/temp ".into(), "a,b".into()] };
        assert_eq!(super::mqtt_env(true, &s), ("mqtts://broker.example.ch".into(), "wgd".into(), "capteurs/porte,capteurs/+/temp".into()));
        assert_eq!(super::mqtt_env(false, &s), Default::default());
        assert_eq!(super::mqtt_env(true, &crate::MqttSettings { topics: vec![], ..s }), Default::default());
    }

    #[test]
    fn browser_flag() {
        let sites = vec!["portail.example.ch".to_string(), " *.intra.example ".to_string(), String::new()];
        assert_eq!(super::browser_env(true, &sites), "portail.example.ch,*.intra.example");
        assert_eq!(super::browser_env(false, &sites), "");
        assert_eq!(super::browser_env(true, &[]), "");
    }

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
    fn skills_flag() {
        // No [agent] skills: off (docs/BACKLOG.md 15).
        let cf: crate::CustomerFile = toml::from_str("[customer]\nid = \"x\"\nname = \"X\"\n").unwrap();
        assert_eq!(cf.agent.skills.env(), "");
        let cf: crate::CustomerFile = toml::from_str("[customer]\nid = \"x\"\nname = \"X\"\n[agent]\nskills = \"catalog\"\n").unwrap();
        assert_eq!(cf.agent.skills.env(), "catalog");
        let cf: crate::CustomerFile = toml::from_str("[customer]\nid = \"x\"\nname = \"X\"\n[agent]\nmemory = \"cards\"\nskills = \"import\"\n").unwrap();
        assert_eq!(cf.agent.skills.env(), "import");
        assert!(toml::from_str::<crate::CustomerFile>("[customer]\nid = \"x\"\nname = \"X\"\n[agent]\nskills = \"on\"\n").is_err());
    }

    #[test]
    fn develop_flag() {
        // Off unless the operator writes [agent] develop = true.
        let cf: crate::CustomerFile = toml::from_str("[customer]\nid = \"x\"\nname = \"X\"\n").unwrap();
        assert!(!cf.agent.develop);
        let cf: crate::CustomerFile = toml::from_str("[customer]\nid = \"x\"\nname = \"X\"\n[agent]\ndevelop = true\n").unwrap();
        assert!(cf.agent.develop);
        assert!(toml::from_str::<crate::CustomerFile>("[customer]\nid = \"x\"\nname = \"X\"\n[agent]\ndevelop = \"on\"\n").is_err());
        // Not a module: the team page cannot turn it on.
        assert!(!crate::team::MODULES.contains(&"develop"));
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
