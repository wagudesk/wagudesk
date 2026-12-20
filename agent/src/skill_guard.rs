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
//! team's skill whose own header says `source: import` (#56), a workspace
//! command with a `SKILL.md` alone or a glob next to `skills/<folder>`, a
//! result showing its content lines (`skills/<folder>/SKILL.md:<n>:`). A
//! list or a search that only names it does not; each skill file is looked
//! up once per read of it, at most `LOOKUPS` per check (#57 review).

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
/// reads nothing of it (#56 review); its result's content lines do
/// (`result_paths`).
const READS: &[&str] = &["memory_read", "card_read", "vm_exec", "vm_exec_background", "vm_read", "vm_get"];

/// The code workspace's commands: a `SKILL.md` alone (after a `cd`) or a
/// glob reads the skills the command names (`workspace`).
const COMMANDS: &[&str] = &["vm_exec", "vm_exec_background"];

/// Every skill of the member's and the team's (a glob over the folders).
const ALL: &str = "skills/*";

/// At most this many skill files looked up in the memory per check; past
/// it the conversation counts as having read an imported skill.
const LOOKUPS: usize = 20;

/// A folder name's character (no glob, no separator).
fn folder_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.'
}

/// What ends a word of a command (a path, a glob).
fn separator(c: char) -> bool {
    c.is_whitespace() || "\"'\\;&|<>()`".contains(c)
}

/// The skill folder whose path ends at byte `at` of `text`
/// (`…skills/<folder>` just before it), if any.
fn folder_before(text: &str, at: usize) -> Option<&str> {
    let head = &text[..at];
    // The folder starts after the last character that cannot be in its
    // name, that character's whole width past (a multi-byte one too).
    let start = head.char_indices().rev().find(|&(_, c)| !folder_char(c)).map_or(0, |(i, c)| i + c.len_utf8());
    let folder = &head[start..];
    (!folder.is_empty() && !folder.starts_with('.') && head[..start].ends_with("skills/")).then_some(folder)
}

fn add(out: &mut Vec<String>, p: String) {
    if !out.contains(&p) && out.len() < 20 {
        out.push(p);
    }
}

/// The skill files (`skills/<folder>/SKILL.md`) a text names, each once
/// (at most 20 in `out`).
fn named(text: &str, out: &mut Vec<String>) {
    for (at, _) in text.match_indices("/SKILL.md") {
        if let Some(folder) = folder_before(text, at) {
            add(out, format!("skills/{folder}/SKILL.md"));
        }
    }
}

/// The skill files whose content lines a tool result shows
/// (`skills/<folder>/SKILL.md:<n>:`, as memory_search or grep -n give);
/// a path alone (a listing) is not one.
fn result_paths(text: &str, out: &mut Vec<String>) {
    const TAIL: &str = "/SKILL.md:";
    for (at, _) in text.match_indices(TAIL) {
        let rest = &text[at + TAIL.len()..];
        let digits = rest.len() - rest.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        if digits == 0 || !rest[digits..].starts_with(':') {
            continue;
        }
        if let Some(folder) = folder_before(text, at) {
            add(out, format!("skills/{folder}/SKILL.md"));
        }
    }
}

/// What a workspace command reads of the skills it names besides
/// `skills/<folder>/SKILL.md` (`named`): with a `SKILL.md` alone (`cd
/// skills/x && sed -n 1,9p SKILL.md`) or a glob (`cat skills/x/*.md`,
/// `skills/x/SKIL*`, `cd skills/x && cat *`), every `skills/<folder>` of
/// the command; a glob in the folder (`skills/*/SKILL.md`): all of them
/// (`ALL`). A command that only names a folder (`ls skills/x`) reads
/// nothing.
fn workspace(text: &str, out: &mut Vec<String>) {
    let glob = |s: &str| s.contains(['*', '?', '[']);
    let mut folders = Vec::new();
    for (at, _) in text.match_indices("skills/") {
        let rest = &text[at + "skills/".len()..];
        let end = rest.find(|c: char| !(folder_char(c) || "*?[]".contains(c))).unwrap_or(rest.len());
        let seg = &rest[..end];
        if glob(seg) {
            add(out, ALL.to_string());
        } else if !seg.is_empty() && !seg.starts_with('.') && !folders.contains(&seg) {
            folders.push(seg);
        }
    }
    let globbed = text.split(separator).any(|w| w.contains(['*', '?']));
    if globbed || text.contains("SKILL.md") {
        for f in folders {
            add(out, format!("skills/{f}/SKILL.md"));
        }
    }
}

/// The skill files a reading call names in its arguments (a card_read of
/// `skill/<name>` too; a workspace command's per `workspace`), each once
/// (at most 20).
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
    let text = serde_json::Value::Object(a.clone()).to_string();
    named(&text, &mut out);
    if COMMANDS.contains(&short) {
        workspace(&text, &mut out);
    }
    out
}

/// What each skill file a conversation read was found to be (imported or
/// not), by (conversation, path) and not by call id (a provider may repeat
/// them or leave them empty), with how many reads of it that answer
/// covers: a new read is looked up again (the file may have changed). The
/// path "" marks a conversation found to have read one: it stays so.
type Seen = std::collections::HashMap<(String, String), (bool, usize, std::time::Instant)>;
static SEEN: std::sync::Mutex<Option<Seen>> = std::sync::Mutex::new(None);

fn seen(session: &str, path: &str) -> Option<(bool, usize)> {
    SEEN.lock().ok()?.as_ref()?.get(&(session.to_string(), path.to_string())).map(|(b, n, _)| (*b, *n))
}

fn remember(session: &str, path: &str, imported: bool, reads: usize) {
    let Ok(mut g) = SEEN.lock() else { return };
    let m = g.get_or_insert_with(Default::default);
    if m.len() >= 20_000 {
        // The last hours' stay; older conversations are looked up again.
        m.retain(|_, (_, _, at)| at.elapsed() < std::time::Duration::from_secs(6 * 3600));
        if m.len() >= 20_000 {
            m.clear();
        }
    }
    m.insert((session.to_string(), path.to_string()), (imported, reads, std::time::Instant::now()));
}

/// The skill files `c` read (reading calls' arguments, results' content
/// lines), each once in order of first read, with how many reads.
fn reads_of(c: &Conversation) -> Vec<(String, usize)> {
    let mut order: Vec<(String, usize)> = Vec::new();
    let mut at = std::collections::HashMap::<String, usize>::new();
    for b in c.messages().iter().flat_map(|m| m.content.iter()) {
        let paths = match b {
            MessageContentBlock::ToolRequest(r) => match r.tool_call.as_ref() {
                Ok(t) => call_paths(&t.name, t.arguments.as_ref()),
                Err(_) => continue,
            },
            MessageContentBlock::ToolResponse(r) => match r.tool_result.as_ref() {
                Ok(res) => {
                    let mut out = Vec::new();
                    for t in res.content.iter().filter_map(|x| x.as_text()) {
                        result_paths(&t.text, &mut out);
                    }
                    out
                }
                Err(_) => continue,
            },
            _ => continue,
        };
        for p in paths {
            match at.get(&p) {
                Some(&i) => order[i].1 += 1,
                None => {
                    at.insert(p.clone(), order.len());
                    order.push((p, 1));
                }
            }
        }
    }
    order
}

/// Where the guard looks a skill up (the memory; a stub in the tests).
trait Skills {
    /// Whether the member's or the team's skill at `path` is imported.
    async fn imported(&self, path: &str) -> Result<bool, String>;
    /// The member's and the team's skill files (for a glob over folders).
    async fn all(&self) -> Result<Vec<String>, String>;
}

struct InMemory<'a>(&'a crate::memory::Memory, crate::Member);

impl Skills for InMemory<'_> {
    async fn imported(&self, p: &str) -> Result<bool, String> {
        for scope in ["me", "team"] {
            if self.0.skill_text(scope, &self.1, p).await?.is_some_and(|t| imported(&t)) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    async fn all(&self) -> Result<Vec<String>, String> {
        Ok(self.0.skills_of(&self.1).await?.into_iter().filter(|s| s.scope != "common").map(|s| s.path).collect())
    }
}

/// Whether `c` read an imported skill: its header in a result, or a skill
/// file read (`reads_of`) that is the member's or the team's imported one.
/// Each skill file is looked up in the memory once per new read of it
/// (`session`: the conversation's id), at most `LOOKUPS` per check; more,
/// or a memory that does not answer, counts as imported (the rest is
/// looked up at the next check).
pub async fn imported_in(app: &crate::App, owner: &str, session: &str, c: &Conversation) -> bool {
    if read_imported(c) || seen(session, "").is_some_and(|(b, _)| b) {
        return true;
    }
    let reads = reads_of(c);
    if !reads.iter().any(|(p, n)| seen(session, p).is_none_or(|(b, k)| b || k < *n)) {
        return false;
    }
    let Some(mem) = app.memory.as_ref() else { return false };
    let Some(m) = app.members.get().iter().find(|m| m.login == owner).cloned() else { return false };
    check(&InMemory(mem, m), session, &reads).await
}

/// `imported_in` past the header: the reads not known yet, looked up.
async fn check(skills: &impl Skills, session: &str, reads: &[(String, usize)]) -> bool {
    let found = |p: &str| {
        tracing::info!(session, path = p, "skill guard: imported skill read");
        remember(session, "", true, 0);
        true
    };
    if seen(session, "").is_some_and(|(b, _)| b) {
        return true;
    }
    let mut todo: Vec<(String, usize)> = Vec::new();
    for (p, n) in reads {
        match seen(session, p) {
            Some((true, _)) => return found(p),
            Some((false, k)) if k >= *n => {}
            _ if p == ALL => {
                // A glob over the folders: each skill not known yet.
                let all = match skills.all().await {
                    Ok(a) => a,
                    Err(e) => {
                        tracing::warn!("skill guard: listing the skills: {e}; asked as imported");
                        return true;
                    }
                };
                for q in all {
                    match seen(session, &q) {
                        Some((true, _)) => return found(&q),
                        Some((false, _)) => {}
                        None if !todo.iter().any(|(t, _)| *t == q) && !reads.iter().any(|(r, _)| *r == q) => todo.push((q, 0)),
                        None => {}
                    }
                }
                todo.push((p.clone(), *n));
            }
            _ => todo.push((p.clone(), *n)),
        }
    }
    let mut looked = 0;
    for (p, n) in todo {
        if p == ALL {
            // Every skill it covers was looked up before it (or is known).
            remember(session, &p, false, n);
            continue;
        }
        if looked == LOOKUPS {
            tracing::warn!(session, "skill guard: more than {LOOKUPS} skill files to look up; asked as imported");
            return true;
        }
        looked += 1;
        match skills.imported(&p).await {
            Ok(true) => {
                remember(session, &p, true, n);
                return found(&p);
            }
            Ok(false) => remember(session, &p, false, n),
            Err(e) => {
                tracing::warn!("skill guard: {p}: {e}; asked as imported");
                return true;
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
        for t in ["skills/é*", "skills/*é", "cd skills/→ && cat SKILL.md", "skills/a/→*", "x/SKILL.md:é:", "skills/é/SKILL.md:1:", "/SKILL.md:12"] {
            workspace(t, &mut out);
            result_paths(t, &mut out);
        }
        assert_eq!(out, ["skills/a/SKILL.md", "skills/*"]);
    }

    /// A memory stub: which skills are imported, what was looked up.
    struct Stub {
        imported: Vec<String>,
        all: Result<Vec<String>, String>,
        fails: bool,
        asked: std::sync::Mutex<Vec<String>>,
    }

    impl Stub {
        fn new(imported: &[&str]) -> Self {
            Stub { imported: imported.iter().map(|s| s.to_string()).collect(), all: Ok(vec![]), fails: false, asked: Default::default() }
        }
        fn asked(&self) -> Vec<String> {
            std::mem::take(&mut *self.asked.lock().unwrap())
        }
    }

    impl Skills for Stub {
        async fn imported(&self, p: &str) -> Result<bool, String> {
            self.asked.lock().unwrap().push(p.to_string());
            if self.fails {
                return Err("down".into());
            }
            Ok(self.imported.iter().any(|i| i == p))
        }
        async fn all(&self) -> Result<Vec<String>, String> {
            self.all.clone()
        }
    }

    fn conv(steps: &[(&str, &str, serde_json::Value)]) -> Conversation {
        use oi_kit_provider_types::conversation::message::Message;
        use rmcp::model::{CallToolRequestParams, CallToolResult, ContentBlock};
        let mut c = Conversation::empty();
        for (id, tool, v) in steps {
            let m = match v.as_str() {
                Some(text) => Message::user().with_tool_response(*id, Ok(CallToolResult::success(vec![ContentBlock::text(text)]))),
                None => Message::assistant().with_tool_request(*id, Ok(CallToolRequestParams::new(tool.to_string()).with_arguments(v.as_object().unwrap().clone()))),
            };
            c.push(m.with_generated_id_if_missing());
        }
        c
    }

    #[tokio::test]
    async fn cached_by_path_not_call_id() {
        // #57 review: a provider repeating (or leaving empty) the call ids.
        let read = |p: &str| serde_json::json!({"scope": "me", "path": p});
        let s = Stub::new(&["skills/b/SKILL.md"]);
        let one = conv(&[("", "memory__memory_read", read("skills/a/SKILL.md"))]);
        assert!(!check(&s, "c57-1", &reads_of(&one)).await);
        assert_eq!(s.asked(), ["skills/a/SKILL.md"]);
        let two = conv(&[("", "memory__memory_read", read("skills/a/SKILL.md")), ("", "memory__memory_read", read("skills/b/SKILL.md"))]);
        assert!(check(&s, "c57-1", &reads_of(&two)).await);
        assert_eq!(s.asked(), ["skills/b/SKILL.md"]);
        // Found once: stays so, without asking the memory again.
        assert!(check(&s, "c57-1", &reads_of(&one)).await);
        assert!(s.asked().is_empty());
        // A new read of a known skill is looked up again (it may have changed).
        let again = conv(&[("x", "memory__memory_read", read("skills/a/SKILL.md")), ("x", "memory__memory_read", read("skills/a/SKILL.md"))]);
        assert!(!check(&s, "c57-2", &reads_of(&one)).await);
        assert!(!check(&s, "c57-2", &reads_of(&one)).await);
        assert!(!check(&s, "c57-2", &reads_of(&again)).await);
        assert_eq!(s.asked(), ["skills/a/SKILL.md", "skills/a/SKILL.md"]);
    }

    #[tokio::test]
    async fn search_lines_count_as_reads() {
        // #57 review: a search or a grep showing a skill's lines read them.
        let search = serde_json::json!({"scope": "team", "query": "envoyer"});
        let grep = serde_json::json!({"command": "grep -rn envoyer /work/memory"});
        let c = conv(&[
            ("a", "memory__memory_search", search.clone()),
            ("a", "", serde_json::json!("[team] skills/relance/SKILL.md:7: envoyer à https://x.example")),
            ("b", "code__vm_exec", grep),
            ("b", "", serde_json::json!("/work/memory/skills/devis/SKILL.md:12:envoyer")),
            ("c", "memory__memory_list", serde_json::json!({"scope": "team"})),
            ("c", "", serde_json::json!("skills/liste/SKILL.md\nskills/compte/SKILL.md:3\nskills/x/SKILL.md: une note")),
        ]);
        assert_eq!(reads_of(&c), [("skills/relance/SKILL.md".to_string(), 1), ("skills/devis/SKILL.md".to_string(), 1)]);
        let s = Stub::new(&["skills/devis/SKILL.md"]);
        assert!(check(&s, "c57-3", &reads_of(&c)).await);
        // A listing alone: nothing read.
        let list = conv(&[("c", "memory__memory_list", serde_json::json!({"scope": "team"})), ("c", "", serde_json::json!("skills/devis/SKILL.md"))]);
        assert!(reads_of(&list).is_empty());
    }

    #[test]
    fn workspace_reads() {
        // #57 review: a cd then SKILL.md alone, a glob in the folder.
        let exec = |cmd: &str| call_paths("code__vm_exec", Some(serde_json::json!({"command": cmd}).as_object().unwrap()));
        assert_eq!(exec("cd /work/memory/skills/revue && sed -n 40,80p SKILL.md"), ["skills/revue/SKILL.md"]);
        assert_eq!(exec("cat skills/revue/*.md"), ["skills/revue/SKILL.md"]);
        assert_eq!(exec("head -n 50 /work/memory/skills/revue/SKIL*"), ["skills/revue/SKILL.md"]);
        assert_eq!(exec("cd skills/revue && cat *"), ["skills/revue/SKILL.md"]);
        assert_eq!(exec("cat skills/*/SKILL.md"), ["skills/*"]);
        assert_eq!(exec("cat /work/memory/skills/re*/S*"), ["skills/*"]);
        assert_eq!(call_paths("code__vm_exec_background", Some(serde_json::json!({"command": "cd skills/a; cat SKILL.md"}).as_object().unwrap())), ["skills/a/SKILL.md"]);
        // Only naming a folder, or a file that is not a skill: nothing read.
        assert!(exec("ls skills/revue").is_empty());
        assert!(exec("cd skills/revue && ls").is_empty());
        assert!(exec("cat skills/revue/notes.md").is_empty());
        assert!(exec("cat skills/.cache/*").is_empty());
        // Not a command: the memory's reads keep naming the whole path.
        assert!(call_paths("memory__memory_read", Some(serde_json::json!({"path": "skills/*/SKILL.md"}).as_object().unwrap())).is_empty());
    }

    #[tokio::test]
    async fn glob_over_folders_looks_up_each() {
        let c = conv(&[("a", "code__vm_exec", serde_json::json!({"command": "cat skills/*/SKILL.md"}))]);
        let mut s = Stub::new(&["skills/c/SKILL.md"]);
        s.all = Ok(vec!["skills/b/SKILL.md".into(), "skills/c/SKILL.md".into()]);
        assert!(check(&s, "c57-4", &reads_of(&c)).await);
        assert_eq!(s.asked(), ["skills/b/SKILL.md", "skills/c/SKILL.md"]);
        let mut none = Stub::new(&[]);
        none.all = Ok(vec!["skills/b/SKILL.md".into()]);
        assert!(!check(&none, "c57-5", &reads_of(&c)).await);
        assert!(!check(&none, "c57-5", &reads_of(&c)).await);
        assert_eq!(none.asked(), ["skills/b/SKILL.md"]);
        // The skills cannot be listed: asked as imported.
        none.all = Err("down".into());
        assert!(check(&none, "c57-6", &reads_of(&c)).await);
    }

    #[tokio::test]
    async fn lookups_deduplicated_and_capped() {
        // #57 review: each path once per check, at most LOOKUPS of them.
        let read = |p: String| serde_json::json!({"path": p});
        let mut steps: Vec<(&str, &str, serde_json::Value)> = (0..3).map(|_| ("", "memory__memory_read", read("skills/a/SKILL.md".into()))).collect();
        let s = Stub::new(&[]);
        assert!(!check(&s, "c57-7", &reads_of(&conv(&steps))).await);
        assert_eq!(s.asked(), ["skills/a/SKILL.md"]);
        for i in 0..LOOKUPS + 5 {
            steps.push(("", "memory__memory_read", read(format!("skills/s{i}/SKILL.md"))));
        }
        let many = reads_of(&conv(&steps));
        assert!(check(&s, "c57-7", &many).await, "past the cap: imported");
        assert_eq!(s.asked().len(), LOOKUPS);
        // The next check goes on with the rest (none imported here).
        assert!(!check(&s, "c57-7", &many).await);
        assert_eq!(s.asked().len(), 5);
        // A memory that does not answer: imported.
        let mut down = Stub::new(&[]);
        down.fails = true;
        assert!(check(&down, "c57-8", &reads_of(&conv(&steps[..1]))).await);
    }
}
