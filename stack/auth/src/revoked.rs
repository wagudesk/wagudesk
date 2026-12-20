//! Signed-out sessions (issue #34). The cookies stay signed values with
//! nothing stored per session; signing out writes the signed-out cookie's
//! fingerprint (SHA-256 of its kind and signed payload) here until the
//! cookie would have expired, and `/verify` and the sign-in's pages refuse
//! it. Kept in AUTH_STATE_DIR/revoked.json (a volume: it survives a
//! restart), rewritten whole (temporary file, then rename) at each sign-out,
//! the expired ones dropped.

use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;

use crate::token::now;

pub struct Revoked {
    file: PathBuf,
    /// fingerprint -> the cookie's expiry (unix seconds).
    set: Mutex<HashMap<String, u64>>,
}

fn fingerprint(kind: &str, token: &str) -> String {
    // The signed part only: the signature is checked on exactly these bytes.
    let payload = token.split_once('.').map_or(token, |(p, _)| p);
    hex::encode(Sha256::new().chain_update(kind).chain_update(".").chain_update(payload).finalize())
}

impl Revoked {
    /// The list as last written (a missing file: none yet; a broken one is
    /// said and kept aside, not overwritten silently).
    pub fn load(dir: &str) -> Self {
        let file = PathBuf::from(dir).join("revoked.json");
        let n = now();
        let set = match std::fs::read(&file) {
            Ok(b) => match serde_json::from_slice::<HashMap<String, u64>>(&b) {
                Ok(m) => m.into_iter().filter(|(_, exp)| *exp > n).collect(),
                Err(e) => {
                    tracing::error!("{}: {e}; kept as {}.broken", file.display(), file.display());
                    let _ = std::fs::rename(&file, file.with_extension("json.broken"));
                    HashMap::new()
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => HashMap::new(),
            Err(e) => {
                tracing::error!("{}: {e}", file.display());
                HashMap::new()
            }
        };
        tracing::info!("{} signed-out session(s) still refused ({})", set.len(), file.display());
        Self { file, set: Mutex::new(set) }
    }

    pub fn is_revoked(&self, kind: &str, token: &str) -> bool {
        self.set.lock().unwrap().contains_key(&fingerprint(kind, token))
    }

    /// Refuse this cookie from now until `exp`, and write the list.
    pub fn revoke(&self, kind: &str, token: &str, exp: u64) {
        let mut set = self.set.lock().unwrap();
        let n = now();
        set.retain(|_, e| *e > n);
        set.insert(fingerprint(kind, token), exp);
        let tmp = self.file.with_extension("json.tmp");
        let res = serde_json::to_vec(&*set).map_err(std::io::Error::other).and_then(|b| std::fs::write(&tmp, b)).and_then(|_| std::fs::rename(&tmp, &self.file));
        if let Err(e) = res {
            // Still refused until a restart.
            tracing::error!("{}: {e}", self.file.display());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn survives_a_restart_and_forgets_the_expired() {
        let dir = std::env::temp_dir().join(format!("wgd-auth-revoked-{}", crate::token::random(6)));
        std::fs::create_dir_all(&dir).unwrap();
        let d = dir.to_str().unwrap();
        let r = Revoked::load(d);
        assert!(!r.is_revoked("host", "abc.sig"));
        r.revoke("host", "abc.sig", now() + 60);
        r.revoke("sso", "old.sig", now() - 1);
        assert!(r.is_revoked("host", "abc.sig"));
        assert!(r.is_revoked("host", "abc.other-sig"), "the signed part decides");
        assert!(!r.is_revoked("sso", "abc.sig"), "another kind");
        let r = Revoked::load(d);
        assert!(r.is_revoked("host", "abc.sig"), "after a restart");
        assert!(!r.is_revoked("sso", "old.sig"), "expired: dropped");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
