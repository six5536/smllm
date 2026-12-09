//! `smllm mcp`: the stdio MCP server with the one `smllm` tool (D3, MCP-1,
//! AGT-4).

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex, PoisonError},
};

use rmcp::{
    ErrorData, RoleServer, ServerHandler, ServiceExt as _,
    model::{
        CacheScope, CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock,
        Implementation, ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig,
        Tool,
    },
    service::RequestContext,
};
use serde_json::{Map, Value};
use smllm_core::{AGENT_RULES, ParamValue};

use crate::{
    cache::ConfigCache,
    error::{Error, Result},
    output::EXIT_OK,
    paths,
    runtime::Runtime,
};

/// The tool's name, from the core (WASM-1).
pub const TOOL: &str = smllm_core::TOOL_NAME;

/// The tool description from the core, with the full agent rules (AGT-4).
pub fn description() -> String {
    smllm_core::tool_description()
}

/// The tool's input schema, from the core (MCP-1, WASM-1).
pub fn input_schema() -> Map<String, Value> {
    serde_json::from_str(smllm_core::TOOL_INPUT_SCHEMA).unwrap_or_default()
}

/// Serve one tool call, and return `(ok, text)`.
// sokf-implements: MCP-1_AC-3
pub fn call(
    args: &Map<String, Value>,
    cwd: &std::path::Path,
    explicit: Option<&std::path::Path>,
    cache: &ConfigCache,
) -> (bool, String) {
    match call_inner(args, cwd, explicit, cache) {
        Ok(r) => r,
        Err(e) => (false, format!("error: {e}")),
    }
}

// sokf-implements: MCP-1_AC-2
fn call_inner(
    args: &Map<String, Value>,
    cwd: &std::path::Path,
    explicit: Option<&std::path::Path>,
    cache: &ConfigCache,
) -> Result<(bool, String)> {
    let str_arg = |k: &str| match args.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) if s.is_empty() => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        Some(_) => Err(Error::msg(format!("{k} must be a string"))),
    };
    let session = str_arg("session")?;
    let event = str_arg("event")?;
    // A JSON string becomes a string param, and any other JSON value becomes
    // its compact JSON text, which only a JSON param accepts (MCP-1).
    // sokf-implements: MCP-1_AC-6
    let mut params = Vec::new();
    match args.get("params") {
        None | Some(Value::Null) => {}
        Some(Value::Object(m)) => {
            for (k, v) in m {
                let value = match v {
                    Value::String(s) => ParamValue::Str(s.clone()),
                    other => ParamValue::Json(other.to_string()),
                };
                params.push((k.clone(), value));
            }
        }
        Some(_) => return Err(Error::msg("params must be an object")),
    }
    // The cache keeps the loaded configs between calls, and lends this call
    // a runtime used by no other call until this call gives it back
    // (MCP-1).
    let files = Runtime::call_configs(session.as_deref(), explicit, cwd)?;
    let mut rt = cache.lend(&files)?;
    let reply = rt.call("mcp", session.as_deref(), event.as_deref(), &params, cwd)?;
    Ok((reply.ok, reply.text))
}

#[derive(Clone)]
struct Server {
    cwd: Arc<PathBuf>,
    explicit: Option<Arc<PathBuf>>,
    /// The cache of loaded configs, which lends each call a runtime
    /// (`MCP-1`).
    cache: Arc<ConfigCache>,
    /// A fair lock for each session key, held for each call of the session,
    /// because the client can pipeline calls, and two calls on one session
    /// must not interleave their reads and writes (`STORE-3`). Calls of
    /// different sessions don't wait for each other.
    sessions: Arc<Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>>,
}

impl Server {
    /// The lock of session `key`, made on its first call. The server keys
    /// the lock by `key` in lower case, because on a file system that ignores
    /// case, two spellings of a key open the same session file.
    fn session_lock(&self, key: &str) -> Arc<tokio::sync::Mutex<()>> {
        let mut sessions = self.sessions.lock().unwrap_or_else(PoisonError::into_inner);
        Arc::clone(sessions.entry(key.to_ascii_lowercase()).or_default())
    }
}

/// The session key of a call's arguments, when it gives one.
fn session_key(args: &Map<String, Value>) -> Option<&str> {
    match args.get("session") {
        Some(Value::String(s)) if !s.is_empty() => Some(s),
        _ => None,
    }
}

impl ServerHandler for Server {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("smllm", env!("CARGO_PKG_VERSION")))
            .with_instructions(AGENT_RULES)
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> std::result::Result<ListToolsResult, ErrorData> {
        // MCP 2026-07-28 requires the cache hints, which rmcp leaves
        // optional.
        Ok(ListToolsResult::with_all_items(vec![Tool::new(
            TOOL,
            description(),
            Arc::new(input_schema()),
        )])
        .with_ttl_ms(0)
        .with_cache_scope(CacheScope::Private))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> std::result::Result<CallToolResponse, ErrorData> {
        if request.name != TOOL {
            return Err(ErrorData::invalid_params(
                format!("no tool {}", request.name),
                None,
            ));
        }
        let args = request.arguments.unwrap_or_default();
        // The calls of one session run one at a time, in the order in which
        // they arrive: rmcp spawns each request's handler in that order, the
        // current-thread runtime starts them in the order spawned, and the
        // wait for the lock below is the handler's first await, so each call
        // joins the fair lock's queue in arrival order. A call without a key
        // takes no lock.
        // sokf-implements: MCP-1_AC-8
        let turn = match session_key(&args) {
            Some(key) => Some(self.session_lock(key).lock_owned().await),
            None => None,
        };
        let cwd = self.cwd.clone();
        let explicit = self.explicit.clone();
        let cache = Arc::clone(&self.cache);
        // Guards and actions can run commands for minutes, so each call runs
        // off the async runtime, and the calls of different sessions run in
        // parallel.
        // sokf-implements: MCP-1_AC-7
        let (ok, text) = tokio::task::spawn_blocking(move || {
            // The session's lock is freed only when the call ends, even if
            // the handler is dropped while it waits for this thread.
            let _turn = turn;
            call(
                &args,
                &cwd,
                explicit.as_deref().map(|p| p.as_path()),
                &cache,
            )
        })
        .await
        .unwrap_or_else(|e| (false, format!("error: {e}")));
        let content = vec![ContentBlock::text(text)];
        Ok(if ok {
            CallToolResult::success(content)
        } else {
            CallToolResult::error(content)
        }
        .into())
    }
}

/// `smllm mcp`.
// sokf-implements: MCP-1_AC-1
pub fn serve(explicit: Option<&std::path::Path>) -> Result<u8> {
    let cwd = paths::cwd()?;
    let _ = paths::user_state_dir()?;
    let server = Server {
        cwd: Arc::new(cwd),
        explicit: explicit.map(|p| Arc::new(p.to_path_buf())),
        cache: Arc::default(),
        sessions: Arc::default(),
    };
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| Error::msg(format!("tokio: {e}")))?;
    rt.block_on(async move {
        let running = server
            .serve(rmcp::transport::stdio())
            .await
            .map_err(|e| Error::msg(format!("mcp: {e}")))?;
        running
            .waiting()
            .await
            .map_err(|e| Error::msg(format!("mcp: {e}")))?;
        Ok::<(), Error>(())
    })?;
    Ok(EXIT_OK)
}
