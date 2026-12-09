//! MCP Apps (SEP-1865, extension `io.modelcontextprotocol/ui`) served by VOS.
//!
//! The Constellation HUD is a self-contained HTML document exposed as the `ui://` resource
//! [`HUD_URI`]. The `vos_hud` tool links to it through `_meta.ui.resourceUri`, so hosts that
//! support MCP Apps (Claude, VS Code, ...) render the portfolio, token ROI and friction
//! warnings inline. Hosts without MCP Apps support still receive the same data as text.

use serde_json::{Value, json};
use vos_store::{Store, StoreError};

use crate::McpError;

/// URI of the Constellation HUD UI resource.
pub const HUD_URI: &str = "ui://vos/constellation";

/// MIME type of MCP App HTML resources.
pub const MCP_APP_MIME: &str = "text/html;profile=mcp-app";

/// Capability key of the MCP Apps extension.
pub const UI_EXTENSION: &str = "io.modelcontextprotocol/ui";

/// Name of the tool rendered by the HUD.
pub const HUD_TOOL: &str = "vos_hud";

/// Default number of friction warnings in the HUD payload.
pub const DEFAULT_FRICTION_LIMIT: usize = 20;

const HUD_HTML: &str = include_str!("apps/hud.html");

/// Capability advertised under `capabilities.extensions`.
pub fn ui_extension_capability() -> Value {
    json!({ "mimeTypes": [MCP_APP_MIME] })
}

/// Whether the tool result of `tool` is rendered by an MCP App (and so carries
/// `structuredContent`).
pub fn has_ui(tool: &str) -> bool {
    tool == HUD_TOOL
}

fn ui_meta() -> Value {
    json!({ "ui": { "prefersBorder": true } })
}

/// Entry for `resources/list`.
pub fn hud_resource_entry() -> Value {
    json!({
        "uri": HUD_URI,
        "name": "Constellation HUD",
        "description": "Interactive MCP App rendering the vos_hud tool result: project portfolio, token ROI and friction warnings.",
        "mimeType": MCP_APP_MIME,
        "_meta": ui_meta()
    })
}

/// Returns the `resources/read` result for a `ui://` URI served by VOS.
pub fn read_ui_resource(uri: &str) -> Option<Value> {
    (uri == HUD_URI).then(|| {
        json!({
            "contents": [{
                "uri": HUD_URI,
                "mimeType": MCP_APP_MIME,
                "text": HUD_HTML,
                "_meta": ui_meta()
            }]
        })
    })
}

/// Tool definition of `vos_hud`, linked to the HUD resource.
pub fn hud_tool_definition() -> Value {
    json!({
        "name": HUD_TOOL,
        "title": "VOS Constellation HUD",
        "description": "Show the VOS dashboard: project portfolio (health, dirty files, recovery difficulty, stale facts, leases), token ROI by command and active friction warnings. Renders inline in hosts that support MCP Apps.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "project": { "type": "string", "description": "Limit ROI and friction warnings to one project." },
                "limit": { "type": "integer", "minimum": 1, "maximum": 200, "description": "Maximum friction warnings (default 20)." }
            },
            "required": [],
            "additionalProperties": false
        },
        "_meta": { "ui": { "resourceUri": HUD_URI } }
    })
}

/// Builds the HUD payload: `{project, portfolio, roi, frictions}`.
pub fn hud_payload(
    store: &Store,
    project: Option<&str>,
    friction_limit: usize,
) -> Result<Value, McpError> {
    if let Some(name) = project
        && store.get_project_by_name(name)?.is_none()
    {
        return Err(McpError::Store(StoreError::NotFound(
            "project",
            name.to_string(),
        )));
    }
    let portfolio = store.constellation_portfolio()?;
    let roi = store.roi_report(project)?;
    let frictions = store.list_frictions(project, false, friction_limit.clamp(1, 200))?;
    Ok(json!({
        "project": project,
        "portfolio": serde_json::to_value(portfolio)?,
        "roi": serde_json::to_value(roi)?,
        "frictions": serde_json::to_value(frictions)?,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hud_html_is_self_contained_and_speaks_the_protocol() {
        assert!(HUD_HTML.contains("ui/initialize"));
        assert!(HUD_HTML.contains("ui/notifications/initialized"));
        assert!(HUD_HTML.contains("ui/notifications/tool-result"));
        assert!(HUD_HTML.contains("ui/resource-teardown"));
        assert!(!HUD_HTML.contains("innerHTML"));
        for external in ["src=\"http", "href=\"http", "@import", "fetch("] {
            assert!(!HUD_HTML.contains(external), "external reference: {external}");
        }
    }

    #[test]
    fn only_hud_uri_is_readable() {
        let read = read_ui_resource(HUD_URI).unwrap();
        assert_eq!(read["contents"][0]["mimeType"], MCP_APP_MIME);
        assert!(read_ui_resource("ui://vos/other").is_none());
        assert_eq!(hud_tool_definition()["_meta"]["ui"]["resourceUri"], HUD_URI);
    }
}
