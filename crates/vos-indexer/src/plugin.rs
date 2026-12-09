//! Distributable Claude Code plugin for VOS (`vos plugin export`).
//!
//! Writes a self-contained plugin marketplace that any repository can install with
//! `/plugin marketplace add <dir>` followed by `/plugin install vos@vos`:
//!
//! ```text
//! <out>/.claude-plugin/marketplace.json
//! <out>/plugins/vos/.claude-plugin/plugin.json   (inline `vos mcp` server)
//! <out>/plugins/vos/hooks/hooks.json             (SessionStart + PostToolUse)
//! <out>/plugins/vos/skills/<name>/SKILL.md       (generic VOS skills + optional playbooks)
//! <out>/plugins/vos/README.md
//! ```
//!
//! Hooks call `vos hook session-start` / `vos hook post-edit`, which resolve the project
//! from the hook's working directory, so one plugin serves every registered project.
//! Every written file carries the `generated-by: vos` marker and is never overwritten when
//! the marker is missing.

use std::path::Path;

use serde::Serialize;
use serde_json::json;
use vos_core::util::normalize_display_path;
use vos_store::{PlaybookOptions, Store};

use crate::IndexerError;
use crate::agents::{GENERATED_MARKER, write_owned_file};
use crate::setup::McpConfigStatus;

/// Plugin and marketplace name used by `/plugin install vos@vos`.
pub const PLUGIN_NAME: &str = "vos";

const PLUGIN_DESCRIPTION: &str = "VOS local project memory: MCP tools, session-start recovery, \
     re-index on edit, and skills for recall, change impact and handoff.";

/// Options for [`export_claude_plugin`].
#[derive(Debug, Clone, Default)]
pub struct PluginExportOptions {
    /// Refresh files that already carry the `generated-by: vos` marker.
    pub force: bool,
    /// Also export procedural playbooks of this project as plugin skills.
    pub playbooks_project: Option<String>,
    /// Playbook thresholds (used only with `playbooks_project`).
    pub playbook_options: PlaybookOptions,
}

/// Result of [`export_claude_plugin`].
#[derive(Debug, Clone, Serialize)]
pub struct PluginExportReport {
    /// Marketplace root directory.
    pub root: String,
    /// Plugin directory inside the marketplace.
    pub plugin_dir: String,
    /// Status of every generic file written.
    pub files: Vec<McpConfigStatus>,
    /// Playbook `SKILL.md` files written (empty without `playbooks_project`).
    pub playbook_skills: Vec<String>,
    /// Commands the user runs inside Claude Code to install the plugin.
    pub install_commands: Vec<String>,
}

/// A generic skill shipped with the plugin.
struct BuiltinSkill {
    name: &'static str,
    description: &'static str,
    body: &'static str,
}

const BUILTIN_SKILLS: [BuiltinSkill; 3] = [
    BuiltinSkill {
        name: "vos-memory",
        description: "Recover and query VOS project memory. Use at the start of a task, when resuming \
            work, or when asked what happened before, why a file exists, or where something lives.",
        body: "# VOS project memory\n\
\n\
VOS is a local, deterministic memory layer for this repository, exposed by the `vos` MCP server.\n\
\n\
1. Call `vos_list_projects` if you do not know the project name; VOS matches projects by root path.\n\
2. Call `vos_continue` with the project to recover the last session, open questions, active rules \
and the files to continue from. A session-start hook may already have injected this briefing.\n\
3. Use `vos_search` for a topic and `vos_why` for a single file instead of broad file scans.\n\
4. Use `vos_recall` for verified facts and `vos_changed_since` for what moved since a point in time.\n\
\n\
If VOS reports `no_relevant_memory` or an empty result, proceed without it and do not invent \
context. CLI fallback: `vos continue <project> --json --compact`.\n",
    },
    BuiltinSkill {
        name: "vos-change-impact",
        description: "Estimate the blast radius of a code change with VOS before editing. Use before \
            touching unfamiliar code, renaming or changing a widely used symbol, or picking tests to run.",
        body: "# Change impact with VOS\n\
\n\
1. Call `vos_pack` with the task goal to get a token-budgeted context pack of the most useful files.\n\
2. For one symbol, call `vos_ripple` to list the files an edit is likely to touch (callers, co-change \
partners, tests); `vos_callers` gives direct call sites.\n\
3. Call `vos_affected_tests` with the files you plan to change and run those tests first.\n\
4. Call `vos_guard` or `vos_preflight` before risky edits to surface friction warnings and active \
leases held by other agents.\n\
\n\
Treat the results as evidence, not certainty: open the files before editing them.\n",
    },
    BuiltinSkill {
        name: "vos-session-handoff",
        description: "Record durable decisions and hand work over through VOS. Use when a decision is made, \
            when stopping work, or when another agent or a later session must continue.",
        body: "# Sessions, facts and handoff\n\
\n\
1. Call `vos_session_start` at the beginning of a work session.\n\
2. Record durable, verifiable decisions with `vos_fact` (subject, predicate, object, evidence). \
New facts start as proposed until they are verified.\n\
3. Use `vos_claim` / `vos_release` to lease an area when several agents work in parallel.\n\
4. Before stopping, call `vos_handoff` with what is done, what is next and open risks, then \
`vos_session_stop` with a short note.\n\
\n\
Never record secrets or guesses as facts.\n",
    },
];

/// Renders a generic plugin skill as an Agent Skills `SKILL.md`.
fn render_builtin_skill(skill: &BuiltinSkill) -> String {
    let description = skill.description.split_whitespace().collect::<Vec<_>>().join(" ");
    format!(
        "---\nname: {}\ndescription: \"{}\"\nmetadata:\n  {GENERATED_MARKER}\n---\n\n{}",
        skill.name,
        description.replace('"', "'"),
        skill.body
    )
}

fn pretty(value: &serde_json::Value) -> Result<String, IndexerError> {
    let mut text = serde_json::to_string_pretty(value)
        .map_err(|e| IndexerError::Core(vos_core::VosError::InvalidInput(e.to_string())))?;
    text.push('\n');
    Ok(text)
}

/// Writes the VOS Claude Code plugin marketplace into `out`.
pub fn export_claude_plugin(
    store: &Store,
    out: &Path,
    options: &PluginExportOptions,
) -> Result<PluginExportReport, IndexerError> {
    let force = options.force;
    let version = env!("CARGO_PKG_VERSION");
    let plugin_dir = out.join("plugins").join(PLUGIN_NAME);
    let keywords = json!(["memory", "mcp", "context", GENERATED_MARKER]);
    let mut files = Vec::new();

    let marketplace = json!({
        "name": PLUGIN_NAME,
        "owner": { "name": "VOS" },
        "metadata": { "description": PLUGIN_DESCRIPTION, "version": version },
        "plugins": [{
            "name": PLUGIN_NAME,
            "source": format!("./plugins/{PLUGIN_NAME}"),
            "description": PLUGIN_DESCRIPTION,
            "version": version,
            "keywords": keywords,
        }],
    });
    files.push(write_owned_file(
        &out.join(".claude-plugin").join("marketplace.json"),
        &pretty(&marketplace)?,
        force,
    )?);

    let manifest = json!({
        "name": PLUGIN_NAME,
        "version": version,
        "description": PLUGIN_DESCRIPTION,
        "keywords": keywords,
        "mcpServers": {
            "vos": { "command": "vos", "args": ["mcp"] }
        },
    });
    files.push(write_owned_file(
        &plugin_dir.join(".claude-plugin").join("plugin.json"),
        &pretty(&manifest)?,
        force,
    )?);

    let hooks = json!({
        "description": format!("VOS memory hooks ({GENERATED_MARKER})"),
        "hooks": {
            "SessionStart": [{
                "matcher": "startup|resume|clear|compact",
                "hooks": [{ "type": "command", "command": "vos hook session-start", "timeout": 30 }]
            }],
            "PostToolUse": [{
                "matcher": "Edit|Write|MultiEdit|NotebookEdit",
                "hooks": [{ "type": "command", "command": "vos hook post-edit", "timeout": 60 }]
            }]
        }
    });
    files.push(write_owned_file(
        &plugin_dir.join("hooks").join("hooks.json"),
        &pretty(&hooks)?,
        force,
    )?);

    for skill in &BUILTIN_SKILLS {
        files.push(write_owned_file(
            &plugin_dir.join("skills").join(skill.name).join("SKILL.md"),
            &render_builtin_skill(skill),
            force,
        )?);
    }

    let marketplace_dir = normalize_display_path(out);
    let install_commands = vec![
        format!("/plugin marketplace add {marketplace_dir}"),
        format!("/plugin install {PLUGIN_NAME}@{PLUGIN_NAME}"),
    ];
    let readme = format!(
        "<!-- {GENERATED_MARKER} -->\n\
         # VOS plugin for Claude Code\n\
         \n\
         {PLUGIN_DESCRIPTION}\n\
         \n\
         Requires the `vos` binary on `PATH` and a project registered with `vos init`.\n\
         \n\
         ## Install\n\
         \n\
         ```text\n{}\n{}\n```\n\
         \n\
         ## Contents\n\
         \n\
         - MCP server `vos` (`vos mcp`).\n\
         - `SessionStart` hook: `vos hook session-start` injects the `vos continue` briefing of the \
         project that contains the working directory.\n\
         - `PostToolUse` hook: `vos hook post-edit` re-indexes the edited file.\n\
         - Skills: {}.\n\
         \n\
         Regenerate with `vos plugin export --force`; do not edit generated files by hand.\n",
        install_commands[0],
        install_commands[1],
        BUILTIN_SKILLS
            .iter()
            .map(|s| format!("`{}`", s.name))
            .collect::<Vec<_>>()
            .join(", ")
    );
    files.push(write_owned_file(&plugin_dir.join("README.md"), &readme, force)?);

    let playbook_skills = match options.playbooks_project.as_deref() {
        Some(project) => {
            store
                .export_skills(
                    project,
                    &plugin_dir.join("skills"),
                    options.playbook_options,
                )?
                .written
        }
        None => Vec::new(),
    };

    Ok(PluginExportReport {
        root: marketplace_dir,
        plugin_dir: normalize_display_path(&plugin_dir),
        files,
        playbook_skills,
        install_commands,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_skills_have_valid_frontmatter() {
        for skill in &BUILTIN_SKILLS {
            let md = render_builtin_skill(skill);
            assert!(md.starts_with("---\nname: "));
            assert!(md.contains(GENERATED_MARKER));
            assert!(skill.name.chars().all(|c| c.is_ascii_lowercase() || c == '-'));
            assert!(skill.description.len() <= 1024);
            assert!(!md.contains("  description"), "description must be one line");
        }
    }
}
