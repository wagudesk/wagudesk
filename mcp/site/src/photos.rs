//! Photos for the site (GitHub issues #29 and #2):
//! - photo_upload: a chat attachment (an image only, by its content) copied
//!   into a proposal under static/images/, the path to use in the pages
//!   returned (repo::add_image). The agent checks first that the caller may
//!   open the attachment's thread (wgd-agent files.rs `photo_check`).
//! - image_read of a public http(s) address: downloaded here, public
//!   addresses only (as wgd-agent's http_fetch: no private, loopback,
//!   link-local or internal ranges, every redirect resolved and checked
//!   again, no proxy), FETCH_MAX at most, an image by its content only.
//!   IMAGE_FETCH_ALLOW_PRIVATE=1: private ranges too (tests, dev only).

use anyhow::{bail, Result};
use ipnet::IpNet;
use std::io::Read;
use std::net::{IpAddr, SocketAddr, ToSocketAddrs};
use std::time::Duration;

/// An image downloaded for image_read (the vision model's own limit).
const FETCH_MAX: usize = 10 << 20;
const REDIRECTS: u32 = 5;

/// What an image is by its first bytes (its extension): jpg, png, webp,
/// gif, avif. HEIC (iPhone) gets its own advice.
pub fn sniff(b: &[u8]) -> Result<&'static str> {
    let ftyp = |brands: &[&[u8]]| b.len() >= 12 && &b[4..8] == b"ftyp" && brands.contains(&&b[8..12]);
    Ok(if b.starts_with(&[0xff, 0xd8, 0xff]) {
        "jpg"
    } else if b.starts_with(b"\x89PNG\r\n\x1a\n") {
        "png"
    } else if b.len() >= 12 && &b[..4] == b"RIFF" && &b[8..12] == b"WEBP" {
        "webp"
    } else if b.starts_with(b"GIF87a") || b.starts_with(b"GIF89a") {
        "gif"
    } else if ftyp(&[b"avif", b"avis"]) {
        "avif"
    } else if ftyp(&[b"heic", b"heix", b"hevc", b"heim", b"heis", b"mif1", b"msf1"]) {
        bail!("HEIC photos (iPhone) are not accepted: ask for the photo as JPEG (iPhone: Settings > Camera > Formats > Most Compatible, or share it as JPEG)")
    } else {
        bail!("not an image (jpg, png, webp, gif or avif, by its content)")
    })
}

const DENIED_NETS: &[&str] = &[
    "0.0.0.0/8",
    "10.0.0.0/8",
    "100.64.0.0/10",
    "127.0.0.0/8",
    "169.254.0.0/16",
    "172.16.0.0/12",
    "192.0.0.0/24",
    "192.0.2.0/24",
    "192.168.0.0/16",
    "198.18.0.0/15",
    "198.51.100.0/24",
    "203.0.113.0/24",
    "224.0.0.0/4",
    "240.0.0.0/4",
    "::/96",
    "::ffff:0:0/96",
    "64:ff9b::/96",
    "64:ff9b:1::/48",
    "100::/64",
    "2001::/32",
    "2001:db8::/32",
    "2002::/16",
    "fc00::/7",
    "fe80::/10",
    "ff00::/8",
];

/// A public address (the ranges of wgd-agent's egress policy, vm/policy.rs).
pub fn public(ip: IpAddr) -> bool {
    let ip = match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map(IpAddr::V4).unwrap_or(IpAddr::V6(v6)),
        v4 => v4,
    };
    !DENIED_NETS.iter().filter_map(|n| n.parse::<IpNet>().ok()).any(|net| net.contains(&ip))
}

fn allow_private() -> bool {
    std::env::var("IMAGE_FETCH_ALLOW_PRIVATE").is_ok_and(|v| v.trim() == "1")
}

/// Every connection (the first and each redirect's) goes to these checked
/// addresses only: no other lookup in between.
fn resolve(netloc: &str) -> std::io::Result<Vec<SocketAddr>> {
    let deny = |m: String| std::io::Error::new(std::io::ErrorKind::PermissionDenied, m);
    let addrs: Vec<SocketAddr> = netloc.to_socket_addrs()?.collect();
    if addrs.iter().any(|a| a.port() == 25 || a.port() == 0) {
        return Err(deny(format!("{netloc}: port not allowed")));
    }
    if !allow_private() {
        // The internal address a name resolves to is not given (the model
        // would repeat it).
        if addrs.iter().any(|a| !public(a.ip())) {
            return Err(deny(format!("{netloc} is a private or internal address: only public web addresses are read")));
        }
    }
    Ok(addrs)
}

/// A public image on the web, for image_read: (a name with its type's
/// extension, the bytes).
pub fn fetch(url: &str) -> Result<(String, Vec<u8>)> {
    let url = url.trim();
    let lower = url.to_ascii_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://")) {
        bail!("only http(s) addresses are read from the web");
    }
    let agent = ureq::AgentBuilder::new()
        .resolver(resolve)
        .try_proxy_from_env(false)
        .redirects(REDIRECTS)
        .timeout(Duration::from_secs(30))
        .user_agent(concat!("wagudesk-site/", env!("CARGO_PKG_VERSION")))
        .build();
    let res = match agent.get(url).set("Accept", "image/*").call() {
        Ok(r) => r,
        Err(ureq::Error::Status(code, _)) => bail!("{url}: the web server answered HTTP {code}"),
        Err(e) => bail!("{url} cannot be read: {e}"),
    };
    let ct = res.content_type().to_ascii_lowercase();
    if !ct.starts_with("image/") && ct != "application/octet-stream" {
        bail!("{url} is not an image (it is {ct}): give the address of the image itself, not of the page that shows it");
    }
    let mut body = Vec::new();
    res.into_reader().take(FETCH_MAX as u64 + 1).read_to_end(&mut body)?;
    if body.len() > FETCH_MAX {
        bail!("{url}: image too large (more than {} MB)", FETCH_MAX >> 20);
    }
    let ext = sniff(&body).map_err(|e| anyhow::anyhow!("{url}: {e:#}"))?;
    Ok((format!("web.{ext}"), body))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sniffs_images_only() {
        assert_eq!(sniff(&[0xff, 0xd8, 0xff, 0xe0, 0, 0]).unwrap(), "jpg");
        assert_eq!(sniff(b"\x89PNG\r\n\x1a\nxxxx").unwrap(), "png");
        assert_eq!(sniff(b"RIFF\0\0\0\0WEBPVP8 ").unwrap(), "webp");
        assert_eq!(sniff(b"GIF89a....").unwrap(), "gif");
        assert_eq!(sniff(b"\0\0\0\x1cftypavif\0\0").unwrap(), "avif");
        assert!(format!("{:#}", sniff(b"\0\0\0\x18ftypheic\0\0").unwrap_err()).contains("JPEG"));
        assert!(sniff(b"<svg xmlns=").is_err());
        assert!(sniff(b"%PDF-1.4").is_err());
        assert!(sniff(b"").is_err());
    }

    #[test]
    fn public_addresses_only() {
        for ip in ["127.0.0.1", "10.1.2.3", "192.168.1.1", "169.254.169.254", "172.20.0.5", "::1", "fd00::1", "::ffff:127.0.0.1", "100.64.0.1"] {
            assert!(!public(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["1.1.1.1", "185.70.42.1", "2a00:1450:4001::1"] {
            assert!(public(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn refuses_other_schemes_and_private_hosts() {
        assert!(fetch("file:///etc/passwd").is_err());
        assert!(fetch("ftp://x/y.jpg").is_err());
        let e = format!("{:#}", fetch("http://127.0.0.1:9/x.jpg").unwrap_err());
        assert!(e.contains("private or internal"), "{e}");
        // A name: the internal address it resolves to is not given.
        let e = format!("{:#}", fetch("http://localhost:9/x.jpg").unwrap_err());
        assert!(e.contains("localhost:9 is a private or internal address") && !e.contains("127.0.0.1"), "{e}");
    }
}
