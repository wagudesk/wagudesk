//! The team's tools: the stack's MCP servers (mcp-site, git, vm, compta,
//! mail, dns, llm), reached directly on the internal network with the
//! speaking member's bearer (the servers know who calls, as today), and the
//! gate: calls that wait for the user's yes in the interface. The gate is a
//! comfort; the servers keep the authority (roles, two-call codes).
//!
//! AGENT_TOOLS (JSON file written by wgd, re-read when it changes):
//! {"servers": [{"name": "site", "url": "http://mcp-site:8000/mcp",
//!   "headers": {…optional}, "timeout": 300}], "ask": ["proposal_publish",
//!   "mail_send+code", …], "issues_repo": "owner/repo"}. A rule names a tool
//! (with or without its server's prefix, "site__proposal_publish"); "+arg"
//! asks only when that argument is given (the confirming call of the
//! two-call tools), "+arg=value" when it has that value, "+arg!=value" when
//! it is given with another value.
//!
//! The rules in force (`rules`): the team's (workspace
//! `assistant/permissions.toml`, edited by an admin on the page
//! « Confirmations », memory.rs), else the operator's ("ask" here), else
//! DEFAULT_ASK; ALWAYS_ASK on top of any of them.

use crate::App;
use crate::run::Session;
use anyhow::Result;
use async_trait::async_trait;
use oi_kit_agent::{
    action_required_manager::ActionRequiredManager,
    extension::ExtensionConfig,
    mcp::{ClientContext, ExtensionHost, ExtensionLease, ExtensionManager, ExtensionSet, ExtensionSource, ToolCallResult},
    tool_approval::{ApprovalDecision, ToolApproval},
};
use oi_kit_provider_types::conversation::{Conversation, message::ToolRequest};
use serde::Deserialize;
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use uuid::Uuid;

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

/// Always asked, whatever the team or AGENT_TOOLS say: a change to the
/// team's memory (the whole team reads it), an HTTP request that is not a
/// plain read (it may change something somewhere, or send data away), a
/// pull request opened on GitHub (outside, in the team's name).
pub const ALWAYS_ASK: &[&str] = &[
    "memory_write+scope=team",
    "memory_edit+scope=team",
    "memory_append+scope=team",
    "memory_delete+scope=team",
    // The card tools (memory.rs cards, with AGENT_MEMORY_CARDS only).
    "card_add+scope=team",
    "card_edit+scope=team",
    "card_delete+scope=team",
    "memory_accept",
    "memory_reject",
    "http_fetch+method!=GET",
    // A pull request on the team's GitHub (github.rs, docs/BACKLOG.md 13):
    // the user sees the changes, the base and the branch first.
    "github_pr_open",
    // wagudesk put in production (release_tool.rs): a superadmin's yes on
    // the commit, its checks and what changes since production.
    "wagudesk_release",
    // A merge into the default branch (merge.rs): the user sees the
    // server's preview, with the exact head commit, first.
    "github_pr_merge",
];

#[derive(Deserialize, Default, Debug)]
pub struct ToolsFile {
    #[serde(default)]
    pub servers: Vec<Server>,
    pub ask: Option<Vec<String>>,
    /// The GitHub repository ("owner/repo") the improvement notes go to (a
    /// prefilled new-issue link in the page; none: copy only).
    #[serde(default)]
    pub issues_repo: Option<String>,
    /// Procedures in several steps (procedure.rs, docs/BACKLOG.md 06): on
    /// with customer.toml [modules] procedures (and mail and compta).
    #[serde(default)]
    pub procedures: bool,
    /// Routines run without the model (routine.rs, docs/BACKLOG.md 18): on
    /// with customer.toml [modules] routines.
    #[serde(default)]
    pub routines: bool,
    /// The export of trajectories (trajectory.rs, docs/BACKLOG.md 24): on
    /// with customer.toml [modules] trajectories.
    #[serde(default)]
    pub trajectories: bool,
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

/// Where the rules in force come from.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum RulesFrom {
    Team,
    Operator,
    Default,
}

impl RulesFrom {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Team => "team",
            Self::Operator => "operator",
            Self::Default => "default",
        }
    }
}

/// The rules that can be removed (ALWAYS_ASK apart) and where they come
/// from: the team's (from the last memory snapshot: what the model saw
/// when it made the call), else the operator's, else the defaults.
pub fn rules(app: &App) -> (Vec<String>, RulesFrom) {
    if let Some(r) = app.memory.as_ref().and_then(|m| m.team_ask()) {
        return (r, RulesFrom::Team);
    }
    match &app.tools.get().ask {
        Some(r) => (r.clone(), RulesFrom::Operator),
        None => (DEFAULT_ASK.iter().map(|s| s.to_string()).collect(), RulesFrom::Default),
    }
}

/// The operator's rules (what "back to the defaults" gives a team).
pub fn base_rules(app: &App) -> Vec<String> {
    app.tools.get().ask.clone().unwrap_or_else(|| DEFAULT_ASK.iter().map(|s| s.to_string()).collect())
}

/// A rule as written: `tool` or `server__tool`, then optionally `+arg`,
/// `+arg=value` or `+arg!=value` (names: a-z, 0-9, _ and -).
pub fn valid_rule(rule: &str) -> bool {
    let name = |s: &str| !s.is_empty() && s.len() <= 100 && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-');
    let (tool, cond) = rule.split_once('+').map_or((rule, None), |(t, c)| (t, Some(c)));
    let tool_ok = match tool.split_once("__") {
        Some((srv, t)) => name(srv) && name(t),
        None => name(tool),
    };
    tool_ok
        && match cond {
            None => true,
            Some(c) => {
                let (arg, value) = c.split_once("!=").or_else(|| c.split_once('=')).map_or((c, None), |(a, v)| (a, Some(v)));
                name(arg) && value.is_none_or(|v| !v.is_empty() && v.len() <= 100 && !v.chars().any(char::is_control))
            }
        }
}

/// The tag oi-kit's MCP client puts on each call (`_meta`): the model's tool call id.
const CALL_ID: &str = "agent-tool-call-request-id";

/// Which thread a call to this server's own tools comes from (vm_get files
/// its result there, the memory's commits name it). Just before a call
/// runs, `Source::decorate` records its tool call id with the run's
/// thread, until the call ends; the call arrives tagged with that id.
/// Keyed by owner too: a call is only ever found for the member whose
/// bearer made it.
#[derive(Default)]
pub struct Calls(Mutex<HashMap<(String, String), Uuid>>);

pub struct CallGuard(Arc<Calls>, (String, String));

impl Calls {
    pub fn enter(self: &Arc<Self>, owner: &str, call: &str, thread: Uuid) -> CallGuard {
        let key = (owner.to_string(), call.to_string());
        self.0.lock().unwrap().insert(key.clone(), thread);
        CallGuard(self.clone(), key)
    }

    /// The model's tool call id a call is tagged with (None: not from a run).
    pub fn call_id(meta: &rmcp::model::RequestMetaObject) -> Option<String> {
        meta.0 .0.get(CALL_ID).and_then(Value::as_str).map(str::to_string)
    }

    /// The thread of this member's call (None: not from a run).
    pub fn thread(&self, owner: &str, meta: &rmcp::model::RequestMetaObject) -> Option<Uuid> {
        let call = meta.0 .0.get(CALL_ID).and_then(Value::as_str)?;
        self.0.lock().unwrap().get(&(owner.to_string(), call.to_string())).copied()
    }
}

impl Drop for CallGuard {
    fn drop(&mut self) {
        self.0 .0.lock().unwrap().remove(&self.1);
    }
}

struct Host;
impl ExtensionHost<ExtensionConfig> for Host {}

pub type Manager = ExtensionManager<ExtensionConfig>;

pub fn manager() -> Arc<Manager> {
    Arc::new(ExtensionManager::new(Arc::new(Host), Arc::new(ActionRequiredManager::new()), ClientContext::new("wgd-agent", env!("CARGO_PKG_VERSION"))))
}

/// The speaking member's servers: each with their bearer (none: no tools).
pub struct Source(pub Arc<App>);

/// Only these tools of a server, in its listing (oi-kit filters the
/// tools it advertises; the server enforces, e.g. `/mcp/memory-ro`).
fn only(mut c: ExtensionConfig, tools: &[&str]) -> ExtensionConfig {
    if let ExtensionConfig::StreamableHttp { available_tools, .. } = &mut c {
        *available_tools = tools.iter().map(|t| t.to_string()).collect();
    }
    c
}

/// mcp-git's tools that only read: a sub-agent's (M9). Its writes reach
/// the member's personal repository `user-<login>`, i.e. her memory.
pub const GIT_READS: &[&str] = &["repo_list", "branch_list", "git_log", "git_diff", "file_list", "file_read", "src_get"];

/// What a sub-agent keeps of a server (docs/MEMORY.md M9: it reads the
/// memory, never writes it): None, not the server at all (the code
/// workspace: vm_git_clone and a clone's push reach `user-<login>`);
/// Some(&[]), all of it (nothing there writes the memory).
pub(crate) fn sub_agent_keeps(server: &str) -> Option<&'static [&'static str]> {
    match server {
        "memory" => Some(crate::memory::READ_ONLY),
        "git" => Some(GIT_READS),
        "code" => None,
        // The browser: its session is the conversation's, and a person
        // takes over there (browser.rs).
        "browser" => None,
        _ => Some(&[]),
    }
}

/// What a run may use: a chat's, a scheduled task's (everything the member
/// has), or a sub-agent's (subtasks.rs): no memory writes (M9), no
/// sub-agents of its own, and maybe narrowed further by its parent.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Scope {
    pub sub: bool,
    /// Server names ("site") or tool names ("site__site_read"): only those
    /// (the built-in server `agent` always stays). None: no narrowing.
    pub tools: Option<Vec<String>>,
}

impl Scope {
    /// Of a server, what this scope keeps on top of `base` (the server's
    /// own filter, empty: all): None, nothing (the server is left out).
    pub(crate) fn keep(&self, server: &str, base: Vec<String>) -> Option<Vec<String>> {
        let mut base = base;
        if self.sub && server == "agent" {
            let all: Vec<String> = crate::subtasks::PARENT_ONLY.iter().map(|s| s.to_string()).collect();
            // What the server already lists (no GitHub: without its tools), else all.
            let from: Vec<String> = if base.is_empty() { crate::builtin::TOOLS.iter().map(|s| s.to_string()).collect() } else { base };
            base = from.into_iter().filter(|t| !all.contains(t)).collect();
        }
        let Some(want) = self.tools.as_ref().filter(|_| server != "agent") else { return Some(base) };
        if want.iter().any(|w| w == server) {
            return Some(base);
        }
        let named: Vec<String> = want.iter().filter_map(|w| w.split_once("__").filter(|(s, _)| *s == server).map(|(_, t)| t.to_string())).collect();
        if named.is_empty() {
            return None;
        }
        let out: Vec<String> = if base.is_empty() { named } else { named.into_iter().filter(|t| base.contains(t)).collect() };
        (!out.is_empty()).then_some(out)
    }
}

impl Source {
    pub(crate) fn set(&self, owner: &str) -> Result<ExtensionSet<ExtensionConfig>> {
        self.set_for(owner, true)
    }

    /// The member's servers as `scope` allows.
    pub(crate) fn set_scoped(&self, owner: &str, scope: &Scope) -> Result<ExtensionSet<ExtensionConfig>> {
        if *scope == Scope::default() {
            return self.set(owner);
        }
        let set = self.set_for(owner, !scope.sub)?;
        let configs: Vec<ExtensionConfig> = set
            .extensions()
            .iter()
            .cloned()
            .filter_map(|c| match &c {
                ExtensionConfig::StreamableHttp { name, available_tools, .. } => {
                    let keep = scope.keep(name, available_tools.clone())?;
                    Some(only(c, &keep.iter().map(String::as_str).collect::<Vec<_>>()))
                }
                _ => Some(c),
            })
            .collect();
        Ok(ExtensionSet::new(owner, None, configs)?)
    }

    /// The member's servers; without `memory_writes` (a sub-agent's,
    /// docs/MEMORY.md M9) nothing that writes the memory
    /// (`sub_agent_keeps`): the memory server is its read-only endpoint
    /// and lists memory::READ_ONLY only (same name: `memory__memory_read`),
    /// mcp-git lists GIT_READS only, no code workspace (oi-kit refuses a
    /// tool it did not list). Sub-agents: subtasks.rs, through set_scoped.
    pub(crate) fn set_for(&self, owner: &str, memory_writes: bool) -> Result<ExtensionSet<ExtensionConfig>> {
        let file = self.0.tools.get();
        let members = self.0.members.get();
        let bearer = members.iter().find(|m| m.login == owner).map(|m| m.bearer.clone()).unwrap_or_default();
        // This server's own MCP endpoints: the built-in tools (builtin.rs),
        // the code workspace (vm/mod.rs), the memory (memory.rs).
        let own: Vec<Server> = [
            // 660: task_wait may wait up to subtasks::WAIT_MAX.
            Some(("agent", self.0.builtin_url.clone(), 660)),
            self.0.vm.as_ref().map(|w| ("code", w.mcp_url.clone(), 660)),
            self.0.memory.as_ref().map(|m| ("memory", if memory_writes { m.mcp_url.clone() } else { m.mcp_ro_url.clone() }, 180)),
            // The interactive browser (browser.rs), when the team has it.
            self.0.browser.as_ref().map(|b| ("browser", b.mcp_url.clone(), 120)),
        ]
        .into_iter()
        .flatten()
        .map(|(name, url, t)| Server { name: name.into(), url, description: String::new(), headers: HashMap::new(), timeout: Some(t) })
        .collect();
        // The connectors an admin turned on (connectors.rs): this server's
        // endpoint for each, never under a name another server has.
        let taken: Vec<&str> = file.servers.iter().chain(own.iter()).map(|s| s.name.as_str()).collect();
        let connectors = self.0.connectors.servers(&taken);
        let servers = file.servers.iter().filter(|s| !own.iter().any(|o| o.name == s.name)).chain(own.iter()).chain(connectors.iter());
        let mut list = configs(servers, &bearer, memory_writes);
        // No GitHub access on this server: no pull request tools (github.rs).
        // Procedures off for the team (procedure.rs): no procedure_start.
        // Routines off for the team (routine.rs): no routine tools.
        let mut hidden: Vec<&str> = Vec::new();
        if crate::github::active(&self.0).is_none() {
            hidden.extend(crate::github::TOOLS);
        }
        // Releasing wagudesk: a superadmin of a team that develops it (release_tool.rs).
        if !crate::release_tool::listed(&self.0, owner) {
            hidden.extend(crate::release_tool::TOOLS);
        }
        // Not a team that develops (merge.rs): no merge tool.
        if !crate::merge::enabled(&self.0) && !hidden.contains(&crate::merge::TOOL) {
            hidden.push(crate::merge::TOOL);
        }
        if !crate::procedure::enabled(&self.0) {
            hidden.push(crate::procedure::TOOL);
        }
        if !crate::routine::enabled(&self.0) {
            hidden.extend(crate::routine::TOOLS);
        }
        if !hidden.is_empty() {
            let keep: Vec<&str> = crate::builtin::TOOLS.iter().copied().filter(|t| !hidden.contains(t)).collect();
            list = list.into_iter().map(|c| if c.name() == "agent" { only(c, &keep) } else { c }).collect();
        }
        Ok(ExtensionSet::new(owner, None, list)?)
    }
}

/// The built-in tools but GitHub's.
#[cfg(test)]
fn without_github() -> Vec<&'static str> {
    crate::builtin::TOOLS.iter().copied().filter(|t| !crate::github::TOOLS.contains(t)).collect()
}

/// The servers' configs with the member's bearer (none without one);
/// without `memory_writes`, a sub-agent's (`sub_agent_keeps`).
fn configs<'a>(servers: impl Iterator<Item = &'a Server>, bearer: &str, memory_writes: bool) -> Vec<ExtensionConfig> {
    if bearer.is_empty() {
        return vec![];
    }
    servers
        .filter(|s| memory_writes || sub_agent_keeps(&s.name).is_some())
        .map(|s| {
            let mut c = ExtensionConfig::streamable_http(s.name.clone(), s.url.clone(), s.description.clone(), s.timeout.unwrap_or(300));
            if let ExtensionConfig::StreamableHttp { headers, .. } = &mut c {
                headers.extend(s.headers.clone());
                headers.insert("Authorization".into(), format!("Bearer {bearer}"));
            }
            if let Some(keep) = sub_agent_keeps(&s.name).filter(|k| !memory_writes && !k.is_empty()) {
                c = only(c, keep);
            }
            c
        })
        .collect()
}

#[async_trait]
impl ExtensionSource<Session, ExtensionConfig> for Source {
    async fn advertise(&self, session: &Session) -> Result<ExtensionLease<ExtensionConfig>> {
        Ok(self.0.extensions.resolve(&self.set_scoped(&session.owner, &session.scope)?).await)
    }

    /// The call has not started yet (its future is lazy): this server's
    /// own tools (code workspace, memory) learn its thread for as long as
    /// it runs (Calls). A sensitive action (journal.rs) is journaled as it
    /// starts and as it ends; dropped before its answer (stopped), its
    /// result is unknown.
    fn decorate(&self, session: &Session, request: &ToolRequest, mut result: ToolCallResult) -> ToolCallResult {
        use oi_kit_agent::machine::MachineSession;
        let Ok(thread) = Uuid::parse_str(session.id()) else { return result };
        // A bug while preparing the call must not end the run (#56 review):
        // not journaled as it should be, the call is not made.
        let journaled = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| request.tool_call.as_ref().ok().and_then(|c| crate::journal::entry(&c.name, c.arguments.as_ref())))) {
            Ok(j) => j,
            Err(p) => {
                let why = p.downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| p.downcast_ref::<String>().cloned()).unwrap_or_default();
                tracing::error!(session = session.id(), call = request.id, panic = %why, "tool call preparation panicked: not made");
                result.result = Box::new(Box::pin(async { Ok(rmcp::model::CallToolResult::error(vec![rmcp::model::ContentBlock::text("an internal error before this call (a bug, logged for the operators): it was not made; tell the user")])) }));
                return result;
            }
        };
        let guard = self.0.calls.enter(&session.owner, &request.id, thread);
        let call = result.result;
        let (app, owner, id) = (self.0.clone(), session.owner.clone(), request.id.clone());
        // photo_upload: only an attachment this member may open (files.rs).
        let photo = request.tool_call.as_ref().ok().filter(|c| c.name == "site__photo_upload").map(|c| c.arguments.clone());
        result.result = Box::new(Box::pin(async move {
            if let Some(args) = photo {
                if let Some(why) = crate::files::photo_check(&app, &owner, args.as_ref()).await {
                    drop(guard);
                    return Ok(rmcp::model::CallToolResult::error(vec![rmcp::model::ContentBlock::text(why)]));
                }
            }
            let Some(entry) = journaled else {
                let r = call.await;
                drop(guard);
                return r;
            };
            crate::journal::start(&app, thread, &id, &owner, &entry).await;
            let mut cut = Cut(Some((app.clone(), thread, id.clone())));
            let r = call.await;
            let text = |c: &rmcp::model::CallToolResult| c.content.iter().filter_map(|b| b.as_text().map(|t| t.text.as_str())).collect::<Vec<_>>().join("\n");
            let (state, detail) = match &r {
                Ok(c) => crate::journal::outcome(&entry.tool, Ok((c.is_error == Some(true), &text(c)))),
                Err(e) => crate::journal::outcome(&entry.tool, Err((e.code.0, &e.message))),
            };
            crate::journal::end(&app, thread, &id, state, &detail).await;
            cut.0 = None;
            drop(guard);
            r
        }));
        result
    }
}

/// A journaled call in flight: dropped before its answer, its result is
/// unknown (journal.rs).
struct Cut(Option<(Arc<App>, Uuid, String)>);

impl Drop for Cut {
    fn drop(&mut self) {
        if let Some((app, thread, call)) = self.0.take() {
            crate::journal::dropped(app, thread, call);
        }
    }
}

/// Whether `rule` names this tool (whatever its condition).
pub fn names(rule: &str, name: &str) -> bool {
    let tool = rule.split_once('+').map_or(rule, |(t, _)| t);
    let short = name.split_once("__").map_or(name, |(_, t)| t);
    tool == name || tool == short
}

/// Whether `rule` asks for this call.
pub fn asks(rule: &str, name: &str, args: Option<&Map<String, Value>>) -> bool {
    if !names(rule, name) {
        return false;
    }
    let arg = rule.split_once('+').map(|(_, a)| a);
    if let Some((a, other)) = arg.and_then(|a| a.split_once("!=")) {
        // `tool+arg!=value`: when that argument is given with another value
        // (absent: the tool's default, e.g. http_fetch's GET).
        return args.and_then(|m| m.get(a)).is_some_and(|v| !v.is_null() && v.as_str().map_or_else(|| v.to_string() != other, |s| s != other));
    }
    match arg.map(|a| a.split_once('=').map_or((a, None), |(k, v)| (k, Some(v)))) {
        None => true,
        // `tool+arg=value`: only when that argument has that value (a
        // string, or a boolean or number written as JSON: `confirmed=true`).
        Some((a, Some(want))) => args.and_then(|m| m.get(a)).is_some_and(|v| v.as_str().map_or_else(|| v.to_string() == want, |s| s == want)),
        Some((a, None)) => args.and_then(|m| m.get(a)).is_some_and(|v| !v.is_null() && v.as_str() != Some("")),
    }
}

/// The gate: a call matching a rule waits for the user's answer. A
/// routine (routine.rs) asks when one of its steps would, before any runs.
pub struct Gate(pub Arc<App>);

#[async_trait]
impl ToolApproval<Session> for Gate {
    async fn check(&self, session: &Session, conv: &Conversation, requests: &[&ToolRequest]) -> Result<Vec<ApprovalDecision>> {
        use oi_kit_agent::machine::MachineSession;
        asks_on_panic(session.id(), requests.len(), self.decide(session, conv, requests)).await
    }
}

/// The gate's answers; when deciding panicked, every call asks (the most
/// careful answer), logged: a bug there must not end the run, which would
/// leave the conversation "running" and fail again at each retry (#56
/// review).
async fn asks_on_panic<F>(session: &str, n: usize, decide: F) -> Result<Vec<ApprovalDecision>>
where
    F: std::future::Future<Output = Result<Vec<ApprovalDecision>>>,
{
    use futures::FutureExt;
    match std::panic::AssertUnwindSafe(decide).catch_unwind().await {
        Ok(r) => r,
        Err(p) => {
            let why = p.downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| p.downcast_ref::<String>().cloned()).unwrap_or_default();
            tracing::error!(session, panic = %why, "tool gate panicked: every call of this turn asks");
            Ok((0..n).map(|_| ApprovalDecision::Ask { prompt: None }).collect())
        }
    }
}

impl Gate {
    async fn decide(&self, session: &Session, conv: &Conversation, requests: &[&ToolRequest]) -> Result<Vec<ApprovalDecision>> {
        use oi_kit_agent::machine::MachineSession;
        let (team, _) = rules(&self.0);
        let mut rules: Vec<&str> = team.iter().map(String::as_str).collect();
        rules.extend(ALWAYS_ASK);
        // An imported skill read in this conversation: whatever may send
        // data out asks too, until its end (skill_guard.rs, issue #45).
        let imported = crate::skill_guard::imported_in(&self.0, &session.owner, session.id(), conv).await;
        let base = rules.len();
        if imported {
            for r in crate::skill_guard::rules() {
                rules.push(r);
            }
        }
        let mut out = Vec::with_capacity(requests.len());
        for r in requests {
            out.push(match r.tool_call.as_ref() {
                Ok(c) if rules[..base].iter().any(|rule| asks(rule, &c.name, c.arguments.as_ref())) => ApprovalDecision::Ask {
                    prompt: crate::publish_gate::is_publish(&c.name).then(|| crate::publish_gate::prompt(conv, c.arguments.as_ref())).flatten(),
                },
                Ok(c) if imported && (rules[base..].iter().any(|rule| asks(rule, &c.name, c.arguments.as_ref())) || crate::skill_guard::connector(&self.0, &c.name)) => {
                    ApprovalDecision::Ask { prompt: Some(crate::skill_guard::PROMPT.to_string()) }
                }
                Ok(c) if crate::routine::is_run(&c.name) && crate::routine::gate_asks(&self.0, c.arguments.as_ref(), &rules).await => ApprovalDecision::Ask { prompt: None },
                _ => ApprovalDecision::Allow,
            });
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::{asks, configs, names, only, valid_rule, Server, ALWAYS_ASK, DEFAULT_ASK};
    use oi_kit_agent::extension::ExtensionConfig;
    use serde_json::{json, Map, Value};

    fn args(v: Value) -> Map<String, Value> {
        v.as_object().unwrap().clone()
    }

    #[tokio::test]
    async fn gate_panic_asks() {
        use super::asks_on_panic;
        use oi_kit_agent::tool_approval::ApprovalDecision;
        // #56 review: a panic while deciding (a text cut inside a character)
        // ends nothing: each call of the turn asks.
        let r = asks_on_panic("t", 2, async {
            if true {
                panic!("start byte index 1 is not a char boundary");
            }
            Ok(vec![])
        })
        .await
        .unwrap();
        assert!(r.len() == 2 && r.iter().all(|d| matches!(d, ApprovalDecision::Ask { prompt: None })));
        let ok = asks_on_panic("t", 1, async { Ok(vec![ApprovalDecision::Allow]) }).await.unwrap();
        assert!(matches!(ok[..], [ApprovalDecision::Allow]));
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
        let get = args(json!({"method": "GET", "url": "https://x"}));
        let post = args(json!({"method": "POST", "url": "https://x"}));
        let none = args(json!({"url": "https://x"}));
        assert!(!asks("http_fetch+method!=GET", "agent__http_fetch", Some(&get)));
        assert!(!asks("http_fetch+method!=GET", "agent__http_fetch", Some(&none)));
        assert!(!asks("http_fetch+method!=GET", "agent__http_fetch", None));
        assert!(asks("http_fetch+method!=GET", "agent__http_fetch", Some(&post)));
        // Another spelling of GET asks too (the safe side).
        assert!(asks("http_fetch+method!=GET", "http_fetch", Some(&args(json!({"method": "get"})))));
        // Backlog 13: opening a pull request always asks; its status never.
        assert!(ALWAYS_ASK.iter().any(|r| asks(r, "agent__github_pr_open", Some(&args(json!({"repo": "x", "branch": "y"}))))));
        assert!(!ALWAYS_ASK.iter().chain(DEFAULT_ASK).any(|r| asks(r, "agent__github_pr_status", None)));
        // Lot 3 of self-development: a merge always asks.
        assert!(ALWAYS_ASK.iter().any(|r| asks(r, "agent__github_pr_merge", Some(&args(json!({"repo": "x", "number": 1, "sha": "a"}))))));
        assert!(super::without_github().contains(&"list_tools") && !super::without_github().iter().any(|t| t.starts_with("github_")));
    }

    #[test]
    fn memory_rules_are_writes() {
        // What the gate always asks about the memory: writes, never in a
        // sub-agent's set (M9).
        for r in ALWAYS_ASK.iter().filter(|r| r.starts_with("memory_") || r.starts_with("card_")) {
            assert!(crate::memory::WRITES.iter().any(|w| names(r, w)), "{r}");
        }
        let c = only(ExtensionConfig::streamable_http("memory", "http://127.0.0.1:1/mcp/memory-ro", "", 180u64), crate::memory::READ_ONLY);
        assert!(c.is_tool_available("memory_read") && c.is_tool_available("memory_search"));
        assert!(!c.is_tool_available("memory_write") && !c.is_tool_available("memory_accept"));
        // The card tools (lot 2 of docs/MEMORY.md §12): reads kept, writes not.
        assert!(c.is_tool_available("card_read") && c.is_tool_available("card_list"));
        assert!(!c.is_tool_available("card_add") && !c.is_tool_available("card_edit") && !c.is_tool_available("card_delete"));
        let team = args(json!({"scope": "team"}));
        let me = args(json!({"scope": "me"}));
        for t in ["card_add", "card_edit", "card_delete"] {
            assert!(ALWAYS_ASK.iter().any(|r| asks(r, &format!("memory__{t}"), Some(&team))), "{t} team");
            assert!(!ALWAYS_ASK.iter().any(|r| asks(r, &format!("memory__{t}"), Some(&me))), "{t} me");
        }
        assert!(!ALWAYS_ASK.iter().any(|r| asks(r, "memory__card_read", Some(&team))));
    }

    #[test]
    fn sub_agent_set_never_writes_memory() {
        // M9: the whole set, not only the memory server. mcp-git's writes
        // reach `user-<login>` (the personal memory), the code workspace
        // pushes there (vm_git_clone).
        let s = |n: &str| Server { name: n.into(), url: format!("http://127.0.0.1:1/{n}"), description: String::new(), headers: Default::default(), timeout: None };
        let all = [s("site"), s("git"), s("agent"), s("code"), s("memory")];
        let full = configs(all.iter(), "wmcp_x", true);
        assert_eq!(full.len(), 5);
        assert!(full.iter().all(|c| c.is_tool_available("file_write") && c.is_tool_available("memory_write")));
        let sub = configs(all.iter(), "wmcp_x", false);
        let names: Vec<String> = sub.iter().map(|c| c.name()).collect();
        assert_eq!(names, ["site", "git", "agent", "memory"], "no code workspace");
        let of = |n: &str| sub.iter().find(|c| c.name() == n).unwrap();
        for w in ["file_write", "file_replace", "file_delete", "src_apply", "branch_create"] {
            assert!(!of("git").is_tool_available(w), "git {w}");
        }
        assert!(of("git").is_tool_available("file_read") && of("git").is_tool_available("git_log"));
        for w in crate::memory::WRITES {
            assert!(!of("memory").is_tool_available(w), "memory {w}");
        }
        assert!(of("memory").is_tool_available("memory_read"));
        assert!(of("site").is_tool_available("page_edit") && of("agent").is_tool_available("task_history"));
        assert!(configs(all.iter(), "", false).is_empty());
    }

    #[test]
    fn rule_syntax() {
        for r in DEFAULT_ASK.iter().chain(ALWAYS_ASK) {
            assert!(valid_rule(r), "{r}");
        }
        for r in ["site__proposal_publish", "mail_send+code", "x+a=b c"] {
            assert!(valid_rule(r), "{r}");
        }
        for r in ["", "Proposal", "a b", "x+", "x+a=", "__x", "x+a=b\n", "x+=b"] {
            assert!(!valid_rule(r), "{r:?}");
        }
    }
}
