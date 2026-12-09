//! Retrieval evaluation: VOS search versus a naive lexical baseline.
//!
//! Each retriever returns a ranked list of repository-relative file paths.
//! Every task is scored with reciprocal rank, file-level F1@k, recall@k and
//! budgeted yield (file cost is `bytes / 4` tokens, matching the VOS packer).
//! Two runs over the same tasks can be compared as a paired experiment with
//! a bootstrap confidence interval on the per-task reciprocal-rank delta.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use vos_store::Store;

use crate::dataset::RetrievalTask;
use crate::metrics::{
    CostedFile, Prf, budgeted_yield, dedup_ranked, file_prf_at_k, mean, normalize_path,
    recall_at_k, reciprocal_rank,
};
use crate::paired::{PairedReport, RunConditions, TaskOutcome, compare_paired};
use crate::stats::BootstrapConfig;
use crate::{BenchError, Result};

/// Anything that ranks files for a query.
pub trait Retriever {
    fn name(&self) -> &str;
    /// Ranked file paths, best first. Paths may be absolute or relative.
    fn retrieve(&self, query: &str) -> Result<Vec<String>>;
}

/// VOS hybrid search scoped to one project.
pub struct VosRetriever<'a> {
    store: &'a Store,
    project: String,
    limit: usize,
}

impl<'a> VosRetriever<'a> {
    pub fn new(store: &'a Store, project: impl Into<String>, limit: usize) -> Self {
        Self {
            store,
            project: project.into(),
            limit,
        }
    }
}

impl Retriever for VosRetriever<'_> {
    fn name(&self) -> &str {
        "vos"
    }

    fn retrieve(&self, query: &str) -> Result<Vec<String>> {
        let hits = self.store.search(query, Some(&self.project), self.limit)?;
        Ok(hits.into_iter().map(|h| h.path).collect())
    }
}

const SKIP_DIRS: &[&str] = &["target", "node_modules", "__pycache__", "dist", "build"];
const MAX_FILE_BYTES: u64 = 1_000_000;
const STOPWORDS: &[&str] = &[
    "the", "and", "for", "with", "where", "what", "how", "does", "which", "that", "this", "from",
    "into", "are", "is", "of", "to", "in", "on", "a", "an", "it", "be", "by", "or",
];

/// Naive lexical baseline: rank files by query-term occurrences
/// (path matches weigh 3x). This is the "grep" an agent does without memory.
pub struct LexicalBaseline {
    files: Vec<(String, String)>,
    limit: usize,
}

impl LexicalBaseline {
    /// Load every text file under `root` (skipping hidden and build dirs).
    pub fn from_root(root: &Path, limit: usize) -> Result<Self> {
        let mut files = Vec::new();
        walk(root, root, &mut files)?;
        files.sort();
        Ok(Self { files, limit })
    }
}

fn walk(root: &Path, dir: &Path, out: &mut Vec<(String, String)>) -> Result<()> {
    let entries =
        std::fs::read_dir(dir).map_err(|e| BenchError::io(dir.display().to_string(), e))?;
    for entry in entries {
        let entry = entry.map_err(|e| BenchError::io(dir.display().to_string(), e))?;
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        let file_type = entry
            .file_type()
            .map_err(|e| BenchError::io(path.display().to_string(), e))?;
        if file_type.is_dir() {
            if name.starts_with('.') || SKIP_DIRS.contains(&name.as_str()) {
                continue;
            }
            walk(root, &path, out)?;
        } else if file_type.is_file() {
            let too_big = entry
                .metadata()
                .map(|m| m.len() > MAX_FILE_BYTES)
                .unwrap_or(true);
            if too_big {
                continue;
            }
            let Ok(content) = std::fs::read_to_string(&path) else {
                continue;
            };
            let rel = path.strip_prefix(root).unwrap_or(&path);
            out.push((
                normalize_path(&rel.display().to_string()),
                content.to_lowercase(),
            ));
        }
    }
    Ok(())
}

/// Lowercase alphanumeric query terms of length >= 3, minus stopwords.
pub fn query_terms(query: &str) -> Vec<String> {
    let mut terms: Vec<String> = Vec::new();
    for term in query
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .filter(|t| t.len() >= 3 && !STOPWORDS.contains(t))
    {
        if !terms.iter().any(|t| t == term) {
            terms.push(term.to_string());
        }
    }
    terms
}

impl Retriever for LexicalBaseline {
    fn name(&self) -> &str {
        "lexical-baseline"
    }

    fn retrieve(&self, query: &str) -> Result<Vec<String>> {
        let terms = query_terms(query);
        let mut scored: Vec<(usize, &str)> = self
            .files
            .iter()
            .filter_map(|(path, content)| {
                let lower_path = path.to_lowercase();
                let score: usize = terms
                    .iter()
                    .map(|t| {
                        content.matches(t.as_str()).count()
                            + 3 * lower_path.matches(t.as_str()).count()
                    })
                    .sum();
                (score > 0).then_some((score, path.as_str()))
            })
            .collect();
        scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(b.1)));
        Ok(scored
            .into_iter()
            .take(self.limit)
            .map(|(_, p)| p.to_string())
            .collect())
    }
}

/// Evaluation settings.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct EvalSettings {
    /// Cutoff for F1@k and recall@k.
    pub k: usize,
    /// Token budget for budgeted yield.
    pub budget_tokens: usize,
}

impl Default for EvalSettings {
    fn default() -> Self {
        Self {
            k: 5,
            budget_tokens: 4000,
        }
    }
}

/// Per-task retrieval result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CaseResult {
    pub id: String,
    pub query: String,
    pub gold_files: Vec<String>,
    /// Top-k unique retrieved files, repository-relative where possible.
    pub top_files: Vec<String>,
    pub reciprocal_rank: f64,
    pub prf_at_k: Prf,
    pub recall_at_k: f64,
    pub budgeted_yield: f64,
}

/// Aggregates over all tasks of one run.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct RunSummary {
    pub cases: usize,
    pub mrr: f64,
    pub mean_f1_at_k: f64,
    pub mean_recall_at_k: f64,
    pub mean_budgeted_yield: f64,
}

/// One retriever's results over a task set.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RetrievalRun {
    pub retriever: String,
    pub settings: EvalSettings,
    pub summary: RunSummary,
    pub cases: Vec<CaseResult>,
}

/// Make a retrieved path repository-relative if it lies under `root`.
pub fn relativize(path: &str, root: &Path) -> String {
    let p = normalize_path(path);
    let canonical = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    for base in [canonical.as_path(), root] {
        let b = normalize_path(&base.display().to_string());
        if !b.is_empty()
            && let Some(rest) = p.strip_prefix(&b)
            && let Some(rel) = rest.strip_prefix('/')
        {
            return rel.to_string();
        }
    }
    p
}

fn file_cost(rel_or_abs: &str, root: &Path, cache: &mut HashMap<String, usize>) -> usize {
    if let Some(cost) = cache.get(rel_or_abs) {
        return *cost;
    }
    let candidate = PathBuf::from(rel_or_abs);
    let full = if candidate.is_absolute() {
        candidate
    } else {
        root.join(candidate)
    };
    let cost = std::fs::metadata(&full)
        .map(|m| {
            usize::try_from(m.len())
                .unwrap_or(usize::MAX)
                .div_ceil(4)
                .max(1)
        })
        .unwrap_or(0);
    cache.insert(rel_or_abs.to_string(), cost);
    cost
}

/// Evaluate a retriever over tasks whose gold paths are relative to `root`.
pub fn evaluate(
    retriever: &dyn Retriever,
    tasks: &[RetrievalTask],
    root: &Path,
    settings: EvalSettings,
) -> Result<RetrievalRun> {
    if settings.k == 0 {
        return Err(BenchError::Invalid("k must be at least 1".to_string()));
    }
    let mut cost_cache = HashMap::new();
    let mut cases = Vec::with_capacity(tasks.len());
    for task in tasks {
        let raw = retriever.retrieve(&task.query)?;
        let ranked: Vec<String> =
            dedup_ranked(&raw.iter().map(|p| relativize(p, root)).collect::<Vec<_>>());
        let costed: Vec<CostedFile> = ranked
            .iter()
            .map(|p| CostedFile {
                path: p.clone(),
                tokens: file_cost(p, root, &mut cost_cache),
            })
            .collect();
        cases.push(CaseResult {
            id: task.id.clone(),
            query: task.query.clone(),
            gold_files: task.gold_files.clone(),
            top_files: ranked.iter().take(settings.k).cloned().collect(),
            reciprocal_rank: reciprocal_rank(&ranked, &task.gold_files),
            prf_at_k: file_prf_at_k(&ranked, &task.gold_files, settings.k),
            recall_at_k: recall_at_k(&ranked, &task.gold_files, settings.k),
            budgeted_yield: budgeted_yield(&costed, &task.gold_files, settings.budget_tokens),
        });
    }
    let summary = summarize(&cases);
    Ok(RetrievalRun {
        retriever: retriever.name().to_string(),
        settings,
        summary,
        cases,
    })
}

/// Aggregate per-case results.
pub fn summarize(cases: &[CaseResult]) -> RunSummary {
    let collect = |f: fn(&CaseResult) -> f64| cases.iter().map(f).collect::<Vec<_>>();
    RunSummary {
        cases: cases.len(),
        mrr: mean(&collect(|c| c.reciprocal_rank)),
        mean_f1_at_k: mean(&collect(|c| c.prf_at_k.f1)),
        mean_recall_at_k: mean(&collect(|c| c.recall_at_k)),
        mean_budgeted_yield: mean(&collect(|c| c.budgeted_yield)),
    }
}

/// Paired comparison of two runs on per-task reciprocal rank
/// (`on` = VOS, `off` = baseline).
pub fn compare_runs(
    on: &RetrievalRun,
    off: &RetrievalRun,
    cfg: &BootstrapConfig,
) -> Result<PairedReport> {
    let to_outcomes = |run: &RetrievalRun| -> Vec<TaskOutcome> {
        run.cases
            .iter()
            .map(|c| TaskOutcome {
                task_id: c.id.clone(),
                resolved: c.reciprocal_rank >= 1.0,
                score: Some(c.reciprocal_rank),
                tokens: None,
                duration_ms: None,
            })
            .collect()
    };
    compare_paired(
        RunConditions {
            agent: format!("{} vs {}", on.retriever, off.retriever),
            seed: cfg.seed,
            budget_tokens: on.settings.budget_tokens as u64,
        },
        &to_outcomes(on),
        &to_outcomes(off),
        cfg,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixed(Vec<String>);
    impl Retriever for Fixed {
        fn name(&self) -> &str {
            "fixed"
        }
        fn retrieve(&self, _query: &str) -> Result<Vec<String>> {
            Ok(self.0.clone())
        }
    }

    fn task(id: &str, gold: &[&str]) -> RetrievalTask {
        RetrievalTask {
            id: id.into(),
            query: "anything".into(),
            repo: None,
            gold_files: gold.iter().map(|s| (*s).to_string()).collect(),
        }
    }

    #[test]
    fn query_terms_drop_stopwords_and_short_tokens() {
        assert_eq!(
            query_terms("Where is the WAL compaction of a log?"),
            vec!["wal", "compaction", "log"]
        );
    }

    #[test]
    fn evaluates_fixed_ranking_and_relativizes() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        std::fs::write(dir.path().join("src/a.rs"), "x".repeat(400)).unwrap();
        std::fs::write(dir.path().join("src/b.rs"), "y".repeat(40)).unwrap();
        let abs_a = dir.path().join("src/a.rs").display().to_string();
        let retriever = Fixed(vec![abs_a.clone(), abs_a, "src/b.rs".into()]);
        let run = evaluate(
            &retriever,
            &[task("t1", &["src/b.rs"]), task("t2", &["src/zzz.rs"])],
            dir.path(),
            EvalSettings {
                k: 5,
                budget_tokens: 105,
            },
        )
        .unwrap();
        assert_eq!(run.cases[0].top_files, vec!["src/a.rs", "src/b.rs"]);
        assert!((run.cases[0].reciprocal_rank - 0.5).abs() < 1e-9);
        assert!((run.cases[0].budgeted_yield - 0.0).abs() < 1e-9);
        assert_eq!(run.cases[1].reciprocal_rank, 0.0);
        assert!((run.summary.mrr - 0.25).abs() < 1e-9);
    }

    #[test]
    fn lexical_baseline_ranks_by_term_hits_and_skips_hidden_dirs() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(".git")).unwrap();
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        std::fs::write(dir.path().join(".git/compaction"), "compaction compaction").unwrap();
        std::fs::write(dir.path().join("src/compaction.rs"), "fn compact() {}").unwrap();
        std::fs::write(dir.path().join("src/other.rs"), "compaction once").unwrap();
        let baseline = LexicalBaseline::from_root(dir.path(), 10).unwrap();
        let ranked = baseline.retrieve("compaction").unwrap();
        assert_eq!(ranked, vec!["src/compaction.rs", "src/other.rs"]);
    }

    #[test]
    fn compare_runs_pairs_by_case() {
        let dir = tempfile::tempdir().unwrap();
        let tasks = [task("a", &["g.rs"]), task("b", &["g.rs"])];
        let good = evaluate(
            &Fixed(vec!["g.rs".into()]),
            &tasks,
            dir.path(),
            EvalSettings::default(),
        )
        .unwrap();
        let bad = evaluate(
            &Fixed(vec!["x.rs".into()]),
            &tasks,
            dir.path(),
            EvalSettings::default(),
        )
        .unwrap();
        let report = compare_runs(&good, &bad, &BootstrapConfig::default()).unwrap();
        assert_eq!(report.wins, 2);
        assert_eq!(report.verdict, "improvement");
    }
}
