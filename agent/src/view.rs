//! oi-kit's messages as the API shows them: {id, role, created, parts}.
//! Parts: text, thinking, error, tool_call, tool_result, image (its bytes
//! at /api/v1/threads/{t}/messages/{id}/images/{n}), gate (a call waiting
//! for the user's yes, with its answer once given), file (one the user
//! attached: id, name, mime, size; its bytes at …/files/{id}).

use oi_kit_provider_types::conversation::Conversation;
use oi_kit_provider_types::conversation::message::{ActionRequiredData, Message, MessageContentBlock};
use oi_kit_provider_types::permission::Permission;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

/// The text of an MCP result's content (its "text" items).
fn texts(v: &Value) -> String {
    let mut out = Vec::new();
    if let Some(items) = v.pointer("/value/content").or_else(|| v.get("content")).and_then(Value::as_array) {
        for i in items {
            if let Some(t) = i.get("text").and_then(Value::as_str) {
                out.push(t.to_string());
            }
        }
    }
    out.join("\n")
}

pub fn parts(m: &Message) -> Vec<Value> {
    let mut out = Vec::new();
    let mut images = 0;
    for c in &m.content {
        match c {
            MessageContentBlock::Text(t) => out.push(json!({ "type": "text", "text": t.text })),
            MessageContentBlock::Thinking(t) => out.push(json!({ "type": "thinking", "text": t.thinking })),
            MessageContentBlock::Error(e) => out.push(json!({ "type": "error", "text": e.message })),
            MessageContentBlock::Image(i) => {
                out.push(json!({ "type": "image", "mime": i.mime_type, "n": images }));
                images += 1;
            }
            MessageContentBlock::ToolRequest(r) => {
                let call = r.tool_call.as_ref().ok();
                out.push(json!({
                    "type": "tool_call",
                    "id": r.id,
                    "name": call.map(|c| c.name.to_string()),
                    "args": call.and_then(|c| c.arguments.clone()),
                }));
            }
            MessageContentBlock::ToolResponse(r) => {
                let (ok, text) = match &r.tool_result {
                    Ok(res) => (res.is_error != Some(true), texts(&serde_json::to_value(res).unwrap_or(Value::Null))),
                    Err(e) => (false, e.message.to_string()),
                };
                out.push(json!({ "type": "tool_result", "id": r.id, "ok": ok, "text": text }));
            }
            MessageContentBlock::ActionRequired(a) => {
                if let ActionRequiredData::ToolConfirmation { id, tool_name, arguments, prompt } = &a.data {
                    out.push(json!({ "type": "gate", "id": id, "name": tool_name, "args": arguments, "prompt": prompt, "answer": Value::Null }));
                }
            }
            _ => {}
        }
    }
    // Files the user attached (files.rs), noted on their message.
    if let Some(Value::Array(files)) = m.metadata.operation_note("wgd", "files") {
        for f in files {
            out.push(json!({ "type": "file", "id": f["id"], "name": f["name"], "mime": f["mime"], "size": f["size"] }));
        }
    }
    out
}

/// None for what the user does not see (internal messages, empty ones).
pub fn message(m: &Message) -> Option<Value> {
    if !m.metadata.user_visible {
        return None;
    }
    let parts = parts(m);
    if parts.is_empty() {
        return None;
    }
    Some(json!({
        "id": m.id,
        "role": serde_json::to_value(&m.role).unwrap_or(Value::Null),
        "created": m.created,
        "parts": parts,
    }))
}

/// The user's answers to gates, by call id: "allow" or "deny".
pub fn answers(c: &Conversation) -> HashMap<String, &'static str> {
    let mut out = HashMap::new();
    for m in c.messages() {
        for b in &m.content {
            if let MessageContentBlock::ActionRequired(a) = b {
                if let ActionRequiredData::ToolConfirmationResponse { id, permission } = &a.data {
                    let v = if matches!(permission, Permission::AllowOnce | Permission::AlwaysAllow) { "allow" } else { "deny" };
                    out.insert(id.clone(), v);
                }
            }
        }
    }
    out
}

/// The whole thread as the user sees it, gates with their answers.
pub fn messages(c: &Conversation) -> Vec<Value> {
    let answers = answers(c);
    let closed = answered_calls(c);
    c.messages()
        .iter()
        .filter_map(message)
        .map(|mut m| {
            if let Some(parts) = m.get_mut("parts").and_then(Value::as_array_mut) {
                for p in parts.iter_mut().filter(|p| p["type"] == "gate") {
                    let id = p["id"].as_str().unwrap_or_default().to_string();
                    p["answer"] = match answers.get(&id) {
                        Some(a) => json!(a),
                        // Answered by writing instead (the call was closed).
                        None if closed.contains(&id) => json!("deny"),
                        None => Value::Null,
                    };
                }
            }
            m
        })
        .collect()
}

/// Tool calls that have their result.
fn answered_calls(c: &Conversation) -> HashSet<String> {
    let mut out = HashSet::new();
    for m in c.messages() {
        for b in &m.content {
            if let MessageContentBlock::ToolResponse(r) = b {
                out.insert(r.id.clone());
            }
        }
    }
    out
}

/// The gates still waiting for the user (asked, not answered, call open).
pub fn pending_gates(c: &Conversation) -> Vec<Value> {
    let answers = answers(c);
    let closed = answered_calls(c);
    let mut out = Vec::new();
    for m in c.messages() {
        for p in parts(m).into_iter().filter(|p| p["type"] == "gate") {
            let id = p["id"].as_str().unwrap_or_default();
            if !answers.contains_key(id) && !closed.contains(id) {
                out.push(p);
            }
        }
    }
    out
}
