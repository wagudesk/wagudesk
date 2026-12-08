//! mcp-site — wagudesk MCP server for a customer's Hugo site.
//!
//! Auth: every /mcp request needs `Authorization: Bearer <token>`; the
//! SHA-256 of the token must be in MCP_USERS_FILE (written by `wgd
//! connect-mcp`: [{sha256, login, email, role}], re-read on each request).
//! The matching user is the caller of the tools (who edits, who may publish).
//! Tools: whoami (diagnostic) so far; site tools come next.

use rmcp::{
    handler::server::{router::tool::ToolRouter, tool::Extension},
    model::{ServerCapabilities, ServerConfig},
    tool, tool_handler, tool_router,
    transport::streamable_http_server::{
        session::local::LocalSessionManager, StreamableHttpServerConfig, StreamableHttpService,
    },
    ServerHandler,
};
use std::sync::Arc;

use axum::{
    extract::Request,
    http::StatusCode,
    middleware::{self, Next},
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use sha2::{Digest, Sha256};

/// The authenticated caller, put in the request extensions by `auth`.
#[derive(Debug, Clone, Deserialize)]
pub struct Caller {
    pub login: String,
    pub email: String,
    pub role: String,
}

#[derive(Deserialize)]
struct UserRecord {
    sha256: String,
    #[serde(flatten)]
    caller: Caller,
}

fn users_file() -> String {
    std::env::var("MCP_USERS_FILE").unwrap_or_else(|_| "/etc/wgd/users.json".into())
}

/// Fail closed: no file, unreadable file or unknown token -> 401.
async fn auth(mut req: Request, next: Next) -> Response {
    let bearer = req
        .headers()
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::trim)
        .filter(|t| !t.is_empty());
    let Some(bearer) = bearer else {
        return (StatusCode::UNAUTHORIZED, "bearer required").into_response();
    };
    let digest = hex::encode(Sha256::digest(bearer.as_bytes()));
    let users: Vec<UserRecord> = match std::fs::read_to_string(users_file()) {
        Ok(s) => serde_json::from_str(&s).unwrap_or_default(),
        Err(_) => Vec::new(),
    };
    match users.into_iter().find(|u| u.sha256 == digest) {
        Some(u) => {
            req.extensions_mut().insert(u.caller);
            next.run(req).await
        }
        None => {
            tracing::warn!("rejected an unknown bearer");
            (StatusCode::UNAUTHORIZED, "unknown bearer").into_response()
        }
    }
}

#[derive(Debug, Clone)]
struct Site {
    #[allow(dead_code)]
    tool_router: ToolRouter<Self>,
}

#[tool_router]
impl Site {
    fn new() -> Self {
        Self { tool_router: Self::tool_router() }
    }

    #[tool(description = "Diagnostic: who is calling (login, role) and what the assistant platform sends.")]
    async fn whoami(&self, Extension(parts): Extension<http::request::Parts>) -> String {
        let mut out = Vec::new();
        match parts.extensions.get::<Caller>() {
            Some(c) => out.push(format!("caller: {} <{}> role={}", c.login, c.email, c.role)),
            None => out.push("caller: unknown".into()),
        }
        for (k, v) in parts.headers.iter() {
            let v = v.to_str().unwrap_or("<bin>");
            let shown = if k == "authorization" || k == "cookie" {
                format!("<redacted, {} bytes>", v.len())
            } else {
                v.to_string()
            };
            out.push(format!("{k}: {shown}"));
        }
        let s = out.join("\n");
        tracing::info!(target: "probe", "whoami headers:\n{s}");
        s
    }
}

#[tool_handler]
impl ServerHandler for Site {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
    }
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();
    let listen = std::env::var("LISTEN").unwrap_or_else(|_| "0.0.0.0:8000".into());
    let mut config = StreamableHttpServerConfig::default();
    // Host header: the public name through the edge (PUBLIC_HOSTS, comma
    // separated), or local names for tests.
    let mut hosts: Vec<String> = vec!["mcp-site".into(), "mcp-site:8000".into(), "localhost".into(), "127.0.0.1".into()];
    if let Ok(p) = std::env::var("PUBLIC_HOSTS") {
        hosts.extend(p.split(',').map(|h| h.trim().to_string()).filter(|h| !h.is_empty()));
    }
    config.allowed_hosts = hosts;
    let service = StreamableHttpService::new(|| Ok(Site::new()), Arc::new(LocalSessionManager::default()), config);
    let app = axum::Router::new()
        .route_service("/mcp", service)
        .layer(middleware::from_fn(auth))
        // After the layer: /health stays unauthenticated.
        .route("/health", axum::routing::get(|| async { "ok" }));
    let addr: std::net::SocketAddr = listen.parse()?;
    match (std::env::var("TLS_CERT"), std::env::var("TLS_KEY")) {
        (Ok(cert), Ok(key)) => {
            // ring: no aws-lc build deps (cmake/clang) in the alpine builder.
            #[allow(deprecated)]
            let _ = rustls::crypto::ring::default_provider().install_default();
            let tls = axum_server::tls_rustls::RustlsConfig::from_pem_file(cert, key).await?;
            tracing::info!("mcp-site listening on https://{addr}");
            axum_server::bind_rustls(addr, tls).serve(app.into_make_service()).await?;
        }
        _ => {
            tracing::info!("mcp-site listening on http://{addr} (no TLS_CERT/TLS_KEY)");
            axum_server::bind(addr).serve(app.into_make_service()).await?;
        }
    }
    Ok(())
}
