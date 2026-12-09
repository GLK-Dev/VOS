//! Symbol-level call-graph queries and SCIP JSON compiler-index import (`v2.5`).

use std::collections::HashSet;
use std::path::Path;

use rusqlite::params;
use serde::Deserialize;
use vos_core::compact::compact_path;
use vos_core::{ScipImportReport, SymbolEdgeInput, SymbolEdgeRecord, SymbolInput, SymbolKind};

use crate::{Store, StoreError};

#[derive(Debug, Deserialize)]
struct ScipIndexDoc {
    #[serde(default)]
    documents: Vec<ScipDocument>,
}

#[derive(Debug, Deserialize)]
struct ScipDocument {
    #[serde(default)]
    relative_path: String,
    #[serde(default)]
    occurrences: Vec<ScipOccurrence>,
    #[serde(default)]
    symbols: Vec<ScipSymbolInfo>,
}

#[derive(Debug, Deserialize)]
struct ScipOccurrence {
    #[serde(default)]
    symbol: String,
    #[serde(default)]
    range: Vec<i64>,
    #[serde(default)]
    symbol_roles: i32,
}

#[derive(Debug, Deserialize)]
struct ScipSymbolInfo {
    #[serde(default)]
    symbol: String,
    #[serde(default)]
    signature_documentation: Option<ScipSigDoc>,
}

#[derive(Debug, Deserialize)]
struct ScipSigDoc {
    #[serde(default)]
    text: String,
}

impl Store {
    /// Lists callers or implementors referencing `symbol` inside `project_name`.
    pub fn symbol_callers(
        &self,
        project_name: &str,
        symbol: &str,
        limit: usize,
    ) -> Result<Vec<SymbolEdgeRecord>, StoreError> {
        let proj = self
            .get_project_by_name(project_name)?
            .ok_or_else(|| StoreError::NotFound("project", project_name.to_string()))?;
        let root = proj.root_path.as_deref();
        let clean = symbol.trim();
        if clean.is_empty() {
            return Err(StoreError::InvalidInput("symbol name cannot be empty".into()));
        }

        let capped = limit.clamp(1, 100) as i64;
        let mut stmt = self.conn.prepare(
            "SELECT fo.path, se.from_symbol, se.to_symbol, to_obj.path, se.edge_kind, se.source, se.line_no
             FROM symbol_edges se
             JOIN objects fo ON fo.id = se.from_object_id
             LEFT JOIN objects to_obj ON to_obj.id = se.to_object_id
             WHERE se.project_id = ?1
               AND LOWER(se.to_symbol) = LOWER(?2)
               AND fo.is_deleted = 0
             ORDER BY se.source DESC, fo.path ASC, se.line_no ASC
             LIMIT ?3",
        )?;
        let rows = stmt.query_map(params![proj.id, clean, capped], |row| {
            let fp: String = row.get(0)?;
            let tp: Option<String> = row.get(3)?;
            Ok(SymbolEdgeRecord {
                from_path: compact_path(&fp, root),
                from_symbol: row.get(1)?,
                to_symbol: row.get(2)?,
                to_path: tp.as_deref().map(|p| compact_path(p, root)),
                edge_kind: row.get(4)?,
                source: row.get(5)?,
                line_no: row.get::<_, i64>(6)?.max(0) as usize,
            })
        })?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    /// Lists outgoing symbol calls and trait implementations emitted by `symbol` in `project_name`.
    pub fn symbol_callees(
        &self,
        project_name: &str,
        symbol: &str,
        limit: usize,
    ) -> Result<Vec<SymbolEdgeRecord>, StoreError> {
        let proj = self
            .get_project_by_name(project_name)?
            .ok_or_else(|| StoreError::NotFound("project", project_name.to_string()))?;
        let root = proj.root_path.as_deref();
        let clean = symbol.trim();
        if clean.is_empty() {
            return Err(StoreError::InvalidInput("symbol name cannot be empty".into()));
        }

        let capped = limit.clamp(1, 100) as i64;
        let mut stmt = self.conn.prepare(
            "SELECT fo.path, se.from_symbol, se.to_symbol, to_obj.path, se.edge_kind, se.source, se.line_no
             FROM symbol_edges se
             JOIN objects fo ON fo.id = se.from_object_id
             LEFT JOIN objects to_obj ON to_obj.id = se.to_object_id
             WHERE se.project_id = ?1
               AND LOWER(se.from_symbol) = LOWER(?2)
               AND fo.is_deleted = 0
             ORDER BY se.line_no ASC, se.to_symbol ASC
             LIMIT ?3",
        )?;
        let rows = stmt.query_map(params![proj.id, clean, capped], |row| {
            let fp: String = row.get(0)?;
            let tp: Option<String> = row.get(3)?;
            Ok(SymbolEdgeRecord {
                from_path: compact_path(&fp, root),
                from_symbol: row.get(1)?,
                to_symbol: row.get(2)?,
                to_path: tp.as_deref().map(|p| compact_path(p, root)),
                edge_kind: row.get(4)?,
                source: row.get(5)?,
                line_no: row.get::<_, i64>(6)?.max(0) as usize,
            })
        })?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    /// Imports compiler-accurate definitions and references from a SCIP JSON export (`scip print --json`).
    pub fn import_scip_json(
        &mut self,
        project_name: &str,
        scip_path: &Path,
    ) -> Result<ScipImportReport, StoreError> {
        let proj = self
            .get_project_by_name(project_name)?
            .ok_or_else(|| StoreError::NotFound("project", project_name.to_string()))?;
        let raw = std::fs::read_to_string(scip_path).map_err(|err| {
            if err.kind() == std::io::ErrorKind::NotFound {
                StoreError::NotFound("SCIP JSON file", scip_path.display().to_string())
            } else {
                StoreError::Io(err)
            }
        })?;
        let parsed: ScipIndexDoc = serde_json::from_str(&raw).map_err(|e| {
            StoreError::InvalidInput(format!(
                "invalid SCIP JSON in {}: {e} (hint: export binary .scip with `scip print --json`)",
                scip_path.display()
            ))
        })?;

        let documents_scanned = parsed.documents.len();
        let mut symbols_upserted = 0usize;
        let mut edges_upserted = 0usize;

        let mut per_doc: Vec<(String, Vec<SymbolInput>, Vec<SymbolEdgeInput>)> = Vec::new();
        for doc in parsed.documents {
            if doc.relative_path.trim().is_empty() {
                continue;
            }
            let Ok(details) = self.show_object_scoped(&doc.relative_path, Some(&proj.name)) else {
                continue;
            };
            let object_id = details.object.id;

            let mut sig_by_scip: std::collections::HashMap<&str, &str> = std::collections::HashMap::new();
            for s in &doc.symbols {
                if let Some(sig) = s.signature_documentation.as_ref().map(|d| d.text.as_str()) {
                    sig_by_scip.insert(s.symbol.as_str(), sig);
                }
            }

            let mut defs = Vec::new();
            let mut def_spans: Vec<(usize, String)> = Vec::new();
            for occ in &doc.occurrences {
                if (occ.symbol_roles & 1) != 0 {
                    let short = scip_short_name(&occ.symbol);
                    if short.is_empty() {
                        continue;
                    }
                    let line = occ.range.first().copied().unwrap_or(0).max(0) as usize + 1;
                    let sig = sig_by_scip
                        .get(occ.symbol.as_str())
                        .copied()
                        .unwrap_or(&short)
                        .lines()
                        .next()
                        .unwrap_or(&short)
                        .to_string();
                    defs.push(SymbolInput {
                        name: short.clone(),
                        kind: SymbolKind::Fn,
                        signature: sig,
                        start_line: line,
                        end_line: line,
                    });
                    def_spans.push((line, short));
                }
            }
            def_spans.sort_by_key(|(l, _)| *l);

            let mut edges = Vec::new();
            let mut seen_edges = HashSet::new();
            for occ in &doc.occurrences {
                if (occ.symbol_roles & 1) != 0 || occ.symbol.starts_with("local ") {
                    continue;
                }
                let to_short = scip_short_name(&occ.symbol);
                if to_short.is_empty() {
                    continue;
                }
                let line = occ.range.first().copied().unwrap_or(0).max(0) as usize + 1;
                let from_short = def_spans
                    .iter()
                    .rev()
                    .find(|(dl, _)| *dl <= line)
                    .map(|(_, n)| n.as_str())
                    .unwrap_or("<module>");
                if from_short != to_short
                    && seen_edges.insert((from_short.to_string(), to_short.clone()))
                {
                    edges.push(SymbolEdgeInput {
                        from_symbol: from_short.to_string(),
                        to_symbol: to_short,
                        edge_kind: "references".to_string(),
                        line_no: line,
                    });
                }
            }

            per_doc.push((object_id, defs, edges));
        }

        let mut batch = self.begin_index_batch()?;
        for (object_id, defs, edges) in per_doc {
            if !defs.is_empty() {
                symbols_upserted += batch.sync_symbols(&object_id, &defs, true)?;
            }
            edges_upserted += batch.sync_symbol_edges(Some(&proj.id), &object_id, "scip", &edges, true)?;
        }
        batch.commit()?;

        Ok(ScipImportReport {
            project_name: proj.name,
            scip_path: compact_path(&scip_path.to_string_lossy(), proj.root_path.as_deref()),
            documents_scanned,
            symbols_upserted,
            edges_upserted,
        })
    }
}

fn scip_short_name(scip_symbol: &str) -> String {
    let desc = scip_symbol.split_whitespace().last().unwrap_or("");
    let trimmed = desc.trim_end_matches(['.', '#', '(', ')', '/']);
    let last = trimmed.rsplit(['/', '.', '#']).next().unwrap_or("");
    let clean = last.split('(').next().unwrap_or(last).trim_matches('`');
    if !clean.is_empty() && clean.chars().all(|c| c.is_alphanumeric() || c == '_') {
        clean.to_string()
    } else {
        String::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::UpsertObjectInput;
    use tempfile::TempDir;
    use vos_core::ObjectKind;

    #[test]
    fn callers_and_scip_json_import_resolve_symbol_edges() {
        let tmp = TempDir::new().unwrap();
        let scip_file = tmp.path().join("index.scip.json");
        std::fs::write(
            &scip_file,
            r#"{
              "documents": [
                {
                  "relative_path": "src/lib.rs",
                  "symbols": [{ "symbol": "rust-analyzer cargo demo 0.1.0 greet().", "signature_documentation": { "text": "pub fn greet()" } }],
                  "occurrences": [{ "symbol": "rust-analyzer cargo demo 0.1.0 greet().", "range": [0, 7, 0, 12], "symbol_roles": 1 }]
                },
                {
                  "relative_path": "src/main.rs",
                  "occurrences": [
                    { "symbol": "rust-analyzer cargo demo 0.1.0 main().", "range": [0, 3, 0, 7], "symbol_roles": 1 },
                    { "symbol": "rust-analyzer cargo demo 0.1.0 greet().", "range": [1, 4, 1, 9], "symbol_roles": 0 }
                  ]
                }
              ]
            }"#,
        )
        .unwrap();

        let mut store = Store::open_in_memory().unwrap();
        let proj = store.create_project("demo", None, None).unwrap();
        let mut b = store.begin_index_batch().unwrap();
        for (p, body) in [("src/lib.rs", "pub fn greet() {}"), ("src/main.rs", "fn main() {\n    greet();\n}")] {
            b.upsert_object(UpsertObjectInput {
                project_id: Some(proj.id.clone()),
                path: p.into(),
                kind: ObjectKind::Code,
                title: p.into(),
                summary: None,
                content_hash: format!("h_{p}"),
                size_bytes: body.len() as i64,
                modified_at: 100,
                is_noise: false,
                chunks: vec![body.into()],
            })
            .unwrap();
        }
        b.commit().unwrap();

        let rep = store.import_scip_json("demo", &scip_file).unwrap();
        assert_eq!(rep.documents_scanned, 2);
        assert_eq!(rep.symbols_upserted, 2);
        assert_eq!(rep.edges_upserted, 1);

        let callers = store.symbol_callers("demo", "greet", 10).unwrap();
        assert_eq!(callers.len(), 1);
        assert_eq!(callers[0].from_symbol, "main");
        assert_eq!(callers[0].source, "scip");
    }
}
