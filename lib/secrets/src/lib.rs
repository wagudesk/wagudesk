//! What in a text looks like a secret: known API key prefixes, a PEM
//! private key, an IBAN (its checksum), a password-like `key = value`. A
//! safety net (docs/MEMORY.md M8), not a guarantee. Used by the agent's
//! memory tools (agent/src/memory.rs) and by mcp-git on the members'
//! personal repositories (user-<login>: its tools and pushes).

/// What in `text` looks like a secret (None: nothing).
pub fn secret(text: &str) -> Option<&'static str> {
    if text.contains("-----BEGIN") && text.contains("PRIVATE KEY-----") {
        return Some("a private key (PEM)");
    }
    // (prefix, at least this many key characters after it)
    const KEYS: &[(&str, usize)] = &[
        ("sk-", 20),
        ("sk_live_", 16),
        ("sk_test_", 16),
        ("rk_live_", 16),
        ("whsec_", 20),
        ("ghp_", 30),
        ("gho_", 30),
        ("ghu_", 30),
        ("ghs_", 30),
        ("ghr_", 30),
        ("github_pat_", 20),
        ("glpat-", 20),
        ("xoxb-", 10),
        ("xoxp-", 10),
        ("xoxa-", 10),
        ("xapp-", 10),
        ("AIza", 30),
        ("wmcp_", 16),
        // wagudesk personal API tokens (agent/src/tokens.rs).
        ("wgdp_", 16),
    ];
    let key_char = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    for w in text.split(|c: char| !key_char(c)) {
        if KEYS.iter().any(|(p, n)| w.strip_prefix(p).is_some_and(|rest| rest.len() >= *n)) {
            return Some("an API key or token");
        }
        // AWS access key ids: AKIA/ASIA and 16 upper-case letters or digits.
        if w.len() == 20 && (w.starts_with("AKIA") || w.starts_with("ASIA")) && w.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit()) {
            return Some("an API key or token");
        }
    }
    if iban(text) {
        return Some("an IBAN");
    }
    if text.lines().any(password_line) {
        return Some("a password (key = value)");
    }
    None
}

/// An IBAN (2 letters, 2 check digits, then letters and digits, maybe in
/// groups of 4) whose mod-97 checksum holds.
fn iban(text: &str) -> bool {
    let b = text.as_bytes();
    let valid = |s: &[u8]| {
        let mut r: u32 = 0;
        for &c in s[4..].iter().chain(&s[..4]) {
            let v = if c.is_ascii_digit() { (c - b'0') as u32 } else { (c - b'A') as u32 + 10 };
            r = if v >= 10 { (r * 100 + v) % 97 } else { (r * 10 + v) % 97 };
        }
        r == 1
    };
    for i in 0..b.len().saturating_sub(14) {
        if (i > 0 && b[i - 1].is_ascii_alphanumeric()) || !(b[i].is_ascii_uppercase() && b[i + 1].is_ascii_uppercase() && b[i + 2].is_ascii_digit() && b[i + 3].is_ascii_digit()) {
            continue;
        }
        // Its characters, and where a group ends (a space, or the end).
        let (mut s, mut ends, mut j) = (Vec::new(), Vec::new(), i);
        while j < b.len() && s.len() < 34 {
            if b[j].is_ascii_alphanumeric() {
                s.push(b[j].to_ascii_uppercase());
                j += 1;
            } else if b[j] == b' ' && b.get(j + 1).is_some_and(u8::is_ascii_alphanumeric) {
                ends.push(s.len());
                j += 1;
            } else {
                break;
            }
        }
        ends.push(s.len());
        if ends.iter().any(|&n| n >= 15 && valid(&s[..n])) {
            return true;
        }
    }
    false
}

/// A line like `password: Bijoux2024!` (a password-like key, then one
/// word that is not a placeholder), also after a label: `Wi-Fi : password =
/// Bijoux2024!` (each `=` or `:` is tried, the key being what follows the
/// one before it).
fn password_line(line: &str) -> bool {
    let seps: Vec<usize> = line.match_indices(['=', ':']).map(|(i, _)| i).collect();
    seps.iter().enumerate().any(|(n, &at)| {
        let from = if n == 0 { 0 } else { seps[n - 1] + 1 };
        // Two separators side by side (`==`, `::`) belong to the first one.
        (n == 0 || from < at) && password_pair(&line[from..at], &line[at + 1..])
    })
}

fn password_pair(key: &str, value: &str) -> bool {
    const WORDS: &[&str] = &["password", "passwd", "pwd", "mdp", "mot de passe", "mot_de_passe", "passphrase", "secret", "token", "api_key", "apikey", "api-key"];
    let key = key.trim().to_lowercase();
    let value = value.trim_start_matches(['=', ':']).trim().trim_matches(['"', '\'', '`', '*']);
    let named = key.chars().count() <= 40
        && WORDS.iter().any(|w| {
            key.match_indices(w).any(|(i, _)| {
                let before = key[..i].chars().next_back();
                let after = key[i + w.len()..].chars().next();
                !before.is_some_and(char::is_alphabetic) && !after.is_some_and(char::is_alphabetic)
            })
        });
    named
        && value.len() >= 6
        && !value.contains(char::is_whitespace)
        && !value.starts_with(['<', '{', '$', '('])
        && !value.contains("...")
        && !value.contains('…')
        && (value.len() >= 16 || value.chars().any(|c| c.is_ascii_digit() || c.is_ascii_punctuation()))
}


/// A file as it would be after a change: refused only when it would hold a
/// secret it did not hold before (a file that already had one does not
/// block every later change; the written passage is checked on its own).
pub fn added(before: Option<&str>, after: &str) -> Option<&'static str> {
    match secret(after) {
        Some(what) if before.is_none_or(|b| secret(b).is_none()) => Some(what),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_refused() {
        for s in [
            "clé : sk-or-v1-0123456789abcdef0123456789abcdef",
            "OPENAI=sk-proj-AbCdEfGhIjKlMnOpQrStUvWx",
            "ghp_0123456789abcdefghijABCDEFGHIJ012345",
            "AKIAIOSFODNN7EXAMPLE",
            "bearer wmcp_0123456789abcdef0123456789abcdef",
            "-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXktdjEAAAAA\n-----END OPENSSH PRIVATE KEY-----",
            "IBAN de l'atelier : CH93 0076 2011 6238 5295 7",
            "iban=GB82WEST12345698765432",
            "password = Bijoux2024!",
            "- Mot de passe du Wi-Fi : \"Atelier#42\"",
            "mdp: hunter22",
            "API_KEY=4f9a1c2e8b7d6a5f4e3d2c1b0a9f8e7d",
        ] {
            assert!(secret(s).is_some(), "{s}");
        }
        for s in [
            "Ana préfère le tutoiement.",
            "Le mot de passe du Wi-Fi est dans le gestionnaire de mots de passe d'Ana.",
            "token: à demander à Max",
            "password: <dans Bitwarden>",
            "Secretary: Jean",
            "Les tâches sk-1 et sk-2 sont finies.",
            "Commande CH93 livrée le 3 mars, réf. CH93 0076 2011 6238 5295 8",
            "Le secret : bien écouter le client",
            "mdp: changeme",
        ] {
            assert!(secret(s).is_none(), "{s}: {:?}", secret(s));
        }
    }

    #[test]
    fn added_only_when_new() {
        assert!(added(None, "mdp: hunter22").is_some());
        // After a label, and a label alone is not a password.
        assert!(secret("Wi-Fi : password = Bijoux2024!").is_some());
        assert!(secret("- Wi-Fi : mot de passe : Bijoux2024!").is_some());
        assert!(secret("Réunion : 10:30, salle B").is_none());
        assert!(secret("Wi-Fi : le mot de passe est sur le routeur").is_none());
        assert!(added(Some("rien"), "mdp: hunter22").is_some());
        assert!(added(Some("mdp: hunter22"), "mdp: hunter22\nautre ligne").is_none());
        assert!(added(Some("x"), "rien de secret").is_none());
    }
}
