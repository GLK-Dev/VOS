//! Paired ON/OFF comparison of per-task outcomes.
//!
//! Both arms must run with the same agent, seed and budget; only the memory
//! switch differs. Tasks are paired by `task_id`. Tasks present in only one
//! arm are reported as unpaired and excluded from the statistics, never
//! imputed.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::stats::{BootstrapConfig, ConfidenceInterval, paired_bootstrap_ci};
use crate::{BenchError, Result};

/// One task result from one arm of a paired run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskOutcome {
    pub task_id: String,
    /// Binary outcome (for example: the task's tests pass).
    #[serde(default)]
    pub resolved: bool,
    /// Optional continuous score in `[0, 1]`. Defaults to `resolved` as 0/1.
    #[serde(default)]
    pub score: Option<f64>,
    /// Tokens the agent consumed, if the runner reports it.
    #[serde(default)]
    pub tokens: Option<u64>,
    /// Wall-clock milliseconds, if measured.
    #[serde(default)]
    pub duration_ms: Option<u64>,
}

impl TaskOutcome {
    pub fn value(&self) -> f64 {
        self.score.unwrap_or(if self.resolved { 1.0 } else { 0.0 })
    }
}

/// Fixed conditions shared by both arms.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct RunConditions {
    pub agent: String,
    pub seed: u64,
    pub budget_tokens: u64,
}

/// Paired comparison report.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PairedReport {
    pub conditions: RunConditions,
    pub paired_tasks: usize,
    pub unpaired_task_ids: Vec<String>,
    pub on_mean: f64,
    pub off_mean: f64,
    /// Mean of `on - off` with a bootstrap confidence interval.
    pub delta: ConfidenceInterval,
    pub wins: usize,
    pub losses: usize,
    pub ties: usize,
    /// Plain-language verdict: `improvement`, `regression`, or `inconclusive`.
    pub verdict: String,
}

/// Compare two arms of a paired run.
pub fn compare_paired(
    conditions: RunConditions,
    on: &[TaskOutcome],
    off: &[TaskOutcome],
    cfg: &BootstrapConfig,
) -> Result<PairedReport> {
    let on_map = index_by_id(on, "ON")?;
    let off_map = index_by_id(off, "OFF")?;

    let mut on_values = Vec::new();
    let mut off_values = Vec::new();
    let mut unpaired = Vec::new();
    let (mut wins, mut losses, mut ties) = (0usize, 0usize, 0usize);

    for (id, on_outcome) in &on_map {
        match off_map.get(id) {
            Some(off_outcome) => {
                let (a, b) = (on_outcome.value(), off_outcome.value());
                if (a - b).abs() < 1e-12 {
                    ties += 1;
                } else if a > b {
                    wins += 1;
                } else {
                    losses += 1;
                }
                on_values.push(a);
                off_values.push(b);
            }
            None => unpaired.push(id.clone()),
        }
    }
    unpaired.extend(
        off_map
            .keys()
            .filter(|id| !on_map.contains_key(*id))
            .cloned(),
    );
    unpaired.sort();

    if on_values.is_empty() {
        return Err(BenchError::Invalid(
            "no task appears in both the ON and OFF arms".to_string(),
        ));
    }

    let delta = paired_bootstrap_ci(&on_values, &off_values, cfg)?;
    let verdict = if delta.excludes_zero_positive() {
        "improvement"
    } else if delta.excludes_zero_negative() {
        "regression"
    } else {
        "inconclusive"
    };
    let n = on_values.len() as f64;
    Ok(PairedReport {
        conditions,
        paired_tasks: on_values.len(),
        unpaired_task_ids: unpaired,
        on_mean: on_values.iter().sum::<f64>() / n,
        off_mean: off_values.iter().sum::<f64>() / n,
        delta,
        wins,
        losses,
        ties,
        verdict: verdict.to_string(),
    })
}

fn index_by_id<'a>(
    outcomes: &'a [TaskOutcome],
    arm: &str,
) -> Result<BTreeMap<String, &'a TaskOutcome>> {
    let mut map = BTreeMap::new();
    for outcome in outcomes {
        if let Some(score) = outcome.score
            && !(0.0..=1.0).contains(&score)
        {
            return Err(BenchError::Invalid(format!(
                "{arm} task `{}` has score {score} outside [0, 1]",
                outcome.task_id
            )));
        }
        if map.insert(outcome.task_id.clone(), outcome).is_some() {
            return Err(BenchError::Invalid(format!(
                "{arm} arm lists task `{}` more than once",
                outcome.task_id
            )));
        }
    }
    Ok(map)
}

/// Load task outcomes from a JSONL file (one [`TaskOutcome`] per line) or a
/// JSON array.
pub fn load_outcomes(path: &Path) -> Result<Vec<TaskOutcome>> {
    let raw =
        std::fs::read_to_string(path).map_err(|e| BenchError::io(path.display().to_string(), e))?;
    parse_outcomes(&raw, &path.display().to_string())
}

/// Parse outcomes from JSONL or a JSON array.
pub fn parse_outcomes(raw: &str, context: &str) -> Result<Vec<TaskOutcome>> {
    let trimmed = raw.trim_start();
    if trimmed.starts_with('[') {
        return serde_json::from_str(trimmed).map_err(|e| BenchError::json(context, e));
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

#[cfg(test)]
mod tests {
    use super::*;

    fn outcome(id: &str, resolved: bool) -> TaskOutcome {
        TaskOutcome {
            task_id: id.to_string(),
            resolved,
            score: None,
            tokens: None,
            duration_ms: None,
        }
    }

    #[test]
    fn pairs_by_task_id_and_reports_unpaired() {
        let on = vec![
            outcome("a", true),
            outcome("b", true),
            outcome("only-on", true),
        ];
        let off = vec![
            outcome("b", false),
            outcome("a", true),
            outcome("only-off", false),
        ];
        let report = compare_paired(
            RunConditions::default(),
            &on,
            &off,
            &BootstrapConfig::default(),
        )
        .unwrap();
        assert_eq!(report.paired_tasks, 2);
        assert_eq!(report.unpaired_task_ids, vec!["only-off", "only-on"]);
        assert_eq!((report.wins, report.losses, report.ties), (1, 0, 1));
        assert_eq!(report.on_mean, 1.0);
        assert_eq!(report.off_mean, 0.5);
    }

    #[test]
    fn identical_arms_are_inconclusive() {
        let arm: Vec<TaskOutcome> = (0..10)
            .map(|i| outcome(&i.to_string(), i % 2 == 0))
            .collect();
        let report = compare_paired(
            RunConditions::default(),
            &arm,
            &arm,
            &BootstrapConfig::default(),
        )
        .unwrap();
        assert_eq!(report.verdict, "inconclusive");
        assert_eq!(report.delta.estimate, 0.0);
    }

    #[test]
    fn rejects_duplicates_out_of_range_and_disjoint_arms() {
        let cfg = BootstrapConfig::default();
        let dup = vec![outcome("a", true), outcome("a", false)];
        assert!(compare_paired(RunConditions::default(), &dup, &dup, &cfg).is_err());
        let mut bad = outcome("a", true);
        bad.score = Some(1.5);
        assert!(
            compare_paired(
                RunConditions::default(),
                &[bad],
                &[outcome("a", true)],
                &cfg
            )
            .is_err()
        );
        assert!(
            compare_paired(
                RunConditions::default(),
                &[outcome("a", true)],
                &[outcome("b", true)],
                &cfg
            )
            .is_err()
        );
    }

    #[test]
    fn parses_jsonl_and_array() {
        let jsonl = "{\"task_id\":\"a\",\"resolved\":true}\n\n{\"task_id\":\"b\",\"score\":0.25}\n";
        let parsed = parse_outcomes(jsonl, "t").unwrap();
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[1].value(), 0.25);
        let arr = "[{\"task_id\":\"a\"}]";
        assert_eq!(parse_outcomes(arr, "t").unwrap()[0].value(), 0.0);
        assert!(parse_outcomes("{bad", "t").is_err());
    }
}
