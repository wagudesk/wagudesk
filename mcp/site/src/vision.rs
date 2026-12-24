//! image_read: what an image shows, as text. The agent keeps a user's chat
//! images as files (/workspace/attachments/<thread>/<file> for the model)
//! when the team's model cannot read images. This tool reads the file and
//! asks the vision model itself (OpenAI-compatible
//! chat/completions, the customer's LLM key), then returns the answer.
//!
//! Attachments: ATTACH_ROOT is the stack's `attach` volume (the agent's,
//! read-only here): <root>/users/<login>/attachments/<thread>/<file>
//! (agent/src/files.rs). Until the agent has moved an older volume's files
//! (its start-up migration from <root>/tenants/<t>/users/), that layout is
//! read too. The thread directory is a random UUID: knowing the path is
//! having the attachment. Site photos come from the site (repo::media).

use anyhow::{anyhow, bail, Context, Result};
use base64::Engine;
use serde_json::{json, Value};
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

const MAX_BYTES: usize = 10 * 1024 * 1024;

/// The image's type by its content (photos::sniff), never by its name: a
/// file that is not an image is refused before any (paid) vision call.
pub fn mime(name: &str, bytes: &[u8]) -> Result<&'static str> {
    let file = name.rsplit('/').next().unwrap_or(name);
    let kind = crate::photos::sniff(bytes).map_err(|e| anyhow!("`{file}`: {e:#}; nothing was sent to the vision model"))?;
    Ok(match kind {
        "jpg" => "image/jpeg",
        "png" => "image/png",
        "webp" => "image/webp",
        "gif" => "image/gif",
        _ => bail!("`{file}` is an {kind} image, which this tool does not read (jpg, png, webp, gif): ask for it as JPEG or PNG"),
    })
}

/// The attachment file behind a path the assistant saw in the chat.
pub fn attachment(path: &str) -> Result<Option<PathBuf>> {
    let p = path.trim();
    let Some(rest) = p.strip_prefix("/workspace/attachments/").or_else(|| p.strip_prefix("attachments/")).or_else(|| p.strip_prefix("workspace/attachments/")) else {
        return Ok(None);
    };
    if rest.is_empty() || Path::new(rest).components().any(|c| !matches!(c, Component::Normal(_))) {
        bail!("invalid path `{path}`");
    }
    let root = PathBuf::from(std::env::var("ATTACH_ROOT").unwrap_or_else(|_| "/attach".into()));
    let mut found = find(&root, rest)?;
    match found.len() {
        0 => bail!("no attachment `{path}` (use the exact project path shown with the attachment)"),
        1 => Ok(found.pop()),
        _ => bail!("ambiguous attachment path `{path}`"),
    }
}

/// The files `<thread>/<file>` (`rest`) under every user's attachments:
/// the current layout, then the older one (during the transition).
fn find(root: &Path, rest: &str) -> Result<Vec<PathBuf>> {
    std::fs::read_dir(root).with_context(|| "the chat attachments are not reachable here")?;
    let mut dirs = vec![root.join("users")];
    if let Ok(ts) = std::fs::read_dir(root.join("tenants")) {
        dirs.extend(ts.flatten().map(|t| t.path().join("users")));
    }
    let mut found = Vec::new();
    for d in dirs {
        let Ok(users) = std::fs::read_dir(&d) else { continue };
        for u in users.flatten() {
            let f = u.path().join("attachments").join(rest);
            if f.is_file() {
                found.push(f);
            }
        }
    }
    Ok(found)
}

/// Ask the vision model about an image.
pub fn describe(name: &str, bytes: &[u8], question: Option<&str>) -> Result<String> {
    let mime = mime(name, bytes)?;
    if bytes.len() > MAX_BYTES {
        bail!("image too large ({} MB, at most 10)", bytes.len() / (1024 * 1024));
    }
    let key = std::env::var("LLM_API_KEY").ok().filter(|k| !k.is_empty()).ok_or_else(|| anyhow!("no LLM key here"))?;
    let base = std::env::var("LLM_BASE_URL").ok().filter(|u| !u.is_empty()).unwrap_or_else(|| "https://openrouter.ai/api/v1".into());
    let model = std::env::var("VISION_MODEL").ok().filter(|m| !m.is_empty()).ok_or_else(|| anyhow!("no VISION_MODEL here"))?;
    // "none": the team's own model, checked without vision (`wgd byok
    // set-endpoint`); the image is sent nowhere else.
    if model == "none" {
        bail!("the team's model does not read images (its endpoint was checked without vision): ask the person to describe the image or copy its text");
    }
    let data = base64::engine::general_purpose::STANDARD.encode(bytes);
    let ask = question.map(str::trim).filter(|q| !q.is_empty()).unwrap_or(
        "Décris précisément cette image et transcris tout le texte visible, tel quel (montants, dates, noms, numéros compris).",
    );
    let body = json!({
        "model": model,
        "messages": [
            {"role": "system", "content": "You look at an image for an assistant that cannot see it. Answer in the language of the question. Be factual and complete: describe what is visible and transcribe all visible text exactly (keep numbers, amounts, dates). Say plainly when something is unreadable or uncertain; never invent."},
            {"role": "user", "content": [
                {"type": "text", "text": ask},
                {"type": "image_url", "image_url": {"url": format!("data:{mime};base64,{data}")}}
            ]}
        ]
    });
    let res = ureq::post(&format!("{}/chat/completions", base.trim_end_matches('/')))
        .set("Authorization", &format!("Bearer {key}"))
        .timeout(Duration::from_secs(180))
        .send_json(body);
    let v: Value = match res {
        Ok(r) => r.into_json()?,
        Err(ureq::Error::Status(code, r)) => {
            let v: Value = r.into_json().unwrap_or(Value::Null);
            let msg = v.pointer("/error/message").and_then(Value::as_str).unwrap_or("");
            tracing::warn!(code, %msg, "vision model refused");
            bail!("the vision model refused ({code}): {msg}")
        }
        Err(e) => bail!("vision model unreachable: {e}"),
    };
    let text = v.pointer("/choices/0/message/content").and_then(Value::as_str).unwrap_or("").trim().to_string();
    if text.is_empty() {
        bail!("the vision model gave no answer");
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn type_by_content_not_name() {
        // Issue #41: a text file named .jpg is refused before any vision call
        // (the key and model are checked after: none is set here).
        let e = describe("/attach/t/g4-fake.jpg", b"not an image at all", None).unwrap_err().to_string();
        assert!(e.contains("`g4-fake.jpg`: not an image") && e.contains("nothing was sent"), "{e}");
        assert_eq!(mime("photo.txt", b"\x89PNG\r\n\x1a\n....").unwrap(), "image/png");
        assert_eq!(mime("x.png", &[0xff, 0xd8, 0xff, 0xe0]).unwrap(), "image/jpeg");
        let avif = b"\0\0\0\x1cftypavif\0\0\0\0";
        assert!(mime("web.avif", avif).unwrap_err().to_string().contains("does not read"), "avif");
    }

    #[test]
    fn both_layouts_found() {
        let root = std::env::temp_dir().join(format!("vision-find-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let new = root.join("users/ana/attachments/t1");
        let old = root.join("tenants/wgd/users/bob/attachments/t2");
        std::fs::create_dir_all(&new).unwrap();
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(new.join("a.png"), b"x").unwrap();
        std::fs::write(old.join("b.png"), b"x").unwrap();
        assert_eq!(find(&root, "t1/a.png").unwrap(), vec![new.join("a.png")]);
        assert_eq!(find(&root, "t2/b.png").unwrap(), vec![old.join("b.png")]);
        assert!(find(&root, "t1/none.png").unwrap().is_empty());
        assert!(find(&root.join("missing"), "t1/a.png").is_err());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
