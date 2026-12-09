//! Dual-generation MCP protocol negotiation (`v3.1`).
//!
//! VOS serves two protocol generations from one dispatcher:
//!
//! * **Legacy (handshake)** — `2024-11-05` … `2025-11-25`. Clients call `initialize` once and
//!   send plain requests afterwards. Results are returned unchanged.
//! * **Stateless** — `2026-07-28` and newer. No `initialize`; every request carries its protocol
//!   version, client capabilities and client info in `params._meta`. Every result carries
//!   `resultType`, server identity in `_meta`, and cache hints on list/read results.

use serde_json::{Map, Value, json};

/// Newest MCP revision implemented by VOS (stateless, `_meta`-negotiated).
pub const LATEST_PROTOCOL_VERSION: &str = "2026-07-28";

/// First revision of the stateless (`initialize`-free) protocol generation.
pub const STATELESS_PROTOCOL_VERSION: &str = "2026-07-28";

/// Every MCP revision VOS accepts, newest first.
pub const SUPPORTED_PROTOCOL_VERSIONS: &[&str] = &[
    "2026-07-28",
    "2025-11-25",
    "2025-06-18",
    "2025-03-26",
    "2024-11-05",
];

/// `_meta` key carrying the request protocol revision.
pub const META_PROTOCOL_VERSION: &str = "io.modelcontextprotocol/protocolVersion";
/// `_meta` key carrying the client capability object.
pub const META_CLIENT_CAPABILITIES: &str = "io.modelcontextprotocol/clientCapabilities";
/// `_meta` key carrying the client identity.
pub const META_CLIENT_INFO: &str = "io.modelcontextprotocol/clientInfo";
/// `_meta` key carrying the server identity on every stateless result.
pub const META_SERVER_INFO: &str = "io.modelcontextprotocol/serverInfo";

/// JSON-RPC error code: HTTP routing header disagrees with the request body.
pub const ERR_HEADER_MISMATCH: i64 = -32020;
/// JSON-RPC error code: a client capability the method needs was not declared.
pub const ERR_MISSING_CLIENT_CAPABILITY: i64 = -32021;
/// JSON-RPC error code: the requested protocol revision is not supported.
pub const ERR_UNSUPPORTED_PROTOCOL_VERSION: i64 = -32022;

/// Cache lifetime advertised for results that only change when the binary changes.
const STATIC_TTL_MS: u64 = 3_600_000;
/// Cache lifetime advertised for results derived from live project memory.
const LIVE_TTL_MS: u64 = 30_000;

/// Protocol generation selected for a single request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Negotiated {
    /// Handshake-era request without `_meta` protocol fields.
    Legacy,
    /// Stateless request; holds the accepted revision.
    Stateless(String),
}

/// Structured JSON-RPC error produced by the dispatcher.
#[derive(Debug, Clone, PartialEq)]
pub struct RpcError {
    pub code: i64,
    pub message: String,
    pub data: Option<Value>,
}

impl RpcError {
    pub fn new(code: i64, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            data: None,
        }
    }

    pub fn with_data(mut self, data: Value) -> Self {
        self.data = Some(data);
        self
    }

    pub fn into_value(self, id: Value) -> Value {
        let mut error = json!({ "code": self.code, "message": self.message });
        if let (Some(data), Some(obj)) = (self.data, error.as_object_mut()) {
            obj.insert("data".to_string(), data);
        }
        json!({ "jsonrpc": "2.0", "id": id, "error": error })
    }
}

/// Returns `true` when `version` is one of [`SUPPORTED_PROTOCOL_VERSIONS`].
pub fn is_supported_version(version: &str) -> bool {
    SUPPORTED_PROTOCOL_VERSIONS.contains(&version)
}

/// Returns `true` when `version` belongs to the stateless protocol generation.
pub fn is_stateless_version(version: &str) -> bool {
    // ISO dates compare correctly as strings.
    version >= STATELESS_PROTOCOL_VERSION
}

/// Builds the `-32022` error listing supported revisions.
pub fn unsupported_version_error(requested: &str) -> RpcError {
    RpcError::new(
        ERR_UNSUPPORTED_PROTOCOL_VERSION,
        format!("Unsupported protocol version: {requested}"),
    )
    .with_data(json!({
        "requested": requested,
        "supported": SUPPORTED_PROTOCOL_VERSIONS,
    }))
}

/// Selects the protocol generation for a request from `params._meta`.
pub fn negotiate(params: &Value) -> Result<Negotiated, RpcError> {
    let Some(raw) = params
        .get("_meta")
        .and_then(|meta| meta.get(META_PROTOCOL_VERSION))
    else {
        return Ok(Negotiated::Legacy);
    };
    let Some(version) = raw.as_str() else {
        return Err(RpcError::new(
            -32602,
            format!("Invalid params: `_meta.{META_PROTOCOL_VERSION}` must be a string"),
        ));
    };
    if !is_supported_version(version) {
        return Err(unsupported_version_error(version));
    }
    if is_stateless_version(version) {
        Ok(Negotiated::Stateless(version.to_string()))
    } else {
        // A handshake-era revision sent through `_meta` is served with legacy result shapes.
        Ok(Negotiated::Legacy)
    }
}

/// Picks the revision answered to a legacy `initialize` request.
pub fn negotiate_initialize_version(requested: Option<&str>) -> &'static str {
    let fallback = crate::PROTOCOL_VERSION;
    let Some(requested) = requested else {
        return fallback;
    };
    // `initialize` belongs to the handshake generation: answer with the newest handshake revision
    // the client can speak, never with a stateless one.
    SUPPORTED_PROTOCOL_VERSIONS
        .iter()
        .copied()
        .filter(|v| !is_stateless_version(v))
        .find(|v| *v == requested)
        .or_else(|| {
            SUPPORTED_PROTOCOL_VERSIONS
                .iter()
                .copied()
                .find(|v| !is_stateless_version(v) && *v <= requested)
        })
        .unwrap_or(fallback)
}

/// Server identity object shared by `initialize`, `server/discover` and result `_meta`.
pub fn server_info() -> Value {
    json!({ "name": "vos", "version": env!("CARGO_PKG_VERSION") })
}

/// Capability object advertised by both protocol generations.
pub fn server_capabilities() -> Value {
    json!({
        "tools": { "listChanged": false },
        "resources": { "subscribe": false, "listChanged": false },
        "prompts": { "listChanged": false },
        "extensions": {
            crate::apps::UI_EXTENSION: crate::apps::ui_extension_capability()
        }
    })
}

/// Usage guidance returned to clients on `initialize` and `server/discover`.
pub const SERVER_INSTRUCTIONS: &str = "VOS Project Memory System. Start tasks with vos_continue or vos_status to orient in the project, use vos_search / vos_why / vos_graph / vos_show for targeted lookup, and track sessions with vos_session_start and vos_session_stop.";

/// Result body of `server/discover`.
pub fn discover_result() -> Value {
    json!({
        "supportedVersions": SUPPORTED_PROTOCOL_VERSIONS,
        "capabilities": server_capabilities(),
        "serverInfo": server_info(),
        "instructions": SERVER_INSTRUCTIONS
    })
}

/// Cache hint `(ttlMs, cacheScope)` for cacheable methods, `None` otherwise.
pub fn cache_hint(method: &str) -> Option<(u64, &'static str)> {
    match method {
        "server/discover" | "tools/list" | "prompts/list" | "resources/templates/list" => {
            Some((STATIC_TTL_MS, "public"))
        }
        // Resource listings and bodies expose private project memory.
        "resources/list" | "resources/read" => Some((LIVE_TTL_MS, "private")),
        _ => None,
    }
}

/// Decorates a successful result for the stateless generation.
pub fn decorate_stateless_result(method: &str, result: Value) -> Value {
    let mut obj = match result {
        Value::Object(map) => map,
        other => {
            let mut map = Map::new();
            map.insert("value".to_string(), other);
            map
        }
    };
    obj.insert("resultType".to_string(), json!("complete"));
    if let Some((ttl, scope)) = cache_hint(method) {
        obj.insert("ttlMs".to_string(), json!(ttl));
        obj.insert("cacheScope".to_string(), json!(scope));
    }
    let meta = obj
        .entry("_meta".to_string())
        .or_insert_with(|| Value::Object(Map::new()));
    if let Some(meta_obj) = meta.as_object_mut() {
        meta_obj.insert(META_SERVER_INFO.to_string(), server_info());
    }
    Value::Object(obj)
}

/// Routing name carried by the HTTP `Mcp-Name` header for `method`, if any.
pub fn routing_name<'a>(method: &str, params: &'a Value) -> Option<&'a str> {
    let key = match method {
        "tools/call" | "prompts/get" => "name",
        "resources/read" => "uri",
        _ => return None,
    };
    params.get(key).and_then(Value::as_str)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn negotiation_distinguishes_generations_and_rejects_unknown_versions() {
        assert_eq!(negotiate(&Value::Null).unwrap(), Negotiated::Legacy);
        assert_eq!(negotiate(&json!({"x": 1})).unwrap(), Negotiated::Legacy);

        let stateless = json!({"_meta": {META_PROTOCOL_VERSION: "2026-07-28"}});
        assert_eq!(
            negotiate(&stateless).unwrap(),
            Negotiated::Stateless("2026-07-28".to_string())
        );

        let legacy_meta = json!({"_meta": {META_PROTOCOL_VERSION: "2025-06-18"}});
        assert_eq!(negotiate(&legacy_meta).unwrap(), Negotiated::Legacy);

        let err = negotiate(&json!({"_meta": {META_PROTOCOL_VERSION: "1999-01-01"}})).unwrap_err();
        assert_eq!(err.code, ERR_UNSUPPORTED_PROTOCOL_VERSION);
        assert_eq!(err.data.unwrap()["supported"][0], LATEST_PROTOCOL_VERSION);

        let err = negotiate(&json!({"_meta": {META_PROTOCOL_VERSION: 7}})).unwrap_err();
        assert_eq!(err.code, -32602);
    }

    #[test]
    fn initialize_negotiation_stays_in_handshake_generation() {
        assert_eq!(negotiate_initialize_version(Some("2025-03-26")), "2025-03-26");
        assert_eq!(negotiate_initialize_version(Some("2025-11-25")), "2025-11-25");
        // Unknown newer handshake date -> newest handshake revision not after it.
        assert_eq!(negotiate_initialize_version(Some("2025-12-31")), "2025-11-25");
        // Stateless revisions cannot be negotiated through `initialize`.
        assert_eq!(negotiate_initialize_version(Some("2026-07-28")), "2025-11-25");
        assert_eq!(negotiate_initialize_version(Some("2020-01-01")), crate::PROTOCOL_VERSION);
        assert_eq!(negotiate_initialize_version(None), crate::PROTOCOL_VERSION);
    }

    #[test]
    fn stateless_decoration_adds_result_type_cache_hints_and_server_info() {
        let out = decorate_stateless_result("tools/list", json!({"tools": []}));
        assert_eq!(out["resultType"], "complete");
        assert_eq!(out["cacheScope"], "public");
        assert!(out["ttlMs"].as_u64().is_some());
        assert_eq!(out["_meta"][META_SERVER_INFO]["name"], "vos");

        let call = decorate_stateless_result("tools/call", json!({"content": []}));
        assert_eq!(call["resultType"], "complete");
        assert!(call.get("ttlMs").is_none());

        let read = decorate_stateless_result("resources/read", json!({"contents": []}));
        assert_eq!(read["cacheScope"], "private");
    }
}
