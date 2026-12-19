//! page_check: what a visitor's browser gets from a page of one of the
//! team's live sites (status, HTTP headers, size), read only, no proposal.
//! The address is always built here from SITE_URL (the team's sites, as
//! the public edge serves them, CSP included): never a URL from the model.
//!
//! How it is reached: by its public name, like a visitor (on the server the
//! public edge is the host's Caddy: the stack's containers reach it through
//! the host's public address, the way hosted MCP calls went until
//! 2026-12-10). SITE_CONNECT (host:port, optional) connects to that address
//! instead for every site name, keeping the name (Host, TLS SNI): for tests
//! and for a server whose containers cannot reach its own public address.
//! No redirect is followed (the Location is shown); the body is read up to
//! MAX_BODY, only to count it.

use anyhow::{Result, anyhow, bail};
use std::io::Read;
use std::net::{SocketAddr, ToSocketAddrs};
use std::time::{Duration, Instant};

const MAX_BODY: u64 = 4 << 20;
const TIMEOUT: Duration = Duration::from_secs(15);

/// The page's address on the site at `base` (SITE_URL of that site, ending
/// with /): a path of that site only ("/", "/a-propos/", "css/main.css",
/// with a query if needed), or a full address that starts with `base`.
pub fn page_url(base: &str, path: &str) -> Result<String> {
    let p = path.trim();
    let rest = if p.contains("://") {
        p.strip_prefix(base)
            .or_else(|| p.strip_prefix(base.trim_end_matches('/')).filter(|r| r.is_empty() || r.starts_with('/') || r.starts_with('?')))
            .ok_or_else(|| anyhow!("`{p}` is not an address of this site ({base}): page_check reads the team's own sites only"))?
    } else {
        p
    };
    let rest = rest.trim_start_matches('/');
    if rest.len() > 1024 {
        bail!("path too long");
    }
    if rest.chars().any(|c| !c.is_ascii() || c.is_ascii_control() || c == ' ' || c == '\\' || c == '#') {
        bail!("`{path}`: give a plain path of the site (no spaces, backslashes or #; other characters percent-encoded)");
    }
    let only_path = rest.split('?').next().unwrap_or("");
    if only_path.split('/').any(|s| s == ".." || s == ".") {
        bail!("`{path}`: no . or .. in the path");
    }
    Ok(format!("{base}{rest}"))
}

/// GET `url` and describe the answer for the model.
pub fn check(url: &str, connect: Option<&str>) -> Result<String> {
    let mut b = ureq::AgentBuilder::new().redirects(0).timeout(TIMEOUT).user_agent("wagudesk-page-check");
    if let Some(addr) = connect.filter(|a| !a.is_empty()) {
        let to: Vec<SocketAddr> = addr.to_socket_addrs().map_err(|e| anyhow!("SITE_CONNECT `{addr}`: {e}"))?.collect();
        b = b.resolver(move |_: &str| Ok(to.clone()));
    }
    let t0 = Instant::now();
    let resp = match b.build().get(url).call() {
        Ok(r) => r,
        Err(ureq::Error::Status(_, r)) => r,
        Err(ureq::Error::Transport(t)) => bail!("{url} could not be reached: {t}"),
    };
    let ms = t0.elapsed().as_millis();
    let mut out = vec![format!("GET {url}"), format!("{} {} {} ({ms} ms)", resp.http_version(), resp.status(), resp.status_text())];
    let mut names = resp.headers_names();
    names.sort();
    names.dedup();
    for n in &names {
        for v in resp.all(n) {
            // Public anyway; a cookie's value is of no use to an audit.
            let v = if n == "set-cookie" { format!("{}=<value hidden>{}", v.split('=').next().unwrap_or(""), v.find(';').map(|i| &v[i..]).unwrap_or("")) } else { v.to_string() };
            out.push(format!("{n}: {v}"));
        }
    }
    if (300..400).contains(&resp.status()) {
        out.push("(redirect not followed: check its Location with page_check if it is on the site)".into());
    }
    let mut n = 0u64;
    let mut buf = [0u8; 16 * 1024];
    let mut r = resp.into_reader().take(MAX_BODY + 1);
    loop {
        match r.read(&mut buf) {
            Ok(0) => break,
            Ok(k) => n += k as u64,
            Err(e) => {
                out.push(format!("body: read failed after {n} bytes ({e})"));
                break;
            }
        }
    }
    out.push(if n > MAX_BODY { format!("body: more than {MAX_BODY} bytes (not read further)") } else { format!("body: {n} bytes (as sent, after any compression is undone)") });
    Ok(out.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::net::TcpListener;

    #[test]
    fn urls_stay_on_the_site() {
        let b = "https://atelier.desk.example/";
        assert_eq!(page_url(b, "").unwrap(), b);
        assert_eq!(page_url(b, "/a-propos/").unwrap(), "https://atelier.desk.example/a-propos/");
        assert_eq!(page_url(b, "css/main.css?v=2").unwrap(), "https://atelier.desk.example/css/main.css?v=2");
        assert_eq!(page_url(b, "https://atelier.desk.example/x/").unwrap(), "https://atelier.desk.example/x/");
        assert_eq!(page_url(b, "https://atelier.desk.example").unwrap(), b);
        // A leading // is a path here, never another host.
        assert_eq!(page_url(b, "//evil.example/").unwrap(), "https://atelier.desk.example/evil.example/");
        for bad in [
            "https://evil.example/",
            "https://atelier.desk.example.evil.example/",
            "https://atelier.desk.example@evil.example/",
            "http://atelier.desk.example/",
            "/a b",
            "/x#y",
            "/../etc/passwd",
            "\\\\evil",
            "/é",
        ] {
            assert!(page_url(b, bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn status_and_headers() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap().to_string();
        let srv = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let mut req = [0u8; 2048];
            let n = s.read(&mut req).unwrap();
            let req = String::from_utf8_lossy(&req[..n]).into_owned();
            s.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Security-Policy: default-src 'self'\r\nSet-Cookie: a=secret; Path=/\r\nContent-Length: 5\r\n\r\nnope!").unwrap();
            req
        });
        let out = check("http://site.test/missing/", Some(&addr)).unwrap();
        let req = srv.join().unwrap();
        assert!(req.starts_with("GET /missing/ HTTP/1.1"), "{req}");
        assert!(req.to_lowercase().contains("host: site.test"), "{req}");
        assert!(out.contains("404 Not Found"), "{out}");
        assert!(out.contains("content-security-policy: default-src 'self'"), "{out}");
        assert!(out.contains("set-cookie: a=<value hidden>; Path=/") && !out.contains("secret"), "{out}");
        assert!(out.contains("body: 5 bytes"), "{out}");
    }
}
