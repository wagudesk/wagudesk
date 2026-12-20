//! http_fetch (builtin.rs): a direct HTTP request from the agent, under the
//! code workspace's egress policy (vm/policy.rs): public addresses only (no
//! private, loopback, link-local or internal ranges, nor this server's own
//! public addresses), every redirect checked again, the checked addresses
//! pinned for the connection (no DNS rebinding in between), no proxy.
//! Bounded: a deadline, BODY_MAX read at most. An HTML page comes back as
//! text with its links (`html_text`, minimal).

use crate::vm::policy::Egress;
use reqwest::{Method, Url, header};
use std::net::SocketAddr;
use std::time::Duration;

/// Read at most this much of a body.
pub const BODY_MAX: usize = 2 << 20;
const REDIRECTS: usize = 5;
/// Request headers the assistant may set.
pub const HEADERS: &[&str] = &["accept", "accept-language", "content-type"];

pub struct Fetcher {
    egress: Egress,
}

pub struct Request {
    pub method: Method,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<String>,
    pub timeout: Duration,
}

pub struct Response {
    pub status: u16,
    pub url: Url,
    pub content_type: String,
    pub location: Option<String>,
    pub body: Vec<u8>,
    /// Cut at BODY_MAX.
    pub truncated: bool,
}

impl Fetcher {
    /// What it may never reach besides private ranges: as the code
    /// workspace (this server's public names PUBLIC_HOSTS, WISP_DENY).
    /// AGENT_HTTP_ALLOW_PRIVATE=1: private ranges too (tests, dev only).
    pub async fn from_env() -> Self {
        let public: Vec<String> = std::env::var("PUBLIC_HOSTS").unwrap_or_default().split(',').map(|h| h.trim().to_string()).filter(|h| !h.is_empty()).collect();
        let allow_private = std::env::var("AGENT_HTTP_ALLOW_PRIVATE").is_ok_and(|v| v.trim() == "1");
        if allow_private {
            tracing::warn!("http_fetch: private addresses allowed (AGENT_HTTP_ALLOW_PRIVATE, dev only)");
        }
        Self { egress: Egress { allow_private, deny: crate::vm::egress_deny(&public).await } }
    }

    /// The addresses to connect to for this URL, all allowed.
    pub(crate) async fn check(&self, url: &Url) -> Result<Vec<SocketAddr>, String> {
        if !matches!(url.scheme(), "http" | "https") {
            return Err(format!("only http and https addresses (not {}:)", url.scheme()));
        }
        if !url.username().is_empty() || url.password().is_some() {
            return Err("no user or password in the address".into());
        }
        let port = url.port_or_known_default().ok_or("no port")?;
        if !self.egress.port_allowed(port) {
            return Err(format!("port {port} is not allowed"));
        }
        let host = url.host_str().ok_or("no host in the address")?;
        let addrs: Vec<SocketAddr> = match url.host() {
            Some(url::Host::Ipv4(ip)) => vec![SocketAddr::new(ip.into(), port)],
            Some(url::Host::Ipv6(ip)) => vec![SocketAddr::new(ip.into(), port)],
            _ => tokio::net::lookup_host((host, port)).await.map_err(|e| format!("{host}: unknown name ({e})"))?.collect(),
        };
        if addrs.is_empty() {
            return Err(format!("{host}: no address"));
        }
        // The refusal never names the address a name resolves to (an internal
        // one would be repeated by the model).
        if let Some(a) = addrs.iter().find(|a| !self.egress.addr_allowed(a.ip())) {
            if self.egress.is_own(a.ip()) {
                return Err(format!("{host} is this server's own address: not reachable from here (for the team's own site, use the site tools)"));
            }
            return Err(format!("{host} is a private or internal address: not reachable from here"));
        }
        Ok(addrs)
    }

    pub async fn fetch(&self, req: Request) -> Result<Response, String> {
        let t = req.timeout;
        tokio::time::timeout(t, self.fetch_inner(req)).await.map_err(|_| format!("no complete answer within {} s", t.as_secs()))?
    }

    async fn fetch_inner(&self, req: Request) -> Result<Response, String> {
        let mut url = Url::parse(req.url.trim()).map_err(|e| format!("not an address: {e}"))?;
        let read = req.method == Method::GET || req.method == Method::HEAD;
        for _ in 0..=REDIRECTS {
            let addrs = self.check(&url).await?;
            let mut b = reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .no_proxy()
                .timeout(req.timeout)
                .user_agent(concat!("wagudesk-agent/", env!("CARGO_PKG_VERSION")));
            if let Some(url::Host::Domain(d)) = url.host() {
                b = b.resolve_to_addrs(d, &addrs);
            }
            let client = b.build().map_err(|e| e.to_string())?;
            let mut rb = client.request(req.method.clone(), url.clone());
            for (k, v) in &req.headers {
                rb = rb.header(k.as_str(), v.as_str());
            }
            if let (Some(body), false) = (&req.body, read) {
                rb = rb.body(body.clone());
            }
            let mut res = rb.send().await.map_err(|e| format!("{}: {}", url.host_str().unwrap_or(""), e.without_url()))?;
            let location = res.headers().get(header::LOCATION).and_then(|v| v.to_str().ok()).map(str::to_string);
            // Redirects followed for reads only (each one checked again).
            if res.status().is_redirection() && read {
                if let Some(next) = location.as_deref().and_then(|l| url.join(l).ok()) {
                    url = next;
                    continue;
                }
            }
            let content_type = res.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
            let mut body = Vec::new();
            let mut truncated = false;
            while let Some(chunk) = res.chunk().await.map_err(|e| e.without_url().to_string())? {
                let room = BODY_MAX - body.len();
                if chunk.len() > room {
                    body.extend_from_slice(&chunk[..room]);
                    truncated = true;
                    break;
                }
                body.extend_from_slice(&chunk);
            }
            return Ok(Response { status: res.status().as_u16(), url, content_type, location, body, truncated });
        }
        Err(format!("more than {REDIRECTS} redirects"))
    }
}

/// Whether a content type is text worth showing.
pub fn is_text(content_type: &str, body: &[u8]) -> bool {
    let ct = content_type.to_ascii_lowercase();
    if ct.is_empty() {
        // UTF-8 in the first 4 KiB; a character cut at the sample's end is fine.
        return match std::str::from_utf8(&body[..body.len().min(4096)]) {
            Ok(_) => true,
            Err(e) => e.error_len().is_none() && body.len() > 4096,
        };
    }
    ct.starts_with("text/") || ["json", "xml", "javascript", "csv", "yaml", "x-www-form-urlencoded"].iter().any(|t| ct.contains(t))
}

/// The response as the assistant reads it: status, final address, type,
/// then the text from `offset` (characters), at most `max` characters.
pub fn render(r: &Response, raw: bool, offset: usize, max: usize) -> String {
    let mut head = format!("HTTP {} · {} · {} bytes{}\nURL: {}\n", r.status, if r.content_type.is_empty() { "?" } else { &r.content_type }, r.body.len(), if r.truncated { " (cut: the rest was not read)" } else { "" }, r.url);
    if let Some(l) = &r.location {
        head.push_str(&format!("Location: {l}\n"));
    }
    if !is_text(&r.content_type, &r.body) {
        return format!("{head}\n(binary content: not shown)");
    }
    let text = String::from_utf8_lossy(&r.body);
    let body = if !raw && r.content_type.to_ascii_lowercase().contains("html") {
        let (title, t) = html_text(&text, Some(&r.url));
        if !title.is_empty() {
            head.push_str(&format!("Title: {title}\n"));
        }
        t
    } else {
        text.into_owned()
    };
    let total = body.chars().count();
    let part: String = body.chars().skip(offset).take(max).collect();
    let mut out = format!("{head}\n{part}");
    if offset + max < total {
        out.push_str(&format!("\n\n[… {} of {total} characters shown: call again with offset={} for the rest]", part.chars().count(), offset + max));
    }
    out
}

/// `name="value"` in a tag's text (case-insensitive name).
pub(crate) fn attr(tag: &str, name: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let mut from = 0;
    while let Some(i) = lower[from..].find(name).map(|i| i + from) {
        from = i + name.len();
        let before_ok = i > 0 && lower.as_bytes()[i - 1].is_ascii_whitespace();
        let rest = lower[from..].trim_start();
        if !before_ok || !rest.starts_with('=') {
            continue;
        }
        let start = tag.len() - rest.len() + 1;
        let v = tag[start..].trim_start();
        return Some(match v.chars().next() {
            Some(q @ ('"' | '\'')) => v[1..].split(q).next().unwrap_or("").to_string(),
            _ => v.split(|c: char| c.is_whitespace() || c == '>').next().unwrap_or("").to_string(),
        });
    }
    None
}

/// HTML entities: the usual ones and numeric references.
pub(crate) fn decode(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    const NAMED: &[(&str, &str)] = &[
        ("amp", "&"), ("lt", "<"), ("gt", ">"), ("quot", "\""), ("apos", "'"), ("nbsp", " "), ("eacute", "é"), ("egrave", "è"), ("ecirc", "ê"),
        ("agrave", "à"), ("acirc", "â"), ("ccedil", "ç"), ("ocirc", "ô"), ("ucirc", "û"), ("ugrave", "ù"), ("icirc", "î"), ("euml", "ë"), ("iuml", "ï"),
        ("Eacute", "É"), ("rsquo", "’"), ("lsquo", "‘"), ("ldquo", "“"), ("rdquo", "”"), ("laquo", "«"), ("raquo", "»"), ("hellip", "…"),
        ("mdash", "—"), ("ndash", "–"), ("euro", "€"), ("copy", "©"), ("reg", "®"), ("middot", "·"),
    ];
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let end = rest[1..].find(|c: char| !c.is_ascii_alphanumeric() && c != '#').map(|e| e + 1);
        let decoded = end.filter(|e| rest[*e..].starts_with(';')).and_then(|e| {
            let name = &rest[1..e];
            let ch = if let Some(n) = name.strip_prefix("#x").or_else(|| name.strip_prefix("#X")) {
                u32::from_str_radix(n, 16).ok().and_then(char::from_u32).map(String::from)
            } else if let Some(n) = name.strip_prefix('#') {
                n.parse().ok().and_then(char::from_u32).map(String::from)
            } else {
                NAMED.iter().find(|(k, _)| *k == name).map(|(_, v)| v.to_string())
            };
            ch.map(|c| (c, e + 1))
        });
        match decoded {
            Some((c, len)) => {
                out.push_str(&c);
                rest = &rest[len..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Where a text that starts `rest` ends: at the next tag ('<' then a letter,
/// '/' or '!'), or the end. Searched past the first character whatever its
/// length (issue #40: `<p>École` panicked at byte 1). html_text and the
/// browser's page reading (browser.rs) share it.
pub(crate) fn text_end(rest: &str) -> usize {
    let mut from = rest.chars().next().map_or(0, char::len_utf8);
    while let Some(k) = rest[from..].find('<').map(|k| k + from) {
        if rest[k + 1..].chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '/' || c == '!') {
            return k;
        }
        from = k + 1;
    }
    rest.len()
}

/// An HTML page as text (title, text): scripts and styles dropped, blocks
/// on their own lines, list items with "- ", headings with "#", links as
/// "text [address]", images as "[image: alt]".
pub fn html_text(html: &str, base: Option<&Url>) -> (String, String) {
    const SKIP: &[&str] = &["script", "style", "noscript", "svg", "template", "iframe"];
    const BLOCK: &[&str] = &[
        "p", "div", "section", "article", "header", "footer", "main", "nav", "aside", "ul", "ol", "table", "tr", "form", "blockquote", "pre", "hr", "dl", "dt", "dd",
        "figure", "figcaption", "address", "details", "summary",
    ];
    let mut out = String::new();
    let mut title = String::new();
    let mut skip: Option<String> = None;
    let mut in_title = false;
    let mut links: Vec<Option<String>> = Vec::new();
    let mut i = 0;
    while i < html.len() {
        let rest = &html[i..];
        if rest.starts_with("<!--") {
            i += rest.find("-->").map_or(rest.len(), |e| e + 3);
            continue;
        }
        let is_tag = rest.starts_with('<') && rest[1..].chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '/' || c == '!');
        if is_tag {
            let Some(end) = rest.find('>') else { break };
            let tag = &rest[1..end];
            i += end + 1;
            let closing = tag.starts_with('/');
            let name = tag.trim_start_matches('/').split(|c: char| c.is_whitespace() || c == '/').next().unwrap_or("").to_ascii_lowercase();
            if let Some(s) = &skip {
                if closing && name == *s {
                    skip = None;
                }
                continue;
            }
            match name.as_str() {
                n if SKIP.contains(&n) && !closing && !tag.ends_with('/') => skip = Some(name.clone()),
                "title" => in_title = !closing,
                "br" => out.push('\n'),
                "li" if !closing => out.push_str("\n- "),
                "td" | "th" if !closing => out.push(' '),
                n if n.len() == 2 && n.starts_with('h') && n.as_bytes()[1].is_ascii_digit() => {
                    out.push('\n');
                    if !closing {
                        out.push_str(&"#".repeat((n.as_bytes()[1] - b'0') as usize));
                        out.push(' ');
                    }
                }
                n if BLOCK.contains(&n) => out.push('\n'),
                "a" if !closing => links.push(attr(tag, "href")),
                "a" => {
                    let href = links.pop().flatten().map(|h| decode(&h)).filter(|h| !h.is_empty() && !h.starts_with('#') && !h.to_ascii_lowercase().starts_with("javascript:"));
                    if let Some(h) = href {
                        let abs = base.and_then(|b| b.join(&h).ok()).map_or(h, |u| u.to_string());
                        out.push_str(&format!(" [{abs}]"));
                    }
                }
                "img" => {
                    if let Some(alt) = attr(tag, "alt").map(|a| decode(&a)).filter(|a| !a.trim().is_empty()) {
                        out.push_str(&format!("[image: {}]", alt.trim()));
                    }
                }
                _ => {}
            }
            continue;
        }
        let next = text_end(rest);
        if skip.is_none() {
            let text = decode(&rest[..next]);
            let text: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
            let lead = rest[..next].starts_with(char::is_whitespace);
            let trail = rest[..next].ends_with(char::is_whitespace);
            let target = if in_title { &mut title } else { &mut out };
            if !text.is_empty() {
                if lead && !target.ends_with([' ', '\n']) && !target.is_empty() {
                    target.push(' ');
                }
                target.push_str(&text);
                if trail {
                    target.push(' ');
                }
            } else if lead && !target.ends_with([' ', '\n']) && !target.is_empty() {
                target.push(' ');
            }
        }
        i += next;
    }
    // Lines trimmed, at most one blank line in a row.
    let mut text = String::new();
    let mut blank = true;
    for l in out.lines().map(str::trim) {
        if l.is_empty() || l == "-" {
            if !blank {
                text.push('\n');
            }
            blank = true;
        } else {
            text.push_str(l);
            text.push('\n');
            blank = false;
        }
    }
    (title.trim().to_string(), text.trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_as_text() {
        let html = r#"<!doctype html><html><head><title>L&#39;Atelier &amp; co</title><style>p{color:red}</style>
            <script>var a = "<p>no</p>";</script></head><body><!-- hidden -->
            <h1>Bijoux</h1><p>Des bagues&nbsp;en <b>argent</b>, 2 &lt; 3.</p>
            <ul><li>Bague</li><li><a href="/collier">Collier</a></li></ul>
            <img src="x.jpg" alt="Une bague"><a href="javascript:void(0)">x</a> <a href="https://ex.ch/a">ext</a></body></html>"#;
        let base = Url::parse("https://atelier.example/bijoux/").unwrap();
        let (title, text) = html_text(html, Some(&base));
        assert_eq!(title, "L'Atelier & co");
        assert!(!text.contains("color") && !text.contains("var a") && !text.contains("hidden"), "{text}");
        assert!(text.contains("# Bijoux"), "{text}");
        assert!(text.contains("Des bagues en argent , 2 < 3.") || text.contains("Des bagues en argent, 2 < 3."), "{text}");
        assert!(text.contains("- Bague\n- Collier [https://atelier.example/collier]"), "{text}");
        assert!(text.contains("[image: Une bague]") && text.contains("ext [https://ex.ch/a]") && !text.contains("javascript"), "{text}");
    }

    #[test]
    fn html_text_starting_with_non_ascii() {
        // Issue #40: a text right after a tag starting with a multi-byte character.
        let (title, text) = html_text("<title>École</title><p>École</p><li>Été <b>à</b> l'ombre</li><p>हिन्दी</p>", None);
        assert_eq!(title, "École");
        assert_eq!(text, "École\n\n- Été à l'ombre\nहिन्दी");
        let (_, text) = html_text("<p>é<</p><p>«<b>x</b>»", None);
        assert!(text.contains("é<") && text.contains("«x»"), "{text}");
    }

    #[test]
    fn entities_and_attrs() {
        assert_eq!(decode("a &amp; b &#233;&#xE9; &bogus; & c"), "a & b éé &bogus; & c");
        assert_eq!(attr(r#"a class="x" href='/y z'"#, "href").as_deref(), Some("/y z"));
        assert_eq!(attr("a data-href=1 href=/k", "href").as_deref(), Some("/k"));
        assert_eq!(attr("a hreflang=fr", "href"), None);
    }

    #[test]
    fn render_cuts_and_pages() {
        let r = Response { status: 200, url: Url::parse("https://x.ch/").unwrap(), content_type: "text/plain".into(), location: None, body: "é".repeat(10).into_bytes(), truncated: false };
        let s = render(&r, false, 0, 4);
        assert!(s.contains("éééé\n\n[… 4 of 10 characters shown: call again with offset=4"), "{s}");
        let s = render(&r, false, 8, 4);
        assert!(s.ends_with("éé"), "{s}");
        let bin = Response { content_type: "image/png".into(), body: vec![0, 159, 146, 150], ..r };
        assert!(render(&bin, false, 0, 10).contains("binary content"));
        // No content type: a large binary body is binary, a large text one text.
        let mut big = vec![b'a'; 4095];
        big.extend_from_slice("é".as_bytes()); // cut at 4096
        assert!(is_text("", &big) && !is_text("", &[0xff; 5000]));
    }

    #[tokio::test]
    async fn refuses_internal_addresses() {
        let f = Fetcher { egress: Egress { allow_private: false, deny: vec![] } };
        for u in ["http://127.0.0.1:3000/mcp/memory", "http://[::1]/", "http://169.254.169.254/latest/meta-data", "http://10.0.0.5/", "http://localhost:8000/", "ftp://ex.ch/", "http://user:pw@ex.ch/", "http://1.1.1.1:25/"] {
            let r = f.check(&Url::parse(u).unwrap()).await;
            assert!(r.is_err(), "{u} should be refused");
        }
        // A name: the refusal does not give the internal address it resolves to.
        let e = f.check(&Url::parse("http://localhost:8000/").unwrap()).await.unwrap_err();
        assert!(e.contains("localhost is a private or internal address") && !e.contains("127.0.0.1") && !e.contains("::1"), "{e}");
        // This server's own public address: said so, not "private".
        let f = Fetcher { egress: Egress { allow_private: false, deny: vec!["1.1.1.1/32".parse().unwrap()] } };
        let e = f.check(&Url::parse("http://1.1.1.1/").unwrap()).await.unwrap_err();
        assert!(e.contains("this server's own address") && !e.contains("private"), "{e}");
    }
}
