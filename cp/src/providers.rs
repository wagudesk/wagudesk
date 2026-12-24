//! The AI providers a team may register (docs/developers/llm-providers.md):
//! for each kind, its label, protocol, default base URL (or template), how
//! it authenticates, and known capability hints for its models. The checks
//! themselves are in endpoint_check.rs; the team's configuration in
//! team_llm.rs.

use serde_json::{json, Value};

/// How the provider is spoken to.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Protocol {
    /// OpenAI chat completions (`/chat/completions`, `/models`, Bearer).
    OpenAi,
    /// Anthropic Messages (`/messages`, `/models`, `x-api-key`).
    Anthropic,
    /// Azure OpenAI: header `api-key`; the resource URL; with
    /// `api_version`, `/openai/deployments/<model>/…?api-version=`, else
    /// the v1 API (`/openai/v1/…`, OpenAI-compatible).
    Azure,
}

impl Protocol {
    pub fn as_str(self) -> &'static str {
        match self {
            Protocol::OpenAi => "openai",
            Protocol::Anthropic => "anthropic",
            Protocol::Azure => "azure",
        }
    }
}

pub struct Preset {
    pub kind: &'static str,
    pub label: &'static str,
    pub protocol: Protocol,
    /// The base URL; "" when the team gives it (`url`). `{region}`: from
    /// `region` (Bedrock).
    pub base_url: &'static str,
    /// What `url` looks like when it must be given (shown as a placeholder).
    pub url_hint: &'static str,
    pub needs_url: bool,
    pub needs_region: bool,
    /// Azure: `api_version` may be given (else the v1 API).
    pub api_version: bool,
    /// A key is required (a local OpenAI-compatible server may need none).
    pub needs_key: bool,
    /// Where to make a key, for people.
    pub key_url: &'static str,
    /// One line for the page (French, like the pages).
    pub note: &'static str,
}

pub const PRESETS: &[Preset] = &[
    Preset { kind: "openrouter", label: "OpenRouter", protocol: Protocol::OpenAi, base_url: "https://openrouter.ai/api/v1", url_hint: "", needs_url: false, needs_region: false, api_version: false, needs_key: true, key_url: "https://openrouter.ai/settings/keys", note: "Des centaines de modèles avec une seule clé." },
    Preset { kind: "openai", label: "OpenAI", protocol: Protocol::OpenAi, base_url: "https://api.openai.com/v1", url_hint: "", needs_url: false, needs_region: false, api_version: false, needs_key: true, key_url: "https://platform.openai.com/api-keys", note: "GPT, avec images et audio selon le modèle." },
    Preset { kind: "anthropic", label: "Anthropic", protocol: Protocol::Anthropic, base_url: "https://api.anthropic.com/v1", url_hint: "", needs_url: false, needs_region: false, api_version: false, needs_key: true, key_url: "https://console.anthropic.com/settings/keys", note: "Claude, par l'API Messages d'Anthropic." },
    Preset { kind: "gemini", label: "Google Gemini", protocol: Protocol::OpenAi, base_url: "https://generativelanguage.googleapis.com/v1beta/openai", url_hint: "", needs_url: false, needs_region: false, api_version: false, needs_key: true, key_url: "https://aistudio.google.com/apikey", note: "Gemini : outils, images et audio." },
    Preset { kind: "mistral", label: "Mistral", protocol: Protocol::OpenAi, base_url: "https://api.mistral.ai/v1", url_hint: "", needs_url: false, needs_region: false, api_version: false, needs_key: true, key_url: "https://console.mistral.ai/api-keys", note: "Modèles européens (France)." },
    Preset { kind: "infomaniak", label: "Infomaniak AI", protocol: Protocol::OpenAi, base_url: "", url_hint: "https://api.infomaniak.com/1/ai/<id du produit>/openai", needs_url: true, needs_region: false, api_version: false, needs_key: true, key_url: "https://manager.infomaniak.com/v3/ng/accounts/token/list", note: "Hébergé en Suisse ; l'adresse contient l'identifiant de votre produit IA." },
    Preset { kind: "groq", label: "Groq", protocol: Protocol::OpenAi, base_url: "https://api.groq.com/openai/v1", url_hint: "", needs_url: false, needs_region: false, api_version: false, needs_key: true, key_url: "https://console.groq.com/keys", note: "Modèles ouverts, très rapides." },
    Preset { kind: "mammouth", label: "mammouth.ai", protocol: Protocol::OpenAi, base_url: "https://api.mammouth.ai/v1", url_hint: "", needs_url: false, needs_region: false, api_version: false, needs_key: true, key_url: "https://mammouth.ai/app/account/settings/api", note: "Plusieurs fournisseurs avec un abonnement." },
    Preset { kind: "azure", label: "Azure OpenAI", protocol: Protocol::Azure, base_url: "", url_hint: "https://<ressource>.openai.azure.com", needs_url: true, needs_region: false, api_version: true, needs_key: true, key_url: "https://portal.azure.com/", note: "Votre ressource Azure ; le modèle est le nom du déploiement." },
    Preset { kind: "bedrock", label: "AWS Bedrock", protocol: Protocol::OpenAi, base_url: "https://bedrock-runtime.{region}.amazonaws.com/openai/v1", url_hint: "", needs_url: false, needs_region: true, api_version: false, needs_key: true, key_url: "https://console.aws.amazon.com/bedrock/home#/api-keys", note: "Son point d'accès compatible OpenAI, avec une clé d'API Bedrock." },
    Preset { kind: "openai-compatible", label: "Compatible OpenAI", protocol: Protocol::OpenAi, base_url: "", url_hint: "https://…/v1 (ou http://10.x.x.x:11434/v1)", needs_url: true, needs_region: false, api_version: false, needs_key: false, key_url: "", note: "vLLM, LiteLLM, Ollama, llama.cpp… : n'importe quel serveur compatible OpenAI." },
];

pub fn preset(kind: &str) -> Option<&'static Preset> {
    PRESETS.iter().find(|p| p.kind == kind)
}

pub fn kinds() -> String {
    PRESETS.iter().map(|p| p.kind).collect::<Vec<_>>().join(", ")
}

/// The presets for the pages (no secret in them).
pub fn presets_json() -> Value {
    Value::Array(
        PRESETS
            .iter()
            .map(|p| {
                json!({ "kind": p.kind, "label": p.label, "protocol": p.protocol.as_str(), "url": p.base_url, "url_hint": p.url_hint,
                        "needs_url": p.needs_url, "needs_region": p.needs_region, "api_version": p.api_version, "needs_key": p.needs_key,
                        "key_url": p.key_url, "note": p.note })
            })
            .collect(),
    )
}

/// What a model can do, as far as known (None: unknown).
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Caps {
    pub tools: Option<bool>,
    pub vision: Option<bool>,
    pub audio: Option<bool>,
}

impl Caps {
    pub fn json(&self) -> Value {
        json!({ "tools": self.tools, "vision": self.vision, "audio": self.audio })
    }
}

/// A model listed by the provider: its id, and whether it is a chat model
/// at all (embeddings, speech, images are left out of the pickers).
pub fn model_id(kind: &str, entry: &Value) -> Option<String> {
    let id = entry.get("id").or_else(|| entry.get("name")).and_then(Value::as_str)?.trim();
    // Gemini lists "models/gemini-…"; its chat takes the short name.
    let id = if kind == "gemini" { id.strip_prefix("models/").unwrap_or(id) } else { id };
    if id.is_empty() || id.len() > 200 || id.contains(char::is_whitespace) {
        return None;
    }
    let l = id.to_ascii_lowercase();
    let not_chat = ["embed", "whisper", "tts", "dall-e", "moderation", "rerank", "imagen", "transcribe", "-search-", "davinci", "babbage"];
    if not_chat.iter().any(|w| l.contains(w)) {
        return None;
    }
    Some(id.to_string())
}

/// Known capabilities of a listed model: what the listing says (OpenRouter:
/// supported_parameters and input modalities; Mistral: capabilities), else
/// by its family's name. Hints for the badges; the test decides.
pub fn hints(kind: &str, id: &str, entry: &Value) -> Caps {
    let mut c = Caps::default();
    // OpenRouter.
    if let Some(p) = entry.get("supported_parameters").and_then(Value::as_array) {
        c.tools = Some(p.iter().any(|x| x.as_str() == Some("tools")));
    }
    if let Some(m) = entry.pointer("/architecture/input_modalities").and_then(Value::as_array) {
        c.vision = Some(m.iter().any(|x| x.as_str() == Some("image")));
        c.audio = Some(m.iter().any(|x| x.as_str() == Some("audio")));
    }
    // Mistral.
    if let Some(cap) = entry.get("capabilities").and_then(Value::as_object) {
        let b = |k: &str| cap.get(k).and_then(Value::as_bool);
        c.tools = c.tools.or(b("function_calling"));
        c.vision = c.vision.or(b("vision"));
        c.audio = c.audio.or(b("audio"));
    }
    let l = id.to_ascii_lowercase();
    let has = |w: &[&str]| w.iter().any(|x| l.contains(x));
    let family = if kind == "anthropic" || has(&["claude"]) {
        Caps { tools: Some(true), vision: Some(true), audio: Some(false) }
    } else if has(&["gemini"]) {
        Caps { tools: Some(true), vision: Some(true), audio: Some(true) }
    } else if has(&["gpt-4o-audio", "gpt-audio", "voxtral"]) {
        Caps { tools: None, vision: None, audio: Some(true) }
    } else if has(&["gpt-4o", "gpt-4.1", "gpt-5", "o3", "o4-"]) {
        Caps { tools: Some(true), vision: Some(true), audio: Some(false) }
    } else if has(&["pixtral", "-vl", "vision", "llava", "mistral-medium", "mistral-small"]) {
        Caps { tools: None, vision: Some(true), audio: None }
    } else {
        Caps::default()
    };
    Caps { tools: c.tools.or(family.tools), vision: c.vision.or(family.vision), audio: c.audio.or(family.audio) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets() {
        // Every kind of the design, once, and OpenAI-compatible needs no key.
        for k in ["openrouter", "openai", "anthropic", "gemini", "mistral", "infomaniak", "groq", "mammouth", "azure", "bedrock", "openai-compatible"] {
            assert!(preset(k).is_some(), "{k}");
        }
        assert_eq!(PRESETS.len(), 11);
        assert_eq!(preset("anthropic").unwrap().protocol, Protocol::Anthropic);
        assert_eq!(preset("azure").unwrap().protocol, Protocol::Azure);
        assert!(!preset("openai-compatible").unwrap().needs_key && preset("openai-compatible").unwrap().needs_url);
        assert!(preset("bedrock").unwrap().base_url.contains("{region}"));
        assert!(preset("nope").is_none());
        let j = presets_json();
        assert_eq!(j[2]["protocol"], "anthropic");
    }

    #[test]
    fn models_and_hints() {
        assert_eq!(model_id("gemini", &json!({"id": "models/gemini-2.5-flash"})).as_deref(), Some("gemini-2.5-flash"));
        assert_eq!(model_id("openai", &json!({"id": "text-embedding-3-small"})), None);
        assert_eq!(model_id("openai", &json!({"id": "whisper-1"})), None);
        assert_eq!(model_id("openai-compatible", &json!({"name": "qwen3:14b"})).as_deref(), Some("qwen3:14b"));
        let or = json!({"id": "x/y", "supported_parameters": ["tools", "temperature"], "architecture": {"input_modalities": ["text", "image"]}});
        assert_eq!(hints("openrouter", "x/y", &or), Caps { tools: Some(true), vision: Some(true), audio: Some(false) });
        let mi = json!({"id": "pixtral-large-latest", "capabilities": {"function_calling": true, "vision": true}});
        assert_eq!(hints("mistral", "pixtral-large-latest", &mi), Caps { tools: Some(true), vision: Some(true), audio: None });
        assert_eq!(hints("anthropic", "claude-sonnet-5", &json!({})).tools, Some(true));
        assert_eq!(hints("openai-compatible", "qwen3:14b", &json!({})), Caps::default());
        // The listing wins over the name.
        let or2 = json!({"supported_parameters": ["temperature"]});
        assert_eq!(hints("openrouter", "anthropic/claude-x", &or2).tools, Some(false));
    }
}
