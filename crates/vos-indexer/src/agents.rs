//! Per-agent integration scaffolding for `vos init --agent <name>`.
//!
//! Each target writes the MCP server entry and an instruction file in the format its agent
//! reads natively. Generated instruction files carry a `generated-by: vos` marker; files
//! without it are treated as user-authored and never overwritten. Shared files that users
//! also edit (`AGENTS.md`, Codex `config.toml`) only receive a delimited VOS block.

use std::fs;
use std::path::Path;

use vos_core::VosError;

use crate::IndexerError;
use crate::setup::McpConfigStatus;

/// Marker that identifies files fully owned by VOS.
pub const GENERATED_MARKER: &str = "generated-by: vos";

const BLOCK_BEGIN: &str = "<!-- BEGIN VOS -->";
const BLOCK_END: &str = "<!-- END VOS -->";
const CODEX_SECTION: &str = "[mcp_servers.vos]";

/// Coding agents that `vos init --agent` can configure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum AgentTarget {
    /// Claude Code: `.mcp.json` plus `SessionStart`/`PostToolUse` hooks.
    Claude,
    /// Cursor: `.cursor/mcp.json` plus an always-applied `.cursor/rules/vos.mdc`.
    Cursor,
    /// GitHub Copilot in VS Code: `.vscode/mcp.json` plus `.github/instructions/vos.instructions.md`.
    Copilot,
    /// OpenAI Codex CLI: `.codex/config.toml` MCP section plus a block in `AGENTS.md`.
    Codex,
}

impl AgentTarget {
    /// Every supported agent, in a stable order.
    pub const ALL: [AgentTarget; 4] = [
        AgentTarget::Claude,
        AgentTarget::Cursor,
        AgentTarget::Copilot,
        AgentTarget::Codex,
    ];

    /// Lowercase name used on the command line and in reports.
    pub fn as_str(self) -> &'static str {
        match self {
            AgentTarget::Claude => "claude",
            AgentTarget::Cursor => "cursor",
            AgentTarget::Copilot => "copilot",
            AgentTarget::Codex => "codex",
        }
    }

    /// Parses a comma-separated list such as `claude,cursor` or `all` into a sorted, deduplicated set.
    pub fn parse_list(raw: &[String]) -> Result<Vec<AgentTarget>, VosError> {
        let mut out = Vec::new();
        for token in raw.iter().flat_map(|s| s.split(',')) {
            let name = token.trim().to_ascii_lowercase();
            match name.as_str() {
                "" => {}
                "all" => out.extend(AgentTarget::ALL),
                "claude" | "claude-code" => out.push(AgentTarget::Claude),
                "cursor" => out.push(AgentTarget::Cursor),
                "copilot" | "vscode" => out.push(AgentTarget::Copilot),
                "codex" => out.push(AgentTarget::Codex),
                other => {
                    return Err(VosError::InvalidInput(format!(
                        "unknown agent '{other}' (expected claude, cursor, copilot, codex or all)"
                    )));
                }
            }
        }
        out.sort();
        out.dedup();
        Ok(out)
    }
}

/// Shared guidance telling an agent how to use VOS memory in this project.
pub fn agent_instructions(project_name: &str) -> String {
    format!(
        "# VOS project memory\n\
         \n\
         This repository is registered in VOS as project `{project_name}`. VOS is a local, \
         deterministic memory layer exposed through the `vos` MCP server.\n\
         \n\
         - At the start of a task, call `vos_continue` (project `{project_name}`) to recover the last \
         session, open questions and active rules.\n\
         - Before editing unfamiliar code, call `vos_pack` with the task goal; for a single symbol, \
         `vos_ripple` lists the files an edit is likely to touch.\n\
         - Use `vos_search` and `vos_why` instead of broad file scans.\n\
         - Record durable, verifiable decisions with `vos_fact`; they start as proposed until verified.\n\
         - Call `vos_session_start` / `vos_session_stop` around a work session, with a short stop note.\n\
         - If VOS reports `no_relevant_memory`, proceed without it; do not invent context.\n\
         \n\
         CLI fallback: `vos continue \"{project_name}\" --json --compact`.\n"
    )
}

/// Writes the instruction files for `agents`. MCP and hook files are handled by `init_project`.
pub(crate) fn write_agent_files(
    root: &Path,
    project_name: &str,
    agents: &[AgentTarget],
    setup_mcp: bool,
    force: bool,
) -> Result<Vec<McpConfigStatus>, IndexerError> {
    let body = agent_instructions(project_name);
    let mut out = Vec::new();
    for agent in agents {
        match agent {
            AgentTarget::Claude => {
                out.push(upsert_block(&root.join("CLAUDE.md"), &body, force)?);
            }
            AgentTarget::Cursor => {
                let content = format!(
                    "---\ndescription: How to use VOS project memory\nalwaysApply: true\n---\n\
                     <!-- {GENERATED_MARKER} -->\n{body}"
                );
                out.push(write_owned_file(
                    &root.join(".cursor").join("rules").join("vos.mdc"),
                    &content,
                    force,
                )?);
            }
            AgentTarget::Copilot => {
                let content =
                    format!("---\napplyTo: \"**\"\n---\n<!-- {GENERATED_MARKER} -->\n{body}");
                out.push(write_owned_file(
                    &root
                        .join(".github")
                        .join("instructions")
                        .join("vos.instructions.md"),
                    &content,
                    force,
                )?);
            }
            AgentTarget::Codex => {
                if setup_mcp {
                    out.push(ensure_codex_config(
                        &root.join(".codex").join("config.toml"),
                        force,
                    )?);
                }
                out.push(upsert_block(&root.join("AGENTS.md"), &body, force)?);
            }
        }
    }
    Ok(out)
}

fn status(path: &Path, status: &str) -> McpConfigStatus {
    McpConfigStatus {
        path: path.to_string_lossy().into_owned(),
        status: status.to_string(),
    }
}

fn ensure_parent(path: &Path) -> Result<(), IndexerError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    Ok(())
}

/// Writes a file VOS fully owns. An existing file without the marker is left alone, even with `force`.
pub(crate) fn write_owned_file(path: &Path, content: &str, force: bool) -> Result<McpConfigStatus, IndexerError> {
    if path.exists() {
        let existing = fs::read_to_string(path)?;
        if !existing.contains(GENERATED_MARKER) {
            return Ok(status(path, "skipped (user-authored; no generated-by: vos marker)"));
        }
        if existing == content {
            return Ok(status(path, "unchanged"));
        }
        if !force {
            return Ok(status(path, "unchanged (pass --force to refresh)"));
        }
        fs::write(path, content)?;
        return Ok(status(path, "updated"));
    }
    ensure_parent(path)?;
    fs::write(path, content)?;
    Ok(status(path, "created"))
}

/// Inserts or refreshes a delimited VOS block inside a user-owned Markdown file.
fn upsert_block(path: &Path, body: &str, force: bool) -> Result<McpConfigStatus, IndexerError> {
    let block = format!("{BLOCK_BEGIN}\n{body}{BLOCK_END}\n");
    if !path.exists() {
        ensure_parent(path)?;
        fs::write(path, &block)?;
        return Ok(status(path, "created"));
    }
    let existing = fs::read_to_string(path)?;
    if let (Some(b), Some(e)) = (existing.find(BLOCK_BEGIN), existing.find(BLOCK_END))
        && b < e
    {
        let tail_start = existing[e..]
            .find('\n')
            .map(|off| e + off + 1)
            .unwrap_or(existing.len());
        if existing[b..tail_start] == block {
            return Ok(status(path, "unchanged"));
        }
        if !force {
            return Ok(status(path, "unchanged (pass --force to refresh)"));
        }
        let updated = format!("{}{block}{}", &existing[..b], &existing[tail_start..]);
        fs::write(path, updated)?;
        return Ok(status(path, "updated"));
    }
    let mut combined = existing;
    if !combined.is_empty() {
        if !combined.ends_with('\n') {
            combined.push('\n');
        }
        combined.push('\n');
    }
    combined.push_str(&block);
    fs::write(path, combined)?;
    Ok(status(path, "updated"))
}

/// Adds a `[mcp_servers.vos]` table to a Codex `config.toml`, preserving every other line.
fn ensure_codex_config(path: &Path, force: bool) -> Result<McpConfigStatus, IndexerError> {
    let section = format!("{CODEX_SECTION}\ncommand = \"vos\"\nargs = [\"mcp\"]\n");
    if !path.exists() {
        ensure_parent(path)?;
        fs::write(path, &section)?;
        return Ok(status(path, "created"));
    }
    let existing = fs::read_to_string(path)?;
    let lines: Vec<&str> = existing.lines().collect();
    if let Some(start) = lines.iter().position(|l| l.trim() == CODEX_SECTION) {
        if !force {
            return Ok(status(path, "unchanged"));
        }
        let end = lines[start + 1..]
            .iter()
            .position(|l| l.trim_start().starts_with('['))
            .map(|off| start + 1 + off)
            .unwrap_or(lines.len());
        let mut updated = String::new();
        for line in &lines[..start] {
            updated.push_str(line);
            updated.push('\n');
        }
        updated.push_str(&section);
        if end < lines.len() {
            updated.push('\n');
            for line in &lines[end..] {
                updated.push_str(line);
                updated.push('\n');
            }
        }
        fs::write(path, updated)?;
        return Ok(status(path, "updated"));
    }
    let mut combined = existing;
    if !combined.is_empty() {
        if !combined.ends_with('\n') {
            combined.push('\n');
        }
        combined.push('\n');
    }
    combined.push_str(&section);
    fs::write(path, combined)?;
    Ok(status(path, "updated"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn parse_list_handles_all_commas_and_unknowns() {
        assert_eq!(
            AgentTarget::parse_list(&s(&["all"])).unwrap(),
            AgentTarget::ALL.to_vec()
        );
        assert_eq!(
            AgentTarget::parse_list(&s(&["codex,Claude", "claude"])).unwrap(),
            vec![AgentTarget::Claude, AgentTarget::Codex]
        );
        assert!(AgentTarget::parse_list(&s(&["emacs"])).is_err());
    }

    #[test]
    fn owned_files_never_overwrite_user_content() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(".cursor/rules/vos.mdc");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "my own rules\n").unwrap();
        let st = write_owned_file(&path, "generated-by: vos\nx", true).unwrap();
        assert!(st.status.starts_with("skipped"));
        assert_eq!(fs::read_to_string(&path).unwrap(), "my own rules\n");
    }

    #[test]
    fn block_upsert_preserves_surrounding_text_and_is_idempotent() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("AGENTS.md");
        fs::write(&path, "# Rules\nBe nice.").unwrap();
        assert_eq!(upsert_block(&path, "v1\n", false).unwrap().status, "updated");
        assert_eq!(upsert_block(&path, "v1\n", false).unwrap().status, "unchanged");
        fs::write(
            &path,
            format!("{}\ntrailer\n", fs::read_to_string(&path).unwrap()),
        )
        .unwrap();
        assert_eq!(upsert_block(&path, "v2\n", true).unwrap().status, "updated");
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.starts_with("# Rules\nBe nice.\n\n"));
        assert!(text.contains("v2\n") && !text.contains("v1\n"));
        assert!(text.ends_with("trailer\n"));
        assert_eq!(text.matches(BLOCK_BEGIN).count(), 1);
    }

    #[test]
    fn codex_config_keeps_other_tables() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        fs::write(
            &path,
            "model = \"o4\"\n\n[mcp_servers.vos]\ncommand = \"old\"\n\n[mcp_servers.other]\ncommand = \"x\"\n",
        )
        .unwrap();
        assert_eq!(ensure_codex_config(&path, false).unwrap().status, "unchanged");
        assert_eq!(ensure_codex_config(&path, true).unwrap().status, "updated");
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.starts_with("model = \"o4\"\n"));
        assert!(text.contains("command = \"vos\"\nargs = [\"mcp\"]\n"));
        assert!(!text.contains("\"old\""));
        assert!(text.contains("[mcp_servers.other]\ncommand = \"x\"\n"));

        let fresh = dir.path().join("new/config.toml");
        assert_eq!(ensure_codex_config(&fresh, false).unwrap().status, "created");
    }
}
