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
//! checked: they change nothing here.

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
}
