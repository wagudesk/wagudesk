//! Signed values (cookies, tickets): base64url(JSON) "." base64url(HMAC-SHA256
//! over kind "." payload). The kind keeps one sort from being used as another
//! (a ticket is not a session). Nothing is stored server-side.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use hmac::{Hmac, Mac};
use serde::{Serialize, de::DeserializeOwned};
use sha2::Sha256;
use std::time::{SystemTime, UNIX_EPOCH};

type HmacSha256 = Hmac<Sha256>;

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

pub fn random(n: usize) -> String {
    let mut b = vec![0u8; n];
    getrandom::getrandom(&mut b).expect("random");
    B64.encode(b)
}

pub fn b64(data: &[u8]) -> String {
    B64.encode(data)
}

#[derive(Clone)]
pub struct Signer {
    key: Vec<u8>,
}

impl Signer {
    pub fn new(key: &[u8]) -> Self {
        Self { key: key.to_vec() }
    }

    fn mac(&self, kind: &str, payload: &str) -> HmacSha256 {
        let mut m = HmacSha256::new_from_slice(&self.key).expect("hmac key");
        m.update(kind.as_bytes());
        m.update(b".");
        m.update(payload.as_bytes());
        m
    }

    pub fn sign<T: Serialize>(&self, kind: &str, value: &T) -> String {
        let payload = B64.encode(serde_json::to_vec(value).expect("json"));
        let tag = B64.encode(self.mac(kind, &payload).finalize().into_bytes());
        format!("{payload}.{tag}")
    }

    /// The value if the signature is right (constant time) and it has an
    /// `exp` in the future.
    pub fn verify<T: DeserializeOwned + Expiring>(&self, kind: &str, token: &str) -> Option<T> {
        let (payload, tag) = token.split_once('.')?;
        let tag = B64.decode(tag).ok()?;
        self.mac(kind, payload).verify_slice(&tag).ok()?;
        let v: T = serde_json::from_slice(&B64.decode(payload).ok()?).ok()?;
        (v.exp() > now()).then_some(v)
    }
}

/// Equal, in constant time for equal lengths.
pub fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

pub trait Expiring {
    fn exp(&self) -> u64;
}

#[cfg(test)]
mod tests {
    use super::*;
    #[derive(serde::Serialize, serde::Deserialize)]
    struct T {
        e: String,
        exp: u64,
    }
    impl Expiring for T {
        fn exp(&self) -> u64 {
            self.exp
        }
    }

    #[test]
    fn roundtrip_and_tamper() {
        let s = Signer::new(b"0123456789abcdef0123456789abcdef");
        let t = s.sign("session", &T { e: "a@b".into(), exp: now() + 60 });
        assert_eq!(s.verify::<T>("session", &t).unwrap().e, "a@b");
        assert!(s.verify::<T>("ticket", &t).is_none(), "another kind");
        let (p, g) = t.split_once('.').unwrap();
        let forged = format!("{}.{g}", B64.encode(br#"{"e":"x@b","exp":9999999999}"#));
        assert!(s.verify::<T>("session", &forged).is_none(), "payload changed");
        assert!(Signer::new(b"another key another key another!").verify::<T>("session", &t).is_none());
        assert!(s.verify::<T>("session", &format!("{p}.")).is_none());
        let old = s.sign("session", &T { e: "a@b".into(), exp: now() - 1 });
        assert!(s.verify::<T>("session", &old).is_none(), "expired");
    }
}
