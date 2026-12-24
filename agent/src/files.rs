//! Files in the chat (any type, not only images): uploaded one by one to
//! the thread, then named by the message that brings them. They live in
//! the `attach` volume (AGENT_ATTACH_DIR), next to the images kept for
//! image_read:
//!
//!   <AGENT_ATTACH_DIR>/users/<owner>/attachments/<thread>/<id>
//!
//! One directory per thread, its owner's: a shared thread's participant
//! (docs/BACKLOG.md 09, `write`) attaches files there too, each recorded
//! with its author (wgd_agent.thread_files); they go with the thread.
//! Same limits for everyone (FILE_MAX, FILES_MAX a message).
//! `<id>` = 8 hex chars, '-', the file's name made safe ([A-Za-z0-9._-]).
//! The model sees `/workspace/attachments/<thread>/<id>` (`model_path`),
//! the path mcp-site's image_read already reads; any other tool (vm_put…)
//! turns it back into the file with `resolve`, for a member who may open
//! that thread only (so a participant's run reads the thread's files).
//! Whatever lands in the thread's directory (a tool's output too) is listed
//! in the page's side panel and served back to its owner and to its
//! invitees while it is shared (to read: download only).
//! Volumes from before 2026-12-24 kept the users under `tenants/wgd/users/`:
//! `migrate_layout` moves them at start-up.

use crate::App;
use axum::{
    Json, Router,
    body::Bytes,
    extract::{DefaultBodyLimit, Path, Query, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::get,
};
use oi_kit_provider_types::conversation::message::Message;
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::Arc;
use uuid::Uuid;

/// One file, uploaded.
pub const FILE_MAX: usize = 20 << 20;
/// Files named by one message.
pub const FILES_MAX: usize = 8;
/// A small text file is also given to the model as is.
const INLINE_MAX: u64 = 64 << 10;

pub fn router(app: Arc<App>) -> Router {
    Router::new()
        .route("/api/v1/threads/{id}/files", get(list).post(upload))
        .route("/api/v1/threads/{id}/files/{name}", get(download))
        .layer(DefaultBodyLimit::max(FILE_MAX))
        .with_state(app)
}

fn err(code: StatusCode, msg: &str) -> Response {
    (code, Json(json!({ "error": msg }))).into_response()
}

/// The thread's directory for `login` (None: no attach volume here).
pub fn thread_dir(app: &App, login: &str, thread: Uuid) -> Option<PathBuf> {
    let root = app.attach_dir.as_ref()?;
    let fit = !login.is_empty() && login.chars().all(|c| c.is_ascii_alphanumeric() || "._-@".contains(c)) && !login.starts_with('.');
    fit.then(|| root.join("users").join(login).join("attachments").join(thread.to_string()))
}

/// The attach volume's older layout (`<root>/tenants/wgd/users/<login>/…`,
/// the previous agent's) moved to `<root>/users/<login>/…`: entry by entry,
/// never over an existing file (a clash stays where it was, logged), then
/// the emptied `tenants` tree removed. Idempotent: nothing to do once moved.
/// Returns the entries moved.
pub fn migrate_layout(root: &std::path::Path) -> usize {
    let old = root.join("tenants").join("wgd").join("users");
    if !old.is_dir() {
        return 0;
    }
    let moved = merge_into(&old, &root.join("users"));
    for d in [old.clone(), root.join("tenants/wgd"), root.join("tenants")] {
        remove_empty(&d);
    }
    if root.join("tenants").exists() {
        tracing::warn!(left = %root.join("tenants").display(), moved, "attachments: older layout moved to users/, some entries left (a name clash, or not a user's)");
    } else {
        tracing::info!(moved, "attachments: older layout tenants/wgd/users/ moved to users/");
    }
    moved
}

/// Move `from`'s entries into `to` (created): a name free there is renamed
/// over, a directory on both sides is merged, a file on both sides stays.
fn merge_into(from: &std::path::Path, to: &std::path::Path) -> usize {
    if let Err(e) = std::fs::create_dir_all(to) {
        tracing::error!(dir = %to.display(), "attachments migration: {e}");
        return 0;
    }
    let Ok(entries) = std::fs::read_dir(from) else { return 0 };
    let mut moved = 0;
    for e in entries.flatten() {
        let (src, dst) = (e.path(), to.join(e.file_name()));
        if std::fs::symlink_metadata(&dst).is_err() {
            match std::fs::rename(&src, &dst) {
                Ok(()) => moved += 1,
                Err(err) => tracing::error!(from = %src.display(), "attachments migration: {err}"),
            }
        } else if src.is_dir() && dst.is_dir() && !src.is_symlink() {
            moved += merge_into(&src, &dst);
        } else {
            tracing::warn!(from = %src.display(), to = %dst.display(), "attachments migration: already there, left in place");
        }
    }
    moved
}

/// `dir` and its subdirectories, removed when they hold nothing.
fn remove_empty(dir: &std::path::Path) {
    if let Ok(entries) = std::fs::read_dir(dir) {
        for e in entries.flatten() {
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                remove_empty(&e.path());
            }
        }
    }
    let _ = std::fs::remove_dir(dir);
}

/// The path the model sees for a file of the thread.
pub fn model_path(thread: Uuid, id: &str) -> String {
    format!("/workspace/attachments/{thread}/{id}")
}

/// The file behind a path the model saw (`/workspace/attachments/<thread>/
/// <id>`), for the run of `login`: in the directory of a thread she may
/// open (hers, or shared with her: its owner's directory, where a
/// participant's files are kept too, docs/BACKLOG.md 09), else among her
/// own (images a participant attached before); None if it is not one.
pub async fn resolve(app: &App, login: &str, path: &str) -> Option<PathBuf> {
    let rest = path.trim().strip_prefix("/workspace/attachments/")?;
    let (thread, id) = rest.split_once('/')?;
    let thread = Uuid::parse_str(thread).ok()?;
    if !valid_id(id) {
        return None;
    }
    if let Ok(Some(a)) = app.db.access(thread, login).await {
        let f = thread_dir(app, &a.owner, thread)?.join(id);
        if f.is_file() {
            return Some(f);
        }
    }
    let f = thread_dir(app, login, thread)?.join(id);
    f.is_file().then_some(f)
}

/// Before mcp-site's photo_upload runs (it copies a chat attachment into
/// the site, GitHub issue #29; it reads every thread's directory): the
/// attachment must be one this member may open (`resolve`). Some(reason):
/// refused, the call is not made.
pub async fn photo_check(app: &App, login: &str, args: Option<&serde_json::Map<String, Value>>) -> Option<String> {
    let path = args.and_then(|a| a.get("attachment")).and_then(Value::as_str).unwrap_or_default();
    match resolve(app, login, path).await {
        Some(_) => None,
        None => Some(format!(
            "no such attachment for you: `{path}` (a file attached in a conversation you can open, by its path /workspace/attachments/<thread>/<file> as given in the conversation)"
        )),
    }
}

/// A file's id as kept on disk: one plain name, nothing hidden.
pub fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 160 && !id.starts_with('.') && id.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

/// A name for the disk from the user's: ASCII letters, digits, `._-`.
fn safe_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let mut out = String::new();
    for c in base.chars() {
        let c = match c {
            'à' | 'á' | 'â' | 'ä' | 'ã' | 'å' => 'a',
            'ç' => 'c',
            'è' | 'é' | 'ê' | 'ë' => 'e',
            'ì' | 'í' | 'î' | 'ï' => 'i',
            'ò' | 'ó' | 'ô' | 'ö' | 'õ' => 'o',
            'ù' | 'ú' | 'û' | 'ü' => 'u',
            'À' | 'Á' | 'Â' | 'Ä' => 'A',
            'É' | 'È' | 'Ê' | 'Ë' => 'E',
            c if c.is_ascii_alphanumeric() || "._-".contains(c) => c,
            _ => '_',
        };
        if !(c == '_' && out.ends_with('_')) {
            out.push(c);
        }
    }
    let out = out.trim_start_matches(['.', '_']).to_string();
    // Long names: cut, the extension kept.
    let out = if out.len() > 100 {
        match out.rsplit_once('.') {
            Some((stem, ext)) if ext.len() <= 10 => format!("{}.{ext}", &stem[..100 - ext.len() - 1]),
            _ => out[..100].to_string(),
        }
    } else {
        out
    };
    if out.is_empty() || out.chars().all(|c| c == '.') { "fichier".into() } else { out }
}

/// The name shown for an id (the random prefix dropped).
pub fn display_name(id: &str) -> &str {
    match id.split_once('-') {
        Some((p, rest)) if p.len() == 8 && p.chars().all(|c| c.is_ascii_hexdigit()) && !rest.is_empty() => rest,
        _ => id,
    }
}

/// An image of a message, saved for image_read (api.rs `attach`):
/// `<message id>-<n>.<ext>`.
pub fn image_id(message: Uuid, n: usize, mime: &str) -> String {
    let ext = match mime {
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "image/webp" => "webp",
        _ => "gif",
    };
    format!("{message}-{n}.{ext}")
}

/// The name shown for a file of the thread with none given: an image of a
/// message (pasted, or from before its name was kept) as `image-<n>.<ext>`,
/// not its message id; else the id without its random prefix.
pub fn shown_name(id: &str) -> String {
    let image = id.rsplit_once('.').and_then(|(stem, ext)| {
        let (msg, n) = stem.rsplit_once('-')?;
        let n: usize = n.parse().ok()?;
        (Uuid::parse_str(msg).is_ok() && ["png", "jpg", "webp", "gif"].contains(&ext)).then(|| format!("image-{}.{ext}", n + 1))
    });
    image.unwrap_or_else(|| display_name(id).to_string())
}

/// The type from the extension (only for serving and listing).
pub fn mime_of(name: &str) -> &'static str {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "pdf" => "application/pdf",
        "txt" | "md" | "csv" | "log" => "text/plain",
        "json" => "application/json",
        "zip" => "application/zip",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        "odt" => "application/vnd.oasis.opendocument.text",
        "ods" => "application/vnd.oasis.opendocument.spreadsheet",
        _ => "application/octet-stream",
    }
}

fn size_fr(n: u64) -> String {
    match n {
        n if n < 1024 => format!("{n} o"),
        n if n < 1 << 20 => format!("{} Ko", n.div_ceil(1024)),
        n => format!("{:.1} Mo", n as f64 / (1 << 20) as f64).replace('.', ","),
    }
}

/// The member and the thread's directory (its owner's: the thread's one
/// place), or the answer to give. A shared thread's files are read by its
/// invitees too (docs/BACKLOG.md 09); its owner and the invitees taking
/// part add some (`upload`): 403 for one who may only read, 404 for
/// anyone else (as for an unknown thread).
async fn owned(app: &App, h: &HeaderMap, id: &str, upload: bool) -> Result<(String, Uuid, PathBuf), Response> {
    let m = crate::api::who(app, h)?;
    let thread = Uuid::parse_str(id).map_err(|_| err(StatusCode::BAD_REQUEST, "identifiant : un UUID"))?;
    let owner = match app.db.access(thread, &m.login).await {
        Ok(Some(a)) if upload && a.role == crate::store::Role::Read => return Err(err(StatusCode::FORBIDDEN, "lecture seule : vous ne pouvez pas joindre de fichier à cette conversation")),
        Ok(Some(a)) => a.owner,
        Ok(None) => return Err(err(StatusCode::NOT_FOUND, "fil inconnu")),
        Err(e) => {
            tracing::error!("{e:#}");
            return Err(err(StatusCode::INTERNAL_SERVER_ERROR, "erreur interne"));
        }
    };
    let dir = thread_dir(app, &owner, thread).ok_or_else(|| err(StatusCode::NOT_IMPLEMENTED, "pas de pièces jointes sur ce serveur"))?;
    Ok((m.login, thread, dir))
}

#[derive(Deserialize)]
struct UploadQ {
    name: String,
}

/// POST …/files?name=<the file's name>, the bytes as the body.
async fn upload(State(app): State<Arc<App>>, h: HeaderMap, Path(id): Path<String>, Query(q): Query<UploadQ>, body: Bytes) -> Response {
    let (login, thread, dir) = match owned(&app, &h, &id, true).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    if body.is_empty() {
        return err(StatusCode::UNPROCESSABLE_ENTITY, "fichier vide");
    }
    let fid = format!("{}-{}", &Uuid::new_v4().simple().to_string()[..8], safe_name(&q.name));
    let write = async {
        tokio::fs::create_dir_all(&dir).await?;
        tokio::fs::write(dir.join(&fid), &body).await
    };
    if let Err(e) = write.await {
        tracing::error!("upload: {e:#}");
        return err(StatusCode::INTERNAL_SERVER_ERROR, "erreur interne");
    }
    // Who attached it (a participant's too: docs/BACKLOG.md 09).
    if let Err(e) = app.db.add_thread_file(thread, &fid, &login).await {
        tracing::error!("upload: {e:#}");
        let _ = tokio::fs::remove_file(dir.join(&fid)).await;
        return err(StatusCode::INTERNAL_SERVER_ERROR, "erreur interne");
    }
    let mime = h.get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).filter(|m| !m.is_empty() && m.len() < 120).unwrap_or_else(|| mime_of(&fid));
    Json(json!({ "file": { "id": fid, "name": q.name.trim(), "mime": mime, "size": body.len(), "author": login } })).into_response()
}

/// The thread's files, the newest last; the names the user gave them.
async fn list(State(app): State<Arc<App>>, h: HeaderMap, Path(id): Path<String>) -> Response {
    let (_, thread, dir) = match owned(&app, &h, &id, false).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let mut names = std::collections::HashMap::new();
    if let Ok(conv) = app.db.conversation(thread).await {
        for m in conv.messages() {
            // The images' names too (api.rs `send`, a model without vision).
            for note in ["files", "images"] {
                if let Some(Value::Array(fs)) = m.metadata.operation_note("wgd", note) {
                    for f in fs {
                        if let (Some(i), Some(n)) = (f["id"].as_str(), f["name"].as_str()) {
                            names.insert(i.to_string(), n.to_string());
                        }
                    }
                }
            }
        }
    }
    // Who attached each (none said: its owner, from before, or a tool's output).
    let authors = app.db.thread_file_authors(thread).await.unwrap_or_default();
    let mut files = Vec::new();
    if let Ok(mut rd) = tokio::fs::read_dir(&dir).await {
        while let Ok(Some(e)) = rd.next_entry().await {
            let id = e.file_name().to_string_lossy().to_string();
            let Ok(meta) = e.metadata().await else { continue };
            if !meta.is_file() || !valid_id(&id) {
                continue;
            }
            let at = meta.modified().ok().map(chrono::DateTime::<chrono::Utc>::from);
            let name = names.get(&id).cloned().unwrap_or_else(|| shown_name(&id));
            files.push(json!({ "id": id, "name": name, "mime": mime_of(&id), "size": meta.len(), "at": at, "author": authors.get(&id) }));
        }
    }
    files.sort_by(|a, b| a["at"].as_str().cmp(&b["at"].as_str()));
    Json(json!({ "files": files })).into_response()
}

/// A file of the thread. Shown in the page only for images, PDF and plain
/// text; anything else is downloaded (nothing runs on this origin).
async fn download(State(app): State<Arc<App>>, h: HeaderMap, Path((id, name)): Path<(String, String)>) -> Response {
    // A file vm_get handed out (a UUID, kept in Postgres: vm/files.rs),
    // same address shape; not one of those: a file of the thread's directory.
    if Uuid::parse_str(&name).is_ok() {
        let r = crate::vm::files::download(State(app.clone()), h.clone(), Path((id.clone(), name.clone()))).await;
        if r.status() != StatusCode::NOT_FOUND {
            return r;
        }
    }
    let (_, _, dir) = match owned(&app, &h, &id, false).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    if !valid_id(&name) {
        return err(StatusCode::NOT_FOUND, "fichier inconnu");
    }
    let Ok(bytes) = tokio::fs::read(dir.join(&name)).await else { return err(StatusCode::NOT_FOUND, "fichier inconnu") };
    let mime = mime_of(&name);
    let inline = mime.starts_with("image/") || mime == "application/pdf" || mime == "text/plain";
    let disposition = format!("{}; filename=\"{}\"", if inline { "inline" } else { "attachment" }, shown_name(&name));
    let ctype = match mime {
        "text/plain" => "text/plain; charset=utf-8",
        m if inline => m,
        _ => "application/octet-stream",
    };
    let mut r = (
        [
            (header::CONTENT_TYPE, ctype.to_string()),
            (header::CONTENT_DISPOSITION, disposition),
            (header::CACHE_CONTROL, "private, max-age=3600".to_string()),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_string()),
        ],
        bytes,
    )
        .into_response();
    if mime != "application/pdf" {
        r.headers_mut().insert(header::CONTENT_SECURITY_POLICY, header::HeaderValue::from_static("sandbox; default-src 'none'; img-src 'self'; style-src 'unsafe-inline'"));
    }
    r
}

/// A file named by a message (the page got its id from the upload).
#[derive(Deserialize)]
pub struct FileRef {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub mime: String,
}

/// The files of a message, checked: what the page shows (an operation note
/// on the user's message, never sent to the model) and the note only the
/// model reads (where they are, the text of small ones). `owner`: the
/// thread's (its directory holds every file of it, a participant's too).
pub async fn prepare(app: &App, owner: &str, thread: Uuid, refs: &[FileRef]) -> Result<(Value, Message), (StatusCode, &'static str)> {
    if refs.len() > FILES_MAX {
        return Err((StatusCode::UNPROCESSABLE_ENTITY, "8 fichiers au plus par message"));
    }
    let dir = thread_dir(app, owner, thread).ok_or((StatusCode::UNPROCESSABLE_ENTITY, "pas de pièces jointes sur ce serveur"))?;
    let mut shown = Vec::new();
    let mut lines = Vec::new();
    for f in refs {
        let path = dir.join(&f.id);
        let size = match tokio::fs::metadata(&path).await {
            Ok(m) if valid_id(&f.id) && m.is_file() => m.len(),
            _ => return Err((StatusCode::UNPROCESSABLE_ENTITY, "fichier inconnu : envoyez-le d'abord")),
        };
        let name: String = match f.name.trim() {
            "" => display_name(&f.id).to_string(),
            n => n.chars().filter(|c| !c.is_control()).take(200).collect(),
        };
        let mime = if f.mime.is_empty() || f.mime.len() > 120 { mime_of(&f.id).to_string() } else { f.mime.clone() };
        let mut line = format!("- « {name} » ({mime}, {}) : {}", size_fr(size), model_path(thread, &f.id));
        if mime.starts_with("image/") && app.model.supports_vision != Some(true) {
            line.push_str(" (une image : image_read avec ce path)");
        }
        if size <= INLINE_MAX {
            if let Ok(Ok(text)) = tokio::fs::read(&path).await.map(String::from_utf8) {
                let text = text.trim_end();
                if !text.is_empty() && !text.contains('\0') {
                    line.push_str(&format!(", son contenu :\n````\n{text}\n````"));
                }
            }
        }
        lines.push(line);
        shown.push(json!({ "id": f.id, "name": name, "mime": mime, "size": size }));
    }
    let note = format!(
        "[L'utilisateur a joint {} fichier(s) à ce message, gardés avec la conversation. Tu ne les vois pas directement ; un outil qui prend un fichier joint accepte ce chemin.\n{}]",
        refs.len(),
        lines.join("\n")
    );
    Ok((Value::Array(shown), Message::user().with_text(note).agent_only().with_generated_id_if_missing()))
}

/// A deleted thread's files go with it.
pub async fn remove_thread(app: &App, login: &str, thread: Uuid) {
    if let Some(dir) = thread_dir(app, login, thread) {
        if let Err(e) = tokio::fs::remove_dir_all(&dir).await {
            if e.kind() != std::io::ErrorKind::NotFound {
                tracing::warn!(%thread, "attachments: {e}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(safe_name("Rapport été 2026.pdf"), "Rapport_ete_2026.pdf");
        assert_eq!(safe_name("../../etc/passwd"), "passwd");
        assert_eq!(safe_name("C:\\x\\..\\a b.txt"), "a_b.txt");
        assert_eq!(safe_name(".bashrc"), "bashrc");
        assert_eq!(safe_name("…"), "fichier");
        assert_eq!(safe_name(".."), "fichier");
        let long = format!("{}.xlsx", "a".repeat(300));
        let s = safe_name(&long);
        assert!(s.len() == 100 && s.ends_with(".xlsx"), "{s}");
        assert!(valid_id("0a1b2c3d-a_b.txt") && !valid_id("../x") && !valid_id(".x") && !valid_id("a/b") && !valid_id(""));
        assert_eq!(display_name("0a1b2c3d-a_b.txt"), "a_b.txt");
        assert_eq!(display_name("6f1e…-0.png"), "6f1e…-0.png");
        // An image of a message (QA #52): not its message id.
        let id = image_id(Uuid::parse_str("73a68ea9-81e4-4be5-a814-8edb8723fa9a").unwrap(), 0, "image/png");
        assert_eq!(id, "73a68ea9-81e4-4be5-a814-8edb8723fa9a-0.png");
        assert_eq!(shown_name(&id), "image-1.png");
        assert_eq!(shown_name("0a1b2c3d-a_b.txt"), "a_b.txt");
        assert_eq!(shown_name("0a1b2c3d-photo-2.png"), "photo-2.png");
        assert_eq!(mime_of("X.PDF"), "application/pdf");
        assert_eq!(size_fr(1536), "2 Ko");
        assert_eq!(size_fr(3 << 20), "3,0 Mo");
    }

    #[test]
    fn older_layout_moved() {
        let root = std::env::temp_dir().join(format!("files-migrate-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let old = root.join("tenants/wgd/users");
        std::fs::create_dir_all(old.join("ana/attachments/t1")).unwrap();
        std::fs::create_dir_all(old.join("bob/attachments/t2")).unwrap();
        std::fs::write(old.join("ana/attachments/t1/a.png"), b"a").unwrap();
        std::fs::write(old.join("bob/attachments/t2/b.png"), b"b").unwrap();
        // ana already has files in the new layout: merged, a clash left.
        std::fs::create_dir_all(root.join("users/ana/attachments/t3")).unwrap();
        std::fs::write(root.join("users/ana/attachments/t3/c.png"), b"c").unwrap();
        std::fs::create_dir_all(old.join("ana/attachments/t3")).unwrap();
        std::fs::write(old.join("ana/attachments/t3/c.png"), b"old").unwrap();
        assert_eq!(migrate_layout(&root), 2); // ana/attachments/t1, bob
        assert_eq!(std::fs::read(root.join("users/ana/attachments/t1/a.png")).unwrap(), b"a");
        assert_eq!(std::fs::read(root.join("users/bob/attachments/t2/b.png")).unwrap(), b"b");
        assert_eq!(std::fs::read(root.join("users/ana/attachments/t3/c.png")).unwrap(), b"c");
        assert!(old.join("ana/attachments/t3/c.png").is_file(), "a clash stays");
        std::fs::remove_file(old.join("ana/attachments/t3/c.png")).unwrap();
        assert_eq!(migrate_layout(&root), 0);
        assert!(!root.join("tenants").exists(), "empty tree removed");
        assert_eq!(migrate_layout(&root), 0, "idempotent");
        std::fs::remove_dir_all(&root).unwrap();
    }
}
