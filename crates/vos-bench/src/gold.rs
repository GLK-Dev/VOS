//! Frozen gold-context regression suite.
//!
//! A suite is a YAML file listing small tracked corpora, hand-labelled
//! queries with their gold files, and minimum thresholds. The suite indexes
//! each corpus into an in-memory store, runs VOS search and the lexical
//! baseline, and fails if VOS drops below any threshold. It runs in CI, so a
//! retrieval regression fails the build.
//!
//! The suite also checks abstention: gold queries must not be answered with
//! "no relevant memory", while `negatives` (queries about topics absent from
//! every corpus) must be.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use vos_store::{Store, is_relevant_coverage};

use crate::dataset::RetrievalTask;
use crate::retrieval::{
    EvalSettings, LexicalBaseline, RetrievalRun, RunSummary, VosRetriever, evaluate, summarize,
};
use crate::{BenchError, Result};

/// Number of VOS hits requested per query before deduplication.
pub(crate) const SEARCH_LIMIT: usize = 20;

/// A corpus to index, relative to the suite file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GoldProject {
    pub name: String,
    pub path: PathBuf,
}

/// Minimum aggregate scores VOS must reach.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct GoldThresholds {
    #[serde(default)]
    pub min_mrr: f64,
    #[serde(default)]
    pub min_f1: f64,
    #[serde(default)]
    pub min_yield: f64,
    /// Highest tolerated fraction of gold cases on which VOS abstains.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_false_abstain: Option<f64>,
    /// Lowest tolerated fraction of negative queries on which VOS abstains.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_negative_abstain: Option<f64>,
}

/// One labelled query.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GoldCase {
    pub id: String,
    pub query: String,
    pub project: String,
    pub gold_files: Vec<String>,
}

/// A query about something no corpus contains; VOS should abstain.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NegativeCase {
    pub id: String,
    pub query: String,
    pub project: String,
}

/// Abstention outcome over gold and negative queries.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct AbstentionSummary {
    pub gold_cases: usize,
    /// Gold case ids on which VOS reported no relevant memory.
    pub false_abstains: Vec<String>,
    pub false_abstain_rate: f64,
    pub negative_cases: usize,
    /// Negative case ids that VOS answered instead of abstaining.
    pub answered_negatives: Vec<String>,
    pub negative_abstain_rate: f64,
}

fn default_k() -> usize {
    5
}

fn default_budget() -> usize {
    4000
}

/// The whole suite as stored in YAML.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GoldSuite {
    pub projects: Vec<GoldProject>,
    #[serde(default = "default_k")]
    pub k: usize,
    #[serde(default = "default_budget")]
    pub budget_tokens: usize,
    #[serde(default)]
    pub thresholds: GoldThresholds,
    pub cases: Vec<GoldCase>,
    #[serde(default)]
    pub negatives: Vec<NegativeCase>,
}

impl GoldSuite {
    /// Load a suite from a YAML file.
    pub fn load(path: &Path) -> Result<Self> {
        let raw = std::fs::read_to_string(path)
            .map_err(|e| BenchError::io(path.display().to_string(), e))?;
        let suite: Self = serde_yaml::from_str(&raw)
            .map_err(|e| BenchError::yaml(path.display().to_string(), e))?;
        suite.validate()?;
        Ok(suite)
    }

    fn validate(&self) -> Result<()> {
        if self.cases.is_empty() {
            return Err(BenchError::Invalid("gold suite has no cases".to_string()));
        }
        let mut ids = std::collections::BTreeSet::new();
        for neg in &self.negatives {
            if !ids.insert(neg.id.as_str()) {
                return Err(BenchError::Invalid(format!(
                    "duplicate negative case id `{}`",
                    neg.id
                )));
            }
            if !self.projects.iter().any(|p| p.name == neg.project) {
                return Err(BenchError::Invalid(format!(
                    "negative case `{}` references unknown project `{}`",
                    neg.id, neg.project
                )));
            }
        }
        for case in &self.cases {
            if !ids.insert(case.id.as_str()) {
                return Err(BenchError::Invalid(format!(
                    "duplicate gold case id `{}`",
                    case.id
                )));
            }
            if case.gold_files.is_empty() {
                return Err(BenchError::Invalid(format!(
                    "gold case `{}` has no gold files",
                    case.id
                )));
            }
            if !self.projects.iter().any(|p| p.name == case.project) {
                return Err(BenchError::Invalid(format!(
                    "gold case `{}` references unknown project `{}`",
                    case.id, case.project
                )));
            }
        }
        Ok(())
    }
}

/// Result of running the suite.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GoldReport {
    pub settings: EvalSettings,
    pub thresholds: GoldThresholds,
    pub vos: RunSummary,
    pub baseline: RunSummary,
    pub vos_runs: Vec<RetrievalRun>,
    pub baseline_runs: Vec<RetrievalRun>,
    pub abstention: AbstentionSummary,
    /// Threshold violations; empty means the suite passed.
    pub failures: Vec<String>,
    pub passed: bool,
}

/// Index every corpus into a fresh in-memory store and score all cases.
/// `base_dir` is the directory that project paths are relative to
/// (normally the directory containing the suite file).
pub fn run_gold_suite(suite: &GoldSuite, base_dir: &Path) -> Result<GoldReport> {
    suite.validate()?;
    let settings = EvalSettings {
        k: suite.k,
        budget_tokens: suite.budget_tokens,
    };
    let mut store = Store::open_in_memory()?;
    let mut roots: BTreeMap<&str, PathBuf> = BTreeMap::new();
    for project in &suite.projects {
        let root = base_dir.join(&project.path);
        if !root.is_dir() {
            return Err(BenchError::Invalid(format!(
                "gold project `{}` path {} is not a directory",
                project.name,
                root.display()
            )));
        }
        store.create_project(&project.name, Some(&root), None)?;
        vos_indexer::index_path(&mut store, &root, Some(&project.name))?;
        roots.insert(project.name.as_str(), root);
    }

    let mut vos_runs = Vec::new();
    let mut baseline_runs = Vec::new();
    for (name, root) in &roots {
        let tasks: Vec<RetrievalTask> = suite
            .cases
            .iter()
            .filter(|c| c.project == *name)
            .map(|c| RetrievalTask {
                id: c.id.clone(),
                query: c.query.clone(),
                repo: Some(c.project.clone()),
                gold_files: c.gold_files.clone(),
            })
            .collect();
        if tasks.is_empty() {
            continue;
        }
        let vos = VosRetriever::new(&store, *name, SEARCH_LIMIT);
        vos_runs.push(evaluate(&vos, &tasks, root, settings)?);
        let baseline = LexicalBaseline::from_root(root, SEARCH_LIMIT)?;
        baseline_runs.push(evaluate(&baseline, &tasks, root, settings)?);
    }

    let all_cases = |runs: &[RetrievalRun]| {
        runs.iter()
            .flat_map(|r| r.cases.iter().cloned())
            .collect::<Vec<_>>()
    };
    let vos = summarize(&all_cases(&vos_runs));
    let baseline = summarize(&all_cases(&baseline_runs));

    let abstention = measure_abstention(&store, suite)?;

    let t = suite.thresholds;
    let mut failures = Vec::new();
    if let Some(max) = t.max_false_abstain
        && abstention.false_abstain_rate > max + 1e-9
    {
        failures.push(format!(
            "false-abstain rate {:.3} exceeds {max:.3} ({:?})",
            abstention.false_abstain_rate, abstention.false_abstains
        ));
    }
    if let Some(min) = t.min_negative_abstain
        && abstention.negative_abstain_rate + 1e-9 < min
    {
        failures.push(format!(
            "negative abstain rate {:.3} is below {min:.3} (answered {:?})",
            abstention.negative_abstain_rate, abstention.answered_negatives
        ));
    }
    for (label, value, min) in [
        ("MRR", vos.mrr, t.min_mrr),
        ("F1@k", vos.mean_f1_at_k, t.min_f1),
        ("budgeted yield", vos.mean_budgeted_yield, t.min_yield),
    ] {
        if value + 1e-9 < min {
            failures.push(format!(
                "{label} {value:.3} is below the threshold {min:.3}"
            ));
        }
    }
    Ok(GoldReport {
        settings,
        thresholds: t,
        vos,
        baseline,
        vos_runs,
        baseline_runs,
        abstention,
        passed: failures.is_empty(),
        failures,
    })
}

/// Whether VOS abstains on `query`: none of its hits covers enough of the
/// query's content words. Mirrors the decision `vos pack` makes for a goal.
fn abstains(store: &Store, query: &str, project: &str) -> Result<bool> {
    let hits = store.search(query, Some(project), SEARCH_LIMIT)?;
    let best = hits.iter().map(|h| h.term_coverage).fold(0.0_f64, f64::max);
    Ok(!is_relevant_coverage(best))
}

fn measure_abstention(store: &Store, suite: &GoldSuite) -> Result<AbstentionSummary> {
    let mut false_abstains = Vec::new();
    for case in &suite.cases {
        if abstains(store, &case.query, &case.project)? {
            false_abstains.push(case.id.clone());
        }
    }
    let mut answered_negatives = Vec::new();
    for neg in &suite.negatives {
        if !abstains(store, &neg.query, &neg.project)? {
            answered_negatives.push(neg.id.clone());
        }
    }
    let rate = |n: usize, total: usize| {
        if total == 0 {
            0.0
        } else {
            n as f64 / total as f64
        }
    };
    let negative_cases = suite.negatives.len();
    Ok(AbstentionSummary {
        gold_cases: suite.cases.len(),
        false_abstain_rate: rate(false_abstains.len(), suite.cases.len()),
        false_abstains,
        negative_cases,
        negative_abstain_rate: if negative_cases == 0 {
            0.0
        } else {
            1.0 - rate(answered_negatives.len(), negative_cases)
        },
        answered_negatives,
    })
}

/// Load a suite file and run it relative to its own directory.
pub fn run_gold_suite_file(path: &Path) -> Result<GoldReport> {
    let suite = GoldSuite::load(path)?;
    let base = path.parent().unwrap_or_else(|| Path::new("."));
    run_gold_suite(&suite, base)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_unknown_project_and_duplicates() {
        let yaml = r#"
projects: [{name: a, path: a}]
cases:
  - {id: x, query: q, project: b, gold_files: [f]}
"#;
        let suite: GoldSuite = serde_yaml::from_str(yaml).unwrap();
        assert!(suite.validate().is_err());
        let yaml = r#"
projects: [{name: a, path: a}]
cases:
  - {id: x, query: q, project: a, gold_files: [f]}
  - {id: x, query: q, project: a, gold_files: [f]}
"#;
        let suite: GoldSuite = serde_yaml::from_str(yaml).unwrap();
        assert!(suite.validate().is_err());
    }

    #[test]
    fn runs_a_tiny_suite_end_to_end() {
        let dir = tempfile::tempdir().unwrap();
        let corpus = dir.path().join("corpus");
        std::fs::create_dir_all(corpus.join("src")).unwrap();
        std::fs::write(
            corpus.join("src/compaction.rs"),
            "/// Merges write-ahead log segments during compaction.\npub fn compact_segments() {}\n",
        )
        .unwrap();
        std::fs::write(
            corpus.join("src/routes.rs"),
            "/// HTTP routes for the public API.\npub fn register_routes() {}\n",
        )
        .unwrap();
        let suite = GoldSuite {
            projects: vec![GoldProject {
                name: "tiny".into(),
                path: "corpus".into(),
            }],
            k: 5,
            budget_tokens: 4000,
            thresholds: GoldThresholds {
                min_mrr: 0.5,
                min_f1: 0.0,
                min_yield: 0.0,
                max_false_abstain: Some(0.0),
                min_negative_abstain: Some(1.0),
            },
            cases: vec![GoldCase {
                id: "c1".into(),
                query: "compaction of log segments".into(),
                project: "tiny".into(),
                gold_files: vec!["src/compaction.rs".into()],
            }],
            negatives: vec![NegativeCase {
                id: "n1".into(),
                query: "upload thumbnails to a cdn".into(),
                project: "tiny".into(),
            }],
        };
        let report = run_gold_suite(&suite, dir.path()).unwrap();
        assert!(report.passed, "{report:#?}");
        assert_eq!(report.vos.cases, 1);
        assert_eq!(report.baseline.cases, 1);
        assert!(report.abstention.false_abstains.is_empty());
        assert!(report.abstention.answered_negatives.is_empty());
    }
}
