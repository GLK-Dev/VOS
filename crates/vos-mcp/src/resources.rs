//! MCP Resources (`resources/list`, `resources/read`) and Workflow Prompts (`prompts/list`, `prompts/get`).

use serde_json::{Value, json};
use vos_core::compact::CompactStatus;
use vos_store::Store;

use crate::McpError;

/// Lists live project and portfolio MCP resources exposed by VOS.
pub(crate) fn list_resources(store: &Store) -> Result<Value, McpError> {
    let mut resources = vec![json!({
        "uri": "vos://constellation",
        "name": "Portfolio Constellation",
        "description": "Cross-project pulse, dirty Git state, recovery difficulty, and stale facts.",
        "mimeType": "application/json"
    }), crate::apps::hud_resource_entry()];

    for summary in store.list_projects()? {
        let name = summary.project.name;
        resources.push(json!({
            "uri": format!("vos://project/{name}/pack"),
            "name": format!("{name}: Context Pack"),
            "description": format!("KV-cache-stable compiled context overview for `{name}` (2000t)."),
            "mimeType": "text/markdown"
        }));
        resources.push(json!({
            "uri": format!("vos://project/{name}/status"),
            "name": format!("{name}: Compact Status"),
            "description": format!("Compact health, coverage, critical risks, and Git context for `{name}`."),
            "mimeType": "application/json"
        }));
        resources.push(json!({
            "uri": format!("vos://project/{name}/facts"),
            "name": format!("{name}: Verified Facts"),
            "description": format!("Hash-anchored active and stale engineering facts for `{name}`."),
            "mimeType": "application/json"
        }));
        resources.push(json!({
            "uri": format!("vos://project/{name}/roi"),
            "name": format!("{name}: Token ROI"),
            "description": format!("Observed token savings and CLI/MCP latency telemetry for `{name}`."),
            "mimeType": "application/json"
        }));
        resources.push(json!({
            "uri": format!("vos://project/{name}/repomap"),
            "name": format!("{name}: PageRank RepoMap"),
            "description": format!("Personalized PageRank signature outline for `{name}` (2048t)."),
            "mimeType": "text/markdown"
        }));
        resources.push(json!({
            "uri": format!("vos://project/{name}/frictions"),
            "name": format!("{name}: Friction Warnings"),
            "description": format!("Negative belief / anti-pattern warnings for `{name}`."),
            "mimeType": "application/json"
        }));
    }

    Ok(json!({ "resources": resources }))
}

/// Lists parameterized resource URI templates (`resources/templates/list`).
pub(crate) fn list_resource_templates() -> Value {
    json!({
        "resourceTemplates": [{
            "uriTemplate": "vos://project/{name}/{view}",
            "name": "Project Memory View",
            "description": "Per-project memory view; `view` is one of pack, status, facts, guard, roi, repomap, frictions.",
            "mimeType": "application/json"
        }]
    })
}

/// Reads a single `vos://` resource URI into MCP `contents`.
pub(crate) fn read_resource(store: &Store, params: &Value) -> Result<Value, McpError> {
    let uri = params
        .get("uri")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| McpError::InvalidParams("missing required parameter 'uri'".to_string()))?;

    if let Some(result) = crate::apps::read_ui_resource(uri) {
        return Ok(result);
    }
    if uri == "vos://constellation" {
        let payload = serde_json::to_string(&store.constellation_portfolio()?)?;
        return Ok(json!({
            "contents": [{ "uri": uri, "mimeType": "application/json", "text": payload }]
        }));
    }

    let Some(rest) = uri.strip_prefix("vos://project/") else {
        return Err(McpError::InvalidParams(format!(
            "unsupported resource URI `{uri}`; expected `vos://constellation` or `vos://project/<name>/<view>`"
        )));
    };
    let Some((project, view)) = rest.split_once('/') else {
        return Err(McpError::InvalidParams(format!(
            "resource URI `{uri}` must include `/<view>` (pack|status|facts|guard|roi)"
        )));
    };
    if store.get_project_by_name(project)?.is_none() {
        return Err(McpError::Store(vos_store::StoreError::NotFound(
            "project",
            project.to_string(),
        )));
    }

    let (mime, text) = match view {
        "pack" => {
            let pack = store.compile_context_pack(project, "project overview and active work", 2000)?;
            ("text/markdown", pack.rendered_markdown)
        }
        "status" => {
            let st = store.project_status(project)?;
            let pred = store.predict_recovery_difficulty(&st);
            let compact = CompactStatus::from_status(&st, Some(pred));
            ("application/json", serde_json::to_string(&compact)?)
        }
        "facts" => {
            let facts = store.list_facts(Some(project), false, 80)?;
            ("application/json", serde_json::to_string(&facts)?)
        }
        "guard" => {
            let guard = store.check_guard_rules(project, None)?;
            ("application/json", serde_json::to_string(&guard)?)
        }
        "roi" => {
            let roi = store.roi_report(Some(project))?;
            ("application/json", serde_json::to_string(&roi)?)
        }
        "repomap" => {
            let rm = store.build_repomap(project, None, 2048)?;
            ("text/markdown", rm.rendered_markdown)
        }
        "frictions" => {
            let frics = store.list_frictions(Some(project), false, 60)?;
            ("application/json", serde_json::to_string(&frics)?)
        }
        other => {
            return Err(McpError::InvalidParams(format!(
                "unknown project resource view `{other}` in `{uri}`"
            )));
        }
    };

    Ok(json!({
        "contents": [{ "uri": uri, "mimeType": mime, "text": text }]
    }))
}

/// Lists built-in workflow prompts exposed via MCP `prompts/list`.
pub(crate) fn list_prompts() -> Value {
    json!({
        "prompts": [
            {
                "name": "vos_orient",
                "description": "Compile a KV-cache-stable project orientation briefing for a goal.",
                "arguments": [
                    { "name": "project", "description": "Registered VOS project name", "required": true },
                    { "name": "goal", "description": "Task or feature goal", "required": false },
                    { "name": "budget", "description": "Token budget (default 2500)", "required": false }
                ]
            },
            {
                "name": "vos_preflight_check",
                "description": "Generate a pre-edit blast radius, co-change, fact, lease, and test checklist.",
                "arguments": [
                    { "name": "project", "description": "Registered VOS project name", "required": true },
                    { "name": "targets", "description": "Comma-separated target file paths", "required": false }
                ]
            },
            {
                "name": "vos_handoff_wrap",
                "description": "Prepare a structured end-of-session check with guardrails and token ROI.",
                "arguments": [
                    { "name": "project", "description": "Registered VOS project name", "required": true }
                ]
            }
        ]
    })
}

/// Resolves an MCP `prompts/get` request with live context from the VOS store.
pub(crate) fn get_prompt(store: &Store, params: &Value) -> Result<Value, McpError> {
    let name = params
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| McpError::InvalidParams("missing required parameter 'name'".to_string()))?;
    let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));

    let project = args
        .get("project")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| McpError::InvalidParams("prompt argument 'project' is required".to_string()))?;

    match name {
        "vos_orient" => {
            let goal = args
                .get("goal")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("orient on current repository state");
            let budget = args
                .get("budget")
                .and_then(|v| v.as_u64().or_else(|| v.as_str().and_then(|s| s.parse().ok())))
                .map(|n| n as usize)
                .unwrap_or(2500);
            let pack = store.compile_context_pack(project, goal, budget)?;
            Ok(json!({
                "description": format!("VOS orientation context for `{project}`"),
                "messages": [{
                    "role": "user",
                    "content": { "type": "text", "text": pack.rendered_markdown }
                }]
            }))
        }
        "vos_preflight_check" => {
            let targets: Vec<String> = args
                .get("targets")
                .and_then(Value::as_str)
                .map(|s| {
                    s.split(',')
                        .map(str::trim)
                        .filter(|p| !p.is_empty())
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let pre = store.preflight(project, &targets)?;
            let body = serde_json::to_string_pretty(&pre)?;
            Ok(json!({
                "description": format!("VOS preflight safety briefing for `{project}`"),
                "messages": [{
                    "role": "user",
                    "content": {
                        "type": "text",
                        "text": format!("Review this pre-edit VOS blast simulation for `{project}` before modifying files:\n```json\n{body}\n```")
                    }
                }]
            }))
        }
        "vos_handoff_wrap" => {
            let cont = store.project_continue(project)?;
            let roi = store.roi_report(Some(project))?;
            let guard = store.check_guard_rules(project, None).ok();
            let summary = json!({
                "project": project,
                "active_leases": cont.active_leases,
                "stale_facts_count": cont.stale_facts_count,
                "guard": guard,
                "roi": roi,
            });
            Ok(json!({
                "description": format!("VOS session wrap-up & handoff check for `{project}`"),
                "messages": [{
                    "role": "user",
                    "content": {
                        "type": "text",
                        "text": format!("Verify guardrails, record final verified facts/handoff, and close session cleanly:\n```json\n{}\n```", serde_json::to_string_pretty(&summary)?)
                    }
                }]
            }))
        }
        other => Err(McpError::InvalidParams(format!("unknown prompt: {other}"))),
    }
}
