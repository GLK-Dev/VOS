//! Edit ripple for one symbol (`vos ripple`): definitions, callers, callees,
//! affected tests and Git co-change partners, merged into a ranked
//! multi-file edit set.

use std::collections::{BTreeMap, HashMap, HashSet};

use rusqlite::params;
use vos_core::compact::compact_path;
use vos_core::{
    AffectedTest, CoChangePartner, RippleFile, RippleReport, SymbolEdgeRecord, SymbolKind,
    SymbolRecord,
};

use crate::guard::is_test_file_path;
use crate::{Store, StoreError};

/// Definition files whose Git history is mined for co-change partners.
const CO_CHANGE_TARGETS: usize = 3;
/// Co-change partners kept in the report.
const CO_CHANGE_LIMIT: usize = 8;
/// Files kept in the ranked edit set.
const EDIT_SET_LIMIT: usize = 20;

const WEIGHT_DEFINES: f64 = 4.0;
const WEIGHT_CALLS: f64 = 3.0;
const WEIGHT_CO_CHANGE: f64 = 2.0;
const WEIGHT_TEST: f64 = 1.0;
const WEIGHT_CALLEE: f64 = 1.0;

impl Store {
    /// Collects what an edit to `symbol` ripples into inside `project_name`.
    /// `limit` caps callers and callees (1..=100). Fails with `NotFound` when
    /// the symbol has no definition and no call edges.
    pub fn symbol_ripple(
        &self,
        project_name: &str,
        symbol: &str,
        limit: usize,
    ) -> Result<RippleReport, StoreError> {
        let project = self
            .get_project_by_name(project_name)?
            .ok_or_else(|| StoreError::NotFound("project", project_name.to_string()))?;
        let clean = symbol.trim();
        if clean.is_empty() {
            return Err(StoreError::InvalidInput("symbol name cannot be empty".into()));
        }

        let definitions = self.symbol_definitions(&project.id, project.root_path.as_deref(), clean)?;
        let callers = self.symbol_callers(&project.name, clean, limit)?;
        let callees = self.symbol_callees(&project.name, clean, limit)?;
        if definitions.is_empty() && callers.is_empty() && callees.is_empty() {
            return Err(StoreError::NotFound("symbol", clean.to_string()));
        }

        let mut def_paths: Vec<String> = Vec::new();
        for def in &definitions {
            if !def_paths.contains(&def.path) {
                def_paths.push(def.path.clone());
            }
        }

        // An empty target list would make `affected_tests` fall back to the
        // dirty Git files, which are unrelated to this symbol.
        let (mut tests, mut suggested_commands) = if def_paths.is_empty() {
            (Vec::new(), Vec::new())
        } else {
            let report = self.affected_tests(&project.name, &def_paths)?;
            (report.affected_tests, report.suggested_commands)
        };
        merge_test_callers(&mut tests, &callers, clean);
        suggested_commands.dedup();

        let co_change = self.merge_co_change(&project.name, &def_paths);
        let edit_set = rank_edit_set(&def_paths, &callers, &callees, &tests, &co_change);

        Ok(RippleReport {
            project_name: project.name,
            symbol: clean.to_string(),
            definitions,
            callers,
            callees,
            tests,
            co_change,
            edit_set,
            suggested_commands,
        })
    }

    /// Symbols named exactly `name` (case-insensitive) in live project files.
    fn symbol_definitions(
        &self,
        project_id: &str,
        root: Option<&str>,
        name: &str,
    ) -> Result<Vec<SymbolRecord>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT s.id, s.object_id, o.path, s.name, s.kind, s.signature, s.start_line, s.end_line
             FROM symbols s
             JOIN objects o ON o.id = s.object_id
             WHERE o.project_id = ?1
               AND o.is_deleted = 0
               AND LOWER(s.name) = LOWER(?2)
             ORDER BY o.path ASC, s.start_line ASC
             LIMIT 20",
        )?;
        let rows = stmt.query_map(params![project_id, name], |row| {
            let full_path: String = row.get(2)?;
            let kind: String = row.get(4)?;
            Ok(SymbolRecord {
                id: row.get(0)?,
                object_id: row.get(1)?,
                path: compact_path(&full_path, root),
                project_name: None,
                name: row.get(3)?,
                kind: SymbolKind::from_db(&kind),
                signature: row.get(5)?,
                start_line: row.get::<_, i64>(6)?.max(1) as usize,
                end_line: row.get::<_, i64>(7)?.max(1) as usize,
            })
        })?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    /// Git co-change partners of the first definition files, deduplicated by
    /// path (keeping the strongest), excluding the definitions themselves.
    /// Archaeology failures (no Git, unknown path) yield no partners.
    fn merge_co_change(&self, project_name: &str, def_paths: &[String]) -> Vec<CoChangePartner> {
        let own: HashSet<&str> = def_paths.iter().map(String::as_str).collect();
        let mut by_path: HashMap<String, CoChangePartner> = HashMap::new();
        for target in def_paths.iter().take(CO_CHANGE_TARGETS) {
            let Ok(arch) = self.project_archaeology(target, Some(project_name), CO_CHANGE_LIMIT) else {
                continue;
            };
            for partner in arch.co_change_partners {
                if own.contains(partner.path.as_str()) {
                    continue;
                }
                match by_path.get(&partner.path) {
                    Some(existing) if existing.co_commits >= partner.co_commits => {}
                    _ => {
                        by_path.insert(partner.path.clone(), partner);
                    }
                }
            }
        }
        let mut out: Vec<CoChangePartner> = by_path.into_values().collect();
        out.sort_by(|a, b| {
            b.co_commits
                .cmp(&a.co_commits)
                .then_with(|| b.coupling_ratio.total_cmp(&a.coupling_ratio))
                .then_with(|| a.path.cmp(&b.path))
        });
        out.truncate(CO_CHANGE_LIMIT);
        out
    }
}

/// Adds callers located in test files as direct (distance 0) tests.
fn merge_test_callers(tests: &mut Vec<AffectedTest>, callers: &[SymbolEdgeRecord], symbol: &str) {
    for edge in callers {
        if !is_test_file_path(&edge.from_path) {
            continue;
        }
        let reason = format!("calls `{symbol}` from `{}`", edge.from_symbol);
        match tests.iter_mut().find(|t| t.path == edge.from_path) {
            Some(existing) => {
                if existing.distance > 0 {
                    existing.distance = 0;
                    existing.reason = reason;
                }
            }
            None => tests.push(AffectedTest {
                path: edge.from_path.clone(),
                distance: 0,
                reason,
            }),
        }
    }
    tests.sort_by(|a, b| a.distance.cmp(&b.distance).then_with(|| a.path.cmp(&b.path)));
}

/// Merges every signal into one ranked file list. Scores are additive per
/// distinct reason; ties break by path so the output is deterministic.
fn rank_edit_set(
    def_paths: &[String],
    callers: &[SymbolEdgeRecord],
    callees: &[SymbolEdgeRecord],
    tests: &[AffectedTest],
    co_change: &[CoChangePartner],
) -> Vec<RippleFile> {
    let mut files: BTreeMap<String, (f64, Vec<String>)> = BTreeMap::new();
    let mut add = |path: &str, weight: f64, reason: String| {
        let entry = files.entry(path.to_string()).or_insert((0.0, Vec::new()));
        if !entry.1.contains(&reason) {
            entry.0 += weight;
            entry.1.push(reason);
        }
    };

    for path in def_paths {
        add(path, WEIGHT_DEFINES, "defines".into());
    }
    for edge in callers {
        add(&edge.from_path, WEIGHT_CALLS, "calls".into());
    }
    for partner in co_change {
        add(
            &partner.path,
            WEIGHT_CO_CHANGE * partner.coupling_ratio.clamp(0.0, 1.0),
            format!("co-change {}x", partner.co_commits),
        );
    }
    for test in tests {
        add(&test.path, WEIGHT_TEST, "test".into());
    }
    for edge in callees {
        if let Some(path) = &edge.to_path {
            add(path, WEIGHT_CALLEE, "callee".into());
        }
    }

    let mut out: Vec<RippleFile> = files
        .into_iter()
        .map(|(path, (score, reasons))| RippleFile {
            path,
            score: (score * 100.0).round() / 100.0,
            reasons,
        })
        .collect();
    out.sort_by(|a, b| b.score.total_cmp(&a.score).then_with(|| a.path.cmp(&b.path)));
    out.truncate(EDIT_SET_LIMIT);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use vos_core::ObjectKind;

    fn edge(from_path: &str, from_symbol: &str, to_path: Option<&str>) -> SymbolEdgeRecord {
        SymbolEdgeRecord {
            from_path: from_path.into(),
            from_symbol: from_symbol.into(),
            to_symbol: "target".into(),
            to_path: to_path.map(Into::into),
            edge_kind: "call".into(),
            source: "ast".into(),
            line_no: 1,
        }
    }

    fn partner(path: &str, co_commits: usize, ratio: f64) -> CoChangePartner {
        CoChangePartner {
            path: path.into(),
            kind: ObjectKind::Code,
            co_commits,
            target_commits: 4,
            coupling_ratio: ratio,
            has_static_relation: false,
        }
    }

    #[test]
    fn edit_set_ranks_definitions_callers_co_change_tests_and_callees() {
        let defs = vec!["src/engine.rs".to_string()];
        let callers = vec![
            edge("src/main.rs", "run", None),
            edge("src/main.rs", "run_again", None),
            edge("tests/engine.rs", "smoke", None),
        ];
        let callees = vec![edge("src/engine.rs", "target", Some("src/util.rs"))];
        let mut tests = vec![AffectedTest {
            path: "tests/engine.rs".into(),
            distance: 1,
            reason: "imports engine".into(),
        }];
        merge_test_callers(&mut tests, &callers, "target");
        let co = vec![partner("docs/engine.md", 3, 0.75)];

        let set = rank_edit_set(&defs, &callers, &callees, &tests, &co);
        let ranked: Vec<(&str, f64)> = set.iter().map(|f| (f.path.as_str(), f.score)).collect();
        assert_eq!(
            ranked,
            vec![
                ("src/engine.rs", 4.0),
                ("tests/engine.rs", 4.0),
                ("src/main.rs", 3.0),
                ("docs/engine.md", 1.5),
                ("src/util.rs", 1.0),
            ]
        );
        // Two call edges from one file count once.
        assert_eq!(set.iter().find(|f| f.path == "src/main.rs").map(|f| f.reasons.len()), Some(1));
        // A test-file caller becomes a direct test.
        assert_eq!(tests.len(), 1);
        assert_eq!(tests[0].distance, 0);
        assert!(tests[0].reason.contains("smoke"));
    }
}
