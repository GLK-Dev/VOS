//! Stateless JSON-RPC 2.0 MCP server for VOS over newline-delimited stdio and Streamable HTTP.
//!
//! Serves both MCP protocol generations: the handshake era (`initialize`, `2024-11-05` …
//! `2025-11-25`) and the stateless `2026-07-28` revision negotiated per request via `_meta`.

mod apps;
pub mod http;
pub mod protocol;
mod resources;
mod tools;

use std::io::{self, BufRead, Write};

use serde_json::{Value, json};
use thiserror::Error;
use vos_store::{Store, StoreError};

pub use http::{
    HttpMcpOptions, HttpMcpRequest, HttpMcpResponse, dispatch_http_mcp_frame,
    dispatch_http_mcp_request, serve_http,
};
pub use protocol::{LATEST_PROTOCOL_VERSION, SUPPORTED_PROTOCOL_VERSIONS};

use protocol::{Negotiated, RpcError};

/// Fallback handshake revision answered to `initialize` when the client asks for nothing usable.
pub const PROTOCOL_VERSION: &str = "2024-11-05";

/// Errors produced while serving MCP JSON-RPC requests or dispatching tools.
#[derive(Debug, Error)]
pub enum McpError {
    #[error("I/O error: {0}")]
    Io(#[from] io::Error),
    #[error("JSON serialization error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("{0}")]
    Store(#[from] StoreError),
    #[error("indexing failed: {0}")]
    Indexer(#[from] vos_indexer::IndexerError),
    #[error("invalid arguments: {0}")]
    InvalidParams(String),
    #[error("unknown tool: {0}")]
    UnknownTool(String),
}

/// Controls how many tool schemas `tools/list` exposes upfront (`Full` = all 37, `Core` = 8 + `vos_discover`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum McpProfile {
    Core,
    #[default]
    Full,
}

/// Runs the stateless MCP server over process stdin/stdout with the full tool profile.
pub fn serve_stdio(store: &mut Store) -> Result<(), McpError> {
    serve_stdio_with_profile(store, McpProfile::Full)
}

/// Runs the stateless MCP server over process stdin/stdout with a chosen `McpProfile`.
pub fn serve_stdio_with_profile(store: &mut Store, profile: McpProfile) -> Result<(), McpError> {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let reader = stdin.lock();
    let mut writer = stdout.lock();
    serve_reader_writer_with_profile(store, reader, &mut writer, profile)
}

/// Processes newline-delimited JSON-RPC 2.0 frames with the default `Full` profile.
pub fn serve_reader_writer<R: BufRead, W: Write>(
    store: &mut Store,
    reader: R,
    writer: &mut W,
) -> Result<(), McpError> {
    serve_reader_writer_with_profile(store, reader, writer, McpProfile::Full)
}

/// Processes newline-delimited JSON-RPC 2.0 frames from `reader` and writes responses to `writer`.
pub fn serve_reader_writer_with_profile<R: BufRead, W: Write>(
    store: &mut Store,
    mut reader: R,
    writer: &mut W,
    profile: McpProfile,
) -> Result<(), McpError> {
    let mut line = String::new();
    loop {
        line.clear();
        let read = reader.read_line(&mut line)?;
        if read == 0 {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        let response = match serde_json::from_str::<Value>(trimmed) {
            Ok(req) => handle_request_with_profile(store, &req, profile),
            Err(err) => Some(json_rpc_error(
                Value::Null,
                -32700,
                &format!("Parse error: {err}"),
            )),
        };

        if let Some(resp) = response {
            let encoded = serde_json::to_string(&resp)?;
            writeln!(writer, "{encoded}")?;
            writer.flush()?;
        }
    }
    Ok(())
}

/// Handles a single JSON-RPC 2.0 request or notification with the `Full` profile.
pub fn handle_request(store: &mut Store, req: &Value) -> Option<Value> {
    handle_request_with_profile(store, req, McpProfile::Full)
}

/// Handles a single JSON-RPC 2.0 request or notification using `profile`.
pub fn handle_request_with_profile(
    store: &mut Store,
    req: &Value,
    profile: McpProfile,
) -> Option<Value> {
    let id = req.get("id").cloned();
    let method = match req.get("method").and_then(Value::as_str) {
        Some(m) => m,
        None => {
            return id.map(|req_id| json_rpc_error(req_id, -32600, "Invalid Request: missing method"));
        }
    };

    // JSON-RPC notifications have no "id" member and expect no response frame.
    let req_id = id?;
    let params = req.get("params").cloned().unwrap_or(Value::Null);

    let generation = match protocol::negotiate(&params) {
        Ok(g) => g,
        Err(err) => return Some(err.into_value(req_id)),
    };

    Some(match dispatch(store, method, &params, profile, &generation) {
        Ok(result) => {
            let result = match generation {
                Negotiated::Legacy => result,
                Negotiated::Stateless(_) => protocol::decorate_stateless_result(method, result),
            };
            json_rpc_ok(req_id, result)
        }
        Err(err) => err.into_value(req_id),
    })
}

fn dispatch(
    store: &mut Store,
    method: &str,
    params: &Value,
    profile: McpProfile,
    generation: &Negotiated,
) -> Result<Value, RpcError> {
    match method {
        "server/discover" => Ok(protocol::discover_result()),
        "initialize" => match generation {
            Negotiated::Legacy => Ok(build_initialize_result(params)),
            Negotiated::Stateless(version) => Err(RpcError::new(
                -32601,
                format!(
                    "Method not found: initialize is not part of protocol {version}; use server/discover"
                ),
            )),
        },
        // Removed in 2026-07-28 but kept as a harmless liveness probe for every generation.
        "ping" => Ok(json!({})),
        "tools/list" => {
            let defs = match profile {
                McpProfile::Core => tools::core_tool_definitions(),
                McpProfile::Full => tools::tool_definitions(),
            };
            Ok(json!({ "tools": defs }))
        }
        "tools/call" => handle_tools_call(store, params),
        "resources/list" => resources::list_resources(store).map_err(mcp_error_rpc),
        "resources/templates/list" => Ok(resources::list_resource_templates()),
        "resources/read" => resources::read_resource(store, params).map_err(mcp_error_rpc),
        "prompts/list" => Ok(resources::list_prompts()),
        "prompts/get" => resources::get_prompt(store, params).map_err(mcp_error_rpc),
        _ => Err(RpcError::new(-32601, format!("Method not found: {method}"))),
    }
}

fn build_initialize_result(params: &Value) -> Value {
    let requested = params.get("protocolVersion").and_then(Value::as_str);
    json!({
        "protocolVersion": protocol::negotiate_initialize_version(requested),
        "capabilities": protocol::server_capabilities(),
        "serverInfo": protocol::server_info(),
        "instructions": protocol::SERVER_INSTRUCTIONS
    })
}

fn mcp_error_rpc(err: McpError) -> RpcError {
    match err {
        McpError::InvalidParams(msg) => RpcError::new(-32602, msg),
        // MCP 2026-07-28 reports missing resources/prompts targets as invalid params.
        McpError::Store(StoreError::NotFound(kind, name)) => {
            RpcError::new(-32602, format!("{kind} not found: {name}"))
        }
        other => RpcError::new(-32000, other.to_string()),
    }
}

fn handle_tools_call(store: &mut Store, params: &Value) -> Result<Value, RpcError> {
    let Some(name) = params.get("name").and_then(Value::as_str) else {
        return Err(RpcError::new(-32602, "Invalid params: missing tool name"));
    };
    let arguments = params.get("arguments").cloned().unwrap_or(Value::Null);

    match tools::execute_tool(store, name, &arguments) {
        Ok(payload) => match serde_json::to_string(&payload) {
            Ok(text) => {
                let mut result = json!({
                    "content": [{ "type": "text", "text": text }],
                    "isError": false
                });
                // MCP Apps read the typed payload from `structuredContent`; other tools keep
                // a single text copy to save tokens.
                if apps::has_ui(name) && payload.is_object() {
                    result["structuredContent"] = payload;
                }
                Ok(result)
            }
            Err(err) => Err(RpcError::new(-32603, format!("Serialization failure: {err}"))),
        },
        Err(McpError::UnknownTool(tool)) => {
            Err(RpcError::new(-32602, format!("Unknown tool: {tool}")))
        }
        Err(err) => Ok(json!({
            "content": [{ "type": "text", "text": format!("Error: {err}") }],
            "isError": true
        })),
    }
}

fn json_rpc_ok(id: Value, result: Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result
    })
}

pub(crate) fn json_rpc_error(id: Value, code: i64, message: &str) -> Value {
    RpcError::new(code, message).into_value(id)
}


#[cfg(test)]
mod tests {
    use std::fs;
    use std::io::Cursor;

    use tempfile::TempDir;

    use super::*;

    fn setup_store() -> (TempDir, Store) {
        let tmp = TempDir::new().unwrap();
        let proj = tmp.path().join("demo");
        fs::create_dir_all(proj.join("src")).unwrap();
        fs::write(proj.join("README.md"), "# Demo\n- [ ] Document MCP\n").unwrap();
        fs::write(
            proj.join("src/lib.rs"),
            "pub fn mcp_ping() -> &'static str { \"pong\" }\n",
        )
        .unwrap();
        let store = Store::open_in_memory().unwrap();
        store
            .create_project("demo", Some(proj.as_path()), Some("Demo project"))
            .unwrap();
        (tmp, store)
    }

    #[test]
    fn hud_is_served_as_an_mcp_app() {
        let (_tmp, mut store) = setup_store();
        let call = |store: &mut Store, id: i64, method: &str, params: Value| {
            handle_request(
                store,
                &json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }),
            )
            .unwrap()
        };

        let init = call(&mut store, 1, "initialize", json!({ "protocolVersion": "2025-06-18" }));
        assert_eq!(
            init["result"]["capabilities"]["extensions"][apps::UI_EXTENSION]["mimeTypes"][0],
            apps::MCP_APP_MIME
        );

        let list = call(&mut store, 2, "tools/list", json!({}));
        let hud = list["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["name"] == apps::HUD_TOOL)
            .cloned()
            .unwrap();
        assert_eq!(hud["_meta"]["ui"]["resourceUri"], apps::HUD_URI);

        let resources = call(&mut store, 3, "resources/list", json!({}));
        assert!(resources["result"]["resources"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["uri"] == apps::HUD_URI && r["mimeType"] == apps::MCP_APP_MIME));

        let read = call(&mut store, 4, "resources/read", json!({ "uri": apps::HUD_URI }));
        let content = &read["result"]["contents"][0];
        assert_eq!(content["mimeType"], apps::MCP_APP_MIME);
        assert!(content["text"].as_str().unwrap().contains("ui/initialize"));

        let result = call(&mut store, 5, "tools/call", json!({ "name": "vos_hud", "arguments": { "project": "demo" } }));
        assert_eq!(result["result"]["isError"], false);
        let structured = &result["result"]["structuredContent"];
        assert_eq!(structured["project"], "demo");
        assert!(structured["portfolio"]["projects"].as_array().unwrap().iter().any(|p| p["project_name"] == "demo"));
        assert!(structured["roi"]["by_command"].is_array());
        assert!(structured["frictions"].is_array());
        let text: Value =
            serde_json::from_str(result["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(&text, structured);

        let missing = call(&mut store, 6, "tools/call", json!({ "name": "vos_hud", "arguments": { "project": "nope" } }));
        assert_eq!(missing["result"]["isError"], true);

        let plain = call(&mut store, 7, "tools/call", json!({ "name": "vos_constellation", "arguments": {} }));
        assert!(plain["result"].get("structuredContent").is_none());
    }

    #[test]
    fn stdio_loop_handles_handshake_notifications_tools_and_eof() {
        let (_tmp, mut store) = setup_store();
        let input = [
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26"}}"#,
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
            r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"vos_index","arguments":{"project":"demo"}}}"#,
            r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"vos_continue","arguments":{"project":"demo"}}}"#,
            r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"vos_search","arguments":{"query":"mcp_ping","project":"demo"}}}"#,
            r#"{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"vos_status","arguments":{"project":"missing-proj"}}}"#,
            r#"{not json"#,
        ]
        .join("\n");

        let mut out = Vec::new();
        serve_reader_writer(&mut store, Cursor::new(input.as_bytes()), &mut out).unwrap();

        let text = String::from_utf8(out).unwrap();
        let lines: Vec<Value> = text
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        // Notification yields no output line -> 7 responses total.
        assert_eq!(lines.len(), 7);
        assert_eq!(lines[0]["id"], 1);
        assert_eq!(lines[0]["result"]["protocolVersion"], "2025-03-26");

        let tools = lines[1]["result"]["tools"].as_array().unwrap();
        assert!(tools.iter().any(|t| t["name"] == "vos_continue"));
        assert!(tools.iter().any(|t| t["name"] == "vos_session_stop"));

        assert_eq!(lines[2]["result"]["isError"], false);
        let idx_payload: Value =
            serde_json::from_str(lines[2]["result"]["content"][0]["text"].as_str().unwrap())
                .unwrap();
        assert_eq!(idx_payload["added"], 2);

        let cont_payload: Value =
            serde_json::from_str(lines[3]["result"]["content"][0]["text"].as_str().unwrap())
                .unwrap();
        assert_eq!(cont_payload["resume"]["project"], "demo");
        assert!(cont_payload["recovery_prediction"]["difficulty"].is_string());

        let search_payload: Value =
            serde_json::from_str(lines[4]["result"]["content"][0]["text"].as_str().unwrap())
                .unwrap();
        assert_eq!(search_payload[0]["path"], "src/lib.rs");

        // Logical domain failure surfaces as isError: true rather than crashing server.
        assert_eq!(lines[5]["result"]["isError"], true);
        assert!(lines[5]["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("project not found"));

        // Malformed JSON yields JSON-RPC -32700.
        assert_eq!(lines[6]["error"]["code"], -32700);
    }

    #[test]
    fn mcp_supports_sessions_why_graph_and_drift() {
        let (_tmp, mut store) = setup_store();
        let idx_req = json!({
            "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": { "name": "vos_index", "arguments": { "all": true } }
        });
        assert!(handle_request(&mut store, &idx_req).is_some());

        let start_req = json!({
            "jsonrpc": "2.0", "id": 2, "method": "tools/call",
            "params": { "name": "vos_session_start", "arguments": { "project": "demo", "note": "MCP test" } }
        });
        let start_resp = handle_request(&mut store, &start_req).unwrap();
        assert_eq!(start_resp["result"]["isError"], false);

        let why_req = json!({
            "jsonrpc": "2.0", "id": 3, "method": "tools/call",
            "params": { "name": "vos_why", "arguments": { "target": "src/lib.rs", "project": "demo" } }
        });
        let why_resp = handle_request(&mut store, &why_req).unwrap();
        assert_eq!(why_resp["result"]["isError"], false);

        let graph_req = json!({
            "jsonrpc": "2.0", "id": 4, "method": "tools/call",
            "params": { "name": "vos_graph", "arguments": { "project": "demo" } }
        });
        let graph_resp = handle_request(&mut store, &graph_req).unwrap();
        assert_eq!(graph_resp["result"]["isError"], false);

        let stop_req = json!({
            "jsonrpc": "2.0", "id": 5, "method": "tools/call",
            "params": { "name": "vos_session_stop", "arguments": { "project": "demo", "quality": 5, "note": "Done" } }
        });
        let stop_resp = handle_request(&mut store, &stop_req).unwrap();
        assert_eq!(stop_resp["result"]["isError"], false);
    }

    #[test]
    fn mcp_supports_init_coverage_snapshot_evolution_and_doctor() {
        let tmp = TempDir::new().unwrap();
        let proj = tmp.path().join("fullmcp");
        fs::create_dir_all(proj.join("src")).unwrap();
        fs::write(proj.join("README.md"), "# FullMCP\nSee `src/lib.rs`.\n").unwrap();
        fs::write(proj.join("src/lib.rs"), "pub fn v() {}\n").unwrap();
        fs::write(
            proj.join("vos.rules.toml"),
            "[[rule]]\nname = \"pure\"\nfrom = \"src\"\nforbid_import = \"rusqlite\"\n",
        )
        .unwrap();

        let mut store = Store::open_in_memory().unwrap();
        let init_req = json!({
            "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": { "name": "vos_init", "arguments": { "path": proj.to_str().unwrap(), "setup_mcp": false } }
        });
        let init_resp = handle_request(&mut store, &init_req).unwrap();
        assert_eq!(init_resp["result"]["isError"], false);

        for (id, tool, args) in [
            (2, "vos_coverage", json!({ "project": "fullmcp" })),
            (3, "vos_evolution", json!({ "project": "fullmcp", "since": "7d" })),
            (4, "vos_changed_since", json!({ "project": "fullmcp", "since": "7d" })),
            (5, "vos_related", json!({ "target": "src/lib.rs", "project": "fullmcp" })),
            (6, "vos_snapshot", json!({ "action": "create", "project": "fullmcp", "label": "s1" })),
            (7, "vos_doctor", json!({ "repair": false })),
            (8, "vos_tag", json!({ "target": "src/lib.rs", "project": "fullmcp", "tags": ["core"] })),
            (9, "vos_tags", json!({ "project": "fullmcp" })),
            (10, "vos_untag", json!({ "target": "src/lib.rs", "project": "fullmcp", "tags": ["core"] })),
            (11, "vos_symbols", json!({ "file": "src/lib.rs", "project": "fullmcp" })), 
            (12, "vos_slice", json!({ "target": "src/lib.rs", "project": "fullmcp", "symbol": "v" })), 
            (13, "vos_archaeology", json!({ "target": "src/lib.rs", "project": "fullmcp" })),
            (14, "vos_fact", json!({ "action": "add", "project": "fullmcp", "text": "v() returns unit", "file": "src/lib.rs", "author": "mcp" })), 
            (15, "vos_claim", json!({ "project": "fullmcp", "area": "src", "agent": "mcp-1" })), 
            (16, "vos_handoff", json!({ "project": "fullmcp", "from": "mcp-1", "summary": "verified v1.4 recall" })), 
            (17, "vos_release", json!({ "project": "fullmcp" })), 
            (18, "vos_recall", json!({ "query": "v1.4" })),
            (19, "vos_affected_tests", json!({ "project": "fullmcp", "targets": ["src/lib.rs"] })),
            (20, "vos_preflight", json!({ "project": "fullmcp", "targets": ["src/lib.rs"] })),
            (21, "vos_pack", json!({ "project": "fullmcp", "goal": "v", "budget": 1000 })),
            (22, "vos_calibrate", json!({ "project": "fullmcp" })),
            (23, "vos_constellation", json!({})),
            (24, "vos_hud", json!({ "project": "fullmcp", "limit": 5 })),
        ] {
            let req = json!({
                "jsonrpc": "2.0", "id": id, "method": "tools/call",
                "params": { "name": tool, "arguments": args }
            });
            let resp = handle_request(&mut store, &req).unwrap();
            assert_eq!(resp["result"]["isError"], false, "tool {tool} failed: {resp}");
        }

        let guard_req = json!({
            "jsonrpc": "2.0", "id": 21, "method": "tools/call",
            "params": { "name": "vos_guard", "arguments": { "project": "fullmcp" } }
        });
        let guard_resp = handle_request(&mut store, &guard_req).unwrap();
        assert_eq!(guard_resp["result"]["isError"], false);
        let guard_payload: Value = serde_json::from_str(
            guard_resp["result"]["content"][0]["text"].as_str().unwrap(),
        )
        .unwrap();
        assert_eq!(guard_payload["passed"], true);

        let res_list = handle_request(&mut store, &json!({
            "jsonrpc": "2.0", "id": 22, "method": "resources/list"
        })).unwrap();
        assert!(res_list["result"]["resources"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["uri"] == "vos://project/fullmcp/pack"));

        let res_read = handle_request(&mut store, &json!({
            "jsonrpc": "2.0", "id": 23, "method": "resources/read",
            "params": { "uri": "vos://project/fullmcp/pack" }
        })).unwrap();
        assert!(res_read["result"]["contents"][0]["text"]
            .as_str()
            .unwrap()
            .contains("VOS Context Pack"));

        let prm_get = handle_request(&mut store, &json!({
            "jsonrpc": "2.0", "id": 24, "method": "prompts/get",
            "params": { "name": "vos_orient", "arguments": { "project": "fullmcp", "goal": "v" } }
        })).unwrap();
        assert_eq!(prm_get["result"]["messages"][0]["role"], "user");

        let core_list = handle_request_with_profile(&mut store, &json!({
            "jsonrpc": "2.0", "id": 25, "method": "tools/list"
        }), McpProfile::Core).unwrap();
        assert_eq!(core_list["result"]["tools"].as_array().unwrap().len(), 8);

        let disc = handle_request_with_profile(&mut store, &json!({
            "jsonrpc": "2.0", "id": 26, "method": "tools/call",
            "params": { "name": "vos_discover", "arguments": { "query": "roi" } }
        }), McpProfile::Core).unwrap();
        assert_eq!(disc["result"]["isError"], false);

        let roi = handle_request(&mut store, &json!({
            "jsonrpc": "2.0", "id": 27, "method": "tools/call",
            "params": { "name": "vos_roi", "arguments": { "project": "fullmcp" } }
        })).unwrap();
        assert_eq!(roi["result"]["isError"], false);

        let rm = handle_request(&mut store, &json!({
            "jsonrpc": "2.0", "id": 28, "method": "tools/call",
            "params": { "name": "vos_repomap", "arguments": { "project": "fullmcp" } }
        })).unwrap();
        assert_eq!(rm["result"]["isError"], false);

        let fr = handle_request(&mut store, &json!({
            "jsonrpc": "2.0", "id": 29, "method": "tools/call",
            "params": { "name": "vos_friction", "arguments": {
                "action": "add", "project": "fullmcp",
                "symptom": "crash", "avoid": "unwrap", "file": "src/lib.rs"
            } }
        })).unwrap();
        assert_eq!(fr["result"]["isError"], false);

        let sy = handle_request(&mut store, &json!({
            "jsonrpc": "2.0", "id": 30, "method": "tools/call",
            "params": { "name": "vos_sync", "arguments": { "action": "export", "project": "fullmcp" } }
        })).unwrap();
        assert_eq!(sy["result"]["isError"], false);

        let ca = handle_request(&mut store, &json!({
            "jsonrpc": "2.0", "id": 31, "method": "tools/call",
            "params": { "name": "vos_callers", "arguments": { "project": "fullmcp", "symbol": "v" } }
        })).unwrap();
        assert_eq!(ca["result"]["isError"], false);
    }

    fn rpc(store: &mut Store, frame: Value) -> Value {
        handle_request(store, &frame).unwrap()
    }

    fn stateless_params(extra: Value) -> Value {
        let mut params = json!({
            "_meta": {
                "io.modelcontextprotocol/protocolVersion": "2026-07-28",
                "io.modelcontextprotocol/clientCapabilities": {},
                "io.modelcontextprotocol/clientInfo": { "name": "conformance", "version": "1" }
            }
        });
        if let (Some(dst), Value::Object(src)) = (params.as_object_mut(), extra) {
            dst.extend(src);
        }
        params
    }

    #[test]
    fn stateless_2026_generation_conformance() {
        let (_tmp, mut store) = setup_store();

        // server/discover works without any handshake and is cacheable.
        let disc = rpc(&mut store, json!({"jsonrpc":"2.0","id":1,"method":"server/discover","params":stateless_params(json!({}))}));
        let r = &disc["result"];
        assert_eq!(r["supportedVersions"][0], LATEST_PROTOCOL_VERSION);
        assert_eq!(r["resultType"], "complete");
        assert_eq!(r["cacheScope"], "public");
        assert!(r["ttlMs"].as_u64().is_some());
        assert_eq!(r["serverInfo"]["name"], "vos");
        assert_eq!(r["_meta"]["io.modelcontextprotocol/serverInfo"]["name"], "vos");

        // Cacheable list results carry ttlMs + cacheScope.
        for method in ["tools/list", "prompts/list", "resources/list", "resources/templates/list"] {
            let resp = rpc(&mut store, json!({"jsonrpc":"2.0","id":2,"method":method,"params":stateless_params(json!({}))}));
            assert_eq!(resp["result"]["resultType"], "complete", "{method}");
            assert!(resp["result"]["ttlMs"].as_u64().is_some(), "{method}");
            assert!(resp["result"]["cacheScope"].is_string(), "{method}");
        }
        let read = rpc(&mut store, json!({"jsonrpc":"2.0","id":3,"method":"resources/read","params":stateless_params(json!({"uri":"vos://project/demo/facts"}))}));
        assert_eq!(read["result"]["cacheScope"], "private");

        // tools/call results are complete but not cacheable.
        let call = rpc(&mut store, json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":stateless_params(json!({"name":"vos_list_projects","arguments":{}}))}));
        assert_eq!(call["result"]["resultType"], "complete");
        assert_eq!(call["result"]["isError"], false);
        assert!(call["result"].get("ttlMs").is_none());

        // Missing resource targets map to -32602.
        let missing = rpc(&mut store, json!({"jsonrpc":"2.0","id":5,"method":"resources/read","params":stateless_params(json!({"uri":"vos://project/nope/facts"}))}));
        assert_eq!(missing["error"]["code"], -32602);

        // Unsupported revisions are rejected with -32022 and the supported list.
        let bad = rpc(&mut store, json!({"jsonrpc":"2.0","id":6,"method":"tools/list","params":{"_meta":{"io.modelcontextprotocol/protocolVersion":"2099-01-01"}}}));
        assert_eq!(bad["error"]["code"], protocol::ERR_UNSUPPORTED_PROTOCOL_VERSION);
        assert!(bad["error"]["data"]["supported"].as_array().unwrap().len() >= 2);

        // initialize does not exist in the stateless generation.
        let init = rpc(&mut store, json!({"jsonrpc":"2.0","id":7,"method":"initialize","params":stateless_params(json!({"protocolVersion":"2026-07-28"}))}));
        assert_eq!(init["error"]["code"], -32601);
    }

    #[test]
    fn legacy_handshake_generation_conformance() {
        let (_tmp, mut store) = setup_store();
        for (asked, answered) in [
            ("2024-11-05", "2024-11-05"),
            ("2025-06-18", "2025-06-18"),
            ("2025-11-25", "2025-11-25"),
            ("2026-07-28", "2025-11-25"),
        ] {
            let init = rpc(&mut store, json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":asked}}));
            assert_eq!(init["result"]["protocolVersion"], answered, "{asked}");
            assert_eq!(init["result"]["serverInfo"]["name"], "vos");
        }
        // Legacy results keep their original shape (no stateless decoration).
        let list = rpc(&mut store, json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}));
        assert!(list["result"].get("resultType").is_none());
        assert!(list["result"].get("ttlMs").is_none());
        let ping = rpc(&mut store, json!({"jsonrpc":"2.0","id":3,"method":"ping"}));
        assert_eq!(ping["result"], json!({}));
        // server/discover is available to legacy clients too.
        let disc = rpc(&mut store, json!({"jsonrpc":"2.0","id":4,"method":"server/discover"}));
        assert_eq!(disc["result"]["supportedVersions"][0], LATEST_PROTOCOL_VERSION);
    }

    #[test]
    fn tools_list_is_deterministic_and_matches_snapshot() {
        let (_tmp, mut store) = setup_store();
        let first = rpc(&mut store, json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}));
        let second = rpc(&mut store, json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}));
        assert_eq!(
            serde_json::to_string(&first).unwrap(),
            serde_json::to_string(&second).unwrap()
        );

        let names: Vec<&str> = first["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        let mut unique = names.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), names.len(), "duplicate tool names");

        let snapshot: Vec<&str> = include_str!("../tests/snapshots/tools_list_full.txt")
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect();
        assert_eq!(
            names, snapshot,
            "tools/list order changed; update crates/vos-mcp/tests/snapshots/tools_list_full.txt intentionally"
        );
    }
}