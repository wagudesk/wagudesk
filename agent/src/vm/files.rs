//! The files the assistant hands the user (vm_get): kept in Postgres with
//! their thread (wgd_agent.files, deleted with it), downloaded at
//! `/api/v1/threads/{id}/files/{file}` by the thread's owner only (signed
//! in by the gateway, like the API; anyone else: not found). Always a
//! download (octet-stream, attachment, sandboxed): a file from the VM never
//! runs as a page of this site.

use crate::App;
use axum::{
    Json,
    extract::{Path, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use serde_json::json;
use std::sync::Arc;
use uuid::Uuid;

fn not_found() -> Response {
    (StatusCode::NOT_FOUND, Json(json!({ "error": "fichier inconnu" }))).into_response()
}

/// `filename="…"` (ASCII stand-in) and `filename*=UTF-8''…` (RFC 6266).
fn disposition(name: &str) -> String {
    let ascii: String = name.chars().map(|c| if c.is_ascii_graphic() && c != '"' && c != '\\' || c == ' ' { c } else { '_' }).collect();
    let mut enc = String::new();
    for b in name.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            enc.push(b as char);
        } else {
            enc.push_str(&format!("%{b:02X}"));
        }
    }
    format!("attachment; filename=\"{ascii}\"; filename*=UTF-8''{enc}")
}

pub async fn download(State(app): State<Arc<App>>, headers: HeaderMap, Path((id, file)): Path<(String, String)>) -> Response {
    let m = match crate::api::who(&app, &headers) {
        Ok(m) => m,
        Err(r) => return r,
    };
    let (Ok(thread), Ok(file)) = (Uuid::parse_str(&id), Uuid::parse_str(&file)) else { return not_found() };
    match app.db.file(file, thread, &m.login).await {
        Ok(Some((name, data))) => {
            let mut r = data.into_response();
            let h = r.headers_mut();
            h.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/octet-stream"));
            if let Ok(v) = HeaderValue::from_str(&disposition(&name)) {
                h.insert(header::CONTENT_DISPOSITION, v);
            }
            h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
            h.insert(header::CACHE_CONTROL, HeaderValue::from_static("private, no-store"));
            h.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static("sandbox; default-src 'none'"));
            r
        }
        Ok(None) => not_found(),
        Err(e) => {
            tracing::error!("file: {e:#}");
            (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": "erreur interne" }))).into_response()
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn disposition() {
        assert_eq!(super::disposition("rapport été.pdf"), "attachment; filename=\"rapport _t_.pdf\"; filename*=UTF-8''rapport%20%C3%A9t%C3%A9.pdf");
        assert_eq!(super::disposition("a\"b"), "attachment; filename=\"a_b\"; filename*=UTF-8''a%22b");
    }
}
