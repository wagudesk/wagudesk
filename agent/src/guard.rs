//! A tool that panics answers with an error (issue #40). rmcp runs each
//! request in its own task: a panic there sends no answer, and the chat
//! waited for the server's timeout (11 min for the built-in tools) with the
//! conversation "running". The agent's own MCP servers (builtin, memory,
//! code workspace, browser, connectors) call their tools through `call`.

use futures::FutureExt;
use rmcp::model::{CallToolResponse, CallToolResult, ContentBlock};
use rmcp::ErrorData;
use std::{future::Future, panic::AssertUnwindSafe};

/// The tool's answer, or an error result when it panicked.
pub async fn call<F>(tool: &str, f: F) -> Result<CallToolResponse, ErrorData>
where
    F: Future<Output = Result<CallToolResponse, ErrorData>>,
{
    match AssertUnwindSafe(f).catch_unwind().await {
        Ok(r) => r,
        Err(p) => {
            let why = p.downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| p.downcast_ref::<String>().cloned()).unwrap_or_default();
            tracing::error!(tool, panic = %why, "tool panicked");
            Ok(CallToolResult::error(vec![ContentBlock::text(format!("{tool}: an internal error in this tool (a bug, logged for the operators); try another way or tell the user"))]).into())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn panic_is_an_error_result() {
        let r = call("x", async {
            if true {
                panic!("start byte index 1 is not a char boundary");
            }
            Ok(CallToolResult::success(vec![]).into())
        })
        .await
        .unwrap();
        let CallToolResponse::Complete(r) = r else { panic!("not complete") };
        assert_eq!(r.is_error, Some(true));
        assert!(format!("{:?}", r.content).contains("x: an internal error"));
        let ok = call("y", async { Ok(CallToolResult::success(vec![ContentBlock::text("fine")]).into()) }).await.unwrap();
        assert!(matches!(ok, CallToolResponse::Complete(r) if r.is_error != Some(true)));
    }
}
