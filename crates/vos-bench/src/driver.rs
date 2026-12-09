//! End-to-end drivers used by `vos benchmark` subcommands.
//!
//! The CLI only parses arguments and prints results; everything that loads
//! datasets, resolves projects, runs retrievers or drives an external agent
//! lives here.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use vos_store::Store;

use crate::dataset::{
    DatasetKind, FieldOverrides, FieldUsage, outcome_tasks, read_records, retrieval_tasks,
};
use crate::gold::SEARCH_LIMIT;
use crate::paired::{PairedReport, RunConditions, compare_paired, load_outcomes};
use crate::retrieval::{
    EvalSettings, LexicalBaseline, RetrievalRun, VosRetriever, compare_runs, evaluate,
};
use crate::runner::{AgentCommand, PairedRunPlan, run_paired, write_outcomes};
use crate::stats::BootstrapConfig;
use crate::{BenchError, Result};

/// Settings for a retrieval run over an external dataset.
#[derive(Debug, Clone, PartialEq)]
pub struct RetrievalDatasetConfig {
    pub dataset: PathBuf,
    pub kind: DatasetKind,
    pub overrides: FieldOverrides,
    /// Registered VOS project whose index answers the queries.
    pub project: String,
    /// Repository root; defaults to the project's registered root.
    pub root: Option<PathBuf>,
    /// Only keep tasks whose `repo` field equals this value.
    pub repo_filter: Option<String>,
    pub settings: EvalSettings,
    pub bootstrap: BootstrapConfig,
}

/// Result of a retrieval run over an external dataset.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RetrievalDatasetReport {
    pub dataset: String,
    pub kind: DatasetKind,
    pub project: String,
    pub root: String,
    pub tasks: usize,
    pub skipped_records: usize,
    pub filtered_out: usize,
    pub no_gold: usize,
    pub fields: FieldUsage,
    pub vos: RetrievalRun,
    pub baseline: RetrievalRun,
    /// Paired comparison of per-task reciprocal rank (VOS minus baseline).
    pub paired: PairedReport,
}

/// Load a dataset, run VOS and the lexical baseline on the same tasks, and
/// compare them as a paired experiment.
pub fn run_retrieval_dataset(
    store: &Store,
    cfg: &RetrievalDatasetConfig,
) -> Result<RetrievalDatasetReport> {
    let project = store.get_project_by_name(&cfg.project)?.ok_or_else(|| {
        BenchError::Invalid(format!("project `{}` is not registered", cfg.project))
    })?;
    let root = match (&cfg.root, project.root_path.as_deref()) {
        (Some(root), _) => root.clone(),
        (None, Some(root)) => PathBuf::from(root),
        (None, None) => {
            return Err(BenchError::Invalid(format!(
                "project `{}` has no root path; pass --root",
                cfg.project
            )));
        }
    };
    if !root.is_dir() {
        return Err(BenchError::Invalid(format!(
            "repository root {} is not a directory",
            root.display()
        )));
    }

    let records = read_records(&cfg.dataset)?;
    let loaded = retrieval_tasks(&records, cfg.kind, &cfg.overrides);
    let before = loaded.tasks.len();
    let tasks: Vec<_> = loaded
        .tasks
        .into_iter()
        .filter(|t| match &cfg.repo_filter {
            Some(want) => t.repo.as_deref() == Some(want.as_str()),
            None => true,
        })
        .collect();
    if tasks.is_empty() {
        return Err(BenchError::Invalid(format!(
            "dataset {} produced no tasks (skipped {}, filtered {})",
            cfg.dataset.display(),
            loaded.skipped,
            before
        )));
    }
    let no_gold = tasks.iter().filter(|t| t.gold_files.is_empty()).count();

    let vos = evaluate(
        &VosRetriever::new(store, cfg.project.clone(), SEARCH_LIMIT),
        &tasks,
        &root,
        cfg.settings,
    )?;
    let baseline = evaluate(
        &LexicalBaseline::from_root(&root, SEARCH_LIMIT)?,
        &tasks,
        &root,
        cfg.settings,
    )?;
    let paired = compare_runs(&vos, &baseline, &cfg.bootstrap)?;

    Ok(RetrievalDatasetReport {
        dataset: cfg.dataset.display().to_string(),
        kind: cfg.kind,
        project: cfg.project.clone(),
        root: root.display().to_string(),
        tasks: tasks.len(),
        skipped_records: loaded.skipped,
        filtered_out: before - tasks.len(),
        no_gold,
        fields: loaded.fields,
        vos,
        baseline,
        paired,
    })
}

/// Settings for a paired ON/OFF outcome run driven by an external agent.
#[derive(Debug, Clone, PartialEq)]
pub struct OutcomeRunConfig {
    pub tasks: PathBuf,
    pub kind: DatasetKind,
    pub overrides: FieldOverrides,
    pub agent_command: String,
    pub seed: u64,
    pub budget_tokens: u64,
    pub workdir: PathBuf,
    /// Output directory for prompt files and `on.jsonl` / `off.jsonl`.
    pub out_dir: PathBuf,
    /// Run at most this many tasks (in file order).
    pub limit: Option<usize>,
    pub bootstrap: BootstrapConfig,
}

/// Result of a paired outcome run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OutcomeRunReport {
    pub tasks_file: String,
    pub skipped_records: usize,
    pub on_outcomes: String,
    pub off_outcomes: String,
    pub report: PairedReport,
}

/// Run every task with memory ON and OFF through the external agent, save
/// both arms as JSONL and compare them.
pub fn run_outcome_dataset(cfg: &OutcomeRunConfig) -> Result<OutcomeRunReport> {
    let agent = AgentCommand::parse(&cfg.agent_command)?;
    let records = read_records(&cfg.tasks)?;
    let (mut tasks, skipped) = outcome_tasks(&records, cfg.kind, &cfg.overrides);
    if let Some(limit) = cfg.limit {
        tasks.truncate(limit);
    }
    if tasks.is_empty() {
        return Err(BenchError::Invalid(format!(
            "task file {} produced no tasks (skipped {skipped})",
            cfg.tasks.display()
        )));
    }
    let conditions = RunConditions {
        agent: cfg.agent_command.clone(),
        seed: cfg.seed,
        budget_tokens: cfg.budget_tokens,
    };
    let plan = PairedRunPlan {
        agent,
        conditions: conditions.clone(),
        workdir: cfg.workdir.clone(),
        scratch_dir: cfg.out_dir.join("prompts"),
    };
    let outcomes = run_paired(&plan, &tasks)?;
    let on_path = cfg.out_dir.join("on.jsonl");
    let off_path = cfg.out_dir.join("off.jsonl");
    write_outcomes(&on_path, &outcomes.on)?;
    write_outcomes(&off_path, &outcomes.off)?;
    let report = compare_paired(conditions, &outcomes.on, &outcomes.off, &cfg.bootstrap)?;
    Ok(OutcomeRunReport {
        tasks_file: cfg.tasks.display().to_string(),
        skipped_records: skipped,
        on_outcomes: on_path.display().to_string(),
        off_outcomes: off_path.display().to_string(),
        report,
    })
}

/// Compare two previously recorded outcome files.
pub fn compare_outcome_files(
    on: &Path,
    off: &Path,
    conditions: RunConditions,
    bootstrap: &BootstrapConfig,
) -> Result<PairedReport> {
    let on_outcomes = load_outcomes(on)?;
    let off_outcomes = load_outcomes(off)?;
    compare_paired(conditions, &on_outcomes, &off_outcomes, bootstrap)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_recorded_outcome_files() {
        let dir = tempfile::tempdir().unwrap();
        let on = dir.path().join("on.jsonl");
        let off = dir.path().join("off.jsonl");
        std::fs::write(
            &on,
            "{\"task_id\":\"a\",\"resolved\":true}\n{\"task_id\":\"b\",\"resolved\":true}\n",
        )
        .unwrap();
        std::fs::write(
            &off,
            "{\"task_id\":\"a\",\"resolved\":false}\n{\"task_id\":\"b\",\"resolved\":true}\n",
        )
        .unwrap();
        let report = compare_outcome_files(
            &on,
            &off,
            RunConditions::default(),
            &BootstrapConfig::default(),
        )
        .unwrap();
        assert_eq!(report.paired_tasks, 2);
        assert_eq!(report.wins, 1);
        assert_eq!(report.ties, 1);
    }

    #[test]
    fn retrieval_dataset_requires_registered_project() {
        let store = Store::open_in_memory().unwrap();
        let cfg = RetrievalDatasetConfig {
            dataset: PathBuf::from("missing.jsonl"),
            kind: DatasetKind::Native,
            overrides: FieldOverrides::default(),
            project: "nope".into(),
            root: None,
            repo_filter: None,
            settings: EvalSettings {
                k: 5,
                budget_tokens: 4000,
            },
            bootstrap: BootstrapConfig::default(),
        };
        let err = run_retrieval_dataset(&store, &cfg).unwrap_err();
        assert!(err.to_string().contains("not registered"));
    }

    #[test]
    fn retrieval_dataset_scores_vos_and_baseline() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(
            root.join("src/wal.rs"),
            "/// Appends records to the write-ahead log and fsyncs.\npub fn append_record() {}\n",
        )
        .unwrap();
        std::fs::write(
            root.join("src/http.rs"),
            "/// Serves HTTP requests.\npub fn serve() {}\n",
        )
        .unwrap();
        let mut store = Store::open_in_memory().unwrap();
        store.create_project("demo", Some(&root), None).unwrap();
        vos_indexer::index_path(&mut store, &root, Some("demo")).unwrap();
        let dataset = dir.path().join("tasks.jsonl");
        std::fs::write(
            &dataset,
            "{\"id\":\"q1\",\"query\":\"write-ahead log append\",\"gold_files\":[\"src/wal.rs\"]}\n",
        )
        .unwrap();
        let cfg = RetrievalDatasetConfig {
            dataset,
            kind: DatasetKind::Native,
            overrides: FieldOverrides::default(),
            project: "demo".into(),
            root: None,
            repo_filter: None,
            settings: EvalSettings {
                k: 5,
                budget_tokens: 4000,
            },
            bootstrap: BootstrapConfig::default(),
        };
        let report = run_retrieval_dataset(&store, &cfg).unwrap();
        assert_eq!(report.tasks, 1);
        assert_eq!(report.paired.paired_tasks, 1);
        assert!(report.baseline.summary.mrr > 0.0);
    }
}
