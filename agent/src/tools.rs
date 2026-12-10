//! The team's tools: the stack's MCP servers (mcp-site, git, vm, compta,
//! mail, dns, llm), reached directly on the internal network with the
//! speaking member's bearer (the servers know who calls, as today), and the
//! gate: calls that wait for the user's yes in the interface. The gate is a
//! comfort; the servers keep the authority (roles, two-call codes).
//!
//! AGENT_TOOLS (JSON file written by wgd, re-read when it changes):
//! {"servers": [{"name": "site", "url": "http://mcp-site:8000/mcp",
//!   "headers": {…optional}, "timeout": 300}], "ask": ["proposal_publish",
//!   "mail_send+code", …]}. A rule names a tool (with or without its
//! server's prefix, "site__proposal_publish"); "+arg" asks only when that
//! argument is given (the confirming call of the two-call tools). Without
//! "ask", the defaults below.

use crate::App;
use crate::run::Session;
use anyhow::Result;
use async_trait::async_trait;
use oi_kit_agent::{
    action_required_manager::ActionRequiredManager,
    extension::ExtensionConfig,
    mcp::{ClientContext, ExtensionHost, ExtensionLease, ExtensionManager, ExtensionSet, ExtensionSource},
    tool_approval::{ApprovalDecision, ToolApproval},
};
use oi_kit_provider_types::conversation::{Conversation, message::ToolRequest};
use serde::Deserialize;
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::sync::Arc;

/// What asks the user by default: publishing, accounting writes (the call
/// with confirmed: true), and the confirming call of mail, DNS and LLM
/// changes. The persona does not ask again in text: this is the yes.
pub const DEFAULT_ASK: &[&str] = &[
    "proposal_publish",
    "compta_create_thirdparty+confirmed=true",
    "compta_create_proposal+confirmed=true",
    "compta_create_invoice+confirmed=true",
    "compta_validate_proposal+confirmed=true",
    "compta_close_proposal+confirmed=true",
    "compta_validate_invoice+confirmed=true",
    "compta_add_payment+confirmed=true",
    "mail_send+code",
    "dns_add+code",
    "dns_update+code",
    "dns_delete+code",
    "llm_use_model+code",
    "llm_add_credit+code",
];

/// Always asked, whatever AGENT_TOOLS says: a change to the team's memory
/// (the whole team reads it).
pub const ALWAYS_ASK: &[&str] = &["memory_write+scope=team", "memory_delete+scope=team", "memory_accept", "memory_reject"];

#[derive(Deserialize, Default, Debug)]
pub struct ToolsFile {
    #[serde(default)]
    pub servers: Vec<Server>,
    pub ask: Option<Vec<String>>,
}

#[derive(Deserialize, Debug, Clone)]
pub struct Server {
    pub name: String,
    pub url: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub headers: HashMap<String, String>,
    pub timeout: Option<u64>,
}

struct Host;
impl ExtensionHost<ExtensionConfig> for Host {}

pub type Manager = ExtensionManager<ExtensionConfig>;

pub fn manager() -> Arc<Manager> {
    Arc::new(ExtensionManager::new(Arc::new(Host), Arc::new(ActionRequiredManager::new()), ClientContext::new("wgd-agent", env!("CARGO_PKG_VERSION"))))
}

/// The speaking member's servers: each with their bearer (none: no tools).
pub struct Source(pub Arc<App>);

impl Source {
    fn set(&self, owner: &str) -> Result<ExtensionSet<ExtensionConfig>> {
        let file = self.0.tools.get();
        let members = self.0.members.get();
        let bearer = members.iter().find(|m| m.login == owner).map(|m| m.bearer.clone()).unwrap_or_default();
        // This server's own MCP endpoints: the code workspace (vm/mod.rs),
        // the memory (memory.rs).
        let own: Vec<Server> = [
            self.0.vm.as_ref().map(|w| ("code", w.mcp_url.clone(), 660)),
            self.0.memory.as_ref().map(|m| ("memory", m.mcp_url.clone(), 180)),
        ]
        .into_iter()
        .flatten()
        .map(|(name, url, t)| Server { name: name.into(), url, description: String::new(), headers: HashMap::new(), timeout: Some(t) })
        .collect();
        let configs = if bearer.is_empty() {
            vec![]
        } else {
            file.servers
                .iter()
                .filter(|s| !own.iter().any(|o| o.name == s.name))
                .chain(own.iter())
                .map(|s| {
                    let mut c = ExtensionConfig::streamable_http(s.name.clone(), s.url.clone(), s.description.clone(), s.timeout.unwrap_or(300));
                    if let ExtensionConfig::StreamableHttp { headers, .. } = &mut c {
                        headers.extend(s.headers.clone());
                        headers.insert("Authorization".into(), format!("Bearer {bearer}"));
                    }
                    c
                })
                .collect()
        };
        Ok(ExtensionSet::new(owner, None, configs)?)
    }
}

#[async_trait]
impl ExtensionSource<Session, ExtensionConfig> for Source {
    async fn advertise(&self, session: &Session) -> Result<ExtensionLease<ExtensionConfig>> {
        Ok(self.0.extensions.resolve(&self.set(&session.owner)?).await)
    }
}

/// Whether `rule` asks for this call.
pub fn asks(rule: &str, name: &str, args: Option<&Map<String, Value>>) -> bool {
    let (tool, arg) = match rule.split_once('+') {
        Some((t, a)) => (t, Some(a)),
        None => (rule, None),
    };
    let short = name.split_once("__").map_or(name, |(_, t)| t);
    if tool != name && tool != short {
        return false;
    }
    match arg.map(|a| a.split_once('=').map_or((a, None), |(k, v)| (k, Some(v)))) {
        None => true,
        // `tool+arg=value`: only when that argument has that value (a
        // string, or a boolean or number written as JSON: `confirmed=true`).
        Some((a, Some(want))) => args.and_then(|m| m.get(a)).is_some_and(|v| v.as_str().map_or_else(|| v.to_string() == want, |s| s == want)),
        Some((a, None)) => args.and_then(|m| m.get(a)).is_some_and(|v| !v.is_null() && v.as_str() != Some("")),
    }
}

/// The gate: a call matching a rule waits for the user's answer.
pub struct Gate(pub Arc<App>);

#[async_trait]
impl ToolApproval<Session> for Gate {
    async fn check(&self, _: &Session, _: &Conversation, requests: &[&ToolRequest]) -> Result<Vec<ApprovalDecision>> {
        let file = self.0.tools.get();
        let mut rules: Vec<&str> = match &file.ask {
            Some(r) => r.iter().map(String::as_str).collect(),
            None => DEFAULT_ASK.to_vec(),
        };
        rules.extend(ALWAYS_ASK);
        Ok(requests
            .iter()
            .map(|r| match r.tool_call.as_ref() {
                Ok(c) if rules.iter().any(|rule| asks(rule, &c.name, c.arguments.as_ref())) => ApprovalDecision::Ask { prompt: None },
                _ => ApprovalDecision::Allow,
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::asks;
    use serde_json::{json, Map, Value};

    fn args(v: Value) -> Map<String, Value> {
        v.as_object().unwrap().clone()
    }

    #[test]
    fn rules() {
        let yes = args(json!({"confirmed": true, "code": "k1", "scope": "team"}));
        let no = args(json!({"confirmed": false, "code": "", "scope": "me"}));
        assert!(asks("proposal_publish", "site__proposal_publish", None));
        assert!(!asks("proposal_publish", "site__proposal_list", None));
        assert!(asks("compta_create_invoice+confirmed=true", "compta__compta_create_invoice", Some(&yes)));
        assert!(!asks("compta_create_invoice+confirmed=true", "compta__compta_create_invoice", Some(&no)));
        assert!(!asks("compta_create_invoice+confirmed=true", "compta_create_invoice", None));
        assert!(asks("mail_send+code", "mail_send", Some(&yes)));
        assert!(!asks("mail_send+code", "mail_send", Some(&no)));
        assert!(asks("memory_write+scope=team", "memory_write", Some(&yes)));
        assert!(!asks("memory_write+scope=team", "memory_write", Some(&no)));
    }
}
