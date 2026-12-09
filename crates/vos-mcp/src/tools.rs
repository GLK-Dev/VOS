//! MCP tool schemas and deterministic VOS store/indexer dispatchers.

use std::path::{Path, PathBuf};

use chrono::{Duration, Local, NaiveDate, TimeZone};
use serde::Serialize;
use serde_json::{Value, json};
use vos_core::compact::{
    CompactContinue, CompactGraph, CompactSearchHit, CompactStatus, CompactWhy,
};
use vos_core::util::now_unix;
use vos_core::{GraphDirection, ObjectKind};
use vos_indexer::{
    AgentTarget, IndexOptions, IndexReport, InitOptions, index_path_with_options, init_project,
};
use vos_store::{FrictionInput, HandoffInput, PlaybookOptions, SearchFilters, Store};

use crate::McpError;

#[derive(Serialize)]
struct McpIndexReport {
    #[serde(skip_serializing_if = "Option::is_none")]
    project: Option<String>,
    scanned: usize,
    added: usize,
    modified: usize,
    restored: usize,
    unchanged: usize,
    deleted: usize,
    skipped: usize,
    relations: usize,
    reused: usize,
    changed_dirs: usize,
    root_hash: String,
    elapsed_ms: u128,
}

impl McpIndexReport {
    fn from_report(project: Option<String>, report: &IndexReport) -> Self {
        Self {
            project,
            scanned: report.scanned,
            added: report.added,
            modified: report.modified,
            restored: report.restored,
            unchanged: report.unchanged,
            deleted: report.deleted,
            skipped: report.skipped,
            relations: report.relations,
            reused: report.reused,
            changed_dirs: report.changed_dirs,
            root_hash: report.root_hash.clone(),
            elapsed_ms: report.elapsed.as_millis(),
        }
    }
}

#[derive(Serialize)]
struct McpAllIndexReport {
    projects: Vec<McpIndexReport>,
    skipped_projects: Vec<String>,
    total_scanned: usize,
    total_added: usize,
    total_modified: usize,
    total_restored: usize,
    total_unchanged: usize,
    total_deleted: usize,
    total_relations: usize,
}

/// Returns the JSON Schema tool catalog exposed by `tools/list`.
pub(crate) fn tool_definitions() -> Vec<Value> {
    vec![
        json!({
            "name": "vos_list_projects",
            "description": "List all registered VOS projects with active/deleted object counts and root paths.",
            "inputSchema": {
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }
        }),
        json!({
            "name": "vos_continue",
            "description": "Get a token-efficient project continuation briefing (last session, entry points, active areas, risks, hub counts, and recovery prediction). Call at task start.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string", "description": "Registered VOS project name." },
                    "experimental": { "type": "boolean", "description": "Include recovery prediction (default: true)." }
                },
                "required": ["project"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "vos_status",
            "description": "Get deterministic project health, coverage ratio, documentation health, and risk summary for one project or all projects.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string", "description": "Project name (required unless all=true)." },
                    "all": { "type": "boolean", "description": "Return status across all registered projects." },
                    "experimental": { "type": "boolean", "description": "Include recovery prediction (default: true)." }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "vos_search",
            "description": "Search indexed code, docs, notes, and configs via deterministic FTS5 ranking and structural filters.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Full-text search query (optional if filters are provided)." },
                    "project": { "type": "string", "description": "Restrict search to one project." },
                    "tag": { "type": "string", "description": "Filter by exact tag." },
                    "kind": { "type": "string", "enum": ["code", "note", "doc", "config", "model", "media", "other"], "description": "Filter by object kind." },
                    "since": { "type": "string", "description": "Filter modified since date/offset (YYYY-MM-DD, today, yesterday, 7d, 12h, 2w)." },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 50, "description": "Max hits to return (default: 10)." },
                    "explain": { "type": "boolean", "description": "Include ranking signals per hit (default: false)." },
                    "include_internal": { "type": "boolean", "description": "Include internal search configs/benchmarks (default: false)." }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "vos_show",
            "description": "Inspect metadata, tags, summary, and chunk count for an indexed file or object.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "target": { "type": "string", "description": "Object ID, title, or relative/suffix file path." },
                    "project": { "type": "string", "description": "Optional project scope to disambiguate paths." }
                },
                "required": ["target"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "vos_why",
            "description": "Explain why a file matters: active area, tags, related objects, bounded dependency edges, and blast-radius impact.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "target": { "type": "string", "description": "Object ID, title, or relative/suffix file path." },
                    "project": { "type": "string", "description": "Optional project scope to disambiguate paths." },
                    "relation_limit": { "type": "integer", "minimum": 1, "maximum": 50, "description": "Max incoming/outgoing edges per direction (default: 12)." },
                    "experimental": { "type": "boolean", "description": "Include blast-radius hub impact (default: true)." }
                },
                "required": ["target"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "vos_graph",
            "description": "Explore the deterministic code/documentation dependency graph for a project or specific target file.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string", "description": "Registered VOS project name." },
                    "target": { "type": "string", "description": "Optional target file/title; omit for project hub overview." },
                    "direction": { "type": "string", "enum": ["out", "in", "both"], "description": "Traversal direction (default: both)." },
                    "depth": { "type": "integer", "minimum": 1, "maximum": 4, "description": "Traversal depth (default: 1)." },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 20, "description": "Max hubs or edges per level (default: 5)." },
                    "experimental": { "type": "boolean", "description": "Include hub importance metrics (default: true)." }
                },
                "required": ["project"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "vos_drift",
            "description": "Detect structural documentation drift across one project or all registered projects.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string", "description": "Project name (required unless all=true)." },
                    "all": { "type": "boolean", "description": "Run drift across all registered projects." }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "vos_index",
            "description": "Idempotently index or refresh a registered project, directory path, or all registered projects.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string", "description": "Project name; uses stored root_path if path is omitted." },
                    "path": { "type": "string", "description": "Filesystem path to index." },
                    "all": { "type": "boolean", "description": "Refresh all registered projects." },
                    "no_ignore": { "type": "boolean", "description": "Include files ignored by .gitignore/.vosignore." },
                    "full": { "type": "boolean", "description": "Re-read every file instead of reusing unchanged index tree leaves." }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "vos_session_start",
            "description": "Start a tracked work session for a project, recording predicted recovery difficulty and optional start note.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string", "description": "Registered VOS project name." },
                    "note": { "type": "string", "description": "Optional start/goal note." }
                },
                "required": ["project"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "vos_session_stop",
            "description": "Stop the active work session and save handoff stop note and optional recovery quality rating (1-5).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string", "description": "Optional project name when stopping a specific project session." },
                    "quality": { "type": "integer", "minimum": 1, "maximum": 5, "description": "Recovery quality score 1 (hard) to 5 (instant)." },
                    "note": { "type": "string", "description": "Concise handoff summary for the next session." }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "vos_init",
            "description": "Idempotently register a project directory, index it, and scaffold .mcp.json and .vscode/mcp.json.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Directory path to initialize (defaults to '.')." },
                    "name": { "type": "string", "description": "Explicit project name (defaults to directory slug)." },
                    "description": { "type": "string", "description": "Optional short description." },
                    "index": { "type": "boolean", "description": "Index directory immediately (default: true)." },
                    "setup_mcp": { "type": "boolean", "description": "Scaffold .mcp.json and .vscode/mcp.json (default: true)." },
                    "hooks": { "type": "boolean", "description": "Scaffold Claude Code and Git hooks (default: false)." },
                    "agents": { "type": "array", "items": { "type": "string" }, "description": "Agents to scaffold: claude, cursor, copilot, codex or all." },
                    "force": { "type": "boolean", "description": "Overwrite existing 'vos' MCP entries (default: false)." },
                    "no_ignore": { "type": "boolean", "description": "Include ignored files when indexing (default: false)." }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "vos_coverage",
            "description": "Report relation-weighted documentation coverage by area and optional doc quality scores.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string", "description": "Registered VOS project name." },
                    "experimental": { "type": "boolean", "description": "Include documentation quality metrics (default: true)." }
                },
                "required": ["project"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "vos_evolution",
            "description": "Summarize added/modified/deleted activity, emerging hotspots, and unresolved signals since a date or offset.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string", "description": "Registered VOS project name." },
                    "since": { "type": "string", "description": "Start date/offset (YYYY-MM-DD, 30d, 2w, today; default: 30d)." }
                },
                "required": ["project"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "vos_changed_since",
            "description": "List files added, modified, or deleted since a date or relative offset.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "since": { "type": "string", "description": "Start date/offset (YYYY-MM-DD, 7d, 12h, today, yesterday)." },
                    "project": { "type": "string", "description": "Optional project filter." }, "limit": { "type": "integer", "minimum": 1, "maximum": 200, "description": "Max tags to return (default: 50)." }
                },
                "required": ["since"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "vos_related",
            "description": "Find files deterministically related to a target via directory proximity, shared tags, co-activity, or links.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "target": { "type": "string", "description": "Object ID, title, or relative/suffix file path." },
                    "project": { "type": "string", "description": "Optional project scope." },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 30, "description": "Max related hits (default: 8)." }
                },
                "required": ["target"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "vos_snapshot",
            "description": "Create, list, or compare live project state against saved VOS snapshots.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["create", "list", "compare_live"], "description": "Operation mode (default: list)." },
                    "project": { "type": "string", "description": "Project name (required for compare_live or single create)." },
                    "all": { "type": "boolean", "description": "For action=create, snapshot all registered projects." },
                    "label": { "type": "string", "description": "Optional label when creating a snapshot." },
                    "from_id": { "type": "integer", "description": "Optional snapshot ID to compare against live state." },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 50, "description": "Max snapshots to list (default: 10)." }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "vos_doctor",
            "description": "Check SQLite + FTS5 integrity, orphan objects, stale deleted relations, and missing project root paths.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "repair": { "type": "boolean", "description": "Repair FTS5 drift and clean stale state (default: false)." }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "vos_tags",
            "description": "List all attached tags with object counts (optionally scoped to one project).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string", "description": "Optional project filter." }, "limit": { "type": "integer", "minimum": 1, "maximum": 200, "description": "Max tags to return (default: 50)." }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "vos_tag",
            "description": "Attach one or more manual tags to an indexed file or object.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "target": { "type": "string", "description": "Object ID, title, or relative/suffix file path." },
                    "tags": { "type": "array", "items": { "type": "string" }, "minItems": 1, "description": "Tag names to attach." },
                    "project": { "type": "string", "description": "Optional project scope." }
                },
                "required": ["target", "tags"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "vos_untag",
            "description": "Remove one or more manual tags from an indexed file or object.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "target": { "type": "string", "description": "Object ID, title, or relative/suffix file path." },
                    "tags": { "type": "array", "items": { "type": "string" }, "minItems": 1, "description": "Tag names to remove." },
                    "project": { "type": "string", "description": "Optional project scope." }
                },
                "required": ["target", "tags"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "vos_archaeology",
            "description": "Inspect Git commits, temporal co-change partners (hidden coupling), doc references, and work sessions for a file.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "target": { "type": "string", "description": "Object ID, title, or relative/suffix file path." },
                    "project": { "type": "string", "description": "Optional project scope." },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 50, "description": "Max commits and co-change partners (default: 10)." }
                },
                "required": ["target"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "vos_slice",
            "description": "Read a targeted symbol or line-range slice of a file (with line numbers), or list the file's symbol outline in minimal tokens.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "target": { "type": "string", "description": "Object ID, title, or relative/suffix file path." },
                    "project": { "type": "string", "description": "Optional project scope." },
                    "symbol": { "type": "string", "description": "Symbol name to extract cleanly by exact line span." },
                    "start_line": { "type": "integer", "minimum": 1, "description": "Optional 1-based start line." },
                    "end_line": { "type": "integer", "minimum": 1, "description": "Optional 1-based end line." }
                },
                "required": ["target"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "vos_symbols",
            "description": "Search code functions/structs/traits/headings across indexed files via symbols_fts, or list symbols in one file.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "FTS5 symbol name/signature query." },
                    "file": { "type": "string", "description": "Target file to list all symbols for." },
                    "project": { "type": "string", "description": "Optional project filter." },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 100, "description": "Max hits (default: 25)." }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "vos_fact",
            "description": "Add, list, verify, or archive hash-anchored project facts. Facts added by agents start as 'proposed' and enter context packs only after verify with evidence (test passed, commit landed, user confirmed); verified facts turn 'stale' when bound files change. Text is linted on write: transcripts, shell output, and injection phrases are rejected; directives ('always…', 'never…') require rule=true. Agent proposals need a project or file anchor.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["add", "list", "verify", "archive"], "description": "Operation mode." },
                    "project": { "type": "string", "description": "Project name." },
                    "text": { "type": "string", "description": "Fact statement (required for action=add)." },
                    "rule": { "type": "boolean", "description": "Record an explicit rule that may be phrased as a directive (action=add)." },
                    "file": { "type": "string", "description": "Optional file path to anchor with SHA-256 content_hash." },
                    "symbol": { "type": "string", "description": "Optional symbol anchor." },
                    "author": { "type": "string", "description": "Author/agent identifier." },
                    "id": { "type": "string", "description": "Fact ID (required for verify/archive)." },
                    "evidence": { "type": "string", "description": "Verification evidence, e.g. 'test:cargo test -p core', 'commit:<sha>', 'user' (required for verify; on add it verifies the fact immediately)." },
                    "include_archived": { "type": "boolean", "description": "Include archived facts when listing." },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 200 }
                },
                "required": ["action"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "vos_claim",
            "description": "Claim a directory/area lease in a project to prevent parallel-agent edit collisions.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "area": { "type": "string" },
                    "agent": { "type": "string" },
                    "ttl_mins": { "type": "integer", "minimum": 1, "maximum": 1440 },
                    "note": { "type": "string" }
                },
                "required": ["project", "area", "agent"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "vos_release",
            "description": "Release active area leases in a project.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "area": { "type": "string" },
                    "agent": { "type": "string" }
                },
                "required": ["project"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "vos_handoff",
            "description": "Record a structured handoff note between agents/sessions (releases sender leases by default).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "from": { "type": "string" },
                    "summary": { "type": "string" },
                    "to": { "type": "string" },
                    "next": { "type": "string" },
                    "files": { "type": "array", "items": { "type": "string" } },
                    "keep_leases": { "type": "boolean" }
                },
                "required": ["project", "from", "summary"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "vos_recall",
            "description": "Search across all registered projects' verified facts, handoffs, session notes, Git commits, and code/docs. Returns `no_relevant_memory: true` with no hits when nothing covers enough of the query's content words.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 40 }
                },
                "required": ["query"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "vos_guard",
            "description": "Check declarative architectural guardrails (vos.rules.toml) against graph relations and source imports.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "rules": { "type": "string", "description": "Optional path to vos.rules.toml." }
                },
                "required": ["project"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "vos_affected_tests",
            "description": "Find impacted test files and minimal verification commands for target files (or dirty/recent files when omitted).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "targets": { "type": "array", "items": { "type": "string" } }
                },
                "required": ["project"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "vos_preflight",
            "description": "Run a pre-edit blast simulation combining dependents, temporal co-changes, anchored facts, active leases, open questions, and affected tests.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "targets": { "type": "array", "items": { "type": "string" } }
                },
                "required": ["project"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "vos_pack",
            "description": "Compile a deterministic KV-cache-stable value-per-token context pack strictly within `budget` tokens. Sets `no_relevant_memory: true` (and omits goal-ranked code) when nothing indexed is relevant to the goal. Reports `task_type` (test_lookup, stack_trace, edit, doc_question, general), which routes the budget: affected tests, stack-frame slices, ripple neighbors, docs or the RepoMap.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "goal": { "type": "string" },
                    "budget": { "type": "integer", "minimum": 128, "maximum": 128000 },
                    "prefix_stable": { "type": "boolean", "description": "Place immutable facts/symbols before volatile git/session tail (default true)." }
                },
                "required": ["project", "goal"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "vos_calibrate",
            "description": "Compute empirical recovery prediction weights and false-alarm / missed-difficulty metrics from completed work_sessions.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" }
                },
                "required": [],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "vos_constellation",
            "description": "Return a multi-project Constellation HUD portfolio snapshot showing pulse, dirty Git state, recovery difficulty, stale facts, and active leases.",
            "inputSchema": {
                "type": "object",
                "properties": {},
                "required": [],
                "additionalProperties": false
            }
        }),
        crate::apps::hud_tool_definition(),
        json!({
            "name": "vos_roi",
            "description": "Aggregate observed token savings vs full corpus size and execution latency across VOS calls.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" }
                },
                "required": [],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "vos_discover",
            "description": "Discover additional VOS MCP tools by keyword when connected with `--profile core` (reduces schema overhead).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string" }
                },
                "required": [],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "vos_repomap",
            "description": "Build a token-budgeted Personalized PageRank RepoMap of symbol outlines weighted by dirty files and focus query.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "focus": { "type": "string" },
                    "budget": { "type": "integer", "minimum": 128, "maximum": 32000 }
                },
                "required": ["project"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "vos_friction",
            "description": "Manage hash-anchored negative/friction memory warnings (actions: add, list, search, confirm, dismiss).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["add", "list", "search", "confirm", "dismiss"] },
                    "project": { "type": "string" },
                    "id": { "type": "string" },
                    "query": { "type": "string" },
                    "symptom": { "type": "string" },
                    "avoid": { "type": "string" },
                    "resolution": { "type": "string" },
                    "file": { "type": "string" },
                    "symbol": { "type": "string" },
                    "all": { "type": "boolean" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 100 }
                },
                "required": ["action"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "vos_skills",
            "description": "Procedural memory: playbooks distilled from verified successful sessions, rendered as Agent Skills SKILL.md text (read-only; use `vos skill export` to write files). Action `taxonomy` counts episodic/semantic/procedural memory.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["list", "taxonomy"] },
                    "project": { "type": "string" },
                    "min_sessions": { "type": "integer", "minimum": 1, "maximum": 100 },
                    "min_quality": { "type": "integer", "minimum": 1, "maximum": 5 }
                },
                "required": ["project"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "vos_sync",
            "description": "Export or import Git-portable `.vos/memory.jsonl` project memory (facts, frictions, handoffs).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["export", "import"] },
                    "project": { "type": "string" },
                    "path": { "type": "string" }
                },
                "required": ["action", "project"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "vos_callers",
            "description": "Query AST or SCIP symbol-level callers/implementors (or outgoing callees) for a symbol.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "symbol": { "type": "string" },
                    "callees": { "type": "boolean" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 100 }
                },
                "required": ["project", "symbol"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "vos_ripple",
            "description": "Edit ripple of a symbol before a multi-file change: definitions, callers, callees, affected tests and Git co-change partners, merged into a ranked edit set with test commands.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "symbol": { "type": "string" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 100 }
                },
                "required": ["project", "symbol"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "vos_utility",
            "description": "Learned pack utilities: per-kind and per-item Shapley / leave-one-out credit of packed items against files changed after each logged pack, plus the multipliers the packer applies.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "limit": { "type": "integer", "minimum": 0, "maximum": 100 }
                },
                "required": ["project"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "vos_scip_import",
            "description": "Import compiler-accurate SCIP JSON definitions and reference edges (`scip print --json`).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "path": { "type": "string" }
                },
                "required": ["project", "path"],
                "additionalProperties": false
            }
        }),
    ]
}

const CORE_TOOL_NAMES: &[&str] = &[
    "vos_list_projects",
    "vos_continue",
    "vos_pack",
    "vos_preflight",
    "vos_guard",
    "vos_search",
    "vos_fact",
    "vos_discover",
];

/// Returns the compact 8-tool schema subset exposed under `McpProfile::Core`.
pub(crate) fn core_tool_definitions() -> Vec<Value> {
    tool_definitions()
        .into_iter()
        .filter(|def| {
            def.get("name")
                .and_then(Value::as_str)
                .is_some_and(|n| CORE_TOOL_NAMES.contains(&n))
        })
        .collect()
}

/// Executes an MCP tool call and returns a compact serialized JSON payload.
pub(crate) fn execute_tool(store: &mut Store, name: &str, args: &Value) -> Result<Value, McpError> {
    let args_obj = match args {
        Value::Null => json!({}),
        Value::Object(_) => args.clone(),
        _ => return Err(McpError::InvalidParams("arguments must be a JSON object".into())),
    };

    match name {
        "vos_list_projects" => {
            let projects = store.list_projects()?;
            Ok(serde_json::to_value(projects)?)
        }
        "vos_continue" => {
            let project = require_str(&args_obj, "project")?;
            let experimental = opt_bool(&args_obj, "experimental")?.unwrap_or(true);
            let cont = store.project_continue(project)?;
            let prediction = if experimental {
                let st = store.project_status(project)?;
                Some(store.predict_recovery_difficulty(&st))
            } else {
                None
            };
            Ok(serde_json::to_value(CompactContinue::from_continue(
                &cont,
                prediction,
            ))?)
        }
        "vos_status" => handle_status(store, &args_obj),
        "vos_search" => handle_search(store, &args_obj),
        "vos_show" => {
            let target = require_str(&args_obj, "target")?;
            let project = opt_str(&args_obj, "project")?;
            let details = store.show_object_scoped(target, project)?;
            Ok(serde_json::to_value(details)?)
        }
        "vos_why" => {
            let target = require_str(&args_obj, "target")?;
            let project = opt_str(&args_obj, "project")?;
            let relation_limit = opt_usize(&args_obj, "relation_limit")?.unwrap_or(12).clamp(1, 50);
            let experimental = opt_bool(&args_obj, "experimental")?.unwrap_or(true);
            let why = store.why_object(target, project)?;
            let impact = if experimental {
                Some(store.experimental_why_impact(&why.object.id)?)
            } else {
                None
            };
            Ok(serde_json::to_value(CompactWhy::from_why(
                &why,
                relation_limit,
                impact,
            ))?)
        }
        "vos_graph" => handle_graph(store, &args_obj),
        "vos_drift" => {
            let all = opt_bool(&args_obj, "all")?.unwrap_or(false);
            let project = opt_str(&args_obj, "project")?;
            if all {
                let reports = store.all_project_drifts()?;
                Ok(serde_json::to_value(reports)?)
            } else if let Some(proj) = project {
                let report = store.project_drift(proj)?;
                Ok(serde_json::to_value(report)?)
            } else {
                Err(McpError::InvalidParams(
                    "provide 'project' or set 'all': true".into(),
                ))
            }
        }
        "vos_index" => handle_index(store, &args_obj),
        "vos_session_start" => {
            let project = require_str(&args_obj, "project")?;
            let note = opt_str(&args_obj, "note")?;
            let session = store.start_session(project, note)?;
            Ok(serde_json::to_value(session)?)
        }
        "vos_session_stop" => {
            let project = opt_str(&args_obj, "project")?;
            let note = opt_str(&args_obj, "note")?;
            let quality = opt_u8(&args_obj, "quality")?;
            let session = store.stop_session(project, quality, note)?;
            Ok(serde_json::to_value(session)?)
        }
        "vos_init" => handle_init(store, &args_obj),
        "vos_coverage" => {
            let project = require_str(&args_obj, "project")?;
            let experimental = opt_bool(&args_obj, "experimental")?.unwrap_or(true);
            let coverage = store.project_coverage(project)?;
            let doc_quality = if experimental {
                Some(store.experimental_doc_quality(project)?)
            } else {
                None
            };
            Ok(json!({
                "coverage": coverage,
                "doc_quality": doc_quality
            }))
        }
        "vos_evolution" => {
            let project = require_str(&args_obj, "project")?;
            let since_raw = opt_str(&args_obj, "since")?.unwrap_or("30d");
            let since_ts = parse_since_arg(since_raw)?;
            let evo = store.project_evolution(project, since_ts, since_raw)?;
            Ok(serde_json::to_value(evo)?)
        }
        "vos_changed_since" => {
            let since_raw = require_str(&args_obj, "since")?;
            let since_ts = parse_since_arg(since_raw)?;
            let project = opt_str(&args_obj, "project")?;
            let report = store.changed_since(since_ts, since_raw, project)?;
            Ok(serde_json::to_value(report)?)
        }
        "vos_related" => {
            let target = require_str(&args_obj, "target")?;
            let project = opt_str(&args_obj, "project")?;
            let limit = opt_usize(&args_obj, "limit")?.unwrap_or(8).clamp(1, 30);
            let hits = store.find_related(target, project, limit)?;
            Ok(serde_json::to_value(hits)?)
        }
        "vos_snapshot" => handle_snapshot(store, &args_obj),
        "vos_doctor" => {
            let repair = opt_bool(&args_obj, "repair")?.unwrap_or(false);
            let report = store.doctor(repair)?;
            Ok(serde_json::to_value(report)?)
        }
        "vos_tags" => {
            let project = opt_str(&args_obj, "project")?;
            let limit = opt_usize(&args_obj, "limit")?.unwrap_or(50).clamp(1, 200);
            let tags = store.list_tags(project, limit)?;
            Ok(serde_json::to_value(tags)?)
        }
        "vos_tag" => {
            let target = require_str(&args_obj, "target")?;
            let project = opt_str(&args_obj, "project")?;
            let tags = require_str_array(&args_obj, "tags")?;
            let obj = store.add_tags_scoped(target, project, &tags)?;
            Ok(serde_json::to_value(obj)?)
        }
        "vos_untag" => {
            let target = require_str(&args_obj, "target")?;
            let project = opt_str(&args_obj, "project")?;
            let tags = require_str_array(&args_obj, "tags")?;
            let obj = store.remove_tags_scoped(target, project, &tags)?;
            Ok(serde_json::to_value(obj)?)
        }
        "vos_archaeology" => {
            let target = require_str(&args_obj, "target")?;
            let project = opt_str(&args_obj, "project")?;
            let limit = opt_usize(&args_obj, "limit")?.unwrap_or(10).clamp(1, 50);
            let rep = store.project_archaeology(target, project, limit)?;
            Ok(serde_json::to_value(rep)?)
        }
        "vos_slice" => {
            let target = require_str(&args_obj, "target")?;
            let project = opt_str(&args_obj, "project")?;
            let symbol = opt_str(&args_obj, "symbol")?;
            let start_line = opt_usize(&args_obj, "start_line")?;
            let end_line = opt_usize(&args_obj, "end_line")?;
            let slice = store.slice_object(target, project, symbol, start_line, end_line)?;
            Ok(serde_json::to_value(slice)?)
        }
        "vos_symbols" => {
            let project = opt_str(&args_obj, "project")?;
            let limit = opt_usize(&args_obj, "limit")?.unwrap_or(25).clamp(1, 100);
            if let Some(file) = opt_str(&args_obj, "file")? {
                let syms = store.list_file_symbols(file, project)?;
                Ok(serde_json::to_value(syms)?)
            } else if let Some(query) = opt_str(&args_obj, "query")? {
                let syms = store.search_symbols(query, project, limit)?;
                Ok(serde_json::to_value(syms)?)
            } else {
                Err(McpError::InvalidParams("provide 'query' or 'file'".into()))
            }
        }
        "vos_fact" => handle_fact_tool(store, &args_obj),
        "vos_claim" => {
            let project = require_str(&args_obj, "project")?;
            let area = require_str(&args_obj, "area")?;
            let agent = require_str(&args_obj, "agent")?;
            let ttl_mins = opt_usize(&args_obj, "ttl_mins")?.unwrap_or(30) as u64;
            let note = opt_str(&args_obj, "note")?;
            Ok(serde_json::to_value(store.claim_area(project, area, agent, ttl_mins, note)?)?)
        }
        "vos_release" => {
            let project = require_str(&args_obj, "project")?;
            let area = opt_str(&args_obj, "area")?;
            let agent = opt_str(&args_obj, "agent")?;
            let count = store.release_area(project, area, agent)?;
            Ok(json!({ "released": count }))
        }
        "vos_handoff" => {
            let project = require_str(&args_obj, "project")?;
            let from = require_str(&args_obj, "from")?;
            let summary = require_str(&args_obj, "summary")?;
            let to = opt_str(&args_obj, "to")?;
            let next = opt_str(&args_obj, "next")?;
            let keep_leases = opt_bool(&args_obj, "keep_leases")?.unwrap_or(false);
            let files: Vec<String> = match args_obj.get("files") {
                None | Some(Value::Null) => Vec::new(),
                Some(Value::Array(arr)) => arr
                    .iter()
                    .filter_map(Value::as_str)
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect(),
                Some(_) => return Err(McpError::InvalidParams("'files' must be a string array".into())),
            };
            Ok(serde_json::to_value(store.record_handoff(HandoffInput {
                project_name: project,
                from_agent: from,
                to_agent: to,
                summary,
                next_step: next,
                files: &files,
                release_leases: !keep_leases,
            })?)?)
        }
        "vos_recall" => {
            let query = require_str(&args_obj, "query")?;
            let limit = opt_usize(&args_obj, "limit")?.unwrap_or(15).clamp(1, 40);
            Ok(serde_json::to_value(store.recall_solutions(query, limit)?)?)
        }
        "vos_guard" => {
            let project = require_str(&args_obj, "project")?;
            let rules = opt_str(&args_obj, "rules")?.map(std::path::PathBuf::from);
            Ok(serde_json::to_value(store.check_guard_rules(project, rules.as_deref())?)?)
        }
        "vos_affected_tests" => {
            let project = require_str(&args_obj, "project")?;
            let targets = opt_str_array(&args_obj, "targets")?;
            Ok(serde_json::to_value(store.affected_tests(project, &targets)?)?)
        }
        "vos_preflight" => {
            let project = require_str(&args_obj, "project")?;
            let targets = opt_str_array(&args_obj, "targets")?;
            Ok(serde_json::to_value(store.preflight(project, &targets)?)?)
        }
        "vos_pack" => {
            let project = require_str(&args_obj, "project")?;
            let goal = require_str(&args_obj, "goal")?;
            let budget = opt_usize(&args_obj, "budget")?.unwrap_or(4000).clamp(128, 128_000);
            let prefix_stable = opt_bool(&args_obj, "prefix_stable")?.unwrap_or(true);
            Ok(serde_json::to_value(
                store.compile_context_pack_with_options(project, goal, budget, prefix_stable)?,
            )?)
        }
        "vos_calibrate" => {
            let project = opt_str(&args_obj, "project")?;
            Ok(serde_json::to_value(store.calibrate_recovery(project)?)?)
        }
        "vos_constellation" => {
            Ok(serde_json::to_value(store.constellation_portfolio()?)?)
        }
        "vos_roi" => {
            let project = opt_str(&args_obj, "project")?;
            Ok(serde_json::to_value(store.roi_report(project)?)?)
        }
        "vos_hud" => {
            let project = opt_str(&args_obj, "project")?;
            let limit = opt_usize(&args_obj, "limit")?.unwrap_or(crate::apps::DEFAULT_FRICTION_LIMIT);
            crate::apps::hud_payload(store, project, limit)
        }
        "vos_discover" => {
            let q = opt_str(&args_obj, "query")?.map(str::to_lowercase);
            let matches: Vec<Value> = tool_definitions()
                .into_iter()
                .filter(|t| {
                    let Some(ref term) = q else {
                        return true;
                    };
                    let n = t.get("name").and_then(Value::as_str).unwrap_or("").to_lowercase();
                    let d = t.get("description").and_then(Value::as_str).unwrap_or("").to_lowercase();
                    n.contains(term) || d.contains(term)
                })
                .take(25)
                .map(|t| {
                    json!({
                        "name": t["name"],
                        "description": t["description"],
                        "required": t["inputSchema"]["required"],
                    })
                })
                .collect();
            Ok(json!({ "tools": matches }))
        }
        "vos_repomap" => {
            let project = require_str(&args_obj, "project")?;
            let focus = opt_str(&args_obj, "focus")?;
            let budget = opt_usize(&args_obj, "budget")?.unwrap_or(2048).clamp(128, 32_000);
            Ok(serde_json::to_value(store.build_repomap(project, focus, budget)?)?)
        }
        "vos_friction" => handle_friction(store, &args_obj),
        "vos_skills" => {
            let project = require_str(&args_obj, "project")?;
            match opt_str(&args_obj, "action")?.unwrap_or("list") {
                "list" => {
                    let mut opts = PlaybookOptions::default();
                    if let Some(n) = opt_usize(&args_obj, "min_sessions")? {
                        opts.min_sessions = n.clamp(1, 100);
                    }
                    if let Some(q) = opt_usize(&args_obj, "min_quality")? {
                        opts.min_quality = u8::try_from(q.clamp(1, 5)).unwrap_or(4);
                    }
                    let skills: Vec<Value> = store
                        .distill_playbooks(project, opts)?
                        .into_iter()
                        .map(|pb| {
                            let skill_md = vos_core::render_skill_md(&pb);
                            json!({ "playbook": pb, "skill_md": skill_md })
                        })
                        .collect();
                    Ok(json!({ "project": project, "skills": skills }))
                }
                "taxonomy" => Ok(serde_json::to_value(store.memory_taxonomy(project)?)?),
                other => Err(McpError::InvalidParams(format!(
                    "invalid vos_skills action '{other}'; expected list or taxonomy"
                ))),
            }
        }
        "vos_sync" => {
            let action = require_str(&args_obj, "action")?;
            let project = require_str(&args_obj, "project")?;
            let path = opt_str(&args_obj, "path")?.map(std::path::PathBuf::from);
            match action {
                "export" => Ok(serde_json::to_value(store.export_project_sync(project, path.as_deref())?)?),
                "import" => Ok(serde_json::to_value(store.import_project_sync(project, path.as_deref())?)?),
                other => Err(McpError::InvalidParams(format!(
                    "invalid vos_sync action '{other}'; expected export or import"
                ))),
            }
        }
        "vos_callers" => {
            let project = require_str(&args_obj, "project")?;
            let symbol = require_str(&args_obj, "symbol")?;
            let callees = opt_bool(&args_obj, "callees")?.unwrap_or(false);
            let limit = opt_usize(&args_obj, "limit")?.unwrap_or(25).clamp(1, 100);
            let edges = if callees {
                store.symbol_callees(project, symbol, limit)?
            } else {
                store.symbol_callers(project, symbol, limit)?
            };
            Ok(serde_json::to_value(edges)?)
        }
        "vos_ripple" => {
            let project = require_str(&args_obj, "project")?;
            let symbol = require_str(&args_obj, "symbol")?;
            let limit = opt_usize(&args_obj, "limit")?.unwrap_or(25).clamp(1, 100);
            Ok(serde_json::to_value(store.symbol_ripple(project, symbol, limit)?)?)
        }
        "vos_utility" => {
            let project = require_str(&args_obj, "project")?;
            let limit = opt_usize(&args_obj, "limit")?.unwrap_or(10).min(100);
            Ok(serde_json::to_value(store.pack_utility_report(project, limit)?)?)
        }
        "vos_scip_import" => {
            let project = require_str(&args_obj, "project")?;
            let path = require_str(&args_obj, "path")?;
            Ok(serde_json::to_value(
                store.import_scip_json(project, Path::new(path))?,
            )?)
        }
        _ => Err(McpError::UnknownTool(name.to_string())),
    }
}

fn handle_friction(store: &mut Store, args: &Value) -> Result<Value, McpError> {
    let action = require_str(args, "action")?;
    match action {
        "add" => {
            let project = require_str(args, "project")?;
            let symptom = require_str(args, "symptom")?;
            let avoid = require_str(args, "avoid")?;
            let resolution = opt_str(args, "resolution")?;
            let file = opt_str(args, "file")?;
            let symbol = opt_str(args, "symbol")?;
            Ok(serde_json::to_value(store.add_friction(FrictionInput {
                project_name: project,
                symptom,
                avoid_pattern: avoid,
                resolution,
                path: file,
                symbol,
            })?)?)
        }
        "list" => {
            let project = opt_str(args, "project")?;
            let all = opt_bool(args, "all")?.unwrap_or(false);
            let limit = opt_usize(args, "limit")?.unwrap_or(30).clamp(1, 100);
            Ok(serde_json::to_value(store.list_frictions(project, all, limit)?)?)
        }
        "search" => {
            let query = require_str(args, "query")?;
            let project = opt_str(args, "project")?;
            let limit = opt_usize(args, "limit")?.unwrap_or(20).clamp(1, 100);
            Ok(serde_json::to_value(store.search_frictions(query, project, limit)?)?)
        }
        "confirm" => {
            let id = require_str(args, "id")?;
            Ok(serde_json::to_value(store.confirm_friction(id)?)?)
        }
        "dismiss" => {
            let id = require_str(args, "id")?;
            Ok(serde_json::to_value(store.dismiss_friction(id)?)?)
        }
        other => Err(McpError::InvalidParams(format!(
            "invalid vos_friction action '{other}'; expected add, list, search, confirm, or dismiss"
        ))),
    }
}

fn handle_status(store: &Store, args: &Value) -> Result<Value, McpError> {
    let all = opt_bool(args, "all")?.unwrap_or(false);
    let experimental = opt_bool(args, "experimental")?.unwrap_or(true);
    let project = opt_str(args, "project")?;
    if all {
        let projects = store.list_projects()?;
        let mut out = Vec::with_capacity(projects.len());
        for p in projects {
            let st = store.project_status(&p.project.name)?;
            let pred = if experimental {
                Some(store.predict_recovery_difficulty(&st))
            } else {
                None
            };
            out.push(CompactStatus::from_status(&st, pred));
        }
        return Ok(serde_json::to_value(out)?);
    }
    let proj = project.ok_or_else(|| {
        McpError::InvalidParams("provide 'project' or set 'all': true".into())
    })?;
    let st = store.project_status(proj)?;
    let pred = if experimental {
        Some(store.predict_recovery_difficulty(&st))
    } else {
        None
    };
    Ok(serde_json::to_value(CompactStatus::from_status(&st, pred))?)
}

fn handle_search(store: &Store, args: &Value) -> Result<Value, McpError> {
    let query = opt_str(args, "query")?;
    let project = opt_str(args, "project")?;
    let tag = opt_str(args, "tag")?;
    let kind = match opt_str(args, "kind")? {
        Some(raw) => Some(parse_object_kind(raw)?),
        None => None,
    };
    let since = match opt_str(args, "since")? {
        Some(raw) => Some(parse_since_arg(raw)?),
        None => None,
    };
    let limit = opt_usize(args, "limit")?.unwrap_or(10).clamp(1, 50);
    let explain = opt_bool(args, "explain")?.unwrap_or(false);
    let include_internal = opt_bool(args, "include_internal")?.unwrap_or(false);
    let semantic = opt_bool(args, "semantic")?.unwrap_or(false);

    if query.is_none() && tag.is_none() && kind.is_none() && since.is_none() {
        return Err(McpError::InvalidParams(
            "provide 'query' or at least one filter ('tag', 'kind', 'since')".into(),
        ));
    }

    let root_prefix = match project {
        Some(name) => store
            .get_project_by_name(name)?
            .and_then(|p| p.root_path),
        None => None,
    };

    let filters = SearchFilters {
        project,
        tag,
        kind,
        since,
        limit,
        include_internal,
    };
    let hits = if semantic {
        let q = query.ok_or_else(|| {
            McpError::InvalidParams("semantic search requires a 'query' string".into())
        })?;
        store.search_semantic_rrf(q, filters)?
    } else {
        store.search_with_filters(query, filters)?
    };

    let compact_hits: Vec<CompactSearchHit> = hits
        .iter()
        .map(|h| CompactSearchHit::from_hit(h, root_prefix.as_deref(), explain))
        .collect();
    Ok(serde_json::to_value(compact_hits)?)
}

fn handle_graph(store: &Store, args: &Value) -> Result<Value, McpError> {
    let project = require_str(args, "project")?;
    let target = opt_str(args, "target")?;
    let direction = match opt_str(args, "direction")? {
        Some("out") | Some("outgoing") => GraphDirection::Outgoing,
        Some("in") | Some("incoming") => GraphDirection::Incoming,
        Some("both") | None => GraphDirection::Both,
        Some(other) => {
            return Err(McpError::InvalidParams(format!(
                "invalid direction '{other}' (expected out|in|both)"
            )));
        }
    };
    let depth = opt_usize(args, "depth")?.unwrap_or(1).clamp(1, 4);
    let limit = opt_usize(args, "limit")?.unwrap_or(5).clamp(1, 20);
    let experimental = opt_bool(args, "experimental")?.unwrap_or(true);

    let graph = store.project_graph(project, target, direction, depth, limit)?;
    let importance = if experimental {
        Some(store.experimental_hub_importance(project, limit)?)
    } else {
        None
    };
    Ok(serde_json::to_value(CompactGraph::from_graph(
        &graph,
        importance,
    ))?)
}

fn handle_index(store: &mut Store, args: &Value) -> Result<Value, McpError> {
    let all = opt_bool(args, "all")?.unwrap_or(false);
    let no_ignore = opt_bool(args, "no_ignore")?.unwrap_or(false);
    let full = opt_bool(args, "full")?.unwrap_or(false);
    let project = opt_str(args, "project")?.map(ToString::to_string);
    let path = opt_str(args, "path")?.map(PathBuf::from);

    if all {
        let projects = store.list_projects()?;
        let mut entries = Vec::new();
        let mut skipped_projects = Vec::new();
        let mut total_scanned = 0_usize;
        let mut total_added = 0_usize;
        let mut total_modified = 0_usize;
        let mut total_restored = 0_usize;
        let mut total_unchanged = 0_usize;
        let mut total_deleted = 0_usize;
        let mut total_relations = 0_usize;

        for item in projects {
            let Some(root) = item.project.root_path.as_deref() else {
                skipped_projects.push(format!("{} (no root_path)", item.project.name));
                continue;
            };
            let root_path = Path::new(root);
            if !root_path.exists() {
                skipped_projects.push(format!("{} (missing: {root})", item.project.name));
                continue;
            }
            let report = index_path_with_options(
                store,
                root_path,
                Some(&item.project.name),
                IndexOptions { no_ignore, full },
            )?;
            total_scanned += report.scanned;
            total_added += report.added;
            total_modified += report.modified;
            total_restored += report.restored;
            total_unchanged += report.unchanged;
            total_deleted += report.deleted;
            total_relations += report.relations;
            entries.push(McpIndexReport::from_report(Some(item.project.name), &report));
        }

        return Ok(serde_json::to_value(McpAllIndexReport {
            projects: entries,
            skipped_projects,
            total_scanned,
            total_added,
            total_modified,
            total_restored,
            total_unchanged,
            total_deleted,
            total_relations,
        })?);
    }

    let target_path = match (path, project.as_deref()) {
        (Some(p), _) => p,
        (None, Some(proj_name)) => {
            let proj = store.get_project_by_name(proj_name)?.ok_or_else(|| {
                McpError::InvalidParams(format!("project not found: {proj_name}"))
            })?;
            let root = proj.root_path.ok_or_else(|| {
                McpError::InvalidParams(format!(
                    "project '{proj_name}' has no root_path; pass 'path' explicitly"
                ))
            })?;
            PathBuf::from(root)
        }
        (None, None) => {
            return Err(McpError::InvalidParams(
                "provide 'path', 'project', or set 'all': true".into(),
            ));
        }
    };

    let report = index_path_with_options(
        store,
        &target_path,
        project.as_deref(),
        IndexOptions { no_ignore, full },
    )?;
    Ok(serde_json::to_value(McpIndexReport::from_report(
        project,
        &report,
    ))?)
}

fn handle_init(store: &mut Store, args: &Value) -> Result<Value, McpError> {
    let raw_path = opt_str(args, "path")?.unwrap_or(".");
    let name = opt_str(args, "name")?;
    let description = opt_str(args, "description")?;
    let index = opt_bool(args, "index")?.unwrap_or(true);
    let setup_mcp = opt_bool(args, "setup_mcp")?.unwrap_or(true);
    let force = opt_bool(args, "force")?.unwrap_or(false);
    let no_ignore = opt_bool(args, "no_ignore")?.unwrap_or(false);
    let agent_names: Vec<String> = match args.get("agents") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::String(s)) => vec![s.clone()],
        Some(Value::Array(arr)) => arr
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect(),
        Some(_) => return Err(McpError::InvalidParams("'agents' must be a string array".into())),
    };
    let agents = AgentTarget::parse_list(&agent_names)
        .map_err(|e| McpError::InvalidParams(e.to_string()))?;

    let report = init_project(
        store,
        InitOptions {
            path: Path::new(raw_path),
            name,
            description,
            index,
            no_ignore,
            setup_mcp,
            install_hooks: opt_bool(args, "hooks")?.unwrap_or(false),
            force,
            agents,
        },
    )?;

    Ok(json!({
        "project": report.project,
        "project_created": report.project_created,
        "index_report": report.index_report.as_ref().map(|r| McpIndexReport::from_report(Some(report.project.name.clone()), r)),
        "mcp_configs": report.mcp_configs,
        "hook_configs": report.hook_configs,
        "agent_configs": report.agent_configs,
    }))
}

fn handle_snapshot(store: &Store, args: &Value) -> Result<Value, McpError> {
    let action = opt_str(args, "action")?.unwrap_or("list");
    let project = opt_str(args, "project")?;
    let all = opt_bool(args, "all")?.unwrap_or(false);
    let label = opt_str(args, "label")?;
    let limit = opt_usize(args, "limit")?.unwrap_or(10).clamp(1, 50);

    match action {
        "create" => {
            if all {
                let snaps = store.save_all_snapshots(label)?;
                Ok(serde_json::to_value(snaps)?)
            } else if let Some(proj) = project {
                let snap = store.save_snapshot(proj, label)?;
                Ok(serde_json::to_value(snap)?)
            } else {
                Err(McpError::InvalidParams(
                    "provide 'project' or set 'all': true for snapshot action=create".into(),
                ))
            }
        }
        "list" => {
            let snaps = store.list_snapshots(project, limit)?;
            Ok(serde_json::to_value(snaps)?)
        }
        "compare_live" => {
            let proj = project.ok_or_else(|| {
                McpError::InvalidParams("'project' is required for snapshot action=compare_live".into())
            })?;
            let from_id = match args.get("from_id") {
                None | Some(Value::Null) => None,
                Some(Value::Number(n)) => n.as_i64(),
                Some(_) => {
                    return Err(McpError::InvalidParams("'from_id' must be an integer".into()));
                }
            };
            let diff = store.compare_snapshot_to_live(proj, from_id)?;
            Ok(serde_json::to_value(diff)?)
        }
        other => Err(McpError::InvalidParams(format!(
            "unknown snapshot action '{other}' (expected create|list|compare_live)"
        ))),
    }
}

fn handle_fact_tool(store: &mut Store, args: &Value) -> Result<Value, McpError> {
    let action = require_str(args, "action")?;
    match action {
        "add" => {
            let project = opt_str(args, "project")?;
            let text = require_str(args, "text")?;
            let file = opt_str(args, "file")?;
            let symbol = opt_str(args, "symbol")?;
            let author = opt_str(args, "author")?;
            let evidence = opt_str(args, "evidence")?;
            let propose = if opt_bool(args, "rule")?.unwrap_or(false) { Store::propose_rule } else { Store::propose_fact };
            let fact = propose(store, project, text, file, symbol, author)?;
            match evidence {
                Some(ev) => Ok(serde_json::to_value(store.verify_fact(&fact.id, ev)?)?),
                None => Ok(serde_json::to_value(fact)?),
            }
        }
        "list" => {
            let project = opt_str(args, "project")?;
            let include_archived = opt_bool(args, "include_archived")?.unwrap_or(false);
            let limit = opt_usize(args, "limit")?.unwrap_or(30).clamp(1, 200);
            Ok(serde_json::to_value(store.list_facts(project, include_archived, limit)?)?)
        }
        "verify" => {
            let id = require_str(args, "id")?;
            let evidence = require_str(args, "evidence")?;
            Ok(serde_json::to_value(store.verify_fact(id, evidence)?)?)
        }
        "archive" => {
            let id = require_str(args, "id")?;
            store.archive_fact(id)?;
            Ok(json!({ "archived": id }))
        }
        other => Err(McpError::InvalidParams(format!(
            "unknown fact action '{other}' (expected add|list|verify|archive)"
        ))),
    }
}

fn opt_str_array(obj: &Value, key: &str) -> Result<Vec<String>, McpError> {
    match obj.get(key) {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(_)) => require_str_array(obj, key),
        Some(_) => Err(McpError::InvalidParams(format!(
            "argument '{key}' must be an array of strings"
        ))),
    }
}

fn require_str_array(obj: &Value, key: &str) -> Result<Vec<String>, McpError> {
    let Some(arr) = obj.get(key).and_then(Value::as_array) else {
        return Err(McpError::InvalidParams(format!(
            "missing required string array argument '{key}'"
        )));
    };
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let Some(s) = item.as_str().map(str::trim).filter(|s| !s.is_empty()) else {
            return Err(McpError::InvalidParams(format!(
                "argument '{key}' entries must be non-empty strings"
            )));
        };
        out.push(s.to_string());
    }
    if out.is_empty() {
        return Err(McpError::InvalidParams(format!(
            "argument '{key}' cannot be empty"
        )));
    }
    Ok(out)
}

fn require_str<'a>(obj: &'a Value, key: &str) -> Result<&'a str, McpError> {
    opt_str(obj, key)?.ok_or_else(|| {
        McpError::InvalidParams(format!("missing required string argument '{key}'"))
    })
}

fn opt_str<'a>(obj: &'a Value, key: &str) -> Result<Option<&'a str>, McpError> {
    match obj.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                Ok(None)
            } else {
                Ok(Some(trimmed))
            }
        }
        Some(_) => Err(McpError::InvalidParams(format!(
            "argument '{key}' must be a string"
        ))),
    }
}

fn opt_bool(obj: &Value, key: &str) -> Result<Option<bool>, McpError> {
    match obj.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(b)) => Ok(Some(*b)),
        Some(_) => Err(McpError::InvalidParams(format!(
            "argument '{key}' must be a boolean"
        ))),
    }
}

fn opt_usize(obj: &Value, key: &str) -> Result<Option<usize>, McpError> {
    match obj.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(n)) => {
            let val = n.as_u64().ok_or_else(|| {
                McpError::InvalidParams(format!("argument '{key}' must be a positive integer"))
            })?;
            usize::try_from(val).map(Some).map_err(|_| {
                McpError::InvalidParams(format!("argument '{key}' is out of range"))
            })
        }
        Some(_) => Err(McpError::InvalidParams(format!(
            "argument '{key}' must be an integer"
        ))),
    }
}

fn opt_u8(obj: &Value, key: &str) -> Result<Option<u8>, McpError> {
    match obj.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(n)) => {
            let val = n.as_u64().ok_or_else(|| {
                McpError::InvalidParams(format!("argument '{key}' must be an integer"))
            })?;
            u8::try_from(val).map(Some).map_err(|_| {
                McpError::InvalidParams(format!("argument '{key}' is out of range"))
            })
        }
        Some(_) => Err(McpError::InvalidParams(format!(
            "argument '{key}' must be an integer"
        ))),
    }
}

fn parse_object_kind(raw: &str) -> Result<ObjectKind, McpError> {
    match raw.to_ascii_lowercase().as_str() {
        "code" => Ok(ObjectKind::Code),
        "note" => Ok(ObjectKind::Note),
        "doc" => Ok(ObjectKind::Doc),
        "config" => Ok(ObjectKind::Config),
        "model" => Ok(ObjectKind::Model),
        "media" => Ok(ObjectKind::Media),
        "other" => Ok(ObjectKind::Other),
        _ => Err(McpError::InvalidParams(format!(
            "unknown object kind '{raw}'"
        ))),
    }
}

fn parse_since_arg(raw: &str) -> Result<i64, McpError> {
    let reference_now = now_unix();
    let today = Local::now().date_naive();
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(McpError::InvalidParams("since cannot be empty".into()));
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower == "today" {
        return start_of_local_day(today);
    }
    if lower == "yesterday" {
        let yesterday = today
            .checked_sub_signed(Duration::days(1))
            .ok_or_else(|| McpError::InvalidParams("date underflow".into()))?;
        return start_of_local_day(yesterday);
    }
    if let Some(num) = lower.strip_suffix('d')
        && !num.is_empty()
        && num.chars().all(|c| c.is_ascii_digit())
    {
        let days: i64 = num.parse().map_err(|_| {
            McpError::InvalidParams(format!("invalid day offset '{trimmed}'"))
        })?;
        return Ok(reference_now - days * 86_400);
    }
    if let Some(num) = lower.strip_suffix('w')
        && !num.is_empty()
        && num.chars().all(|c| c.is_ascii_digit())
    {
        let weeks: i64 = num.parse().map_err(|_| {
            McpError::InvalidParams(format!("invalid week offset '{trimmed}'"))
        })?;
        return Ok(reference_now - weeks * 7 * 86_400);
    }
    if let Some(num) = lower.strip_suffix('h')
        && !num.is_empty()
        && num.chars().all(|c| c.is_ascii_digit())
    {
        let hours: i64 = num.parse().map_err(|_| {
            McpError::InvalidParams(format!("invalid hour offset '{trimmed}'"))
        })?;
        return Ok(reference_now - hours * 3_600);
    }
    if let Ok(date) = NaiveDate::parse_from_str(trimmed, "%Y-%m-%d") {
        return start_of_local_day(date);
    }
    if let Ok(ts) = trimmed.parse::<i64>() {
        return Ok(ts);
    }
    Err(McpError::InvalidParams(format!(
        "invalid since value '{trimmed}' (expected YYYY-MM-DD, today, yesterday, Nd, Nh, Nw, or unix timestamp)"
    )))
}

fn start_of_local_day(date: NaiveDate) -> Result<i64, McpError> {
    let naive = date
        .and_hms_opt(0, 0, 0)
        .ok_or_else(|| McpError::InvalidParams("invalid local day".into()))?;
    Local
        .from_local_datetime(&naive)
        .earliest()
        .or_else(|| Local.from_local_datetime(&naive).latest())
        .map(|dt| dt.timestamp())
        .ok_or_else(|| McpError::InvalidParams("ambiguous local date".into()))
}