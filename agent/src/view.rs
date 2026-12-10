//! oi-kit's messages as the API shows them: {id, role, created, parts}.

use oi_kit_provider_types::conversation::message::{Message, MessageContentBlock};
use serde_json::{Value, json};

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
    for c in &m.content {
        match c {
            MessageContentBlock::Text(t) => out.push(json!({ "type": "text", "text": t.text })),
            MessageContentBlock::Thinking(t) => out.push(json!({ "type": "thinking", "text": t.thinking })),
            MessageContentBlock::Error(e) => out.push(json!({ "type": "error", "text": e.message })),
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
                let v = serde_json::to_value(&r.tool_result).unwrap_or(Value::Null);
                out.push(json!({ "type": "tool_result", "id": r.id, "ok": r.tool_result.is_ok(), "text": texts(&v) }));
            }
            _ => {}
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
