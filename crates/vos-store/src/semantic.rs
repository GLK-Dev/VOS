//! Opt-in local hybrid semantic search (`sqlite-vec` + RRF, enabled via `--features semantic`).

#[cfg(feature = "semantic")]
use std::collections::HashMap;

use rusqlite::Connection;
#[cfg(feature = "semantic")]
use rusqlite::params;
#[cfg(feature = "semantic")]
#[cfg(feature = "semantic")]
use vos_core::{SearchHit, SearchSignal, SemanticIndexReport};
#[cfg(not(feature = "semantic"))]
use vos_core::{SearchHit, SemanticIndexReport};

#[cfg(feature = "semantic")]
use crate::SearchFilters;
use crate::{Store, StoreError};

/// Dimensionality of local feature-hashed / Ollama semantic vectors stored in `chunks_vec`.
#[cfg(feature = "semantic")]
pub const SEMANTIC_DIMS: usize = 384;

/// Registers `sqlite-vec` globally via `sqlite3_auto_extension` before opening a `Connection`.
pub(crate) fn register_sqlite_vec_globally() {
    #[cfg(feature = "semantic")]
    {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            // SAFETY: `sqlite3_vec_init` is a static C entrypoint exported by `sqlite-vec` following SQLite's auto-extension signature.
            unsafe {
                type InitFn = unsafe extern "C" fn(
                    *mut rusqlite::ffi::sqlite3,
                    *mut *mut std::ffi::c_char,
                    *const rusqlite::ffi::sqlite3_api_routines,
                ) -> std::ffi::c_int;
                rusqlite::ffi::sqlite3_auto_extension(Some(std::mem::transmute::<
                    *const (),
                    InitFn,
                >(
                    sqlite_vec::sqlite3_vec_init as *const ()
                )));
            }
        });
    }
}

/// Ensures the `chunks_vec` `vec0` virtual table exists when built with `--features semantic`.
pub(crate) fn init_semantic_extension(conn: &Connection) -> Result<(), StoreError> {
    #[cfg(feature = "semantic")]
    {
        conn.execute_batch(
            "CREATE VIRTUAL TABLE IF NOT EXISTS chunks_vec USING vec0(
                chunk_id TEXT PRIMARY KEY,
                embedding float[384]
            );",
        )?;
    }
    #[cfg(not(feature = "semantic"))]
    let _ = conn;
    Ok(())
}

/// Deterministic zero-network 384-d L2-normalized semantic projection over character trigrams + tokens.
#[cfg(feature = "semantic")]
pub fn compute_local_embedding(text: &str) -> [f32; SEMANTIC_DIMS] {
    let mut vec = [0.0_f32; SEMANTIC_DIMS];
    let lower = text.to_lowercase();

    for token in lower
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .filter(|w| w.len() >= 2)
    {
        add_hashed_feature(&mut vec, token.as_bytes(), 2.0);
        let bytes = token.as_bytes();
        if bytes.len() >= 3 {
            for win in bytes.windows(3) {
                add_hashed_feature(&mut vec, win, 1.0);
            }
        }
    }

    let norm: f32 = vec.iter().map(|v| v * v).sum::<f32>().sqrt();
    if norm > 1e-6 {
        for v in &mut vec {
            *v /= norm;
        }
    }
    vec
}

#[cfg(feature = "semantic")]
fn add_hashed_feature(dst: &mut [f32; SEMANTIC_DIMS], bytes: &[u8], weight: f32) {
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x100000001b3);
    }
    let idx = (h as usize) % SEMANTIC_DIMS;
    let sign = if ((h >> 32) & 1) == 0 { 1.0 } else { -1.0 };
    dst[idx] += sign * weight;
}

impl Store {
    /// Indexes chunks into `sqlite-vec` (`chunks_vec`) using `--features semantic`.
    pub fn index_semantic_vectors(
        &self,
        project_name: Option<&str>,
    ) -> Result<SemanticIndexReport, StoreError> {
        #[cfg(feature = "semantic")]
        {
            let filter_id = match project_name {
                Some(name) => Some(
                    self.get_project_by_name(name)?
                        .ok_or_else(|| StoreError::NotFound("project", name.to_string()))?
                        .id,
                ),
                None => None,
            };

            let mut stmt = self.conn.prepare(
                "SELECT c.id, o.title, o.path, c.text
                 FROM chunks c
                 JOIN objects o ON o.id = c.object_id
                 WHERE o.is_deleted = 0
                   AND o.is_noise = 0
                   AND (?1 IS NULL OR o.project_id = ?1)",
            )?;
            let rows = stmt
                .query_map(params![filter_id], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, String>(3)?,
                    ))
                })?
                .collect::<Result<Vec<_>, _>>()?;

            let mut del = self.conn.prepare("DELETE FROM chunks_vec WHERE chunk_id = ?1")?;
            let mut ins = self.conn.prepare(
                "INSERT INTO chunks_vec (chunk_id, embedding) VALUES (?1, ?2)",
            )?;

            let mut count = 0usize;
            for (cid, title, path, body) in rows {
                let emb = compute_local_embedding(&format!("{title} {path}\n{body}"));
                let bytes = floats_to_le_bytes(&emb);
                del.execute(params![cid])?;
                ins.execute(params![cid, bytes])?;
                count += 1;
            }

            Ok(SemanticIndexReport {
                project_filter: project_name.map(str::to_string),
                chunks_embedded: count,
                backend: "sqlite-vec (local-384d)".to_string(),
                dims: SEMANTIC_DIMS,
            })
        }
        #[cfg(not(feature = "semantic"))]
        {
            let _ = project_name;
            Err(StoreError::InvalidInput(
                "semantic vector indexing requires building with `--features semantic`".to_string(),
            ))
        }
    }

    /// Hybrid FTS5 + `sqlite-vec` KNN search fused via Reciprocal Rank Fusion (RRF).
    pub fn search_semantic_rrf(
        &self,
        query: &str,
        filters: crate::SearchFilters<'_>,
    ) -> Result<Vec<SearchHit>, StoreError> {
        #[cfg(feature = "semantic")]
        {
            let clean = query.trim();
            if clean.is_empty() {
                return Err(StoreError::InvalidInput("query cannot be empty".into()));
            }
            let limit = filters.limit.clamp(1, 100);
            let fts_hits = self.search_with_filters(
                Some(clean),
                SearchFilters {
                    limit: limit * 2,
                    ..filters
                },
            )?;

            let q_vec = compute_local_embedding(clean);
            let q_bytes = floats_to_le_bytes(&q_vec);
            let mut knn_stmt = self.conn.prepare(
                "SELECT v.chunk_id, v.distance, o.id, p.name, o.title, o.path, o.kind, o.is_noise, c.text
                 FROM chunks_vec v
                 JOIN chunks c ON c.id = v.chunk_id
                 JOIN objects o ON o.id = c.object_id
                 LEFT JOIN projects p ON p.id = o.project_id
                 WHERE v.embedding MATCH ?1 AND k = 30
                   AND o.is_deleted = 0
                   AND (?2 IS NULL OR p.name = ?2)
                 ORDER BY v.distance ASC",
            )?;
            let vec_rows = knn_stmt
                .query_map(params![q_bytes, filters.project], |row| {
                    Ok((
                        row.get::<_, String>(2)?,
                        row.get::<_, Option<String>>(3)?,
                        row.get::<_, String>(4)?,
                        row.get::<_, String>(5)?,
                        row.get::<_, String>(6)?,
                        row.get::<_, i64>(7)? != 0,
                        row.get::<_, String>(8)?,
                        row.get::<_, f64>(1)?,
                    ))
                })?
                .collect::<Result<Vec<_>, _>>()?;

            let mut by_obj: HashMap<String, SearchHit> = HashMap::new();
            let mut rrf_scores: HashMap<String, f64> = HashMap::new();
            let intent = fts_hits.first().map(|h| h.intent).unwrap_or(vos_core::QueryIntent::Code);

            for (rank, mut hit) in fts_hits.into_iter().enumerate() {
                let rrf = 1.0 / (60.0 + (rank + 1) as f64);
                *rrf_scores.entry(hit.object_id.clone()).or_insert(0.0) += rrf;
                hit.signals.push(SearchSignal {
                    label: "fts5 RRF".to_string(),
                    delta: (rrf * 1000.0).round() / 1000.0,
                });
                by_obj.insert(hit.object_id.clone(), hit);
            }

            let mut seen_vec_objs = std::collections::HashSet::new();
            let mut vec_rank = 0usize;
            for (obj_id, proj_name, title, path, kind_s, is_noise, snippet_src, dist) in vec_rows {
                if !seen_vec_objs.insert(obj_id.clone()) {
                    continue;
                }
                vec_rank += 1;
                let rrf = 1.0 / (60.0 + vec_rank as f64);
                *rrf_scores.entry(obj_id.clone()).or_insert(0.0) += rrf;
                let sig = SearchSignal {
                    label: format!("semantic vec0 RRF (d={dist:.3})"),
                    delta: (rrf * 1000.0).round() / 1000.0,
                };
                // A vector neighbour always exists, so coverage is measured on
                // the text itself; otherwise semantic hits would defeat abstention.
                let coverage = crate::search::text_term_coverage(
                    clean,
                    &format!("{title} {path} {snippet_src}"),
                );
                by_obj
                    .entry(obj_id.clone())
                    .and_modify(|h| h.signals.push(sig.clone()))
                    .or_insert_with(|| SearchHit {
                        object_id: obj_id,
                        project_name: proj_name,
                        title,
                        path,
                        kind: vos_core::ObjectKind::from_db(&kind_s),
                        is_noise,
                        snippet: snippet_src.lines().take(2).collect::<Vec<_>>().join(" "),
                        score: 0.0,
                        intent,
                        signals: vec![sig],
                        term_coverage: coverage,
                    });
            }

            let mut merged: Vec<SearchHit> = by_obj
                .into_iter()
                .map(|(oid, mut hit)| {
                    hit.score = rrf_scores.get(&oid).copied().unwrap_or(0.0) * 100.0;
                    hit
                })
                .collect();
            merged.sort_by(|a, b| b.score.total_cmp(&a.score).then_with(|| a.path.cmp(&b.path)));
            merged.truncate(limit);
            Ok(merged)
        }
        #[cfg(not(feature = "semantic"))]
        {
            let _ = (query, filters);
            Err(StoreError::InvalidInput(
                "semantic hybrid search requires building with `--features semantic`".to_string(),
            ))
        }
    }
}

#[cfg(feature = "semantic")]
fn floats_to_le_bytes(v: &[f32; SEMANTIC_DIMS]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(SEMANTIC_DIMS * 4);
    for f in v {
        bytes.extend_from_slice(&f.to_le_bytes());
    }
    bytes
}

#[cfg(all(test, feature = "semantic"))]
mod tests {
    use super::*;
    use crate::{SearchFilters, UpsertObjectInput};
    use vos_core::ObjectKind;

    #[test]
    fn sqlite_vec_rrf_indexes_and_retrieves_semantic_chunks() {
        let mut store = Store::open_in_memory().unwrap();
        let proj = store.create_project("sem", None, None).unwrap();
        let mut b = store.begin_index_batch().unwrap();
        b.upsert_object(UpsertObjectInput {
            project_id: Some(proj.id),
            path: "src/reconnect.rs".into(),
            kind: ObjectKind::Code,
            title: "reconnect.rs".into(),
            summary: None,
            content_hash: "s1".into(),
            size_bytes: 50,
            modified_at: 100,
            is_noise: false,
            chunks: vec!["pub fn rebind_socket_backoff() {}".into()],
        })
        .unwrap();
        b.commit().unwrap();

        let rep = store.index_semantic_vectors(Some("sem")).unwrap();
        assert_eq!(rep.chunks_embedded, 1);

        let hits = store
            .search_semantic_rrf(
                "rebind_socket",
                SearchFilters {
                    project: Some("sem"),
                    limit: 5,
                    ..Default::default()
                },
            )
            .unwrap();
        assert!(!hits.is_empty());
        assert!(hits[0].signals.iter().any(|s| s.label.contains("semantic vec0 RRF")));
    }
}
