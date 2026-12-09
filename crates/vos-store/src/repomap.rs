//! Personalized PageRank architectural RepoMap (`vos repomap`, `v2.2`).

use std::collections::{HashMap, HashSet};
use std::time::Instant;

use rusqlite::params;
use vos_core::compact::compact_path;
use vos_core::{ObjectKind, RepoMapEntry, RepoMapReport};

use crate::git::inspect_git_context;
use crate::{SearchFilters, Store, StoreError, estimate_tokens};

impl Store {
    /// Computes Personalized PageRank scores over active project dependency edges.
    pub fn personalized_pagerank(
        &self,
        project_id: &str,
        seed_weights: &HashMap<String, f64>,
    ) -> Result<HashMap<String, f64>, StoreError> {
        let active = self.list_active_object_paths(Some(project_id))?;
        let n = active.len();
        if n == 0 {
            return Ok(HashMap::new());
        }

        let mut idx_by_id = HashMap::with_capacity(n);
        for (i, obj) in active.iter().enumerate() {
            idx_by_id.insert(obj.id.as_str(), i);
        }

        let mut adj: Vec<Vec<(usize, f64)>> = vec![Vec::new(); n];
        let mut stmt = self.conn.prepare(
            "SELECT r.from_id, r.to_id
             FROM relations r
             JOIN objects a ON a.id = r.from_id
             JOIN objects b ON b.id = r.to_id
             WHERE a.project_id = ?1 AND b.project_id = ?1
               AND a.is_deleted = 0 AND b.is_deleted = 0
               AND a.is_noise = 0 AND b.is_noise = 0",
        )?;
        let edge_rows = stmt
            .query_map(params![project_id], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;

        for (from_id, to_id) in edge_rows {
            if let (Some(&u), Some(&v)) = (idx_by_id.get(from_id.as_str()), idx_by_id.get(to_id.as_str()))
                && u != v
            {
                adj[u].push((v, 1.0));
                adj[v].push((u, 0.35));
            }
        }

        let mut out_sum = vec![0.0_f64; n];
        for (u, neighbors) in adj.iter().enumerate() {
            out_sum[u] = neighbors.iter().map(|(_, w)| *w).sum();
        }

        let mut teleport = Vec::with_capacity(n);
        let mut tele_sum = 0.0_f64;
        for obj in &active {
            let base = if obj.kind == ObjectKind::Code { 0.4 } else { 0.1 };
            let seed = seed_weights.get(&obj.id).copied().unwrap_or(0.0);
            let w = (base + seed).max(0.01);
            tele_sum += w;
            teleport.push(w);
        }
        for t in &mut teleport {
            *t /= tele_sum;
        }

        let damping = 0.85_f64;
        let mut rank = teleport.clone();
        for _ in 0..25 {
            let mut next = vec![0.0_f64; n];
            let mut dangling_mass = 0.0_f64;

            for (u, neighbors) in adj.iter().enumerate() {
                if out_sum[u] <= f64::EPSILON {
                    dangling_mass += rank[u];
                } else {
                    let flow = damping * rank[u] / out_sum[u];
                    for &(v, w) in neighbors {
                        next[v] += flow * w;
                    }
                }
            }

            let tele_coeff = (1.0 - damping) + damping * dangling_mass;
            for i in 0..n {
                next[i] += tele_coeff * teleport[i];
            }
            rank = next;
        }

        let mut scores = HashMap::with_capacity(n);
        for (i, obj) in active.into_iter().enumerate() {
            scores.insert(obj.id, rank[i]);
        }
        Ok(scores)
    }

    /// Generates a Personalized PageRank RepoMap of symbol outlines strictly within `token_budget`.
    pub fn build_repomap(
        &self,
        project_name: &str,
        focus: Option<&str>,
        token_budget: usize,
    ) -> Result<RepoMapReport, StoreError> {
        self.build_repomap_with_roi(project_name, focus, token_budget, true)
    }

    pub(crate) fn build_repomap_with_roi(
        &self,
        project_name: &str,
        focus: Option<&str>,
        token_budget: usize,
        record_roi: bool,
    ) -> Result<RepoMapReport, StoreError> {
        let started = Instant::now();
        let proj = self
            .get_project_by_name(project_name)?
            .ok_or_else(|| StoreError::NotFound("project", project_name.to_string()))?;
        let budget = token_budget.clamp(128, 32_000);
        let root = proj.root_path.as_deref();

        let active = self.list_active_object_paths(Some(&proj.id))?;
        let total_nodes = active.len();

        let dirty_set: HashSet<String> = inspect_git_context(root)
            .map(|g| {
                g.changed_files
                    .into_iter()
                    .filter_map(|entry| entry.split_whitespace().last().map(|p| p.replace('\\', "/")))
                    .collect()
            })
            .unwrap_or_default();

        let mut seed_weights: HashMap<String, f64> = HashMap::new();
        for obj in &active {
            let rel = compact_path(&obj.path, root).replace('\\', "/");
            if dirty_set.contains(&rel) {
                *seed_weights.entry(obj.id.clone()).or_insert(0.0) += 3.0;
            }
        }

        let clean_focus = focus.map(str::trim).filter(|s| !s.is_empty());
        if let Some(q) = clean_focus {
            if let Ok(hits) = self.search_with_filters(
                Some(q),
                SearchFilters {
                    project: Some(&proj.name),
                    limit: 10,
                    ..SearchFilters::default()
                },
            ) {
                for (idx, h) in hits.into_iter().enumerate() {
                    let boost = (4.5 - (idx as f64) * 0.35).max(0.5);
                    *seed_weights.entry(h.object_id).or_insert(0.0) += boost;
                }
            }
            if let Ok(syms) = self.search_symbols(q, Some(&proj.name), 8) {
                for (idx, sym) in syms.into_iter().enumerate() {
                    let boost = (4.0 - (idx as f64) * 0.4).max(0.5);
                    *seed_weights.entry(sym.object_id).or_insert(0.0) += boost;
                }
            }
        }

        let ppr = self.personalized_pagerank(&proj.id, &seed_weights)?;

        let mut deg_map: HashMap<String, (usize, usize)> = HashMap::new();
        let mut deg_stmt = self.conn.prepare(
            "SELECT r.from_id, r.to_id
             FROM relations r
             JOIN objects a ON a.id = r.from_id
             JOIN objects b ON b.id = r.to_id
             WHERE a.project_id = ?1 AND b.project_id = ?1",
        )?;
        for pair in deg_stmt
            .query_map(params![proj.id], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<Result<Vec<_>, _>>()?
        {
            deg_map.entry(pair.0).or_default().1 += 1;
            deg_map.entry(pair.1).or_default().0 += 1;
        }

        let mut ranked: Vec<_> = active
            .into_iter()
            .filter(|o| o.kind == ObjectKind::Code || seed_weights.contains_key(&o.id))
            .map(|o| {
                let score = ppr.get(&o.id).copied().unwrap_or(0.0);
                (score, o)
            })
            .collect();
        ranked.sort_by(|a, b| {
            b.0.total_cmp(&a.0)
                .then_with(|| a.1.path.cmp(&b.1.path))
        });

        let mut sig_stmt = self.conn.prepare(
            "SELECT signature FROM symbols WHERE object_id = ?1 ORDER BY start_line ASC LIMIT 12",
        )?;

        let header = format!(
            "# VOS RepoMap: `{}`{}\n",
            proj.name,
            clean_focus
                .map(|f| format!(" (focus: {f})"))
                .unwrap_or_default()
        );
        let mut used_tokens = estimate_tokens(&header).min(budget);
        let mut entries = Vec::new();
        let mut md = header;

        for (raw_score, obj) in ranked.into_iter().take(40) {
            let rel = compact_path(&obj.path, root).replace('\\', "/");
            let is_dirty = dirty_set.contains(&rel);
            let signatures: Vec<String> = sig_stmt
                .query_map(params![obj.id], |row| row.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()?;
            let (in_degree, out_degree) = deg_map.get(&obj.id).copied().unwrap_or((0, 0));

            let mut block = format!(
                "\n{}{} (rank {:.4}, in:{} out:{})\n",
                if is_dirty { "* " } else { "" },
                rel,
                raw_score,
                in_degree,
                out_degree
            );
            for sig in &signatures {
                block.push_str(&format!("  | {sig}\n"));
            }
            let tokens = estimate_tokens(&block);
            if used_tokens + tokens > budget {
                continue;
            }
            used_tokens += tokens;
            md.push_str(&block);
            entries.push(RepoMapEntry {
                path: rel,
                rank_score: (raw_score * 10_000.0).round() / 10_000.0,
                in_degree,
                out_degree,
                is_dirty,
                signatures,
                tokens,
            });
        }

        if record_roi {
            let baseline = self.estimate_project_corpus_tokens(&proj.name);
            let _ = self.record_roi_event(
                Some(&proj.name),
                "repomap",
                baseline,
                used_tokens,
                started.elapsed().as_millis() as u64,
            );
        }

        Ok(RepoMapReport {
            project_name: proj.name,
            focus: clean_focus.map(str::to_string),
            token_budget: budget,
            used_tokens,
            total_nodes,
            entries,
            rendered_markdown: md,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{RelationInput, UpsertObjectInput};
    use vos_core::{RelationType, SymbolInput, SymbolKind};

    #[test]
    fn pagerank_elevates_central_hub_and_seed_neighborhood() {
        let mut store = Store::open_in_memory().unwrap();
        let proj = store.create_project("graphapp", None, None).unwrap();

        let mut b = store.begin_index_batch().unwrap();
        for (file, code, sym) in [
            ("src/core.rs", "pub fn hub_api() {}", "pub fn hub_api()"),
            ("src/a.rs", "use crate::core; pub fn a() {}", "pub fn a()"),
            ("src/b.rs", "use crate::core; pub fn b() {}", "pub fn b()"),
            ("src/leaf.rs", "pub fn isolated() {}", "pub fn isolated()"),
        ] {
            let out = b
                .upsert_object(UpsertObjectInput {
                    project_id: Some(proj.id.clone()),
                    path: file.into(),
                    kind: ObjectKind::Code,
                    title: file.into(),
                    summary: None,
                    content_hash: format!("h_{file}"),
                    size_bytes: code.len() as i64,
                    modified_at: 100,
                    is_noise: false,
                    chunks: vec![code.into()],
                })
                .unwrap();
            b.sync_symbols(
                out.object_id(),
                &[SymbolInput {
                    name: sym.into(),
                    kind: SymbolKind::Fn,
                    signature: sym.into(),
                    start_line: 1,
                    end_line: 1,
                }],
                true,
            )
            .unwrap();
        }
        b.commit().unwrap();

        let active = store.list_active_object_paths(Some(&proj.id)).unwrap();
        let id_of = |name: &str| active.iter().find(|o| o.path == name).unwrap().id.clone();
        let mut rb = store.begin_index_batch().unwrap();
        rb.sync_relations(
            &[id_of("src/core.rs"), id_of("src/a.rs"), id_of("src/b.rs"), id_of("src/leaf.rs")],
            &[
                RelationInput {
                    from_object_id: id_of("src/a.rs"),
                    to_object_id: id_of("src/core.rs"),
                    relation_type: RelationType::RustUse,
                    confidence: 1.0,
                    detail: None,
                },
                RelationInput {
                    from_object_id: id_of("src/b.rs"),
                    to_object_id: id_of("src/core.rs"),
                    relation_type: RelationType::RustUse,
                    confidence: 1.0,
                    detail: None,
                },
            ],
        )
        .unwrap();
        rb.commit().unwrap();

        let map = store.build_repomap("graphapp", None, 2000).unwrap();
        assert_eq!(map.entries[0].path, "src/core.rs");
        assert!(map.entries[0].rank_score > map.entries.last().unwrap().rank_score);
        assert!(map.rendered_markdown.contains("pub fn hub_api()"));
    }
}
