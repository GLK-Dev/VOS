//! Git-portable `.vos/memory.jsonl` export and idempotent import (`vos sync`, `v2.2`).

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use rusqlite::params;
use serde::{Deserialize, Serialize};
use vos_core::compact::compact_path;
use vos_core::util::now_unix;
use vos_core::{AgentHandoff, ProjectFact, ProjectFriction, SyncReport};

use crate::{Store, StoreError};

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "kind", content = "data")]
enum SyncRecord {
    Fact(ProjectFact),
    Friction(ProjectFriction),
    Handoff(AgentHandoff),
}

impl Store {
    /// Exports active/stale facts, frictions, and recent handoffs into `.vos/memory.jsonl`.
    pub fn export_project_sync(
        &self,
        project_name: &str,
        out_path: Option<&Path>,
    ) -> Result<SyncReport, StoreError> {
        let proj = self
            .get_project_by_name(project_name)?
            .ok_or_else(|| StoreError::NotFound("project", project_name.to_string()))?;
        let target = resolve_sync_path(proj.root_path.as_deref(), out_path)?;
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }

        let root = proj.root_path.as_deref();
        let mut facts = self.list_facts(Some(&proj.name), false, 500)?;
        facts.sort_by(|a, b| a.id.cmp(&b.id));

        let mut frictions = self.list_frictions(Some(&proj.name), false, 500)?;
        frictions.sort_by(|a, b| a.id.cmp(&b.id));

        let mut h_stmt = self.conn.prepare(
            "SELECT id, from_agent, to_agent, summary, next_step, files_json, created_at
             FROM agent_handoffs WHERE project_id = ?1 ORDER BY created_at DESC LIMIT 50",
        )?;
        let mut handoffs = h_stmt
            .query_map(params![proj.id], |row| {
                let fjson: Option<String> = row.get(5)?;
                let files = fjson
                    .as_deref()
                    .and_then(|s| serde_json::from_str(s).ok())
                    .unwrap_or_default();
                Ok(AgentHandoff {
                    id: row.get(0)?,
                    project_name: proj.name.clone(),
                    from_agent: row.get(1)?,
                    to_agent: row.get(2)?,
                    summary: row.get(3)?,
                    next_step: row.get(4)?,
                    files,
                    created_at: row.get(6)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        handoffs.sort_by(|a, b| a.id.cmp(&b.id));

        let mut lines = Vec::new();
        let facts_count = facts.len();
        let frictions_count = frictions.len();
        let handoffs_count = handoffs.len();

        for mut f in facts {
            f.path = f.path.as_deref().map(|p| compact_path(p, root));
            lines.push(serde_json::to_string(&SyncRecord::Fact(f)).map_err(json_err)?);
        }
        for mut fr in frictions {
            fr.path = fr.path.as_deref().map(|p| compact_path(p, root));
            lines.push(serde_json::to_string(&SyncRecord::Friction(fr)).map_err(json_err)?);
        }
        for h in handoffs {
            lines.push(serde_json::to_string(&SyncRecord::Handoff(h)).map_err(json_err)?);
        }

        let body = if lines.is_empty() {
            String::new()
        } else {
            format!("{}\n", lines.join("\n"))
        };
        std::fs::write(&target, body)?;

        Ok(SyncReport {
            project_name: proj.name,
            sync_path: compact_path(&target.to_string_lossy(), root),
            action: "export".to_string(),
            facts_count,
            frictions_count,
            handoffs_count,
            imported_count: 0,
            skipped_count: 0,
        })
    }

    /// Idempotently imports `.vos/memory.jsonl` into local SQLite while rechecking local file hashes.
    pub fn import_project_sync(
        &mut self,
        project_name: &str,
        src_path: Option<&Path>,
    ) -> Result<SyncReport, StoreError> {
        let proj = self
            .get_project_by_name(project_name)?
            .ok_or_else(|| StoreError::NotFound("project", project_name.to_string()))?;
        let target = resolve_sync_path(proj.root_path.as_deref(), src_path)?;
        if !target.is_file() {
            return Err(StoreError::NotFound(
                "sync file",
                target.display().to_string(),
            ));
        }

        let raw = std::fs::read_to_string(&target)?;
        let mut facts_count = 0usize;
        let mut frictions_count = 0usize;
        let mut handoffs_count = 0usize;
        let mut imported_count = 0usize;
        let mut skipped_count = 0usize;

        let existing_fact_ids: HashSet<String> = self
            .conn
            .prepare("SELECT id FROM facts WHERE project_id = ?1")?
            .query_map(params![proj.id], |row| row.get::<_, String>(0))?
            .collect::<Result<HashSet<_>, _>>()?;
        let existing_fric_ids: HashSet<String> = self
            .conn
            .prepare("SELECT id FROM frictions WHERE project_id = ?1")?
            .query_map(params![proj.id], |row| row.get::<_, String>(0))?
            .collect::<Result<HashSet<_>, _>>()?;
        let existing_handoff_ids: HashSet<String> = self
            .conn
            .prepare("SELECT id FROM agent_handoffs WHERE project_id = ?1")?
            .query_map(params![proj.id], |row| row.get::<_, String>(0))?
            .collect::<Result<HashSet<_>, _>>()?;

        let now = now_unix();
        for (line_idx, line) in raw.lines().enumerate() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let record: SyncRecord = serde_json::from_str(trimmed).map_err(|e| {
                StoreError::InvalidInput(format!("invalid JSONL on line {}: {e}", line_idx + 1))
            })?;
            match record {
                SyncRecord::Fact(f) => {
                    facts_count += 1;
                    if existing_fact_ids.contains(&f.id) {
                        skipped_count += 1;
                        continue;
                    }
                    let (obj_id, status_str) = self.resolve_sync_anchor(
                        &proj.name,
                        f.path.as_deref(),
                        f.anchor_hash.as_deref(),
                        f.status.as_str(),
                    );
                    self.conn.execute(
                        "INSERT INTO facts (id, project_id, object_id, path, symbol, fact_text, anchor_hash, author, status, created_at, updated_at, verified_at, verification_evidence, kind)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
                        params![
                            f.id, proj.id, obj_id, f.path, f.symbol, f.fact_text,
                            f.anchor_hash, f.author, status_str, f.created_at, now, f.verified_at, f.evidence,
                            f.kind.as_str()
                        ],
                    )?;
                    imported_count += 1;
                }
                SyncRecord::Friction(fr) => {
                    frictions_count += 1;
                    if existing_fric_ids.contains(&fr.id) {
                        skipped_count += 1;
                        continue;
                    }
                    let (obj_id, status_str) = self.resolve_sync_anchor(
                        &proj.name,
                        fr.path.as_deref(),
                        fr.anchor_hash.as_deref(),
                        fr.status.as_str(),
                    );
                    self.conn.execute(
                        "INSERT INTO frictions (id, project_id, object_id, path, symbol, symptom, avoid_pattern, resolution, anchor_hash, confidence, hits_count, status, created_at, updated_at)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
                        params![
                            fr.id, proj.id, obj_id, fr.path, fr.symbol, fr.symptom,
                            fr.avoid_pattern, fr.resolution, fr.anchor_hash, fr.confidence,
                            fr.hits_count as i64, status_str, fr.created_at, now
                        ],
                    )?;
                    imported_count += 1;
                }
                SyncRecord::Handoff(h) => {
                    handoffs_count += 1;
                    if existing_handoff_ids.contains(&h.id) {
                        skipped_count += 1;
                        continue;
                    }
                    let files_json = if h.files.is_empty() {
                        None
                    } else {
                        Some(serde_json::to_string(&h.files).map_err(json_err)?)
                    };
                    self.conn.execute(
                        "INSERT INTO agent_handoffs (id, project_id, from_agent, to_agent, summary, next_step, files_json, created_at)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                        params![
                            h.id, proj.id, h.from_agent, h.to_agent, h.summary,
                            h.next_step, files_json, h.created_at
                        ],
                    )?;
                    imported_count += 1;
                }
            }
        }

        Ok(SyncReport {
            project_name: proj.name,
            sync_path: compact_path(&target.to_string_lossy(), proj.root_path.as_deref()),
            action: "import".to_string(),
            facts_count,
            frictions_count,
            handoffs_count,
            imported_count,
            skipped_count,
        })
    }

    fn resolve_sync_anchor(
        &self,
        project_name: &str,
        rel_path: Option<&str>,
        anchor_hash: Option<&str>,
        orig_status: &str,
    ) -> (Option<String>, String) {
        let Some(p) = rel_path else {
            return (None, orig_status.to_string());
        };
        if let Ok(det) = self.show_object_scoped(p, Some(project_name)) {
            let status = match anchor_hash {
                Some(h) if h != det.object.content_hash => "stale".to_string(),
                _ => orig_status.to_string(),
            };
            return (Some(det.object.id), status);
        }
        (None, orig_status.to_string())
    }
}

fn resolve_sync_path(root_path: Option<&str>, custom: Option<&Path>) -> Result<PathBuf, StoreError> {
    if let Some(p) = custom {
        return Ok(p.to_path_buf());
    }
    if let Some(root) = root_path {
        return Ok(Path::new(root).join(".vos").join("memory.jsonl"));
    }
    Ok(PathBuf::from(".vos").join("memory.jsonl"))
}

fn json_err(err: serde_json::Error) -> StoreError {
    StoreError::InvalidInput(format!("sync serialization error: {err}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{FrictionInput, HandoffInput, UpsertObjectInput};
    use tempfile::TempDir;
    use vos_core::{FactStatus, ObjectKind};

    #[test]
    fn sync_exports_and_imports_across_databases_with_stale_hash_check() {
        let tmp = TempDir::new().unwrap();
        let root = vos_core::util::canonicalize_path(tmp.path()).unwrap();
        let src_file = Path::new(&root).join("src/api.rs");
        std::fs::create_dir_all(src_file.parent().unwrap()).unwrap();
        std::fs::write(&src_file, "pub fn serve() {}\n").unwrap();

        let mut s1 = Store::open_in_memory().unwrap();
        let p1 = s1.create_project("syncapp", Some(Path::new(&root)), None).unwrap();
        let mut b1 = s1.begin_index_batch().unwrap();
        b1.upsert_object(UpsertObjectInput {
            project_id: Some(p1.id),
            path: src_file.to_string_lossy().into_owned(),
            kind: ObjectKind::Code,
            title: "api.rs".into(),
            summary: None,
            content_hash: "h_v1".into(),
            size_bytes: 18,
            modified_at: 100,
            is_noise: false,
            chunks: vec!["pub fn serve() {}".into()],
        })
        .unwrap();
        b1.commit().unwrap();

        s1.add_fact(Some("syncapp"), "serve() validates JWT", Some("src/api.rs"), None, Some("dev")).unwrap();
        s1.add_friction(FrictionInput {
            project_name: "syncapp",
            symptom: "Port panic",
            avoid_pattern: "Bind fixed port in unit tests",
            resolution: Some("Bind port 0"),
            path: Some("src/api.rs"),
            symbol: None,
        })
        .unwrap();
        s1.record_handoff(HandoffInput {
            project_name: "syncapp",
            from_agent: "a1",
            to_agent: None,
            summary: "Exported sync",
            next_step: None,
            files: &[],
            release_leases: false,
        })
        .unwrap();

        let exp = s1.export_project_sync("syncapp", None).unwrap();
        assert_eq!(exp.facts_count, 1);
        assert_eq!(exp.frictions_count, 1);
        assert_eq!(exp.handoffs_count, 1);

        // Import into a second database where src/api.rs has moved to h_v2 -> fact & friction turn Stale!
        let mut s2 = Store::open_in_memory().unwrap();
        let p2 = s2.create_project("syncapp", Some(Path::new(&root)), None).unwrap();
        let mut b2 = s2.begin_index_batch().unwrap();
        b2.upsert_object(UpsertObjectInput {
            project_id: Some(p2.id),
            path: src_file.to_string_lossy().into_owned(),
            kind: ObjectKind::Code,
            title: "api.rs".into(),
            summary: None,
            content_hash: "h_v2".into(),
            size_bytes: 20,
            modified_at: 200,
            is_noise: false,
            chunks: vec!["pub fn serve() {}".into()],
        })
        .unwrap();
        b2.commit().unwrap();

        let imp = s2.import_project_sync("syncapp", None).unwrap();
        assert_eq!(imp.imported_count, 3);
        assert_eq!(s2.list_facts(Some("syncapp"), false, 10).unwrap()[0].status, FactStatus::Stale);
        assert_eq!(s2.list_frictions(Some("syncapp"), false, 10).unwrap()[0].status, FactStatus::Stale);

        // Idempotent re-import skips all 3 records.
        let imp2 = s2.import_project_sync("syncapp", None).unwrap();
        assert_eq!(imp2.imported_count, 0);
        assert_eq!(imp2.skipped_count, 3);
    }
}
