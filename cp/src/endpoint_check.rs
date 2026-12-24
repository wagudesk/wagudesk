//! A team's own OpenAI-compatible endpoint, checked before it is kept
//! (`wgd byok <id> set-endpoint`, docs/BACKLOG.md 22, docs/SELF-HOSTING.md):
//! a hosted provider (Mistral, mammouth.ai…) or a model the team runs
//! itself (Ollama, vLLM, llama.cpp server, LiteLLM…).
//!
//! 1. `GET <url>/models` with the key: reachable, key accepted; when it
//!    lists models, the chosen one must be among them.
//! 2. A chat request with one tool (`ping`): the model must call it. The
//!    assistant acts only through tools, so a model that cannot is refused,
//!    with what to change on the server.
//! 3. A chat request with a small red image: "vision: yes" when the answer
//!    names the colour, else "no" (images then go nowhere: mcp-site's
//!    image_read says the model does not read them).
//!
//! Nothing else is ever tried: no other provider, no fallback.
//!
//! The same checks serve a team's registered providers (team_llm.rs), per
//! protocol (providers.rs): the models listed, a tool call, an image, and
//! for dictation a short WAV (`input_audio`).

use crate::llm::Endpoint;
use crate::providers::Protocol;
use anyhow::{bail, Result};
use base64::Engine;
use serde_json::{json, Value};
use std::time::Duration;

/// A 16x16 red PNG.
const RED_PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAABAAAAAQCAIAAACQkWg2AAAAFklEQVR42mO4KyhIEmIY1TCqYfhqAABd+f8BJaOHRAAAAABJRU5ErkJggg==";

/// What the check found.
pub struct Caps {
    pub vision: bool,
}

/// Where the checks go: a team's provider (team_llm.rs) or the own
/// endpoint of `wgd byok set-endpoint`. The key is only sent there.
pub struct Target<'a> {
    pub protocol: Protocol,
    /// The base URL (no trailing slash): `…/v1` (OpenAI, Anthropic), the
    /// resource (Azure).
    pub url: &'a str,
    /// "" for a local server without a key.
    pub key: &'a str,
    /// Azure: the deployments API with this version, else the v1 API.
    pub api_version: Option<&'a str>,
}

enum Fail {
    /// No answer at all (DNS, refused, timeout).
    Unreachable(String),
    /// An HTTP error: its status and the server's message.
    Status(u16, String),
}

impl std::fmt::Display for Fail {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Fail::Unreachable(e) => write!(f, "{e}"),
            Fail::Status(c, m) if m.is_empty() => write!(f, "HTTP {c}"),
            Fail::Status(c, m) => write!(f, "HTTP {c}: {m}"),
        }
    }
}

fn answer(r: Result<ureq::Response, ureq::Error>) -> Result<Value, Fail> {
    match r {
        Ok(resp) => Ok(resp.into_json().unwrap_or(Value::Null)),
        Err(ureq::Error::Status(code, resp)) => {
            let text = resp.into_string().unwrap_or_default();
            let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
            let msg = v.pointer("/error/message").or_else(|| v.get("error")).or_else(|| v.get("message")).and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| text.chars().take(200).collect());
            Err(Fail::Status(code, msg.trim().chars().take(300).collect()))
        }
        Err(e) => Err(Fail::Unreachable(e.to_string())),
    }
}

impl Target<'_> {
    /// A request with the provider's authentication.
    fn req(&self, method: &str, url: &str, secs: u64) -> ureq::Request {
        let r = ureq::request(method, url).set("User-Agent", "wagudesk-wgd").timeout(Duration::from_secs(secs));
        match self.protocol {
            Protocol::Anthropic => r.set("x-api-key", self.key).set("anthropic-version", "2023-06-01"),
            Protocol::Azure => r.set("api-key", self.key),
            Protocol::OpenAi if self.key.is_empty() => r,
            Protocol::OpenAi => r.set("Authorization", &format!("Bearer {}", self.key)),
        }
    }
    fn models_url(&self) -> String {
        match self.protocol {
            Protocol::OpenAi => format!("{}/models", self.url),
            Protocol::Anthropic => format!("{}/models?limit=1000", self.url),
            Protocol::Azure => format!("{}/openai/v1/models", self.url),
        }
    }
    fn chat_url(&self, model: &str) -> String {
        match (self.protocol, self.api_version) {
            (Protocol::OpenAi, _) => format!("{}/chat/completions", self.url),
            (Protocol::Anthropic, _) => format!("{}/messages", self.url),
            (Protocol::Azure, Some(v)) => format!("{}/openai/deployments/{model}/chat/completions?api-version={v}", self.url),
            (Protocol::Azure, None) => format!("{}/openai/v1/chat/completions", self.url),
        }
    }
    /// The chat endpoint's name, for the messages.
    fn chat_name(&self) -> &'static str {
        if self.protocol == Protocol::Anthropic { "messages" } else { "chat/completions" }
    }
    fn chat(&self, model: &str, body: Value) -> Result<Value, Fail> {
        // A local model on a CPU can take its time.
        answer(self.req("POST", &self.chat_url(model), 180).send_json(body))
    }
}

/// The models the provider lists (its raw entries), or None when it has no
/// listing (404, 405: e.g. some OpenAI-compatible gateways). A key refused
/// or no answer: an error that says so.
pub fn list_models(t: &Target) -> Result<Option<Vec<Value>>> {
    match answer(t.req("GET", &t.models_url(), 20).call()) {
        Err(Fail::Status(c @ (401 | 403), m)) => bail!("{}: the provider refused the key (HTTP {c}{}{m})", host_of(t.url), if m.is_empty() { "" } else { ": " }),
        Err(Fail::Status(404 | 405, _)) => Ok(None),
        Err(f) => bail!("{}: the provider cannot be reached ({f})", host_of(t.url)),
        Ok(v) => Ok(Some(v.get("data").or_else(|| v.get("models")).and_then(Value::as_array).cloned().unwrap_or_default())),
    }
}

const NO_TOOLS: &str = "wagudesk's assistant acts only through tools: choose a model that supports tool (function) calling, or turn it on in the server (vLLM: --enable-auto-tool-choice --tool-call-parser <parser>; llama.cpp server: --jinja; Ollama: a model tagged \"tools\")";

/// The model calls a test tool (`ping`): the assistant acts only through
/// tools, so a model that cannot is refused, with what to change.
pub fn check_tools(t: &Target, model: &str) -> Result<()> {
    let (sys, ask) = ("You are being tested by a program. Use the tool you are given.", "Call the function `ping` with word = \"wagudesk\". Do not write any text.");
    let schema = json!({"type": "object", "properties": {"word": {"type": "string"}}, "required": ["word"]});
    let body = match t.protocol {
        Protocol::Anthropic => json!({
            "model": model, "max_tokens": 1024, "system": sys,
            "messages": [{"role": "user", "content": ask}],
            "tools": [{"name": "ping", "description": "Answers a connection test.", "input_schema": schema}]
        }),
        _ => json!({
            "model": model,
            "messages": [{"role": "system", "content": sys}, {"role": "user", "content": ask}],
            "tools": [{"type": "function", "function": {"name": "ping", "description": "Answers a connection test.", "parameters": schema}}],
            "max_tokens": 1024,
            "stream": false
        }),
    };
    let (url, name) = (t.url, t.chat_name());
    match t.chat(model, body) {
        Err(Fail::Status(c @ (401 | 403), m)) => bail!("{url}: {name} refused the key (HTTP {c}: {m})"),
        Err(Fail::Status(404, m)) => bail!("{url}: no {name} for {model} here (HTTP 404: {m})"),
        Err(f @ Fail::Unreachable(_)) => bail!("{url}: {name} did not answer ({f})"),
        Err(f) => bail!("the model {model} cannot call tools on this endpoint ({f}). {NO_TOOLS}"),
        Ok(v) => {
            let (called, text) = match t.protocol {
                Protocol::Anthropic => {
                    let c = v.get("content").and_then(Value::as_array).cloned().unwrap_or_default();
                    let called = c.iter().any(|b| b.get("type").and_then(Value::as_str) == Some("tool_use") && b.get("name").and_then(Value::as_str) == Some("ping"));
                    (called, c.iter().filter_map(|b| b.get("text").and_then(Value::as_str)).collect::<String>())
                }
                _ => {
                    let msg = v.pointer("/choices/0/message").cloned().unwrap_or(Value::Null);
                    let called = msg.get("tool_calls").and_then(Value::as_array).is_some_and(|c| c.iter().any(|t| t.pointer("/function/name").and_then(Value::as_str) == Some("ping")));
                    (called, msg.get("content").and_then(Value::as_str).unwrap_or("").to_string())
                }
            };
            if !called {
                let text: String = text.chars().take(120).collect();
                bail!("the model {model} answered in text instead of calling the test tool, so it cannot call tools here (its answer: {text:?}). {NO_TOOLS}");
            }
            Ok(())
        }
    }
}

/// The model reads a small red image: proven, or not used.
pub fn check_vision(t: &Target, model: &str) -> bool {
    let ask = "What is the colour of this image? Answer with one word.";
    let body = match t.protocol {
        Protocol::Anthropic => json!({
            "model": model, "max_tokens": 1024,
            "messages": [{"role": "user", "content": [
                {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": RED_PNG}},
                {"type": "text", "text": ask}
            ]}]
        }),
        _ => json!({
            "model": model,
            "messages": [{"role": "user", "content": [
                {"type": "text", "text": ask},
                {"type": "image_url", "image_url": {"url": format!("data:image/png;base64,{RED_PNG}")}}
            ]}],
            "max_tokens": 1024,
            "stream": false
        }),
    };
    match t.chat(model, body) {
        Ok(v) => {
            let text = match t.protocol {
                Protocol::Anthropic => v.get("content").and_then(Value::as_array).map(|c| c.iter().filter_map(|b| b.get("text").and_then(Value::as_str)).collect::<String>()).unwrap_or_default(),
                _ => v.pointer("/choices/0/message/content").and_then(Value::as_str).unwrap_or("").to_string(),
            }
            .to_lowercase();
            ["red", "rouge", "rojo", "rosso", "crimson", "scarlet"].iter().any(|w| text.contains(w))
        }
        Err(_) => false,
    }
}

/// A quarter of a second of silence: 16 kHz mono 16-bit WAV (what the chat
/// page sends for dictation, agent/src/voice.rs).
fn silent_wav() -> Vec<u8> {
    let data = 16000 / 4 * 2;
    let mut w = Vec::with_capacity(44 + data);
    w.extend_from_slice(b"RIFF");
    w.extend_from_slice(&((36 + data) as u32).to_le_bytes());
    w.extend_from_slice(b"WAVEfmt ");
    w.extend_from_slice(&16u32.to_le_bytes());
    w.extend_from_slice(&1u16.to_le_bytes()); // PCM
    w.extend_from_slice(&1u16.to_le_bytes()); // mono
    w.extend_from_slice(&16000u32.to_le_bytes());
    w.extend_from_slice(&32000u32.to_le_bytes());
    w.extend_from_slice(&2u16.to_le_bytes());
    w.extend_from_slice(&16u16.to_le_bytes());
    w.extend_from_slice(b"data");
    w.extend_from_slice(&(data as u32).to_le_bytes());
    w.resize(44 + data, 0);
    w
}

/// The model takes audio as the dictation sends it (`input_audio`, WAV):
/// accepted, or not used. Silence proves the format, not the hearing.
/// Anthropic's Messages API takes no audio.
pub fn check_audio(t: &Target, model: &str) -> bool {
    if t.protocol == Protocol::Anthropic {
        return false;
    }
    let b64 = base64::engine::general_purpose::STANDARD.encode(silent_wav());
    let body = json!({
        "model": model,
        "messages": [{"role": "user", "content": [
            {"type": "text", "text": "Transcribe this recording. Answer with the transcription only (empty if nothing is audible)."},
            {"type": "input_audio", "input_audio": {"data": b64, "format": "wav"}}
        ]}],
        "max_tokens": 64,
        "stream": false
    });
    matches!(t.chat(model, body), Ok(v) if v.pointer("/choices/0/message").is_some())
}

/// Checks the endpoint: an error says what is wrong and what to do.
pub fn check(e: &Endpoint) -> Result<Caps> {
    let t = Target { protocol: Protocol::OpenAi, url: &e.url, key: &e.key, api_version: None };
    // 1. Reachable, key accepted, the model offered.
    let models = answer(t.req("GET", &t.models_url(), 20).call());
    match models {
        Err(Fail::Status(c @ (401 | 403), m)) => bail!("{}: the endpoint refused the key (HTTP {c}{}{m})", e.url, if m.is_empty() { "" } else { ": " }),
        Err(f) => bail!("{}: the endpoint refused the key or cannot be reached ({f})", e.url),
        Ok(v) => {
            let ids: Vec<&str> = v.get("data").or_else(|| v.get("models")).and_then(Value::as_array).map(|a| a.iter().filter_map(|m| m.get("id").or_else(|| m.get("name")).and_then(Value::as_str)).collect()).unwrap_or_default();
            if !ids.is_empty() && !ids.contains(&e.model.as_str()) {
                let some: Vec<&str> = ids.iter().take(12).copied().collect();
                bail!("{}: no model {} here (it offers: {}{})", e.url, e.model, some.join(", "), if ids.len() > some.len() { ", …" } else { "" });
            }
        }
    }
    // 2. Tool calls: the assistant cannot work without them.
    check_tools(&t, &e.model)?;
    // 3. Images: proven, or not used.
    Ok(Caps { vision: check_vision(&t, &e.model) })
}

/// `host[:port]` of a URL, for people (no scheme, user or path).
pub fn host_of(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let auth = rest.split(['/', '?', '#']).next().unwrap_or("");
    auth.rsplit_once('@').map_or(auth, |(_, h)| h).to_string()
}

/// Plain http is accepted only to a private address: loopback, RFC 1918,
/// CGNAT (Tailscale), IPv6 ULA, or an internal name (one label, .internal,
/// .local, .lan): a model the team runs next to wagudesk or over its VPN.
/// `rest` is the URL after "http://".
pub fn private_host(rest: &str) -> bool {
    let auth = rest.split(['/', '?', '#']).next().unwrap_or("");
    if auth.contains('@') {
        return false;
    }
    let host = if let Some(v6) = auth.strip_prefix('[') {
        v6.split(']').next().unwrap_or("")
    } else {
        auth.rsplit_once(':').map_or(auth, |(h, _)| h)
    };
    let host = host.to_ascii_lowercase();
    if host.is_empty() {
        return false;
    }
    if let Ok(ip) = host.parse::<std::net::IpAddr>() {
        return match ip {
            std::net::IpAddr::V4(v4) => {
                let o = v4.octets();
                v4.is_loopback() || v4.is_private() || (o[0] == 100 && (64..128).contains(&o[1]))
            }
            std::net::IpAddr::V6(v6) => v6.is_loopback() || (v6.segments()[0] & 0xfe00) == 0xfc00,
        };
    }
    let name_ok = host.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.');
    name_ok && (host == "localhost" || !host.contains('.') || [".internal", ".local", ".lan", ".localhost"].iter().any(|s| host.ends_with(s)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_hosts() {
        for ok in ["127.0.0.1:11434/v1", "10.1.2.3/v1", "192.168.1.20:8000/v1", "172.20.0.4/v1", "100.101.1.2:11434/v1", "[fd12::1]:8080/v1", "ollama:11434/v1", "gpu.internal/v1", "localhost:8080/v1"] {
            assert!(private_host(ok), "{ok}");
        }
        for no in ["api.mistral.ai/v1", "8.8.8.8/v1", "172.40.0.1/v1", "[2001:db8::1]/v1", "user@10.0.0.1/v1", "evil.example.com.internal.example/v1"] {
            assert!(!private_host(no), "{no}");
        }
        assert_eq!(host_of("https://api.mammouth.ai/v1"), "api.mammouth.ai");
        assert_eq!(host_of("http://10.0.0.5:11434/v1/"), "10.0.0.5:11434");
    }
}
