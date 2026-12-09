//! Learned pack utilities (`vos utility`): per-item pack telemetry, outcome
//! attribution and per-kind value multipliers for the packer knapsack.
//!
//! Each logged pack defines a coverage game. Its outcome `T` is the set of
//! project files changed within [`OUTCOME_WINDOW_SECS`] after the pack. An
//! item covers a target file when its own path, or a file path mentioned in
//! its content, names that file. The value of a coalition `S` is the share of
//! `T` covered by at least one item of `S`. For this game the Shapley value is
//! exact in closed form (each target's weight is split equally among the
//! items covering it), and the leave-one-out value is the weight of targets
//! covered by that item alone.
//!
//! Per-kind mean Shapley credit, shrunk toward the global mean, becomes a
//! clamped multiplier on candidate value. Guardrail and orientation kinds are
//! never reweighted.

use std::collections::{BTreeMap, HashSet};

use rusqlite::params;
use vos_core::compact::compact_path;
use vos_core::util::now_unix;
use vos_core::{ItemUtility, KindUtility, PackUtilityReport, PackedItem, TaskType, UtilityFactor};

use crate::cognitive::path_mentions;
use crate::{Store, StoreError};

/// Seconds after a pack during which changed files count as its outcome.
pub const OUTCOME_WINDOW_SECS: i64 = 2 * 60 * 60;
/// Packs with an observed outcome required before factors are applied.
pub const MIN_OUTCOME_PACKS: usize = 3;
/// Most recent packs considered when learning factors.
const PACK_HISTORY: usize = 50;
/// Pseudo-count of the shrinkage toward the global mean credit.
const SHRINKAGE_ITEMS: f64 = 5.0;
const FACTOR_MIN: f64 = 0.5;
const FACTOR_MAX: f64 = 1.5;
/// Content-derived kinds whose value is learned; the rest are guardrails or
/// orientation and always keep factor `1.0`.
const LEARNABLE_KINDS: &[&str] = &["frame", "neighbors", "repomap", "search", "symbol", "tests"];

/// `true` when the packer may reweight items of `kind`.
pub fn is_learnable_kind(kind: &str) -> bool {
    LEARNABLE_KINDS.contains(&kind)
}

/// `true` when the item path `covered` names the project file `target`
/// (equal, or a bare file or suffix mention such as `search.rs`).
fn covers(covered: &str, target: &str) -> bool {
    target == covered
        || (target.len() > covered.len()
            && target.ends_with(covered)
            && target.as_bytes()[target.len() - covered.len() - 1] == b'/')
}

/// Exact Shapley and leave-one-out credit of each item in one pack's coverage
/// game. `item_paths[i]` lists the paths item `i` covers; every target weighs
/// `1 / targets.len()`. Returns `(shapley, loo)` per item; Shapley credits sum
/// to the covered share of the outcome.
pub fn coverage_credits(item_paths: &[Vec<String>], targets: &[String]) -> Vec<(f64, f64)> {
    let mut credits = vec![(0.0, 0.0); item_paths.len()];
    if targets.is_empty() {
        return credits;
    }
    let weight = 1.0 / targets.len() as f64;
    for target in targets {
        let coverers: Vec<usize> = item_paths
            .iter()
            .enumerate()
            .filter(|(_, paths)| paths.iter().any(|p| covers(p, target)))
            .map(|(idx, _)| idx)
            .collect();
        if coverers.is_empty() {
            continue;
        }
        let share = weight / coverers.len() as f64;
        for &idx in &coverers {
            credits[idx].0 += share;
        }
        if let [only] = coverers.as_slice() {
            credits[*only].1 += weight;
        }
    }
    credits
}

/// Per-kind multipliers from `(kind, shapley credit)` observations of
/// learnable items: mean credit shrunk toward the global mean, divided by the
/// global mean, clamped to `[0.5, 1.5]` and rounded to 3 decimals. Empty when
/// no item earned credit.
pub fn learned_factors(observations: &[(String, f64)]) -> BTreeMap<String, f64> {
    let mut out = BTreeMap::new();
    let learnable: Vec<&(String, f64)> = observations.iter().filter(|(k, _)| is_learnable_kind(k)).collect();
    if learnable.is_empty() {
        return out;
    }
    let global = learnable.iter().map(|(_, c)| c).sum::<f64>() / learnable.len() as f64;
    if global <= 0.0 {
        return out;
    }
    let mut per_kind: BTreeMap<&str, (f64, usize)> = BTreeMap::new();
    for (kind, credit) in learnable {
        let entry = per_kind.entry(kind.as_str()).or_insert((0.0, 0));
        entry.0 += credit;
        entry.1 += 1;
    }
    for (kind, (sum, count)) in per_kind {
        let shrunk = (sum + SHRINKAGE_ITEMS * global) / (count as f64 + SHRINKAGE_ITEMS);
        let factor = (shrunk / global).clamp(FACTOR_MIN, FACTOR_MAX);
        out.insert(kind.to_string(), round3(factor));
    }
    out
}

fn round3(x: f64) -> f64 {
    (x * 1000.0).round() / 1000.0
}

/// Project-relative paths an item covers: its own path plus file paths
/// mentioned in its content, deduplicated in first-seen order.
fn item_coverage_paths(item: &PackedItem, root: Option<&str>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut push = |raw: &str| {
        let rel = compact_path(raw, root).replace('\\', "/");
        let rel = rel.trim_start_matches("./").to_string();
        if !rel.is_empty() && rel != "." && !out.contains(&rel) {
            out.push(rel);
        }
    };
    if let Some(path) = &item.path {
        push(path);
    }
    for mention in path_mentions(&item.content) {
        push(mention);
    }
    out
}

/// One logged pack with its items and observed outcome files.
struct PackObservation {
    /// `(item_id, kind, covered paths)` per packed item.
    items: Vec<(String, String, Vec<String>)>,
    targets: Vec<String>,
}

impl Store {
    /// Logs the items of a compiled pack for later outcome attribution.
    pub(crate) fn record_pack_telemetry(
        &self,
        project_name: &str,
        root: Option<&str>,
        goal: &str,
        task_type: TaskType,
        items: &[PackedItem],
    ) -> Result<(), StoreError> {
        let Some(project) = self.get_project_by_name(project_name)? else {
            return Ok(());
        };
        self.conn.execute(
            "INSERT INTO pack_events (project_id, goal, task_type, created_at) VALUES (?1, ?2, ?3, ?4)",
            params![project.id, goal, task_type.as_str(), now_unix()],
        )?;
        let pack_id = self.conn.last_insert_rowid();
        let mut stmt = self.conn.prepare_cached(
            "INSERT OR IGNORE INTO pack_event_items (pack_id, item_id, kind, paths, tokens, value)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )?;
        for item in items {
            let paths = item_coverage_paths(item, root).join("\n");
            stmt.execute(params![pack_id, item.id, item.kind, paths, item.tokens as i64, item.value])?;
        }
        Ok(())
    }

    /// Most recent logged packs of a project with their outcome files.
    fn pack_observations(&self, project_id: &str, root: Option<&str>) -> Result<Vec<PackObservation>, StoreError> {
        let packs: Vec<(i64, i64)> = {
            let mut stmt = self.conn.prepare(
                "SELECT id, created_at FROM pack_events
                 WHERE project_id = ?1
                 ORDER BY created_at DESC, id DESC
                 LIMIT ?2",
            )?;
            let rows = stmt.query_map(params![project_id, PACK_HISTORY as i64], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })?;
            rows.collect::<Result<_, _>>()?
        };
        let mut item_stmt = self.conn.prepare(
            "SELECT item_id, kind, paths FROM pack_event_items WHERE pack_id = ?1 ORDER BY item_id ASC",
        )?;
        let mut target_stmt = self.conn.prepare(
            "SELECT e.path
             FROM events e
             LEFT JOIN objects o ON o.id = e.object_id
             WHERE e.project_id = ?1
               AND COALESCE(o.is_noise, 0) = 0
               AND e.created_at > ?2 AND e.created_at <= ?3
               AND (e.event_type NOT IN ('added', 'modified') OR COALESCE(o.modified_at, e.created_at) > ?2)
             UNION
             SELECT path FROM objects
             WHERE project_id = ?1 AND is_deleted = 0 AND is_noise = 0
               AND modified_at > ?2 AND modified_at <= ?3",
        )?;

        let mut out = Vec::with_capacity(packs.len());
        for (pack_id, created_at) in packs {
            let items = item_stmt
                .query_map(params![pack_id], |row| {
                    let paths: String = row.get(2)?;
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        paths.lines().map(str::to_string).filter(|p| !p.is_empty()).collect::<Vec<_>>(),
                    ))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            let mut targets: Vec<String> = target_stmt
                .query_map(params![project_id, created_at, created_at + OUTCOME_WINDOW_SECS], |row| {
                    row.get::<_, String>(0)
                })?
                .collect::<Result<HashSet<_>, _>>()?
                .into_iter()
                .map(|p| compact_path(&p, root))
                .collect();
            targets.sort();
            targets.dedup();
            out.push(PackObservation { items, targets });
        }
        Ok(out)
    }

    /// Learned per-kind multipliers the packer applies, or empty when fewer
    /// than [`MIN_OUTCOME_PACKS`] logged packs have an observed outcome.
    pub(crate) fn pack_utility_factors(&self, project_name: &str) -> Result<Vec<UtilityFactor>, StoreError> {
        let report = self.pack_utility_report(project_name, 0)?;
        if !report.active {
            return Ok(Vec::new());
        }
        Ok(report
            .kinds
            .into_iter()
            .filter(|k| k.learnable && (k.factor - 1.0).abs() > f64::EPSILON)
            .map(|k| UtilityFactor { kind: k.kind, factor: k.factor })
            .collect())
    }

    /// Credit report over the most recent logged packs of `project_name`;
    /// `item_limit` caps the per-item rows (0 omits them).
    pub fn pack_utility_report(&self, project_name: &str, item_limit: usize) -> Result<PackUtilityReport, StoreError> {
        let project = self
            .get_project_by_name(project_name)?
            .ok_or_else(|| StoreError::NotFound("project", project_name.to_string()))?;
        let observations = self.pack_observations(&project.id, project.root_path.as_deref())?;

        let mut packs_with_outcome = 0_usize;
        let mut credit_obs: Vec<(String, f64)> = Vec::new();
        let mut kinds: BTreeMap<String, (usize, f64, f64)> = BTreeMap::new();
        let mut items: BTreeMap<String, (String, usize, f64, f64)> = BTreeMap::new();
        for obs in &observations {
            if obs.targets.is_empty() {
                continue;
            }
            packs_with_outcome += 1;
            let paths: Vec<Vec<String>> = obs.items.iter().map(|(_, _, p)| p.clone()).collect();
            let credits = coverage_credits(&paths, &obs.targets);
            for ((item_id, kind, _), (shapley, loo)) in obs.items.iter().zip(credits) {
                credit_obs.push((kind.clone(), shapley));
                let k = kinds.entry(kind.clone()).or_insert((0, 0.0, 0.0));
                k.0 += 1;
                k.1 += shapley;
                k.2 += loo;
                let i = items.entry(item_id.clone()).or_insert((kind.clone(), 0, 0.0, 0.0));
                i.1 += 1;
                i.2 += shapley;
                i.3 += loo;
            }
        }

        let factors = learned_factors(&credit_obs);
        let active = packs_with_outcome >= MIN_OUTCOME_PACKS && !factors.is_empty();
        let kinds = kinds
            .into_iter()
            .map(|(kind, (count, shapley, loo))| {
                let learnable = is_learnable_kind(&kind);
                KindUtility {
                    factor: factors.get(&kind).copied().unwrap_or(1.0),
                    mean_shapley: if count == 0 { 0.0 } else { round3(shapley / count as f64) },
                    shapley_total: round3(shapley),
                    loo_total: round3(loo),
                    items: count,
                    learnable,
                    kind,
                }
            })
            .collect();

        let mut item_rows: Vec<ItemUtility> = items
            .into_iter()
            .filter(|(_, (_, _, shapley, _))| *shapley > 0.0)
            .map(|(item_id, (kind, packs, shapley, loo))| ItemUtility {
                item_id,
                kind,
                packs,
                shapley_total: round3(shapley),
                loo_total: round3(loo),
            })
            .collect();
        item_rows.sort_by(|a, b| {
            b.shapley_total
                .total_cmp(&a.shapley_total)
                .then_with(|| a.item_id.cmp(&b.item_id))
        });
        item_rows.truncate(item_limit);

        Ok(PackUtilityReport {
            project_name: project.name,
            packs_logged: observations.len(),
            packs_with_outcome,
            min_packs: MIN_OUTCOME_PACKS,
            outcome_window_secs: OUTCOME_WINDOW_SECS,
            active,
            kinds,
            items: item_rows,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn shapley_splits_shared_targets_and_loo_counts_unique_ones() {
        let items = vec![
            paths(&["src/a.rs"]),
            paths(&["src/a.rs", "b.rs"]),
            paths(&["docs/readme.md"]),
        ];
        let targets = paths(&["src/a.rs", "src/b.rs", "src/c.rs", "src/d.rs"]);
        let credits = coverage_credits(&items, &targets);
        // a.rs is shared by items 0 and 1; b.rs (bare mention) only by item 1.
        assert_eq!(credits[0], (0.125, 0.0));
        assert_eq!(credits[1], (0.375, 0.25));
        assert_eq!(credits[2], (0.0, 0.0));
        // Efficiency: Shapley credits sum to the covered share v(N) = 2/4.
        let total: f64 = credits.iter().map(|c| c.0).sum();
        assert!((total - 0.5).abs() < 1e-12);
    }

    #[test]
    fn coverage_needs_a_path_boundary() {
        assert!(covers("a.rs", "src/a.rs"));
        assert!(covers("src/a.rs", "src/a.rs"));
        assert!(!covers("a.rs", "src/data.rs"));
        assert!(coverage_credits(&[paths(&["x.rs"])], &[]).iter().all(|c| *c == (0.0, 0.0)));
    }

    #[test]
    fn factors_shrink_toward_global_mean_and_clamp() {
        let mut obs: Vec<(String, f64)> = Vec::new();
        for _ in 0..20 {
            obs.push(("symbol".into(), 0.4));
            obs.push(("search".into(), 0.0));
        }
        obs.push(("tests".into(), 0.2));
        // Guardrail kinds never learn, whatever their credit.
        obs.push(("rule".into(), 0.0));
        let factors = learned_factors(&obs);
        assert_eq!(factors.get("symbol"), Some(&1.5));
        assert_eq!(factors.get("search"), Some(&0.5));
        // One observation at the global mean stays at 1.0.
        assert_eq!(factors.get("tests"), Some(&1.0));
        assert!(!factors.contains_key("rule"));
        assert!(learned_factors(&[("symbol".into(), 0.0)]).is_empty());
    }

    fn item(id: &str, kind: &str, path: &str, content: &str) -> PackedItem {
        PackedItem {
            id: id.into(),
            kind: kind.into(),
            path: Some(path.into()),
            symbol: None,
            title: id.into(),
            content: content.into(),
            tokens: 10,
            value: 1.0,
            efficiency: 100.0,
            memory_class: vos_core::MemoryClass::of_kind(kind),
            content_hash: String::new(),
            ttl_ms: 0,
        }
    }

    #[test]
    fn logged_packs_learn_factors_from_files_changed_afterwards() {
        let tmp = tempfile::TempDir::new().unwrap();
        let root = vos_core::util::canonicalize_path(tmp.path()).unwrap();
        let file = std::path::Path::new(&root).join("src").join("router.rs");
        let mut store = Store::open_in_memory().unwrap();
        let proj = store.create_project("web", Some(std::path::Path::new(&root)), None).unwrap();
        let mut batch = store.begin_index_batch().unwrap();
        batch
            .upsert_object(crate::UpsertObjectInput {
                project_id: Some(proj.id.clone()),
                path: file.to_string_lossy().into_owned(),
                kind: vos_core::ObjectKind::Code,
                title: "router.rs".into(),
                summary: None,
                content_hash: "r1".into(),
                size_bytes: 10,
                modified_at: 1_000,
                is_noise: false,
                chunks: vec!["pub fn route() {}".into()],
            })
            .unwrap();
        batch.commit().unwrap();

        let items = vec![
            item("symbol:route", "symbol", &file.to_string_lossy(), "pub fn route() {}"),
            item("search:readme", "search", "docs/readme.md", "Routing overview."),
            item("fact:1", "fact", "src/router.rs", "Routes need auth."),
        ];
        for _ in 0..2 {
            store.record_pack_telemetry("web", Some(&root), "route", TaskType::Edit, &items).unwrap();
        }
        // Packs logged before the edit, inside the outcome window.
        store.conn.execute("UPDATE pack_events SET created_at = 900", []).unwrap();
        let early = store.pack_utility_report("web", 10).unwrap();
        assert_eq!((early.packs_logged, early.packs_with_outcome, early.active), (2, 2, false));
        assert!(store.pack_utility_factors("web").unwrap().is_empty());

        store.record_pack_telemetry("web", Some(&root), "route", TaskType::Edit, &items).unwrap();
        store.conn.execute("UPDATE pack_events SET created_at = 900", []).unwrap();
        let report = store.pack_utility_report("web", 10).unwrap();
        assert!(report.active);
        let kind = |k: &str| report.kinds.iter().find(|u| u.kind == k).unwrap();
        // The symbol shares router.rs with the fact; the search item missed it.
        assert!((kind("symbol").shapley_total - 1.5).abs() < 1e-9);
        assert!(kind("symbol").factor > 1.0);
        assert!(kind("search").factor < 1.0);
        assert!(!kind("fact").learnable);
        assert_eq!(kind("fact").factor, 1.0);
        assert_eq!(report.items[0].item_id, "fact:1");
        let factors = store.pack_utility_factors("web").unwrap();
        assert_eq!(factors.len(), 2);
        assert!(factors.iter().all(|f| f.kind != "fact"));

        // Files changed after the window, or before the pack, are no outcome.
        store.conn.execute("UPDATE pack_events SET created_at = 8201", []).unwrap();
        assert_eq!(store.pack_utility_report("web", 10).unwrap().packs_with_outcome, 0);
    }
}
