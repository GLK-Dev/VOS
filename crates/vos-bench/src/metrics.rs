//! Retrieval metrics over ranked file lists.
//!
//! All functions compare normalized paths (see [`normalize_path`]). A
//! retrieved path matches a gold path if they are equal or if one ends with
//! `/` followed by the other, so absolute index paths still match
//! repository-relative gold paths.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

/// Precision, recall and F1 of a retrieved file set against a gold file set.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct Prf {
    pub precision: f64,
    pub recall: f64,
    pub f1: f64,
}

/// A ranked file together with its estimated token cost.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CostedFile {
    pub path: String,
    pub tokens: usize,
}

/// Normalize a path for comparison: forward slashes, no `./` or `\\?\`
/// prefix, no trailing slash.
pub fn normalize_path(path: &str) -> String {
    let mut p = path.trim().replace('\\', "/");
    if let Some(rest) = p.strip_prefix("//?/") {
        p = rest.to_string();
    }
    while let Some(rest) = p.strip_prefix("./") {
        p = rest.to_string();
    }
    while p.len() > 1 && p.ends_with('/') {
        p.pop();
    }
    p
}

/// Return true if a retrieved path refers to the same file as a gold path.
pub fn paths_match(retrieved: &str, gold: &str) -> bool {
    let r = normalize_path(retrieved);
    let g = normalize_path(gold);
    if r.is_empty() || g.is_empty() {
        return false;
    }
    r == g || r.ends_with(&format!("/{g}")) || g.ends_with(&format!("/{r}"))
}

/// Deduplicate a ranked list, keeping the first occurrence of each path.
pub fn dedup_ranked(ranked: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    ranked
        .iter()
        .filter(|p| seen.insert(normalize_path(p)))
        .cloned()
        .collect()
}

fn matched_gold(retrieved: &[String], gold: &[String]) -> usize {
    gold.iter()
        .filter(|g| retrieved.iter().any(|r| paths_match(r, g)))
        .count()
}

/// File-level precision/recall/F1 of the first `k` unique retrieved files.
///
/// When `gold` is empty the task has no gold context (an abstention case):
/// precision and recall are 1.0 if nothing was retrieved and 0.0 otherwise.
pub fn file_prf_at_k(retrieved: &[String], gold: &[String], k: usize) -> Prf {
    let ranked: Vec<String> = dedup_ranked(retrieved).into_iter().take(k).collect();
    if gold.is_empty() {
        let score = if ranked.is_empty() { 1.0 } else { 0.0 };
        return Prf {
            precision: score,
            recall: score,
            f1: score,
        };
    }
    if ranked.is_empty() {
        return Prf::default();
    }
    let relevant = ranked
        .iter()
        .filter(|r| gold.iter().any(|g| paths_match(r, g)))
        .count();
    let precision = relevant as f64 / ranked.len() as f64;
    let recall = matched_gold(&ranked, gold) as f64 / gold.len() as f64;
    let f1 = if precision + recall > 0.0 {
        2.0 * precision * recall / (precision + recall)
    } else {
        0.0
    };
    Prf {
        precision,
        recall,
        f1,
    }
}

/// Reciprocal rank of the first retrieved file that matches any gold file.
pub fn reciprocal_rank(retrieved: &[String], gold: &[String]) -> f64 {
    dedup_ranked(retrieved)
        .iter()
        .position(|r| gold.iter().any(|g| paths_match(r, g)))
        .map_or(0.0, |idx| 1.0 / (idx as f64 + 1.0))
}

/// Recall of the first `k` unique retrieved files.
pub fn recall_at_k(retrieved: &[String], gold: &[String], k: usize) -> f64 {
    if gold.is_empty() {
        return 0.0;
    }
    let ranked: Vec<String> = dedup_ranked(retrieved).into_iter().take(k).collect();
    matched_gold(&ranked, gold) as f64 / gold.len() as f64
}

/// Budgeted yield: the fraction of gold files an agent would see if it read
/// the ranked files in order until the token budget is exhausted.
///
/// Files are consumed greedily in rank order; a file that does not fit in the
/// remaining budget ends the scan (an agent reads in order, it does not skip
/// ahead). Duplicate paths are counted once.
pub fn budgeted_yield(ranked: &[CostedFile], gold: &[String], budget_tokens: usize) -> f64 {
    if gold.is_empty() {
        return 0.0;
    }
    let mut seen = HashSet::new();
    let mut spent = 0usize;
    let mut read: Vec<String> = Vec::new();
    for file in ranked {
        if !seen.insert(normalize_path(&file.path)) {
            continue;
        }
        if spent.saturating_add(file.tokens) > budget_tokens {
            break;
        }
        spent += file.tokens;
        read.push(file.path.clone());
    }
    matched_gold(&read, gold) as f64 / gold.len() as f64
}

/// Arithmetic mean, or 0.0 for an empty slice.
pub fn mean(values: &[f64]) -> f64 {
    if values.is_empty() {
        0.0
    } else {
        values.iter().sum::<f64>() / values.len() as f64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn normalizes_windows_and_relative_prefixes() {
        assert_eq!(normalize_path(r"\\?\C:\repo\src\a.rs"), "C:/repo/src/a.rs");
        assert_eq!(normalize_path("./src/a.rs"), "src/a.rs");
        assert_eq!(normalize_path("src/dir/"), "src/dir");
    }

    #[test]
    fn absolute_paths_match_relative_gold() {
        assert!(paths_match(
            "/home/u/repo/src/auth/token.rs",
            "src/auth/token.rs"
        ));
        assert!(paths_match(
            r"C:\repo\src\auth\token.rs",
            "src/auth/token.rs"
        ));
        assert!(!paths_match("/repo/src/auth/xtoken.rs", "token.rs"));
        assert!(!paths_match("", "a.rs"));
    }

    #[test]
    fn prf_counts_unique_files_only() {
        let retrieved = v(&["a.rs", "a.rs", "b.rs", "c.rs"]);
        let gold = v(&["a.rs", "d.rs"]);
        let prf = file_prf_at_k(&retrieved, &gold, 5);
        assert!((prf.precision - 1.0 / 3.0).abs() < 1e-9);
        assert!((prf.recall - 0.5).abs() < 1e-9);
        assert!((prf.f1 - 0.4).abs() < 1e-9);
    }

    #[test]
    fn prf_handles_abstention_cases() {
        assert_eq!(file_prf_at_k(&[], &[], 5).f1, 1.0);
        assert_eq!(file_prf_at_k(&v(&["a.rs"]), &[], 5).f1, 0.0);
        assert_eq!(file_prf_at_k(&[], &v(&["a.rs"]), 5).f1, 0.0);
    }

    #[test]
    fn reciprocal_rank_uses_deduplicated_rank() {
        let retrieved = v(&["x.rs", "x.rs", "y.rs", "gold.rs"]);
        assert!((reciprocal_rank(&retrieved, &v(&["gold.rs"])) - 1.0 / 3.0).abs() < 1e-9);
        assert_eq!(reciprocal_rank(&retrieved, &v(&["none.rs"])), 0.0);
    }

    #[test]
    fn budgeted_yield_stops_at_first_file_over_budget() {
        let ranked = vec![
            CostedFile {
                path: "a.rs".into(),
                tokens: 300,
            },
            CostedFile {
                path: "big.rs".into(),
                tokens: 5000,
            },
            CostedFile {
                path: "b.rs".into(),
                tokens: 10,
            },
        ];
        let gold = v(&["a.rs", "b.rs"]);
        assert!((budgeted_yield(&ranked, &gold, 1000) - 0.5).abs() < 1e-9);
        assert!((budgeted_yield(&ranked, &gold, 10_000) - 1.0).abs() < 1e-9);
        assert_eq!(budgeted_yield(&ranked, &gold, 100), 0.0);
    }

    #[test]
    fn recall_at_k_truncates() {
        let retrieved = v(&["a", "b", "c"]);
        assert!((recall_at_k(&retrieved, &v(&["c", "a"]), 2) - 0.5).abs() < 1e-9);
    }
}
