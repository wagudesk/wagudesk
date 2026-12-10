//! The pages: ui/auth, built (SvelteKit, adapter-static) into AUTH_UI_DIR
//! (default /usr/share/wgd-auth/ui), read once at startup and served from
//! memory. Every page is the same shell (index.html): it asks api.rs for
//! its data. The shell carries its own CSP (meta tag, with the hashes of
//! SvelteKit's inline script: ui/auth/vite.config.js); the header adds
//! what a meta tag cannot say (frame-ancestors).

use axum::http::{HeaderValue, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use std::collections::HashMap;
use std::path::Path;

pub struct Web {
    files: HashMap<String, (&'static str, Vec<u8>)>,
    index: Option<Vec<u8>>,
}

fn kind(name: &str) -> &'static str {
    match name.rsplit_once('.').map(|(_, e)| e).unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json",
        "webmanifest" => "application/manifest+json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        "txt" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

fn walk(root: &Path, dir: &Path, out: &mut HashMap<String, (&'static str, Vec<u8>)>) -> std::io::Result<()> {
    for e in std::fs::read_dir(dir)? {
        let p = e?.path();
        if p.is_dir() {
            walk(root, &p, out)?;
        } else if let Ok(rel) = p.strip_prefix(root) {
            let key = format!("/{}", rel.to_string_lossy());
            out.insert(key.clone(), (kind(&key), std::fs::read(&p)?));
        }
    }
    Ok(())
}

impl Web {
    pub fn load(dir: &str) -> Web {
        let mut files = HashMap::new();
        if let Err(e) = walk(Path::new(dir), Path::new(dir), &mut files) {
            tracing::error!("pages: {dir}: {e} (no pages: only the API answers)");
        }
        let index = files.remove("/index.html").map(|(_, b)| b);
        tracing::info!("pages: {} file(s) from {dir}", files.len() + usize::from(index.is_some()));
        Web { files, index }
    }

    /// The page shell.
    pub fn shell(&self, status: StatusCode) -> Response {
        let Some(b) = &self.index else { return (StatusCode::SERVICE_UNAVAILABLE, "pages not installed").into_response() };
        let mut r = (status, b.clone()).into_response();
        let h = r.headers_mut();
        h.insert(header::CONTENT_TYPE, HeaderValue::from_static("text/html; charset=utf-8"));
        h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        h.insert("Content-Security-Policy", HeaderValue::from_static("frame-ancestors 'none'"));
        h.insert("Referrer-Policy", HeaderValue::from_static("no-referrer"));
        h.insert("X-Content-Type-Options", HeaderValue::from_static("nosniff"));
        r
    }

    /// A built file (scripts, styles, fonts, icons), else the shell with a
    /// 404 (the app shows its "not found").
    pub fn file(&self, uri: &Uri) -> Response {
        let Some((ct, b)) = self.files.get(uri.path()) else { return self.shell(StatusCode::NOT_FOUND) };
        let mut r = b.clone().into_response();
        let h = r.headers_mut();
        h.insert(header::CONTENT_TYPE, HeaderValue::from_static(ct));
        let cache = if uri.path().starts_with("/_app/immutable/") { "public, max-age=31536000, immutable" } else { "no-cache" };
        h.insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
        h.insert("X-Content-Type-Options", HeaderValue::from_static("nosniff"));
        r
    }
}
