//! Streamable HTTP MCP transport (`vos mcp --http 127.0.0.1:4174`, `v3.0`).

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};

use serde_json::{Value, json};
use vos_store::Store;

use crate::protocol::{self, ERR_HEADER_MISMATCH, RpcError};
use crate::{McpError, McpProfile, handle_request_with_profile, json_rpc_error};

const MAX_HTTP_BODY_BYTES: usize = 4 * 1024 * 1024;

/// Configuration for the Streamable HTTP MCP server.
#[derive(Debug, Clone, Copy)]
pub struct HttpMcpOptions<'a> {
    pub bind_addr: &'a str,
    pub profile: McpProfile,
    pub bearer_token: Option<&'a str>,
}

/// Parsed HTTP request fields relevant to MCP dispatch.
#[derive(Debug, Clone, Copy, Default)]
pub struct HttpMcpRequest<'a> {
    pub method: &'a str,
    pub path: &'a str,
    pub auth_header: Option<&'a str>,
    /// `Mcp-Method` routing header (MCP `2026-07-28`).
    pub mcp_method: Option<&'a str>,
    /// `Mcp-Name` routing header (tool / prompt name or resource URI).
    pub mcp_name: Option<&'a str>,
    /// `MCP-Protocol-Version` header sent by `2025-06-18`+ clients.
    pub protocol_version: Option<&'a str>,
    pub body: &'a str,
}

/// HTTP response tuple `(status_code, content_type, body, should_shutdown)`.
pub struct HttpMcpResponse {
    pub status: u16,
    pub content_type: &'static str,
    pub body: String,
    pub should_shutdown: bool,
}

/// Serves MCP JSON-RPC 2.0 over Streamable HTTP (`POST /mcp`) until interrupted or `/mcp/shutdown`.
pub fn serve_http(store: &mut Store, opts: HttpMcpOptions<'_>) -> Result<(), McpError> {
    let listener = TcpListener::bind(opts.bind_addr)?;
    let local = listener.local_addr()?;
    eprintln!(
        "VOS MCP Streamable HTTP listening on http://{local}/mcp (profile: {:?}, auth: {})",
        opts.profile,
        if opts.bearer_token.is_some_and(|t| !t.is_empty()) {
            "bearer-token"
        } else {
            "none"
        }
    );

    for incoming in listener.incoming() {
        let Ok(stream) = incoming else {
            continue;
        };
        if let Ok(true) = handle_http_connection(store, stream, opts.profile, opts.bearer_token) {
            break;
        }
    }
    Ok(())
}

fn handle_http_connection(
    store: &mut Store,
    mut stream: TcpStream,
    profile: McpProfile,
    bearer_token: Option<&str>,
) -> Result<bool, McpError> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut req_line = String::new();
    if reader.read_line(&mut req_line)? == 0 {
        return Ok(false);
    }
    let mut parts = req_line.split_whitespace();
    let method = parts.next().unwrap_or("GET");
    let raw_target = parts.next().unwrap_or("/");
    let path = raw_target.split('?').next().unwrap_or(raw_target);

    let mut content_length = 0usize;
    let mut auth_header: Option<String> = None;
    let mut mcp_method: Option<String> = None;
    let mut mcp_name: Option<String> = None;
    let mut protocol_version: Option<String> = None;

    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 || line == "\r\n" || line == "\n" {
            break;
        }
        if let Some((k, v)) = line.split_once(':') {
            let key = k.trim();
            let val = v.trim();
            if key.eq_ignore_ascii_case("content-length") {
                content_length = val.parse::<usize>().unwrap_or(0);
            } else if key.eq_ignore_ascii_case("authorization") {
                auth_header = Some(val.to_string());
            } else if key.eq_ignore_ascii_case("mcp-method") {
                mcp_method = Some(val.to_string());
            } else if key.eq_ignore_ascii_case("mcp-name") {
                mcp_name = Some(val.to_string());
            } else if key.eq_ignore_ascii_case("mcp-protocol-version") {
                protocol_version = Some(val.to_string());
            }
        }
    }

    if content_length > MAX_HTTP_BODY_BYTES {
        write_http_response(
            &mut stream,
            413,
            "application/json",
            "{\"error\":\"payload too large\"}",
        )?;
        return Ok(false);
    }

    let mut body_buf = vec![0u8; content_length];
    if content_length > 0 {
        reader.read_exact(&mut body_buf)?;
    }
    let body_str = String::from_utf8_lossy(&body_buf);

    let resp = dispatch_http_mcp_request(
        store,
        profile,
        bearer_token,
        &HttpMcpRequest {
            method,
            path,
            auth_header: auth_header.as_deref(),
            mcp_method: mcp_method.as_deref(),
            mcp_name: mcp_name.as_deref(),
            protocol_version: protocol_version.as_deref(),
            body: &body_str,
        },
    );
    write_http_response(&mut stream, resp.status, resp.content_type, &resp.body)?;
    Ok(resp.should_shutdown)
}

/// Deterministic Streamable HTTP dispatcher for MCP frames without MCP routing headers.
pub fn dispatch_http_mcp_frame(
    store: &mut Store,
    profile: McpProfile,
    expected_token: Option<&str>,
    method: &str,
    path: &str,
    auth_header: Option<&str>,
    body: &str,
) -> HttpMcpResponse {
    dispatch_http_mcp_request(
        store,
        profile,
        expected_token,
        &HttpMcpRequest {
            method,
            path,
            auth_header,
            body,
            ..HttpMcpRequest::default()
        },
    )
}

/// Deterministic Streamable HTTP dispatcher for MCP frames, routing headers and health checks.
pub fn dispatch_http_mcp_request(
    store: &mut Store,
    profile: McpProfile,
    expected_token: Option<&str>,
    req: &HttpMcpRequest<'_>,
) -> HttpMcpResponse {
    let HttpMcpRequest {
        method,
        path,
        auth_header,
        body,
        ..
    } = *req;
    if method == "OPTIONS" {
        return HttpMcpResponse {
            status: 204,
            content_type: "text/plain",
            body: String::new(),
            should_shutdown: false,
        };
    }

    if method == "GET" && path == "/health" {
        return HttpMcpResponse {
            status: 200,
            content_type: "application/json",
            body: json!({
                "ok": true,
                "service": "vos-mcp",
                "version": env!("CARGO_PKG_VERSION"),
                "transport": "streamable-http"
            })
            .to_string(),
            should_shutdown: false,
        };
    }

    if let Some(secret) = expected_token.map(str::trim).filter(|s| !s.is_empty())
        && !check_bearer_auth(auth_header, secret)
    {
        return HttpMcpResponse {
            status: 401,
            content_type: "application/json",
            body: json_rpc_error(Value::Null, -32001, "Unauthorized: invalid or missing Bearer token")
                .to_string(),
            should_shutdown: false,
        };
    }

    match (method, path) {
        ("GET", "/mcp") => HttpMcpResponse {
            status: 200,
            content_type: "application/json",
            body: json!({
                "name": "vos",
                "version": env!("CARGO_PKG_VERSION"),
                "transport": "streamable-http",
                "endpoint": "/mcp",
                "supportedVersions": protocol::SUPPORTED_PROTOCOL_VERSIONS
            })
            .to_string(),
            should_shutdown: false,
        },
        ("POST", "/mcp/shutdown") => HttpMcpResponse {
            status: 200,
            content_type: "application/json",
            body: "{\"stopped\":true}".to_string(),
            should_shutdown: true,
        },
        ("POST", "/mcp") => {
            let parsed: Value = match serde_json::from_str(body.trim()) {
                Ok(v) => v,
                Err(err) => {
                    return HttpMcpResponse {
                        status: 400,
                        content_type: "application/json",
                        body: json_rpc_error(Value::Null, -32700, &format!("Parse error: {err}"))
                            .to_string(),
                        should_shutdown: false,
                    };
                }
            };

            if let Some(err) = check_routing_headers(req, &parsed) {
                return HttpMcpResponse {
                    status: 400,
                    content_type: "application/json",
                    body: err.into_value(parsed.get("id").cloned().unwrap_or(Value::Null)).to_string(),
                    should_shutdown: false,
                };
            }

            match parsed {
                Value::Array(items) => {
                    if items.is_empty() {
                        return HttpMcpResponse {
                            status: 400,
                            content_type: "application/json",
                            body: json_rpc_error(Value::Null, -32600, "Invalid Request: empty batch")
                                .to_string(),
                            should_shutdown: false,
                        };
                    }
                    let responses: Vec<Value> = items
                        .iter()
                        .filter_map(|req| handle_request_with_profile(store, req, profile))
                        .collect();
                    if responses.is_empty() {
                        HttpMcpResponse {
                            status: 202,
                            content_type: "application/json",
                            body: String::new(),
                            should_shutdown: false,
                        }
                    } else {
                        HttpMcpResponse {
                            status: 200,
                            content_type: "application/json",
                            body: Value::Array(responses).to_string(),
                            should_shutdown: false,
                        }
                    }
                }
                single => match handle_request_with_profile(store, &single, profile) {
                    Some(resp) => HttpMcpResponse {
                        status: 200,
                        content_type: "application/json",
                        body: resp.to_string(),
                        should_shutdown: false,
                    },
                    None => HttpMcpResponse {
                        status: 202,
                        content_type: "application/json",
                        body: String::new(),
                        should_shutdown: false,
                    },
                },
            }
        }
        _ => HttpMcpResponse {
            status: 404,
            content_type: "application/json",
            body: "{\"error\":\"not found; POST JSON-RPC frames to /mcp\"}".to_string(),
            should_shutdown: false,
        },
    }
}

/// Validates `MCP-Protocol-Version`, `Mcp-Method` and `Mcp-Name` against the JSON-RPC body.
///
/// Missing headers are tolerated for handshake-era clients; present headers must agree with the body.
fn check_routing_headers(req: &HttpMcpRequest<'_>, parsed: &Value) -> Option<RpcError> {
    if let Some(version) = req.protocol_version.map(str::trim)
        && !protocol::is_supported_version(version)
    {
        return Some(protocol::unsupported_version_error(version));
    }

    // Routing headers describe a single request; batches are a handshake-era feature.
    let Value::Object(frame) = parsed else {
        return None;
    };
    let body_method = frame.get("method").and_then(Value::as_str).unwrap_or("");

    if let Some(header) = req.mcp_method.map(str::trim)
        && header != body_method
    {
        return Some(header_mismatch("Mcp-Method", header, body_method));
    }

    if let Some(header) = req.mcp_name.map(str::trim) {
        let params = frame.get("params").unwrap_or(&Value::Null);
        let body_name = protocol::routing_name(body_method, params).unwrap_or("");
        if header != body_name {
            return Some(header_mismatch("Mcp-Name", header, body_name));
        }
    }
    None
}

fn header_mismatch(header: &str, header_value: &str, body_value: &str) -> RpcError {
    RpcError::new(
        ERR_HEADER_MISMATCH,
        format!("Header mismatch: {header} `{header_value}` does not match request body `{body_value}`"),
    )
    .with_data(json!({ "header": header, "headerValue": header_value, "bodyValue": body_value }))
}

fn check_bearer_auth(header: Option<&str>, expected: &str) -> bool {
    let Some(raw) = header else {
        return false;
    };
    let Some(provided) = raw.strip_prefix("Bearer ").or_else(|| raw.strip_prefix("bearer ")) else {
        return false;
    };
    let a = provided.trim().as_bytes();
    let b = expected.as_bytes();
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn write_http_response(
    stream: &mut TcpStream,
    status: u16,
    content_type: &str,
    body: &str,
) -> std::io::Result<()> {
    let reason = match status {
        200 => "OK",
        202 => "Accepted",
        204 => "No Content",
        400 => "Bad Request",
        401 => "Unauthorized",
        404 => "Not Found",
        413 => "Payload Too Large",
        _ => "Internal Server Error",
    };
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nAccess-Control-Allow-Origin: *\r\nAccess-Control-Allow-Methods: GET, POST, OPTIONS\r\nAccess-Control-Allow-Headers: Content-Type, Authorization, Mcp-Method, Mcp-Name, MCP-Protocol-Version, Mcp-Session-Id, traceparent, tracestate, baggage\r\nCache-Control: no-store\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes())?;
    if !body.is_empty() {
        stream.write_all(body.as_bytes())?;
    }
    stream.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streamable_http_handles_auth_notifications_batches_and_core_profile() {
        let mut store = Store::open_in_memory().unwrap();
        store.create_project("httpdemo", None, None).unwrap();

        // Unauthorized when bearer token is required.
        let unauth = dispatch_http_mcp_frame(
            &mut store,
            McpProfile::Core,
            Some("s3cr3t"),
            "POST",
            "/mcp",
            None,
            r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#,
        );
        assert_eq!(unauth.status, 401);

        // Authorized with matching Bearer header -> Core profile returns 8 tools.
        let ok = dispatch_http_mcp_frame(
            &mut store,
            McpProfile::Core,
            Some("s3cr3t"),
            "POST",
            "/mcp",
            Some("Bearer s3cr3t"),
            r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#,
        );
        assert_eq!(ok.status, 200);
        let parsed: Value = serde_json::from_str(&ok.body).unwrap();
        assert_eq!(parsed["result"]["tools"].as_array().unwrap().len(), 8);

        // Notification yields 202 Accepted with empty body.
        let notif = dispatch_http_mcp_frame(
            &mut store,
            McpProfile::Full,
            None,
            "POST",
            "/mcp",
            None,
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
        );
        assert_eq!(notif.status, 202);
        assert!(notif.body.is_empty());

        // Batch request mixes notification + ping -> returns 1-element array.
        let batch = dispatch_http_mcp_frame(
            &mut store,
            McpProfile::Full,
            None,
            "POST",
            "/mcp",
            None,
            r#"[{"jsonrpc":"2.0","method":"notifications/initialized"},{"jsonrpc":"2.0","id":9,"method":"ping"}]"#,
        );
        assert_eq!(batch.status, 200);
        let arr: Vec<Value> = serde_json::from_str(&batch.body).unwrap();
        assert_eq!(arr.len(), 1);
        assert_eq!(arr[0]["id"], 9);
    }

    #[test]
    fn streamable_http_validates_mcp_routing_and_version_headers() {
        let mut store = Store::open_in_memory().unwrap();
        store.create_project("httpdemo", None, None).unwrap();
        let body = r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28"},"name":"vos_list_projects","arguments":{}}}"#;

        let ok = dispatch_http_mcp_request(
            &mut store,
            McpProfile::Full,
            None,
            &HttpMcpRequest {
                method: "POST",
                path: "/mcp",
                mcp_method: Some("tools/call"),
                mcp_name: Some("vos_list_projects"),
                protocol_version: Some("2026-07-28"),
                body,
                ..HttpMcpRequest::default()
            },
        );
        assert_eq!(ok.status, 200);
        let parsed: Value = serde_json::from_str(&ok.body).unwrap();
        assert_eq!(parsed["result"]["resultType"], "complete");

        let wrong_method = dispatch_http_mcp_request(
            &mut store,
            McpProfile::Full,
            None,
            &HttpMcpRequest {
                method: "POST",
                path: "/mcp",
                mcp_method: Some("tools/list"),
                body,
                ..HttpMcpRequest::default()
            },
        );
        assert_eq!(wrong_method.status, 400);
        let parsed: Value = serde_json::from_str(&wrong_method.body).unwrap();
        assert_eq!(parsed["error"]["code"], protocol::ERR_HEADER_MISMATCH);
        assert_eq!(parsed["id"], 3);

        let wrong_name = dispatch_http_mcp_request(
            &mut store,
            McpProfile::Full,
            None,
            &HttpMcpRequest {
                method: "POST",
                path: "/mcp",
                mcp_method: Some("tools/call"),
                mcp_name: Some("vos_status"),
                body,
                ..HttpMcpRequest::default()
            },
        );
        assert_eq!(wrong_name.status, 400);
        let parsed: Value = serde_json::from_str(&wrong_name.body).unwrap();
        assert_eq!(parsed["error"]["code"], protocol::ERR_HEADER_MISMATCH);

        let bad_version = dispatch_http_mcp_request(
            &mut store,
            McpProfile::Full,
            None,
            &HttpMcpRequest {
                method: "POST",
                path: "/mcp",
                protocol_version: Some("2030-01-01"),
                body,
                ..HttpMcpRequest::default()
            },
        );
        assert_eq!(bad_version.status, 400);
        let parsed: Value = serde_json::from_str(&bad_version.body).unwrap();
        assert_eq!(parsed["error"]["code"], protocol::ERR_UNSUPPORTED_PROTOCOL_VERSION);
    }
}
