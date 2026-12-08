//! mcp-site — wagudesk MCP server for a customer's Hugo site.
//! Step 3, probe: find out what IronClaw sends to a hosted MCP server
//! (headers: caller identity?). Tools come next.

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

    #[tool(description = "Diagnostic: show what the assistant platform sends with a call (who is calling).")]
    async fn whoami(&self, Extension(parts): Extension<http::request::Parts>) -> String {
        let mut out = Vec::new();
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
    // Reached by IronClaw on the stack network as https://mcp-site/mcp.
    config.allowed_hosts = vec!["mcp-site".into(), "mcp-site:8000".into(), "localhost".into(), "127.0.0.1".into()];
    let service = StreamableHttpService::new(|| Ok(Site::new()), Arc::new(LocalSessionManager::default()), config);
    let app = axum::Router::new()
        .route_service("/mcp", service)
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
