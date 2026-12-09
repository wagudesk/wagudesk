//! IMAP and SMTP, blocking (the tools run them in spawn_blocking): one
//! connection per tool call, mailboxes opened read-only (EXAMINE, BODY.PEEK:
//! reading never marks a message seen), drafts and sent copies by APPEND.

use crate::config::{Account, Security};
use imap::{ClientBuilder, ConnectionMode, Connection, Session, TlsKind};
use lettre::{
    SmtpTransport, Transport,
    message::{Mailbox, Message, header::ContentType},
    transport::smtp::authentication::Credentials,
};
use mail_parser::{Address, HeaderValue, MessageParser, MimeHeaders};

pub type Imap = Session<Connection>;

pub fn connect(a: &Account) -> Result<Imap, String> {
    let mode = match a.imap.security {
        Security::Tls => ConnectionMode::Tls,
        Security::Starttls => ConnectionMode::StartTls,
        Security::None => ConnectionMode::Plaintext,
    };
    let client = ClientBuilder::new(a.imap.host.as_str(), a.imap.port)
        .mode(mode)
        .tls_kind(TlsKind::Rust)
        .connect()
        .map_err(|e| format!("{}: cannot reach {}:{}: {e}", a.id, a.imap.host, a.imap.port))?;
    client
        .login(a.imap_user(), &a.password)
        .map_err(|(e, _)| format!("{}: sign-in refused by {} ({e}); the password may have changed", a.id, a.imap.host))
}

/// One folder of `LIST`, with its special use (\Drafts, \Sent, …) if any.
pub struct Folder {
    pub name: String,
    pub special: Option<&'static str>,
}

pub fn folders(s: &mut Imap) -> Result<Vec<Folder>, String> {
    let names = s.list(None, Some("*")).map_err(|e| format!("LIST: {e}"))?;
    Ok(names
        .iter()
        .map(|n| {
            let attrs = format!("{:?}", n.attributes()).to_ascii_lowercase();
            let special = ["drafts", "sent", "trash", "junk", "archive", "all", "flagged"].into_iter().find(|k| attrs.contains(k));
            Folder { name: n.name().to_string(), special }
        })
        .collect())
}

/// The folder with this special use (RFC 6154), else one with a usual name
/// (also as a subfolder: "INBOX.Sent"), else the first usual name, created.
pub fn special_folder(s: &mut Imap, use_: &str, usual: &[&str]) -> Result<String, String> {
    let all = folders(s)?;
    if let Some(f) = all.iter().find(|f| f.special == Some(use_)) {
        return Ok(f.name.clone());
    }
    let named = |f: &&Folder| {
        let n = f.name.to_ascii_lowercase();
        usual.iter().map(|u| u.to_ascii_lowercase()).any(|u| n == u || n.ends_with(&format!(".{u}")) || n.ends_with(&format!("/{u}")))
    };
    if let Some(f) = all.iter().find(named) {
        return Ok(f.name.clone());
    }
    let name = usual[0];
    s.create(name).map_err(|e| format!("no {use_} folder, and creating {name:?} failed: {e}"))?;
    tracing::info!(folder = name, "created");
    Ok(name.to_string())
}

/// A header line of `mail_list`.
pub struct Summary {
    pub uid: u32,
    pub seen: bool,
    pub answered: bool,
    pub date: String,
    pub from: String,
    pub to: String,
    pub subject: String,
    pub auth: String,
    pub attachments: bool,
}

/// IMAP SEARCH needs quoted strings without quotes or backslashes in them.
fn q(s: &str) -> String {
    format!("\"{}\"", s.chars().filter(|c| *c != '"' && *c != '\\' && !c.is_control()).collect::<String>())
}

pub fn list(s: &mut Imap, folder: &str, search: Option<&str>, unread: bool, from: Option<&str>, since: Option<&str>, limit: usize) -> Result<(usize, Vec<Summary>), String> {
    s.examine(folder).map_err(|e| format!("folder {folder:?}: {e} (mail_folders lists them)"))?;
    let mut crit: Vec<String> = Vec::new();
    if unread {
        crit.push("UNSEEN".into());
    }
    if let Some(f) = from.filter(|f| !f.trim().is_empty()) {
        crit.push(format!("FROM {}", q(f.trim())));
    }
    if let Some(d) = since.filter(|d| !d.trim().is_empty()) {
        crit.push(format!("SINCE {}", imap_date(d.trim())?));
    }
    for w in search.unwrap_or_default().split_whitespace().take(8) {
        // Words anywhere (headers or text): every word must be there.
        crit.push(format!("TEXT {}", q(w)));
    }
    let query = if crit.is_empty() { "ALL".to_string() } else { crit.join(" ") };
    let mut uids: Vec<u32> = s.uid_search(&query).map_err(|e| format!("SEARCH: {e}"))?.into_iter().collect();
    uids.sort_unstable();
    let total = uids.len();
    let pick: Vec<String> = uids.iter().rev().take(limit).map(u32::to_string).collect();
    if pick.is_empty() {
        return Ok((0, Vec::new()));
    }
    let fetched = s
        .uid_fetch(pick.join(","), "(UID FLAGS BODYSTRUCTURE BODY.PEEK[HEADER])")
        .map_err(|e| format!("FETCH: {e}"))?;
    let mut out: Vec<Summary> = fetched
        .iter()
        .filter_map(|f| {
            let uid = f.uid?;
            let m = MessageParser::default().parse_headers(f.header().unwrap_or_default())?;
            let flags = format!("{:?}", f.flags());
            let attachments = format!("{:?}", f.bodystructure()).to_ascii_lowercase().contains("attachment");
            Some(Summary {
                uid,
                seen: flags.contains("Seen"),
                answered: flags.contains("Answered"),
                date: m.date().map(|d| d.to_rfc3339()).unwrap_or_default(),
                from: addrs(m.from()),
                to: addrs(m.to()),
                subject: m.subject().unwrap_or("(sans objet)").to_string(),
                auth: auth_summary(&m),
                attachments,
            })
        })
        .collect();
    out.sort_by(|a, b| b.uid.cmp(&a.uid));
    Ok((total, out))
}

/// "2026-12-01" -> "1-Dec-2026".
fn imap_date(d: &str) -> Result<String, String> {
    let p: Vec<&str> = d.split('-').collect();
    let bad = || format!("since: {d:?}, expected YYYY-MM-DD");
    if p.len() != 3 {
        return Err(bad());
    }
    let m: usize = p[1].parse().map_err(|_| bad())?;
    let day: u32 = p[2].parse().map_err(|_| bad())?;
    let mon = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"].get(m.wrapping_sub(1)).ok_or_else(bad)?;
    Ok(format!("{day}-{mon}-{}", p[0]))
}

pub fn addrs(a: Option<&Address>) -> String {
    let Some(a) = a else { return String::new() };
    a.iter()
        .map(|x| match (x.name(), x.address()) {
            (Some(n), Some(e)) => format!("{n} <{e}>"),
            (None, Some(e)) => e.to_string(),
            (Some(n), None) => n.to_string(),
            _ => String::new(),
        })
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(", ")
}

/// The receiving server's verdict (the topmost Authentication-Results: the
/// one our provider added; lower ones may be forged by the sender).
pub fn auth_summary(m: &mail_parser::Message) -> String {
    let top = m.header_values("Authentication-Results").next();
    let Some(HeaderValue::Text(t)) = top else { return "?".into() };
    let t = t.to_ascii_lowercase();
    let mut parts = Vec::new();
    for k in ["dkim", "spf", "dmarc"] {
        if let Some(i) = t.find(&format!("{k}=")) {
            let v: String = t[i + k.len() + 1..].chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
            parts.push(format!("{k}={v}"));
        }
    }
    if parts.is_empty() { "?".into() } else { parts.join(" ") }
}

pub fn suspicious(auth: &str) -> bool {
    auth.contains("dmarc=fail") || (auth.contains("spf=fail") && auth.contains("dkim=fail"))
}

/// One whole message, parsed.
pub struct Full {
    pub raw: Vec<u8>,
}

pub fn fetch(s: &mut Imap, folder: &str, uid: u32) -> Result<Full, String> {
    s.examine(folder).map_err(|e| format!("folder {folder:?}: {e}"))?;
    let f = s.uid_fetch(uid.to_string(), "(UID BODY.PEEK[])").map_err(|e| format!("FETCH: {e}"))?;
    let raw = f.iter().find(|x| x.uid == Some(uid)).and_then(|x| x.body()).ok_or_else(|| format!("no message {uid} in {folder}"))?;
    Ok(Full { raw: raw.to_vec() })
}

/// Text of a message: its text/plain part, else its HTML made readable.
pub fn body_text(m: &mail_parser::Message) -> String {
    if let Some(t) = m.body_text(0) {
        if !t.trim().is_empty() && m.text_body.first().is_some_and(|&i| m.parts.get(i as usize).is_some_and(|p| !p.is_text_html())) {
            return t.into_owned();
        }
    }
    if let Some(h) = m.body_html(0) {
        return html_text(&h);
    }
    m.body_text(0).map(|t| t.into_owned()).unwrap_or_default()
}

/// Crude HTML to text: drop style/script, turn blocks into lines, strip tags, decode common entities.
pub fn html_text(h: &str) -> String {
    let lower = h.to_ascii_lowercase();
    let mut out = String::with_capacity(h.len() / 2);
    let mut i = 0;
    let b = h.as_bytes();
    while i < b.len() {
        if b[i] == b'<' {
            let rest = &lower[i..];
            for skip in ["<style", "<script", "<head"] {
                if rest.starts_with(skip) {
                    let close = format!("</{}", &skip[1..]);
                    if let Some(e) = rest.find(&close) {
                        i += e;
                    }
                }
            }
            let end = lower[i..].find('>').map(|e| i + e + 1).unwrap_or(b.len());
            let tag = &lower[i..end];
            if ["<br", "<p", "</p", "<div", "</div", "<tr", "<li", "<h1", "<h2", "<h3", "</h"].iter().any(|t| tag.starts_with(t)) {
                out.push('\n');
            }
            if tag.starts_with("<li") {
                out.push_str("- ");
            }
            i = end;
        } else {
            let next = h[i..].find('<').map(|e| i + e).unwrap_or(b.len());
            out.push_str(&h[i..next]);
            i = next;
        }
    }
    let out = out
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&rsquo;", "’")
        .replace("&eacute;", "é")
        .replace("&egrave;", "è")
        .replace("&agrave;", "à");
    // Collapse blank runs.
    let mut lines: Vec<&str> = Vec::new();
    for l in out.lines().map(str::trim_end) {
        if l.trim().is_empty() && lines.last().is_some_and(|p| p.trim().is_empty()) {
            continue;
        }
        lines.push(l);
    }
    lines.join("\n").trim().to_string()
}

pub fn attachments(m: &mail_parser::Message) -> Vec<String> {
    m.attachments()
        .map(|p| {
            let name = p.attachment_name().unwrap_or("(sans nom)");
            let ct = p.content_type().map(|c| format!("{}/{}", c.ctype(), c.subtype().unwrap_or("*"))).unwrap_or_default();
            format!("{name} ({ct}, {} Ko)", p.contents().len().div_ceil(1024))
        })
        .collect()
}

/// What the assistant composes: the same for a draft, a preview and a send.
#[derive(Clone)]
pub struct Outgoing {
    pub to: Vec<String>,
    pub cc: Vec<String>,
    pub subject: String,
    pub body: String,
    pub in_reply_to: Option<String>,
    pub references: Option<String>,
}

fn mailbox(s: &str) -> Result<Mailbox, String> {
    s.trim().parse::<Mailbox>().map_err(|e| format!("address {s:?}: {e}"))
}

pub fn build(a: &Account, o: &Outgoing) -> Result<Message, String> {
    if o.to.is_empty() {
        return Err("at least one recipient (to)".into());
    }
    let from = match &a.name {
        Some(n) if !n.is_empty() => Mailbox::new(Some(n.clone()), a.email.parse().map_err(|e| format!("{}: {e}", a.email))?),
        _ => mailbox(&a.email)?,
    };
    let mut b = Message::builder().from(from).subject(o.subject.clone()).header(ContentType::TEXT_PLAIN);
    for t in &o.to {
        b = b.to(mailbox(t)?);
    }
    for c in &o.cc {
        b = b.cc(mailbox(c)?);
    }
    if let Some(r) = &o.in_reply_to {
        b = b.in_reply_to(r.clone());
    }
    if let Some(r) = &o.references {
        b = b.references(r.clone());
    }
    b.body(o.body.clone()).map_err(|e| format!("message: {e}"))
}

/// Threading for a reply: the original's Message-ID, References and subject.
pub fn reply_headers(raw: &[u8]) -> (Option<String>, Option<String>, String, String) {
    let Some(m) = MessageParser::default().parse(raw) else { return (None, None, String::new(), String::new()) };
    let id = m.message_id().map(|i| format!("<{i}>"));
    let mut refs: Vec<String> = match m.references() {
        HeaderValue::Text(t) => vec![format!("<{t}>")],
        HeaderValue::TextList(l) => l.iter().map(|t| format!("<{t}>")).collect(),
        _ => Vec::new(),
    };
    if let Some(i) = &id {
        refs.push(i.clone());
    }
    let refs = if refs.is_empty() { None } else { Some(refs.join(" ")) };
    let reply_to = m.reply_to().or(m.from()).and_then(|a| a.first()).and_then(|x| x.address()).unwrap_or_default().to_string();
    (id, refs, m.subject().unwrap_or_default().to_string(), reply_to)
}

pub fn append(s: &mut Imap, folder: &str, msg: &[u8], draft: bool) -> Result<(), String> {
    let mut cmd = s.append(folder, msg);
    cmd.flag(imap::types::Flag::Seen);
    if draft {
        cmd.flag(imap::types::Flag::Draft);
    }
    cmd.finish().map(|_| ()).map_err(|e| format!("APPEND to {folder}: {e}"))
}

pub fn smtp_send(a: &Account, msg: &Message) -> Result<(), String> {
    let smtp = a.smtp.as_ref().ok_or_else(|| format!("{}: this mailbox has no SMTP server: it cannot send", a.id))?;
    let creds = Credentials::new(a.smtp_user().to_string(), a.password.clone());
    let t = match smtp.security {
        Security::Tls => SmtpTransport::relay(&smtp.host).map_err(|e| e.to_string())?.port(smtp.port),
        Security::Starttls => SmtpTransport::starttls_relay(&smtp.host).map_err(|e| e.to_string())?.port(smtp.port),
        Security::None => SmtpTransport::builder_dangerous(&smtp.host).port(smtp.port),
    };
    t.credentials(creds).build().send(msg).map(|_| ()).map_err(|e| format!("SMTP {}: {e}", smtp.host))
}
