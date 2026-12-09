//! Project-agnostic Claude Code hook handlers (`vos hook <event>`).
//!
//! Claude Code passes a JSON object on stdin with the session `cwd` and, for tool events,
//! the `tool_input`. These handlers resolve the registered VOS project from that path, so a
//! single distributable plugin works in every repository without hardcoding a project name.
//! Hooks must never break a session: when nothing matches they produce no output.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use vos_core::compact::CompactContinue;
use vos_core::util::canonicalize_path;
use vos_core::Project;
use vos_store::Store;

use crate::{IndexerError, index_path};

/// Maximum size of the context injected at session start, in characters.
pub const SESSION_CONTEXT_BUDGET: usize = 9_000;

/// Claude Code hook events handled by `vos hook`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HookEvent {
    /// `SessionStart`: inject the `vos continue` briefing as additional context.
    SessionStart,
    /// `PostToolUse` on edit tools: re-index the edited file.
    PostEdit,
}

/// Outcome of [`run_claude_hook`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HookOutcome {
    /// No registered project matched, or there was nothing to do.
    Skipped,
    /// JSON to print on stdout for Claude Code.
    Output(String),
    /// The edited file was re-indexed into `project`.
    Indexed { project: String, path: String },
}

/// Fields of the hook payload that VOS uses.
#[derive(Debug, Default)]
struct HookInput {
    cwd: Option<PathBuf>,
    file: Option<PathBuf>,
}

fn parse_input(stdin: &str) -> HookInput {
    let Ok(value) = serde_json::from_str::<Value>(stdin) else {
        return HookInput::default();
    };
    let text = |v: Option<&Value>| {
        v.and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
    };
    let tool_input = value.get("tool_input");
    HookInput {
        cwd: text(value.get("cwd")),
        file: text(tool_input.and_then(|t| t.get("file_path")))
            .or_else(|| text(tool_input.and_then(|t| t.get("notebook_path")))),
    }
}

/// Finds the most specific registered project containing `path`.
fn project_for(store: &Store, path: &Path) -> Result<Option<Project>, IndexerError> {
    let Ok(canonical) = canonicalize_path(path) else {
        return Ok(None);
    };
    Ok(store.find_project_for_path(&canonical)?)
}

/// Handles one Claude Code hook event. `stdin` is the raw hook payload; `fallback_cwd`
/// is used when the payload has no `cwd`.
pub fn run_claude_hook(
    store: &mut Store,
    event: HookEvent,
    stdin: &str,
    fallback_cwd: &Path,
) -> Result<HookOutcome, IndexerError> {
    let input = parse_input(stdin);
    let cwd = input.cwd.unwrap_or_else(|| fallback_cwd.to_path_buf());
    match event {
        HookEvent::SessionStart => session_start(store, &cwd),
        HookEvent::PostEdit => {
            let Some(file) = input.file else {
                return Ok(HookOutcome::Skipped);
            };
            let file = if file.is_absolute() { file } else { cwd.join(file) };
            post_edit(store, &file)
        }
    }
}

fn session_start(store: &Store, cwd: &Path) -> Result<HookOutcome, IndexerError> {
    let Some(project) = project_for(store, cwd)? else {
        return Ok(HookOutcome::Skipped);
    };
    let cont = store.project_continue(&project.name)?;
    let mut briefing = serde_json::to_value(CompactContinue::from_continue(&cont, None))
        .map_err(|e| IndexerError::Core(vos_core::VosError::InvalidInput(e.to_string())))?;
    let header = format!(
        "VOS project memory for `{}` (from `vos continue`). Use it to resume work; query the \
         `vos` MCP tools (vos_search, vos_why, vos_pack) for more. Paths are relative to {}.\n",
        project.name,
        project.root_path.as_deref().unwrap_or(".")
    );
    let body = fit_to_budget(&mut briefing, SESSION_CONTEXT_BUDGET.saturating_sub(header.len()));
    let output = json!({
        "hookSpecificOutput": {
            "hookEventName": "SessionStart",
            "additionalContext": format!("{header}{body}"),
        }
    });
    Ok(HookOutcome::Output(output.to_string()))
}

fn post_edit(store: &mut Store, file: &Path) -> Result<HookOutcome, IndexerError> {
    if !file.is_file() {
        return Ok(HookOutcome::Skipped);
    }
    let Some(project) = project_for(store, file)? else {
        return Ok(HookOutcome::Skipped);
    };
    index_path(store, file, Some(&project.name))?;
    Ok(HookOutcome::Indexed {
        project: project.name,
        path: canonicalize_path(file)?,
    })
}

/// Serializes `value` compactly, dropping the tail of the largest arrays until it fits
/// `budget` characters. Arrays at the top level and one level below are trimmed.
fn fit_to_budget(value: &mut Value, budget: usize) -> String {
    loop {
        let text = value.to_string();
        if text.len() <= budget || !pop_largest_array_tail(value) {
            return text;
        }
    }
}

fn pop_largest_array_tail(value: &mut Value) -> bool {
    largest_array_mut(value).is_some_and(|items| items.pop().is_some())
}

/// Returns the non-empty array with the largest serialized size among the object's
/// fields and their direct object children.
fn largest_array_mut(value: &mut Value) -> Option<&mut Vec<Value>> {
    let mut best: Option<(Vec<String>, usize)> = None;
    if let Value::Object(map) = &*value {
        for (key, child) in map {
            match child {
                Value::Array(items) if !items.is_empty() => {
                    let size = child.to_string().len();
                    if best.as_ref().is_none_or(|(_, s)| size > *s) {
                        best = Some((vec![key.clone()], size));
                    }
                }
                Value::Object(inner) => {
                    for (inner_key, grandchild) in inner {
                        if let Value::Array(items) = grandchild
                            && !items.is_empty()
                        {
                            let size = grandchild.to_string().len();
                            if best.as_ref().is_none_or(|(_, s)| size > *s) {
                                best = Some((vec![key.clone(), inner_key.clone()], size));
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
    let (path, _) = best?;
    let mut cursor = value;
    for key in &path {
        cursor = cursor.get_mut(key)?;
    }
    cursor.as_array_mut()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_cwd_and_file_path() {
        let input = parse_input(
            r#"{"cwd":"/repo","hook_event_name":"PostToolUse","tool_input":{"file_path":"src/a.rs"}}"#,
        );
        assert_eq!(input.cwd, Some(PathBuf::from("/repo")));
        assert_eq!(input.file, Some(PathBuf::from("src/a.rs")));
        let notebook = parse_input(r#"{"tool_input":{"notebook_path":"n.ipynb"}}"#);
        assert_eq!(notebook.file, Some(PathBuf::from("n.ipynb")));
        assert!(parse_input("not json").cwd.is_none());
    }

    #[test]
    fn budget_trims_largest_arrays_first() {
        let mut value = json!({
            "small": [1],
            "nested": { "big": (0..500).collect::<Vec<_>>() },
            "scalar": "kept"
        });
        let text = fit_to_budget(&mut value, 200);
        assert!(text.len() <= 200, "{}", text.len());
        assert_eq!(value["small"], json!([1]));
        assert_eq!(value["scalar"], json!("kept"));
    }

    #[test]
    fn budget_returns_untrimmable_value_whole() {
        let mut value = json!({ "scalar": "x".repeat(50) });
        assert!(fit_to_budget(&mut value, 10).len() > 10);
    }
}
