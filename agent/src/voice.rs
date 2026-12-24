//! Dictation (docs/BACKLOG.md 20): a voice note recorded in the chat page
//! (or an audio file picked there) comes here as a WAV the page made
//! (16 kHz mono), goes to an audio model through the team's own LLM key
//! (LLM_BASE_URL + LLM_API_KEY: on its monthly credit, as the chat), and
//! the text comes back to the page's input field, to be read, corrected
//! and sent by hand as any message. Nothing is sent to the conversation
//! from here, and the audio is kept nowhere: it lives in this request
//! only (no file, no database row, not in the logs).
//!
//! Off unless AGENT_VOICE=on (customer.toml [modules] voice, set by wgd):
//! it costs credit. AGENT_VOICE_MODEL: the model (default MODEL, an
//! OpenRouter model that reads audio; a team's own endpoint: its model).
//! With the team's own providers (providers.rs): the dictation usage's
//! provider and model, and the module on; no dictation usage: off.
//!
//! A dictated message is a message like any other: it never answers a
//! gate (a sensitive action waits for the button; a message refuses it).

use crate::App;
use crate::api::who;
use axum::{
    Json, Router,
    body::Bytes,
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::post,
};
use base64::Engine;
use serde_json::{Value, json};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

/// The default model: Gemini Flash-Lite reads audio and is the cheapest
/// Google model on OpenRouter (about 0.30 $ per million audio tokens: a
/// minute of speech costs well under a cent).
pub const MODEL: &str = "google/gemini-3.5-flash-lite";
/// A note, as the page sends it: 16 kHz mono 16-bit WAV, 5 minutes at
/// most (about 9.6 MB), with room for the header.
pub const AUDIO_MAX: usize = 10 << 20;
/// Transcriptions at once on this server (each holds its audio in memory).
const AT_ONCE: usize = 4;

struct Voice {
    /// The chat completions URL.
    url: String,
    /// The auth header (name, value; an empty value: none).
    auth: (String, String),
    model: String,
    http: reqwest::Client,
    slots: tokio::sync::Semaphore,
}

static VOICE: OnceLock<Option<Voice>> = OnceLock::new();

fn voice() -> Option<&'static Voice> {
    VOICE
        .get_or_init(|| {
            let on = std::env::var("AGENT_VOICE").ok().is_some_and(|v| matches!(v.trim(), "on" | "1" | "true" | "yes"));
            if !on {
                return None;
            }
            let http = reqwest::Client::builder().timeout(Duration::from_secs(120)).redirect(reqwest::redirect::Policy::none()).build().ok()?;
            // The team's own providers (providers.rs): the dictation usage
            // only; empty, or on a provider without audio (Anthropic): off.
            if let Some(t) = crate::providers::team() {
                let Some((p, model)) = t.usable(&t.usage.dictation) else {
                    tracing::info!("dictation off: the team has no dictation usage");
                    return None;
                };
                let Some(e) = t.endpoint(&p, &model) else {
                    tracing::warn!(provider = p, "dictation off: this provider's kind reads no audio");
                    return None;
                };
                tracing::info!(provider = p, model, "dictation on");
                return Some(Voice { url: e.url, auth: e.header, model, http, slots: tokio::sync::Semaphore::new(AT_ONCE) });
            }
            let key = std::env::var("LLM_API_KEY").ok().filter(|k| !k.trim().is_empty())?;
            let base = std::env::var("LLM_BASE_URL").ok().filter(|s| !s.trim().is_empty()).unwrap_or_else(|| "https://openrouter.ai/api/v1".into());
            let model = std::env::var("AGENT_VOICE_MODEL").ok().map(|m| m.trim().to_string()).filter(|m| !m.is_empty()).unwrap_or_else(|| MODEL.into());
            tracing::info!(model, "dictation on");
            Some(Voice { url: format!("{}/chat/completions", base.trim_end_matches('/')), auth: ("Authorization".into(), format!("Bearer {key}")), model, http, slots: tokio::sync::Semaphore::new(AT_ONCE) })
        })
        .as_ref()
}

/// Whether the chat page offers dictation.
pub fn on() -> bool {
    voice().is_some()
}

pub fn router(app: Arc<App>) -> Router {
    Router::new().route("/api/v1/voice/transcribe", post(transcribe)).layer(DefaultBodyLimit::max(AUDIO_MAX)).with_state(app)
}

fn err(code: StatusCode, msg: &str) -> Response {
    (code, Json(json!({ "error": msg }))).into_response()
}

/// A RIFF/WAVE file (what the page makes), else refused before the model.
fn is_wav(b: &[u8]) -> bool {
    b.len() > 44 && &b[0..4] == b"RIFF" && &b[8..12] == b"WAVE"
}

const ASK: &str = "Transcris exactement ce qui est dit dans cet enregistrement, dans la langue parlée, avec la ponctuation. Réponds seulement par la transcription, sans commentaire. Si rien n'est audible, réponds par une chaîne vide.";

/// POST a WAV (audio/wav): `{text}`, the transcription, for the page's
/// input field only.
async fn transcribe(State(app): State<Arc<App>>, h: HeaderMap, body: Bytes) -> Response {
    let m = match who(&app, &h) {
        Ok(m) => m,
        Err(r) => return r,
    };
    let Some(v) = voice() else { return err(StatusCode::NOT_FOUND, "dictée non activée pour l'équipe") };
    let ct = h.get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("");
    if !matches!(ct.split(';').next().unwrap_or("").trim(), "audio/wav" | "audio/x-wav" | "audio/wave") || !is_wav(&body) {
        return err(StatusCode::UNSUPPORTED_MEDIA_TYPE, "un enregistrement WAV attendu");
    }
    let Ok(_slot) = v.slots.try_acquire() else { return err(StatusCode::TOO_MANY_REQUESTS, "trop de dictées en cours, réessayez dans un instant") };
    let t = Instant::now();
    let req = json!({
        "model": v.model,
        "messages": [{ "role": "user", "content": [
            { "type": "text", "text": ASK },
            { "type": "input_audio", "input_audio": { "data": base64::engine::general_purpose::STANDARD.encode(&body), "format": "wav" } }
        ]}],
        "temperature": 0,
    });
    let mut post = v.http.post(&v.url).json(&req);
    if !v.auth.1.is_empty() {
        post = post.header(v.auth.0.as_str(), v.auth.1.as_str());
    }
    let res = post.send().await;
    drop(req);
    let out: Result<String, String> = match res {
        Ok(r) if r.status().is_success() => match r.json::<Value>().await {
            Ok(j) => Ok(j.pointer("/choices/0/message/content").and_then(Value::as_str).unwrap_or("").trim().to_string()),
            Err(e) => Err(format!("unreadable answer: {e}")),
        },
        Ok(r) => {
            let code = r.status().as_u16();
            let j: Value = r.json().await.unwrap_or(Value::Null);
            Err(format!("{code} {}", j.pointer("/error/message").and_then(Value::as_str).unwrap_or("")))
        }
        Err(e) => Err(format!("unreachable: {e}")),
    };
    // What was sent and how long it took; never the audio nor the text.
    match out {
        Ok(text) => {
            tracing::info!(login = m.login, bytes = body.len(), ms = t.elapsed().as_millis() as u64, chars = text.chars().count(), "dictation");
            Json(json!({ "text": text })).into_response()
        }
        Err(e) => {
            // A provider may echo the key back in its error: masked.
            let e = crate::providers::mask_with(std::iter::once(v.auth.1.trim_start_matches("Bearer ")), &e);
            tracing::warn!(login = m.login, bytes = body.len(), "dictation failed: {e}");
            err(StatusCode::BAD_GATEWAY, "la transcription a échoué, réessayez ou écrivez le message")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wav_only() {
        let mut w = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
        w.resize(64, 0);
        assert!(is_wav(&w));
        assert!(!is_wav(b"RIFF\0\0\0\0WAVE"));
        let mut ogg = b"OggS".to_vec();
        ogg.resize(64, 0);
        assert!(!is_wav(&ogg));
    }
}
