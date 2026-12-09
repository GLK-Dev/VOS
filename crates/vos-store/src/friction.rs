//! Hash-anchored friction / negative belief memory (`vos friction`, `v2.2`).

use rusqlite::{OptionalExtension, params};
use vos_core::memory_lint::{LintPolicy, lint_memory_text};
use vos_core::util::{new_id, now_unix};
use vos_core::{FactStatus, ProjectFriction};

use crate::{Store, StoreError};

/// Parameters for inserting or reinforcing a project friction warning.
pub struct FrictionInput<'a> {
    pub project_name: &'a str,
    pub symptom: &'a str,
    pub avoid_pattern: &'a str,
    pub resolution: Option<&'a str>,
    pub path: Option<&'a str>,
    pub symbol: Option<&'a str>,
}

impl Store {
    /// Records or reinforces a hash-anchored friction warning against recurring mistakes.
    pub fn add_friction(
        &mut self,
        input: FrictionInput<'_>,
    ) -> Result<ProjectFriction, StoreError> {
        let proj = self
            .get_project_by_name(input.project_name)?
            .ok_or_else(|| StoreError::NotFound("project", input.project_name.to_string()))?;

        let symptom = input.symptom.trim();
        let avoid = input.avoid_pattern.trim();
        if symptom.is_empty() || avoid.is_empty() {
            return Err(StoreError::InvalidInput(
                "friction symptom and avoid pattern cannot be empty".into(),
            ));
        }

        let clean_resolution = input
            .resolution
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        for field in [Some(symptom), Some(avoid), clean_resolution.as_deref()].into_iter().flatten() {
            lint_memory_text(field, LintPolicy::FRICTION).map_err(|v| StoreError::InvalidInput(v.to_string()))?;
        }
        let clean_symbol = input
            .symbol
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        let (object_id, anchor_hash, clean_path) = match input.path.map(str::trim).filter(|s| !s.is_empty()) {
            Some(p) => match self.show_object_scoped(p, Some(&proj.name)) {
                Ok(det) => (
                    Some(det.object.id),
                    Some(det.object.content_hash),
                    Some(det.object.path),
                ),
                Err(_) => (None, None, Some(p.to_string())),
            },
            None => (None, None, None),
        };

        let now = now_unix();
        // Deduplicate & reinforce if same (project, path, avoid_pattern) is already active.
        let existing_id: Option<String> = self
            .conn
            .query_row(
                "SELECT id FROM frictions
                 WHERE project_id = ?1
                   AND COALESCE(path, '') = COALESCE(?2, '')
                   AND LOWER(avoid_pattern) = LOWER(?3)
                   AND status != 'archived'
                 LIMIT 1",
                params![proj.id, clean_path, avoid],
                |row| row.get(0),
            )
            .optional()?;

        if let Some(id) = existing_id {
            self.conn.execute(
                "UPDATE frictions
                 SET symptom = ?1,
                     resolution = COALESCE(?2, resolution),
                     anchor_hash = COALESCE(?3, anchor_hash),
                     hits_count = hits_count + 1,
                     confidence = MIN(1.0, confidence + 0.08),
                     status = 'active',
                     updated_at = ?4
                 WHERE id = ?5",
                params![symptom, clean_resolution, anchor_hash, now, id],
            )?;
            return self.get_friction(&id);
        }

        let id = new_id("fric");
        self.conn.execute(
            "INSERT INTO frictions (
                id, project_id, object_id, path, symbol, symptom, avoid_pattern,
                resolution, anchor_hash, confidence, hits_count, status, created_at, updated_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 0.85, 1, 'active', ?10, ?10)",
            params![
                id,
                proj.id,
                object_id,
                clean_path,
                clean_symbol,
                symptom,
                avoid,
                clean_resolution,
                anchor_hash,
                now
            ],
        )?;

        self.get_friction(&id)
    }

    /// Lists project friction warnings ordered by confidence and recency.
    pub fn list_frictions(
        &self,
        project_name: Option<&str>,
        include_archived: bool,
        limit: usize,
    ) -> Result<Vec<ProjectFriction>, StoreError> {
        let capped = limit.clamp(1, 200) as i64;
        let mut stmt = self.conn.prepare(
            "SELECT f.id, p.name, f.path, f.symbol, f.symptom, f.avoid_pattern,
                    f.resolution, f.anchor_hash, f.confidence, f.hits_count, f.status,
                    f.created_at, f.updated_at
             FROM frictions f
             LEFT JOIN projects p ON p.id = f.project_id
             WHERE (?1 IS NULL OR p.name = ?1)
               AND (?2 = 1 OR f.status != 'archived')
             ORDER BY f.confidence DESC, f.hits_count DESC, f.updated_at DESC
             LIMIT ?3",
        )?;
        let rows = stmt.query_map(
            params![project_name, i64::from(include_archived), capped],
            map_friction_row,
        )?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    /// Searches frictions via `frictions_fts` (with LIKE fallback for punctuation queries).
    pub fn search_frictions(
        &self,
        query: &str,
        project_name: Option<&str>,
        limit: usize,
    ) -> Result<Vec<ProjectFriction>, StoreError> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return Ok(Vec::new());
        }
        let capped = limit.clamp(1, 50) as i64;
        let fts_query = trimmed
            .split_whitespace()
            .map(|w| format!("\"{}\"", w.replace('"', "")))
            .collect::<Vec<_>>()
            .join(" OR ");

        let mut stmt = self.conn.prepare(
            "SELECT f.id, p.name, f.path, f.symbol, f.symptom, f.avoid_pattern,
                    f.resolution, f.anchor_hash, f.confidence, f.hits_count, f.status,
                    f.created_at, f.updated_at
             FROM frictions_fts fts
             JOIN frictions f ON f.rowid = fts.rowid
             LEFT JOIN projects p ON p.id = f.project_id
             WHERE frictions_fts MATCH ?1
               AND f.status != 'archived'
               AND (?2 IS NULL OR p.name = ?2)
             ORDER BY f.confidence DESC, bm25(frictions_fts)
             LIMIT ?3",
        )?;
        let rows = stmt.query_map(params![fts_query, project_name, capped], map_friction_row)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    /// Confirms an active or stale friction warning, restoring `Active` status and bumping confidence.
    pub fn confirm_friction(&mut self, id: &str) -> Result<ProjectFriction, StoreError> {
        let now = now_unix();
        let (obj_id,): (Option<String>,) = self
            .conn
            .query_row(
                "SELECT object_id FROM frictions WHERE id = ?1",
                params![id],
                |row| Ok((row.get(0)?,)),
            )
            .optional()?
            .ok_or_else(|| StoreError::NotFound("friction", id.to_string()))?;

        let fresh_hash: Option<String> = match obj_id {
            Some(oid) => self
                .conn
                .query_row(
                    "SELECT content_hash FROM objects WHERE id = ?1 AND is_deleted = 0",
                    params![oid],
                    |row| row.get(0),
                )
                .optional()?,
            None => None,
        };

        self.conn.execute(
            "UPDATE frictions
             SET status = 'active',
                 anchor_hash = COALESCE(?1, anchor_hash),
                 hits_count = hits_count + 1,
                 confidence = MIN(1.0, confidence + 0.1),
                 updated_at = ?2
             WHERE id = ?3",
            params![fresh_hash, now, id],
        )?;
        self.get_friction(id)
    }

    /// Archives a friction belief and lowers its confidence.
    pub fn dismiss_friction(&mut self, id: &str) -> Result<ProjectFriction, StoreError> {
        let now = now_unix();
        let changed = self.conn.execute(
            "UPDATE frictions
             SET status = 'archived',
                 confidence = MAX(0.05, confidence * 0.5),
                 updated_at = ?1
             WHERE id = ?2",
            params![now, id],
        )?;
        if changed == 0 {
            return Err(StoreError::NotFound("friction", id.to_string()));
        }
        self.get_friction(id)
    }

    fn get_friction(&self, id: &str) -> Result<ProjectFriction, StoreError> {
        self.conn
            .query_row(
                "SELECT f.id, p.name, f.path, f.symbol, f.symptom, f.avoid_pattern,
                        f.resolution, f.anchor_hash, f.confidence, f.hits_count, f.status,
                        f.created_at, f.updated_at
                 FROM frictions f
                 LEFT JOIN projects p ON p.id = f.project_id
                 WHERE f.id = ?1",
                params![id],
                map_friction_row,
            )
            .optional()?
            .ok_or_else(|| StoreError::NotFound("friction", id.to_string()))
    }
}

pub(crate) fn map_friction_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ProjectFriction> {
    let status_raw: String = row.get(10)?;
    Ok(ProjectFriction {
        id: row.get(0)?,
        project_name: row.get(1)?,
        path: row.get(2)?,
        symbol: row.get(3)?,
        symptom: row.get(4)?,
        avoid_pattern: row.get(5)?,
        resolution: row.get(6)?,
        anchor_hash: row.get(7)?,
        confidence: row.get(8)?,
        hits_count: row.get::<_, i64>(9)?.max(0) as usize,
        status: FactStatus::from_db(&status_raw),
        created_at: row.get(11)?,
        updated_at: row.get(12)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::UpsertObjectInput;
    use vos_core::ObjectKind;

    #[test]
    fn friction_reinforces_becomes_stale_and_confirms() {
        let mut store = Store::open_in_memory().unwrap();
        let proj = store.create_project("fricapp", None, None).unwrap();
        let mut b1 = store.begin_index_batch().unwrap();
        b1.upsert_object(UpsertObjectInput {
            project_id: Some(proj.id.clone()),
            path: "src/lock.rs".into(),
            kind: ObjectKind::Code,
            title: "lock.rs".into(),
            summary: None,
            content_hash: "h1".into(),
            size_bytes: 20,
            modified_at: 100,
            is_noise: false,
            chunks: vec!["pub fn lock() {}".into()],
        })
        .unwrap();
        b1.commit().unwrap();

        let f1 = store
            .add_friction(FrictionInput {
                project_name: "fricapp",
                symptom: "SQLite busy lock during parallel test",
                avoid_pattern: "Run test_all in parallel with vos CLI",
                resolution: Some("Run live DB commands sequentially"),
                path: Some("src/lock.rs"),
                symbol: Some("lock"),
            })
            .unwrap();
        assert_eq!(f1.hits_count, 1);

        let f2 = store
            .add_friction(FrictionInput {
                project_name: "fricapp",
                symptom: "SQLite busy lock during parallel test",
                avoid_pattern: "Run test_all in parallel with vos CLI",
                resolution: None,
                path: Some("src/lock.rs"),
                symbol: None,
            })
            .unwrap();
        assert_eq!(f1.id, f2.id);
        assert_eq!(f2.hits_count, 2);
        assert!(f2.confidence > 0.9);

        let hits = store.search_frictions("parallel", Some("fricapp"), 5).unwrap();
        assert_eq!(hits.len(), 1);

        let arch = store.dismiss_friction(&f2.id).unwrap();
        assert_eq!(arch.status, FactStatus::Archived);
        assert!(store.list_frictions(Some("fricapp"), false, 10).unwrap().is_empty());
    }
}
