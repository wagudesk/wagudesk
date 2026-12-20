//! The API's shape errors as its other errors (GitHub #54): axum's
//! rejections (broken JSON 400, a missing or mistyped field 422, not JSON
//! 415, too big 413) come as English plain text; under /api/ they become
//! `{"error": "<French>"}` with the same status. One layer for every
//! route (api.rs), so each handler keeps its `Json<T>` extractor; an
//! answer already in JSON (the handlers' own errors) is left as it is.

use axum::{
    Json,
    extract::Request,
    http::{StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Response},
};
use serde_json::json;

/// A rejection's text, read at most so far.
const TEXT_MAX: usize = 16 * 1024;

pub async fn layer(req: Request, next: Next) -> Response {
    let api = req.uri().path().starts_with("/api/");
    let res = next.run(req).await;
    let status = res.status();
    if !api || !matches!(status, StatusCode::BAD_REQUEST | StatusCode::PAYLOAD_TOO_LARGE | StatusCode::UNSUPPORTED_MEDIA_TYPE | StatusCode::UNPROCESSABLE_ENTITY) {
        return res;
    }
    let plain = res.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).is_none_or(|t| t.starts_with("text/plain"));
    if !plain {
        return res;
    }
    let (parts, body) = res.into_parts();
    let text = match axum::body::to_bytes(body, TEXT_MAX).await {
        Ok(b) => String::from_utf8_lossy(&b).into_owned(),
        Err(_) => String::new(),
    };
    let mut out = (status, Json(json!({ "error": french(status, &text) }))).into_response();
    // Keep what a route or a layer set (security headers…), but the body's.
    for (k, v) in parts.headers.iter() {
        if k != header::CONTENT_TYPE && k != header::CONTENT_LENGTH {
            out.headers_mut().insert(k.clone(), v.clone());
        }
    }
    out
}

/// A field's name between backticks in serde's text (`name`).
fn ticked(s: &str, after: &str) -> Option<String> {
    let rest = &s[s.find(after)? + after.len()..];
    let rest = rest.strip_prefix('`')?;
    Some(rest[..rest.find('`')?].to_string())
}

/// axum's rejection, said in French; a text that is not axum's (a
/// handler's own plain text) is kept.
fn french(status: StatusCode, text: &str) -> String {
    let t = text.trim();
    match status {
        StatusCode::PAYLOAD_TOO_LARGE => "requête trop grande".into(),
        StatusCode::UNSUPPORTED_MEDIA_TYPE => "le corps de la requête doit être du JSON (Content-Type: application/json)".into(),
        StatusCode::UNPROCESSABLE_ENTITY if t.starts_with("Failed to deserialize the JSON body") => {
            // "…target type: <path>: missing field `x` at line 1 column 2"
            let detail = t.split_once("target type: ").map(|(_, d)| d).unwrap_or(t);
            let (path, what) = match detail.split_once(": ") {
                Some((p, w)) if !p.contains(' ') && p != "." => (Some(p), w),
                _ => (None, detail),
            };
            let at = |f: String| match path {
                Some(p) => format!("{p}.{f}"),
                None => f,
            };
            if let Some(f) = ticked(what, "missing field ") {
                format!("champ manquant : « {} »", at(f))
            } else if let Some(f) = ticked(what, "unknown field ") {
                format!("champ inconnu : « {} »", at(f))
            } else if what.starts_with("invalid type") || what.starts_with("invalid value") || what.starts_with("invalid length") {
                match path {
                    Some(p) => format!("le champ « {p} » n'a pas le bon type"),
                    None => "le corps n'a pas la forme attendue (un objet JSON)".into(),
                }
            } else {
                "le JSON n'a pas la forme attendue".into()
            }
        }
        StatusCode::UNPROCESSABLE_ENTITY => if t.is_empty() { "requête refusée".into() } else { t.into() },
        _ if t.starts_with("Failed to parse the request body as JSON") => "le corps de la requête n'est pas un JSON valide".into(),
        _ if t.starts_with("Failed to buffer the request body") => "corps de la requête illisible".into(),
        _ if t.starts_with("Failed to deserialize query string") => "paramètres de l'adresse invalides".into(),
        _ if t.starts_with("Invalid URL") || t.starts_with("Wrong number of path arguments") => "adresse invalide".into(),
        _ if t.is_empty() => "requête mal formée".into(),
        _ => t.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejections_in_french() {
        let u = StatusCode::UNPROCESSABLE_ENTITY;
        assert_eq!(french(u, "Failed to deserialize the JSON body into the target type: missing field `text` at line 1 column 2"), "champ manquant : « text »");
        assert_eq!(french(u, "Failed to deserialize the JSON body into the target type: files[0]: missing field `path` at line 1 column 20"), "champ manquant : « files[0].path »");
        assert_eq!(french(u, "Failed to deserialize the JSON body into the target type: text: invalid type: integer `1`, expected a string at line 1 column 9"), "le champ « text » n'a pas le bon type");
        assert_eq!(french(u, "Failed to deserialize the JSON body into the target type: invalid type: string \"x\", expected struct T at line 1 column 3"), "le corps n'a pas la forme attendue (un objet JSON)");
        assert_eq!(french(StatusCode::BAD_REQUEST, "Failed to parse the request body as JSON: EOF while parsing an object at line 1 column 1"), "le corps de la requête n'est pas un JSON valide");
        assert_eq!(french(StatusCode::PAYLOAD_TOO_LARGE, "Failed to buffer the request body: length limit exceeded"), "requête trop grande");
        assert!(french(StatusCode::UNSUPPORTED_MEDIA_TYPE, "Expected request with `Content-Type: application/json`").contains("JSON"));
        // A handler's own text stays.
        assert_eq!(french(StatusCode::BAD_REQUEST, "identifiant : un UUID"), "identifiant : un UUID");
    }
}
