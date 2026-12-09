//! Adapters that normalize external benchmark files into common task types.
//!
//! Upstream datasets publish JSON or JSONL records whose field names differ
//! between releases. Instead of hard-coding one schema, every preset carries
//! an ordered list of field aliases, and every field can be overridden
//! explicitly with [`FieldOverrides`]. Always check a preset against the
//! dataset revision you downloaded (`vos bench dataset --kind ... --file ...`
//! prints how many records were recognized and which fields were used).
//!
//! Gold files can come from:
//! - an array of path strings,
//! - an array of objects with a `path`, `file`, `file_path` or `filename` key
//!   (span-level gold contexts are reduced to their files), or
//! - a unified diff (for example a SWE-bench style `patch`), whose
//!   `diff --git a/... b/...` and `+++ b/...` headers name the files.

use std::collections::BTreeSet;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{BenchError, Result};

/// Supported dataset families.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DatasetKind {
    /// ContextBench: gold contexts for repository issues (retrieval).
    ContextBench,
    /// Agent Retrieval Bench: gold files per agent query (retrieval).
    AgentRetrievalBench,
    /// VibeMemBench: multi-session coding tasks scored by outcome.
    VibeMemBench,
    /// The VOS-native format: `{id, query, gold_files, repo}`.
    Native,
}

impl DatasetKind {
    pub fn parse(name: &str) -> Result<Self> {
        match name.trim().to_ascii_lowercase().replace('_', "-").as_str() {
            "contextbench" | "context-bench" => Ok(Self::ContextBench),
            "agent-retrieval-bench" | "agentretrievalbench" | "arb" => {
                Ok(Self::AgentRetrievalBench)
            }
            "vibemembench" | "vibe-mem-bench" | "vibemem" => Ok(Self::VibeMemBench),
            "native" | "vos" => Ok(Self::Native),
            other => Err(BenchError::Invalid(format!(
                "unknown dataset kind `{other}` (expected contextbench, agent-retrieval-bench, vibemembench, native)"
            ))),
        }
    }

    fn aliases(self) -> Aliases {
        const ID: &[&str] = &["instance_id", "task_id", "id", "query_id", "sample_id"];
        const QUERY: &[&str] = &[
            "query",
            "problem_statement",
            "question",
            "instruction",
            "task",
            "prompt",
        ];
        const REPO: &[&str] = &["repo", "repository", "repo_name", "project"];
        match self {
            Self::ContextBench => Aliases {
                id: ID,
                query: QUERY,
                gold: &[
                    "gold_context",
                    "gold_contexts",
                    "contexts",
                    "gold_files",
                    "patch",
                ],
                repo: REPO,
            },
            Self::AgentRetrievalBench => Aliases {
                id: ID,
                query: QUERY,
                gold: &[
                    "gold_files",
                    "gold",
                    "relevant_files",
                    "files",
                    "gold_context",
                ],
                repo: REPO,
            },
            Self::VibeMemBench => Aliases {
                id: ID,
                query: &[
                    "instruction",
                    "query",
                    "task",
                    "prompt",
                    "problem_statement",
                ],
                gold: &["gold_files", "patch"],
                repo: REPO,
            },
            Self::Native => Aliases {
                id: &["id"],
                query: &["query"],
                gold: &["gold_files"],
                repo: &["repo"],
            },
        }
    }
}

struct Aliases {
    id: &'static [&'static str],
    query: &'static [&'static str],
    gold: &'static [&'static str],
    repo: &'static [&'static str],
}

/// Explicit field names that take precedence over a preset's aliases.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct FieldOverrides {
    pub id: Option<String>,
    pub query: Option<String>,
    pub gold: Option<String>,
    pub repo: Option<String>,
}

/// A retrieval task: a query and the files that answer it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RetrievalTask {
    pub id: String,
    pub query: String,
    #[serde(default)]
    pub repo: Option<String>,
    #[serde(default)]
    pub gold_files: Vec<String>,
}

/// An outcome task for an external agent; the raw record is kept so the
/// runner can hand the full upstream payload to the agent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OutcomeTask {
    pub id: String,
    pub instruction: String,
    #[serde(default)]
    pub repo: Option<String>,
    pub raw: Value,
}

/// Which fields an adapter actually used, for transparency.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct FieldUsage {
    pub id: BTreeSet<String>,
    pub query: BTreeSet<String>,
    pub gold: BTreeSet<String>,
    pub repo: BTreeSet<String>,
}

/// Result of loading a dataset file.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct LoadedRetrieval {
    pub tasks: Vec<RetrievalTask>,
    /// Records skipped because an id or query could not be found.
    pub skipped: usize,
    /// Tasks with an empty gold set (natural abstention cases).
    pub no_gold: usize,
    pub fields: FieldUsage,
}

/// Read JSON records from a file: JSONL, a JSON array, or an object with a
/// top-level array under `data`, `instances`, `tasks` or `samples`.
pub fn read_records(path: &Path) -> Result<Vec<Value>> {
    let raw =
        std::fs::read_to_string(path).map_err(|e| BenchError::io(path.display().to_string(), e))?;
    parse_records(&raw, &path.display().to_string())
}

/// Parse JSON records from a string (see [`read_records`]).
pub fn parse_records(raw: &str, context: &str) -> Result<Vec<Value>> {
    let trimmed = raw.trim_start();
    if (trimmed.starts_with('[') || trimmed.starts_with('{'))
        && let Ok(value) = serde_json::from_str::<Value>(trimmed)
    {
        return match value {
            Value::Array(items) => Ok(items),
            Value::Object(map) => {
                for key in ["data", "instances", "tasks", "samples"] {
                    if let Some(Value::Array(items)) = map.get(key) {
                        return Ok(items.clone());
                    }
                }
                Ok(vec![Value::Object(map)])
            }
            other => Err(BenchError::Invalid(format!(
                "{context}: expected JSON records, found {other}"
            ))),
        };
    }
    raw.lines()
        .enumerate()
        .filter(|(_, line)| !line.trim().is_empty())
        .map(|(idx, line)| {
            serde_json::from_str(line)
                .map_err(|e| BenchError::json(format!("{context}:{}", idx + 1), e))
        })
        .collect()
}

fn pick<'a>(
    record: &'a Value,
    override_name: Option<&String>,
    aliases: &[&str],
) -> Option<(String, &'a Value)> {
    if let Some(name) = override_name {
        return lookup(record, name).map(|v| (name.clone(), v));
    }
    aliases
        .iter()
        .find_map(|name| lookup(record, name).map(|v| ((*name).to_string(), v)))
}

/// Look up a field, supporting dotted paths such as `meta.instance_id`.
fn lookup<'a>(record: &'a Value, name: &str) -> Option<&'a Value> {
    let mut current = record;
    for part in name.split('.') {
        current = current.get(part)?;
    }
    if current.is_null() {
        None
    } else {
        Some(current)
    }
}

fn as_text(value: &Value) -> Option<String> {
    match value {
        Value::String(s) if !s.trim().is_empty() => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// Extract gold file paths from a field value (see module docs).
pub fn extract_gold_files(value: &Value) -> Vec<String> {
    let mut files: Vec<String> = Vec::new();
    let mut push = |p: &str| {
        let p = p.trim();
        if !p.is_empty() && !files.iter().any(|f| f == p) {
            files.push(p.to_string());
        }
    };
    match value {
        Value::String(s) if looks_like_diff(s) => {
            for f in files_from_diff(s) {
                push(&f);
            }
        }
        Value::String(s) => push(s),
        Value::Array(items) => {
            for item in items {
                match item {
                    Value::String(s) => push(s),
                    Value::Object(_) => {
                        if let Some(p) = ["path", "file", "file_path", "filename", "file_name"]
                            .iter()
                            .find_map(|k| item.get(*k).and_then(Value::as_str))
                        {
                            push(p);
                        }
                    }
                    _ => {}
                }
            }
        }
        Value::Object(map) => {
            for key in map.keys() {
                push(key);
            }
        }
        _ => {}
    }
    files
}

fn looks_like_diff(s: &str) -> bool {
    s.contains("diff --git ") || (s.contains("\n+++ ") && s.contains("\n--- "))
}

/// File paths touched by a unified diff.
pub fn files_from_diff(diff: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut add = |p: &str| {
        let p = p.trim();
        if p != "/dev/null" && !p.is_empty() && !out.iter().any(|x| x == p) {
            out.push(p.to_string());
        }
    };
    for line in diff.lines() {
        if let Some(rest) = line.strip_prefix("diff --git ") {
            if let Some(b) = rest.split(" b/").nth(1) {
                add(b);
            }
        } else if let Some(rest) = line.strip_prefix("+++ ") {
            let path = rest.split('\t').next().unwrap_or(rest);
            add(path.strip_prefix("b/").unwrap_or(path));
        }
    }
    out
}

/// Normalize records into retrieval tasks.
pub fn retrieval_tasks(
    records: &[Value],
    kind: DatasetKind,
    overrides: &FieldOverrides,
) -> LoadedRetrieval {
    let aliases = kind.aliases();
    let mut loaded = LoadedRetrieval::default();
    for record in records {
        let id = pick(record, overrides.id.as_ref(), aliases.id)
            .and_then(|(name, v)| as_text(v).map(|t| (name, t)));
        let query = pick(record, overrides.query.as_ref(), aliases.query)
            .and_then(|(name, v)| as_text(v).map(|t| (name, t)));
        let (Some((id_field, id)), Some((query_field, query))) = (id, query) else {
            loaded.skipped += 1;
            continue;
        };
        loaded.fields.id.insert(id_field);
        loaded.fields.query.insert(query_field);
        let gold_files = match pick(record, overrides.gold.as_ref(), aliases.gold) {
            Some((name, v)) => {
                loaded.fields.gold.insert(name);
                extract_gold_files(v)
            }
            None => Vec::new(),
        };
        if gold_files.is_empty() {
            loaded.no_gold += 1;
        }
        let repo = pick(record, overrides.repo.as_ref(), aliases.repo).and_then(|(name, v)| {
            as_text(v).inspect(|_| {
                loaded.fields.repo.insert(name);
            })
        });
        loaded.tasks.push(RetrievalTask {
            id,
            query,
            repo,
            gold_files,
        });
    }
    loaded
}

/// Normalize records into outcome tasks for an external agent.
pub fn outcome_tasks(
    records: &[Value],
    kind: DatasetKind,
    overrides: &FieldOverrides,
) -> (Vec<OutcomeTask>, usize) {
    let aliases = kind.aliases();
    let mut tasks = Vec::new();
    let mut skipped = 0;
    for record in records {
        let id = pick(record, overrides.id.as_ref(), aliases.id).and_then(|(_, v)| as_text(v));
        let instruction =
            pick(record, overrides.query.as_ref(), aliases.query).and_then(|(_, v)| as_text(v));
        let (Some(id), Some(instruction)) = (id, instruction) else {
            skipped += 1;
            continue;
        };
        let repo =
            pick(record, overrides.repo.as_ref(), aliases.repo).and_then(|(_, v)| as_text(v));
        tasks.push(OutcomeTask {
            id,
            instruction,
            repo,
            raw: record.clone(),
        });
    }
    (tasks, skipped)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_kind_names() {
        assert_eq!(
            DatasetKind::parse("ContextBench").unwrap(),
            DatasetKind::ContextBench
        );
        assert_eq!(
            DatasetKind::parse("agent_retrieval_bench").unwrap(),
            DatasetKind::AgentRetrievalBench
        );
        assert!(DatasetKind::parse("swe-bench").is_err());
    }

    #[test]
    fn extracts_files_from_unified_diff() {
        let patch = "diff --git a/src/a.py b/src/a.py\n--- a/src/a.py\n+++ b/src/a.py\n@@ -1 +1 @@\n-x\n+y\ndiff --git a/new.py b/new.py\n--- /dev/null\n+++ b/new.py\n";
        assert_eq!(files_from_diff(patch), vec!["src/a.py", "new.py"]);
        assert_eq!(
            extract_gold_files(&json!(patch)),
            vec!["src/a.py", "new.py"]
        );
    }

    #[test]
    fn extracts_files_from_span_objects_and_strings() {
        let spans = json!([
            {"file": "a.rs", "start_line": 1, "end_line": 9},
            {"file": "a.rs", "start_line": 20, "end_line": 30},
            {"path": "b.rs"}
        ]);
        assert_eq!(extract_gold_files(&spans), vec!["a.rs", "b.rs"]);
        assert_eq!(extract_gold_files(&json!(["x", "x", "y"])), vec!["x", "y"]);
    }

    #[test]
    fn contextbench_preset_reads_swe_style_records() {
        let records = parse_records(
            r#"{"instance_id":"org__repo-1","repo":"org/repo","problem_statement":"Crash on save","patch":"diff --git a/io.py b/io.py\n"}
{"instance_id":"org__repo-2","problem_statement":"No gold here"}
{"repo":"org/repo"}"#,
            "t",
        )
        .unwrap();
        let loaded = retrieval_tasks(
            &records,
            DatasetKind::ContextBench,
            &FieldOverrides::default(),
        );
        assert_eq!(loaded.tasks.len(), 2);
        assert_eq!(loaded.skipped, 1);
        assert_eq!(loaded.no_gold, 1);
        assert_eq!(loaded.tasks[0].gold_files, vec!["io.py"]);
        assert_eq!(loaded.tasks[0].repo.as_deref(), Some("org/repo"));
        assert!(loaded.fields.gold.contains("patch"));
    }

    #[test]
    fn overrides_and_dotted_paths_win() {
        let records = vec![json!({"meta": {"key": "k1"}, "text": "find it", "answer": ["f.rs"]})];
        let overrides = FieldOverrides {
            id: Some("meta.key".into()),
            query: Some("text".into()),
            gold: Some("answer".into()),
            repo: None,
        };
        let loaded = retrieval_tasks(&records, DatasetKind::AgentRetrievalBench, &overrides);
        assert_eq!(loaded.tasks[0].id, "k1");
        assert_eq!(loaded.tasks[0].gold_files, vec!["f.rs"]);
    }

    #[test]
    fn reads_wrapped_arrays_and_outcome_tasks() {
        let records = parse_records(
            r#"{"tasks":[{"task_id":7,"instruction":"Add a flag"}]}"#,
            "t",
        )
        .unwrap();
        let (tasks, skipped) = outcome_tasks(
            &records,
            DatasetKind::VibeMemBench,
            &FieldOverrides::default(),
        );
        assert_eq!(skipped, 0);
        assert_eq!(tasks[0].id, "7");
        assert_eq!(tasks[0].instruction, "Add a flag");
    }
}
