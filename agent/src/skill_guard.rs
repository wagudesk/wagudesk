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
//! later part of the file, a search's line, a workspace command) counts
//! too: a call or result naming `skills/<folder>/SKILL.md` of the member's
//! or the team's skill whose own header says `source: import` (#56).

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

/// The skill files (`skills/<folder>/SKILL.md`) a call or a result of `c`
/// names, each once (at most 20).
pub fn skill_paths(c: &Conversation) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut scan = |text: &str| {
        for (at, _) in text.match_indices("/SKILL.md") {
            let head = &text[..at];
            let start = head.rfind(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')).map_or(0, |i| i + 1);
            let folder = &head[start..];
            if folder.is_empty() || folder.starts_with('.') || !head[..start].ends_with("skills/") {
                continue;
            }
            let p = format!("skills/{folder}/SKILL.md");
            if !out.contains(&p) && out.len() < 20 {
                out.push(p);
            }
        }
    };
    for b in c.messages().iter().flat_map(|m| m.content.iter()) {
        match b {
            MessageContentBlock::ToolRequest(r) => {
                if let Some(a) = r.tool_call.as_ref().ok().and_then(|c| c.arguments.as_ref()) {
                    scan(&serde_json::Value::Object(a.clone()).to_string());
                }
            }
            MessageContentBlock::ToolResponse(r) => {
                if let Ok(res) = &r.tool_result {
                    for t in res.content.iter().filter_map(|x| x.as_text()) {
                        scan(&t.text);
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// Whether `c` read an imported skill: its header in a result, or a skill
/// file it names that is the member's or the team's imported one (read
/// in the memory; a memory that does not answer counts as imported).
pub async fn imported_in(app: &crate::App, owner: &str, c: &Conversation) -> bool {
    if read_imported(c) {
        return true;
    }
    let paths = skill_paths(c);
    let (Some(mem), false) = (app.memory.as_ref(), paths.is_empty()) else { return false };
    let Some(m) = app.members.get().iter().find(|m| m.login == owner).cloned() else { return false };
    for p in &paths {
        for scope in ["me", "team"] {
            match mem.skill_text(scope, &m, p).await {
                Ok(Some(t)) if imported(&t) => return true,
                Ok(_) => {}
                Err(e) => {
                    tracing::warn!("skill guard: {scope} {p}: {e}; asked as imported");
                    return true;
                }
            }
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
        assert_eq!(skill_paths(&c), ["skills/revue-de-contrat/SKILL.md", "skills/relance_v2/SKILL.md"]);
    }
}
