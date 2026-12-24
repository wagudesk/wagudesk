//! image_read: what an image shows, as text. The agent keeps a user's chat
//! images as files (/workspace/attachments/<thread>/<file> for the model)
//! when the team's model cannot read images. This tool reads the file and
//! asks the vision model itself (OpenAI-compatible
//! chat/completions, the customer's LLM key), then returns the answer.
//! A team on its own providers (docs/developers/llm-providers.md):
//! VISION_PROVIDER (its images usage: {kind, url, model, api_version}) and
//! VISION_API_KEY, OpenAI chat completions with an image data URL, or
//! Anthropic Messages with a base64 image block; the key masked in errors.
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
    let ask = question.map(str::trim).filter(|q| !q.is_empty()).unwrap_or(
        "Décris précisément cette image et transcris tout le texte visible, tel quel (montants, dates, noms, numéros compris).",
    );
    let data = base64::engine::general_purpose::STANDARD.encode(bytes);
    // The team's own images usage (docs/developers/llm-providers.md).
    if let Some(p) = std::env::var("VISION_PROVIDER").ok().filter(|s| !s.trim().is_empty()) {
        let p: VisionProvider = serde_json::from_str(&p).map_err(|e| anyhow!("VISION_PROVIDER: {e}"))?;
        let key = std::env::var("VISION_API_KEY").unwrap_or_default();
        let req = provider_request(&p, key.trim(), mime, &data, ask)?;
        return send(req, key.trim());
    }
    let key = std::env::var("LLM_API_KEY").ok().filter(|k| !k.is_empty()).ok_or_else(|| anyhow!("no LLM key here"))?;
    let base = std::env::var("LLM_BASE_URL").ok().filter(|u| !u.is_empty()).unwrap_or_else(|| "https://openrouter.ai/api/v1".into());
    let model = std::env::var("VISION_MODEL").ok().filter(|m| !m.is_empty()).ok_or_else(|| anyhow!("no VISION_MODEL here"))?;
    // "none": the team's own model, checked without vision (`wgd byok
    // set-endpoint`); the image is sent nowhere else.
    if model == "none" {
        bail!("the team's model does not read images (its endpoint was checked without vision): ask the person to describe the image or copy its text");
    }
    let req = Request {
        url: format!("{}/chat/completions", base.trim_end_matches('/')),
        headers: vec![("Authorization".into(), format!("Bearer {key}"))],
        body: openai_body(&model, mime, &data, ask),
        format: Format::OpenAi,
    };
    send(req, &key)
}

const SYSTEM: &str = "You look at an image for an assistant that cannot see it. Answer in the language of the question. Be factual and complete: describe what is visible and transcribe all visible text exactly (keep numbers, amounts, dates). Say plainly when something is unreadable or uncertain; never invent.";

/// VISION_PROVIDER: the images usage's provider (as AGENT_LLM_PROVIDERS'
/// entries, no key) and its model.
#[derive(Debug, serde::Deserialize)]
pub struct VisionProvider {
    /// The team's name for it (in the contract; unused here).
    #[serde(default)]
    #[allow(dead_code)]
    pub id: String,
    pub kind: String,
    pub url: String,
    pub model: String,
    #[serde(default)]
    pub api_version: Option<String>,
}

#[derive(Debug, PartialEq)]
pub enum Format {
    OpenAi,
    Anthropic,
}

/// One HTTP request to a vision model.
#[derive(Debug)]
pub struct Request {
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Value,
    pub format: Format,
}

fn openai_body(model: &str, mime: &str, data: &str, ask: &str) -> Value {
    json!({
        "model": model,
        "messages": [
            {"role": "system", "content": SYSTEM},
            {"role": "user", "content": [
                {"type": "text", "text": ask},
                {"type": "image_url", "image_url": {"url": format!("data:{mime};base64,{data}")}}
            ]}
        ]
    })
}

/// The request for the team's images provider: Anthropic Messages (a
/// base64 image block) for `anthropic`, Azure OpenAI (header `api-key`)
/// for `azure`, else OpenAI chat completions (an image data URL).
pub fn provider_request(p: &VisionProvider, key: &str, mime: &str, data: &str, ask: &str) -> Result<Request> {
    let base = p.url.trim().trim_end_matches('/');
    if !(base.starts_with("https://") || base.starts_with("http://")) {
        bail!("VISION_PROVIDER: url is not an http(s) URL");
    }
    if p.model.trim().is_empty() {
        bail!("VISION_PROVIDER: no model");
    }
    let bearer = || if key.is_empty() { vec![] } else { vec![("Authorization".to_string(), format!("Bearer {key}"))] };
    Ok(match p.kind.as_str() {
        "anthropic" => {
            let root = base.strip_suffix("/v1").unwrap_or(base);
            let mut headers = vec![("anthropic-version".to_string(), "2023-06-01".to_string())];
            if !key.is_empty() {
                headers.push(("x-api-key".into(), key.into()));
            }
            Request {
                url: format!("{root}/v1/messages"),
                headers,
                body: json!({
                    "model": p.model,
                    "max_tokens": 2048,
                    "system": SYSTEM,
                    "messages": [{"role": "user", "content": [
                        {"type": "image", "source": {"type": "base64", "media_type": mime, "data": data}},
                        {"type": "text", "text": ask}
                    ]}]
                }),
                format: Format::Anthropic,
            }
        }
        "azure" => {
            let headers = if key.is_empty() { vec![] } else { vec![("api-key".to_string(), key.to_string())] };
            let url = match p.api_version.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
                Some(v) => {
                    let root = base.strip_suffix("/openai/v1").or_else(|| base.strip_suffix("/openai")).unwrap_or(base);
                    format!("{root}/openai/deployments/{}/chat/completions?api-version={v}", p.model)
                }
                None if base.ends_with("/openai/v1") => format!("{base}/chat/completions"),
                None if base.ends_with("/openai") => format!("{base}/v1/chat/completions"),
                None => format!("{base}/openai/v1/chat/completions"),
            };
            Request { url, headers, body: openai_body(&p.model, mime, data, ask), format: Format::OpenAi }
        }
        "openai" | "mistral" | "infomaniak" | "groq" | "mammouth" | "gemini" | "bedrock" | "openai-compatible" | "openrouter" => {
            Request { url: format!("{base}/chat/completions"), headers: bearer(), body: openai_body(&p.model, mime, data, ask), format: Format::OpenAi }
        }
        k => bail!("VISION_PROVIDER: unknown kind {k:?}"),
    })
}

/// The answer's text, from either format.
pub fn answer_text(format: &Format, v: &Value) -> String {
    let t = match format {
        Format::OpenAi => v.pointer("/choices/0/message/content").and_then(Value::as_str).unwrap_or("").to_string(),
        Format::Anthropic => v
            .get("content")
            .and_then(Value::as_array)
            .map(|c| c.iter().filter(|b| b["type"] == "text").filter_map(|b| b["text"].as_str()).collect::<Vec<_>>().join(""))
            .unwrap_or_default(),
    };
    t.trim().to_string()
}

/// The key never in a message (a provider echoing it back).
fn mask(key: &str, s: &str) -> String {
    if key.len() >= 4 { s.replace(key, "••••") } else { s.to_string() }
}

fn send(req: Request, key: &str) -> Result<String> {
    let mut r = ureq::post(&req.url).timeout(Duration::from_secs(180));
    for (k, v) in &req.headers {
        r = r.set(k, v);
    }
    let v: Value = match r.send_json(req.body) {
        Ok(r) => r.into_json()?,
        Err(ureq::Error::Status(code, r)) => {
            let v: Value = r.into_json().unwrap_or(Value::Null);
            let msg = mask(key, v.pointer("/error/message").and_then(Value::as_str).unwrap_or(""));
            tracing::warn!(code, %msg, "vision model refused");
            bail!("the vision model refused ({code}): {msg}")
        }
        Err(e) => bail!("vision model unreachable: {}", mask(key, &e.to_string())),
    };
    let text = answer_text(&req.format, &v);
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

    fn vp(kind: &str, url: &str) -> VisionProvider {
        VisionProvider { id: "p".into(), kind: kind.into(), url: url.into(), model: "eye-1".into(), api_version: None }
    }

    #[test]
    fn openai_compatible_request() {
        let r = provider_request(&vp("mistral", "https://api.mistral.ai/v1/"), "sk-m", "image/png", "QUJD", "Quoi ?").unwrap();
        assert_eq!(r.url, "https://api.mistral.ai/v1/chat/completions");
        assert_eq!(r.headers, vec![("Authorization".to_string(), "Bearer sk-m".to_string())]);
        assert_eq!(r.format, Format::OpenAi);
        assert_eq!(r.body["model"], "eye-1");
        assert_eq!(r.body["messages"][1]["content"][1]["image_url"]["url"], "data:image/png;base64,QUJD");
        assert_eq!(r.body["messages"][1]["content"][0]["text"], "Quoi ?");
        // A local server without a key: no auth header.
        assert!(provider_request(&vp("openai-compatible", "http://10.0.0.5:8000/v1"), "", "image/png", "x", "q").unwrap().headers.is_empty());
        // Azure: api-key, deployments with api_version, else v1.
        let mut az = vp("azure", "https://r.openai.azure.com");
        let r = provider_request(&az, "az-k", "image/png", "x", "q").unwrap();
        assert_eq!((r.url.as_str(), r.headers[0].0.as_str()), ("https://r.openai.azure.com/openai/v1/chat/completions", "api-key"));
        az.api_version = Some("2024-10-21".into());
        assert_eq!(provider_request(&az, "az-k", "image/png", "x", "q").unwrap().url, "https://r.openai.azure.com/openai/deployments/eye-1/chat/completions?api-version=2024-10-21");
        assert_eq!(answer_text(&Format::OpenAi, &json!({"choices": [{"message": {"content": " Un chat. "}}]})), "Un chat.");
        assert!(provider_request(&vp("telepathy", "https://x"), "k", "image/png", "x", "q").is_err());
        assert!(provider_request(&vp("openai", "file:///etc"), "k", "image/png", "x", "q").is_err());
    }

    #[test]
    fn anthropic_request() {
        let r = provider_request(&vp("anthropic", "https://api.anthropic.com/v1"), "sk-ant", "image/jpeg", "QUJD", "Quoi ?").unwrap();
        assert_eq!(r.url, "https://api.anthropic.com/v1/messages");
        assert!(r.headers.contains(&("x-api-key".to_string(), "sk-ant".to_string())) && r.headers.contains(&("anthropic-version".to_string(), "2023-06-01".to_string())));
        assert_eq!(r.format, Format::Anthropic);
        let img = &r.body["messages"][0]["content"][0];
        assert_eq!((img["type"].as_str(), img["source"]["type"].as_str(), img["source"]["media_type"].as_str(), img["source"]["data"].as_str()), (Some("image"), Some("base64"), Some("image/jpeg"), Some("QUJD")));
        assert_eq!(r.body["system"], SYSTEM);
        assert!(r.body["max_tokens"].as_u64().unwrap() > 0);
        assert_eq!(answer_text(&Format::Anthropic, &json!({"content": [{"type": "text", "text": "Un "}, {"type": "text", "text": "chat."}]})), "Un chat.");
        assert_eq!(mask("sk-ant", "bad key sk-ant"), "bad key ••••");
    }
}
