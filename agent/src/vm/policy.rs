// Vendored from Westixy/nixontab core/relay/src/policy.rs (669d2a2): the WISP relay
// of nixontab, same author. Keep in step by hand.

//! Where the VM may connect. The WISP relay is a TCP proxy: without a policy
//! it would open the server's own network (loopback services, the cloud
//! metadata endpoint, the LAN, the host's own services) to anyone with a
//! browser tab.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, UdpSocket};

use ipnet::IpNet;

pub struct Egress {
    /// Dev only: allow private/loopback/link-local destinations.
    pub allow_private: bool,
    /// More destinations denied: the server's own addresses (found at start,
    /// `own_addresses`) and `--wisp-deny`, so the VM cannot reach services on
    /// the host that its firewall keeps from the Internet.
    pub deny: Vec<IpNet>,
}

/// Ports never relayed (SMTP: spam).
const BLOCKED_PORTS: &[u16] = &[25];

const DENIED_NETS: &[&str] = &[
    "0.0.0.0/8",        // "this network"
    "10.0.0.0/8",       // private
    "100.64.0.0/10",    // carrier-grade NAT
    "127.0.0.0/8",      // loopback
    "169.254.0.0/16",   // link-local, cloud metadata (169.254.169.254)
    "172.16.0.0/12",    // private
    "192.0.0.0/24",     // IETF protocol assignments
    "192.0.2.0/24",     // TEST-NET-1 (llm.internal is served before this check)
    "192.168.0.0/16",   // private
    "198.18.0.0/15",    // benchmarking
    "198.51.100.0/24",  // TEST-NET-2
    "203.0.113.0/24",   // TEST-NET-3
    "224.0.0.0/4",      // multicast
    "240.0.0.0/4",      // reserved, broadcast
    "::/96",            // unspecified, loopback, IPv4-compatible (deprecated)
    "::ffff:0:0/96",    // IPv4-mapped: checked as IPv4 instead
    "64:ff9b::/96",     // NAT64: an IPv4 address inside, maybe an internal one
    "64:ff9b:1::/48",   // local-use NAT64
    "100::/64",         // discard
    "2001::/32",        // Teredo: an IPv4 address inside
    "2001:db8::/32",    // documentation
    "2002::/16",        // 6to4: an IPv4 address inside
    "fc00::/7",         // unique local
    "fe80::/10",        // link-local
    "ff00::/8",         // multicast
];

impl Egress {
    pub fn port_allowed(&self, port: u16) -> bool {
        port != 0 && !BLOCKED_PORTS.contains(&port)
    }

    pub fn addr_allowed(&self, ip: IpAddr) -> bool {
        if self.allow_private {
            return true;
        }
        let ip = match ip {
            IpAddr::V6(v6) => v6.to_ipv4_mapped().map(IpAddr::V4).unwrap_or(IpAddr::V6(v6)),
            v4 => v4,
        };
        !DENIED_NETS
            .iter()
            .filter_map(|n| n.parse::<IpNet>().ok())
            .chain(self.deny.iter().copied())
            .any(|net| net.contains(&ip))
    }
}

impl Egress {
    /// Denied as this server's own address (or `--wisp-deny`), not as a
    /// private range: for a refusal that says so.
    pub fn is_own(&self, ip: IpAddr) -> bool {
        let ip = match ip {
            IpAddr::V6(v6) => v6.to_ipv4_mapped().map(IpAddr::V4).unwrap_or(IpAddr::V6(v6)),
            v4 => v4,
        };
        let private = DENIED_NETS.iter().filter_map(|n| n.parse::<IpNet>().ok()).any(|net| net.contains(&ip));
        !private && self.deny.iter().any(|net| net.contains(&ip))
    }
}

/// The addresses this host goes out from (a UDP "connect" sends nothing: it
/// only picks a route). On a VPS: its public addresses. Behind 1:1 NAT (some
/// clouds) the public address is not local: give it with `--wisp-deny`.
pub fn own_addresses() -> Vec<IpNet> {
    let probes: [(IpAddr, IpAddr); 2] = [
        (Ipv4Addr::UNSPECIFIED.into(), Ipv4Addr::new(192, 0, 2, 1).into()),
        (Ipv6Addr::UNSPECIFIED.into(), Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 1).into()),
    ];
    probes
        .into_iter()
        .filter_map(|(bind, to)| {
            let s = UdpSocket::bind((bind, 0)).ok()?;
            s.connect((to, 9)).ok()?;
            let ip = s.local_addr().ok()?.ip();
            (!ip.is_unspecified() && !ip.is_loopback()).then(|| IpNet::from(ip))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn denies_internal_destinations() {
        let e = Egress { allow_private: false, deny: vec!["203.0.114.7/32".parse().unwrap()] };
        for ip in [
            "127.0.0.1", "10.1.2.3", "192.168.1.1", "169.254.169.254", "172.20.0.1", "::1", "fe80::1", "::ffff:127.0.0.1",
            "64:ff9b::a00:1", "2002:a00:1::1", "2001:0:4136:e378::1", "::7f00:1", "203.0.114.7",
        ] {
            assert!(!e.addr_allowed(ip.parse().unwrap()), "{ip} should be denied");
        }
        for ip in ["140.82.121.4", "1.1.1.1", "2606:4700:4700::1111", "203.0.114.8"] {
            assert!(e.addr_allowed(ip.parse().unwrap()), "{ip} should be allowed");
        }
        assert!(!e.port_allowed(25));
        assert!(e.port_allowed(443));
    }

    #[test]
    fn own_addresses_are_not_loopback() {
        for net in own_addresses() {
            assert!(!net.addr().is_loopback());
        }
    }
}
