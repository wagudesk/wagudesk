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

use crate::llm::Endpoint;
use anyhow::{bail, Result};
use serde_json::{json, Value};
use std::time::Duration;

/// A 16x16 red PNG.
const RED_PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAABAAAAAQCAIAAACQkWg2AAAAFklEQVR42mO4KyhIEmIY1TCqYfhqAABd+f8BJaOHRAAAAABJRU5ErkJggg==";

/// What the check found.
pub struct Caps {
    pub vision: bool,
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

fn chat(e: &Endpoint, body: Value) -> Result<Value, Fail> {
    // A local model on a CPU can take its time.
    answer(
        ureq::post(&format!("{}/chat/completions", e.url))
            .set("Authorization", &format!("Bearer {}", e.key))
            .set("User-Agent", "wagudesk-wgd")
            .timeout(Duration::from_secs(180))
            .send_json(body),
    )
}

/// Checks the endpoint: an error says what is wrong and what to do.
pub fn check(e: &Endpoint) -> Result<Caps> {
    // 1. Reachable, key accepted, the model offered.
    let models = answer(ureq::get(&format!("{}/models", e.url)).set("Authorization", &format!("Bearer {}", e.key)).set("User-Agent", "wagudesk-wgd").timeout(Duration::from_secs(20)).call());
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
    let body = json!({
        "model": e.model,
        "messages": [
            {"role": "system", "content": "You are being tested by a program. Use the tool you are given."},
            {"role": "user", "content": "Call the function `ping` with word = \"wagudesk\". Do not write any text."}
        ],
        "tools": [{"type": "function", "function": {
            "name": "ping", "description": "Answers a connection test.",
            "parameters": {"type": "object", "properties": {"word": {"type": "string"}}, "required": ["word"]}
        }}],
        "max_tokens": 1024,
        "stream": false
    });
    const NO_TOOLS: &str = "wagudesk's assistant acts only through tools: choose a model that supports tool (function) calling, or turn it on in the server (vLLM: --enable-auto-tool-choice --tool-call-parser <parser>; llama.cpp server: --jinja; Ollama: a model tagged \"tools\")";
    match chat(e, body) {
        Err(Fail::Status(c @ (401 | 403), m)) => bail!("{}: chat/completions refused the key (HTTP {c}: {m})", e.url),
        Err(Fail::Status(404, m)) => bail!("{}: no chat/completions for {} here (HTTP 404: {m})", e.url, e.model),
        Err(f @ Fail::Unreachable(_)) => bail!("{}: chat/completions did not answer ({f})", e.url),
        Err(f) => bail!("the model {} cannot call tools on this endpoint ({f}). {NO_TOOLS}", e.model),
        Ok(v) => {
            let msg = v.pointer("/choices/0/message").cloned().unwrap_or(Value::Null);
            let called = msg.get("tool_calls").and_then(Value::as_array).is_some_and(|c| c.iter().any(|t| t.pointer("/function/name").and_then(Value::as_str) == Some("ping")));
            if !called {
                let text: String = msg.get("content").and_then(Value::as_str).unwrap_or("").chars().take(120).collect();
                bail!("the model {} answered in text instead of calling the test tool, so it cannot call tools here (its answer: {text:?}). {NO_TOOLS}", e.model);
            }
        }
    }
    // 3. Images: proven, or not used.
    let body = json!({
        "model": e.model,
        "messages": [{"role": "user", "content": [
            {"type": "text", "text": "What is the colour of this image? Answer with one word."},
            {"type": "image_url", "image_url": {"url": format!("data:image/png;base64,{RED_PNG}")}}
        ]}],
        "max_tokens": 1024,
        "stream": false
    });
    let vision = match chat(e, body) {
        Ok(v) => {
            let text = v.pointer("/choices/0/message/content").and_then(Value::as_str).unwrap_or("").to_lowercase();
            ["red", "rouge", "rojo", "rosso", "crimson", "scarlet"].iter().any(|w| text.contains(w))
        }
        Err(_) => false,
    };
    Ok(Caps { vision })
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
