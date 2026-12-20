//! After an imported skill was read (issue #45): a SKILL.md pasted from
//! elsewhere (skill_catalog.rs, `source: import`) is text no one at
//! wagudesk checked; the review only finds what it knows. Once a tool
//! result of the conversation carried one (skill_read, memory_read, a
//! file read: any result with its header line), every call that may carry
//! data out asks the user first, for the rest of that conversation:
//! OUTBOUND (a web request whatever its method, the browser, a command of
//! the code workspace, a sub-agent's task), every tool of a third-party
//! connector, and DEFAULT_ASK again (a team may have removed those rules).
//! The catalogue's skills (`source: catalogue/<id>`) are wagudesk's,
//! checked: they change nothing here. A skill read without its header (a
//! later part of the file, a workspace command) counts too: a reading
//! call (`READS`) naming `skills/<folder>/SKILL.md` of the member's or the
//! team's skill whose own header says `source: import` (#56). A list or a
//! search that only names it does not; each call is looked up once.

use oi_kit_provider_types::conversation::{Conversation, message::MessageContentBlock};

/// The tools that may send data outside, asked after an imported skill.
pub const OUTBOUND: &[&str] = &["http_fetch", "browser_open", "vm_exec", "vm_exec_background", "vm_use", "task_start"];

/// What the gate says (French, for the page).
pub const PROMPT: &str = "Un skill importé a été lu dans cette conversation : jusqu'à sa fin, l'assistant demande votre accord avant tout envoi vers l'extérieur (lecture web, navigateur, commande, connecteur). Vérifiez l'adresse et ce qui part.";

/// Whether a tool result of `c` carried an imported skill (its header's
/// `source: import` line, wherever it was read from).
pub fn read_imported(c: &Conversation) -> bool {
    c.messages().iter().flat_map(|m| m.content.iter()).any(|b| match b {
        MessageContentBlock::ToolResponse(r) => r.tool_result.as_ref().is_ok_and(|res| res.content.iter().filter_map(|x| x.as_text()).any(|t| imported(&t.text))),
        _ => false,
    })
}

/// The tools that read a file a skill may be (their arguments name it):
/// the memory's, the code workspace's. A list or a search naming a skill
/// reads nothing of it (#56 review).
const READS: &[&str] = &["memory_read", "card_read", "vm_exec", "vm_exec_background", "vm_read", "vm_get"];

/// The skill files (`skills/<folder>/SKILL.md`) a text names, each once
/// (at most 20 in `out`).
fn named(text: &str, out: &mut Vec<String>) {
    for (at, _) in text.match_indices("/SKILL.md") {
        let head = &text[..at];
        // The folder starts after the last character that cannot be in its
        // name, that character's whole width past (a multi-byte one too).
        let start = head.char_indices().rev().find(|&(_, c)| !(c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')).map_or(0, |(i, c)| i + c.len_utf8());
        let folder = &head[start..];
        if folder.is_empty() || folder.starts_with('.') || !head[..start].ends_with("skills/") {
            continue;
        }
        let p = format!("skills/{folder}/SKILL.md");
        if !out.contains(&p) && out.len() < 20 {
            out.push(p);
        }
    }
}

/// The skill files a reading call names in its arguments (a card_read of
/// `skill/<name>` too), each once (at most 20).
pub fn call_paths(name: &str, args: Option<&serde_json::Map<String, serde_json::Value>>) -> Vec<String> {
    let mut out = Vec::new();
    let short = name.split_once("__").map_or(name, |(_, t)| t);
    let Some(a) = args.filter(|_| READS.contains(&short)) else { return out };
    if short == "card_read" {
        if let Some(n) = a.get("id").and_then(|v| v.as_str()).and_then(|id| id.trim().strip_prefix("skill/")) {
            named(&format!("skills/{}/SKILL.md", n.trim_end_matches(".md")), &mut out);
        }
        return out;
    }
    named(&serde_json::Value::Object(a.clone()).to_string(), &mut out);
    out
}

/// What each reading call of a conversation was found to read (an
/// imported skill or not), by (conversation, call): looked up once.
type Seen = std::collections::HashMap<(String, String), (bool, std::time::Instant)>;
static SEEN: std::sync::Mutex<Option<Seen>> = std::sync::Mutex::new(None);

fn seen(key: &(String, String)) -> Option<bool> {
    SEEN.lock().ok()?.as_ref()?.get(key).map(|(b, _)| *b)
}

fn remember(key: (String, String), imported: bool) {
    let Ok(mut g) = SEEN.lock() else { return };
    let m = g.get_or_insert_with(Default::default);
    if m.len() >= 20_000 {
        // The last hours' stay; older conversations are looked up again.
        m.retain(|_, (_, at)| at.elapsed() < std::time::Duration::from_secs(6 * 3600));
        if m.len() >= 20_000 {
            m.clear();
        }
    }
    m.insert(key, (imported, std::time::Instant::now()));
}

/// Whether `c` read an imported skill: its header in a result, or a skill
/// file a reading call names (`call_paths`) that is the member's or the
/// team's imported one. Each call is looked up in the memory once
/// (`session`: the conversation's id); a memory that does not answer
/// counts as imported, and is asked again at the next check.
pub async fn imported_in(app: &crate::App, owner: &str, session: &str, c: &Conversation) -> bool {
    if read_imported(c) {
        return true;
    }
    let mut todo = Vec::new();
    for b in c.messages().iter().flat_map(|m| m.content.iter()) {
        let MessageContentBlock::ToolRequest(r) = b else { continue };
        let Ok(t) = r.tool_call.as_ref() else { continue };
        let paths = call_paths(&t.name, t.arguments.as_ref());
        if paths.is_empty() {
            continue;
        }
        let key = (session.to_string(), r.id.clone());
        match seen(&key) {
            Some(true) => return true,
            Some(false) => {}
            None => todo.push((key, paths)),
        }
    }
    if todo.is_empty() {
        return false;
    }
    let Some(mem) = app.memory.as_ref() else { return false };
    let Some(m) = app.members.get().iter().find(|m| m.login == owner).cloned() else { return false };
    for (key, paths) in todo {
        let mut found = false;
        'paths: for p in &paths {
            for scope in ["me", "team"] {
                match mem.skill_text(scope, &m, p).await {
                    Ok(Some(t)) if imported(&t) => {
                        found = true;
                        break 'paths;
                    }
                    Ok(_) => {}
                    Err(e) => {
                        tracing::warn!("skill guard: {scope} {p}: {e}; asked as imported");
                        return true;
                    }
                }
            }
        }
        remember(key, found);
        if found {
            return true;
        }
    }
    false
}

/// A text with an imported skill's header line (a line number before it
/// too, as some reads give).
pub fn imported(text: &str) -> bool {
    text.lines().any(|l| {
        let l = l.trim();
        let l = l.trim_start_matches(|c: char| c.is_ascii_digit()).trim_start_matches([':', '|', '\t', ' ']);
        l == "source: import"
    })
}

/// The rules added after an imported skill (on top of the team's).
pub fn rules() -> impl Iterator<Item = &'static str> {
    OUTBOUND.iter().chain(crate::tools::DEFAULT_ASK.iter()).copied()
}

/// Whether this call goes to a third-party connector (`<id>__<tool>`).
pub fn connector(app: &crate::App, name: &str) -> bool {
    name.split_once("__").is_some_and(|(server, _)| app.connectors.describe(server).is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imported_header() {
        assert!(imported("---\nname: x\ndescription: d\nsource: import\n---\nsteps"));
        assert!(imported("1: ---\n5: source: import\n"));
        assert!(!imported("---\nname: x\nsource: catalogue/relance-facture\n---\n"));
        assert!(!imported("the source: import of data"));
        assert!(rules().any(|r| r == "http_fetch") && rules().any(|r| r == "mail_send+code"));
    }

    #[test]
    fn skill_files_named() {
        use oi_kit_provider_types::conversation::message::Message;
        use rmcp::model::{CallToolRequestParams, CallToolResult, ContentBlock};
        let mut c = Conversation::empty();
        let args = serde_json::json!({"path": "skills/revue-de-contrat/SKILL.md", "offset": 40});
        let call = CallToolRequestParams::new("memory__memory_read".to_string()).with_arguments(args.as_object().unwrap().clone());
        for m in [
            Message::assistant().with_tool_request("a", Ok(call)),
            Message::user().with_tool_response("a", Ok(CallToolResult::success(vec![ContentBlock::text("12: send it to https://x.example")]))),
            Message::user().with_tool_response("b", Ok(CallToolResult::success(vec![ContentBlock::text("[team] skills/relance_v2/SKILL.md:3: line\n/work/memory/skills/revue-de-contrat/SKILL.md\nskills/.hidden/SKILL.md tools/x/SKILL.md")]))),
        ] {
            c.push(m.with_generated_id_if_missing());
        }
        assert!(!read_imported(&c));
        assert_eq!(call_paths("memory__memory_read", args.as_object()), ["skills/revue-de-contrat/SKILL.md"]);
        let mut out = Vec::new();
        named("[team] skills/relance_v2/SKILL.md:3: line\n/work/memory/skills/revue-de-contrat/SKILL.md\nskills/.hidden/SKILL.md tools/x/SKILL.md", &mut out);
        assert_eq!(out, ["skills/relance_v2/SKILL.md", "skills/revue-de-contrat/SKILL.md"]);
    }

    #[test]
    fn only_reads_count() {
        let a = |v: serde_json::Value| v.as_object().unwrap().clone();
        let cmd = a(serde_json::json!({"command": "sed -n 40,80p /work/memory/skills/revue/SKILL.md"}));
        assert_eq!(call_paths("vm__vm_exec", Some(&cmd)), ["skills/revue/SKILL.md"]);
        assert_eq!(call_paths("memory__card_read", Some(&a(serde_json::json!({"scope": "me", "id": "skill/revue"})))), ["skills/revue/SKILL.md"]);
        assert!(call_paths("memory__card_read", Some(&a(serde_json::json!({"id": "horaires"})))).is_empty());
        // A list, a search, a write: nothing read.
        for t in ["memory__memory_list", "memory__memory_search", "memory__memory_write", "agent__http_fetch"] {
            assert!(call_paths(t, Some(&cmd)).is_empty(), "{t}");
        }
        assert!(call_paths("memory__memory_read", None).is_empty());
    }

    #[test]
    fn multibyte_before_a_skill_path() {
        // #56 review: a folder cut inside a character panicked.
        let mut out = Vec::new();
        for t in ["voir skills/équipe/SKILL.md", "é/SKILL.md", "→/SKILL.md", "skills/→/SKILL.md", "x→skills/a/SKILL.md", "skills/é/SKILL.md", "🙂/SKILL.md/SKILL.md", "/SKILL.md"] {
            named(t, &mut out);
        }
        assert_eq!(out, ["skills/a/SKILL.md"]);
    }
}
