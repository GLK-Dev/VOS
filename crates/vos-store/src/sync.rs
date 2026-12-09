//! Git-portable `.vos/memory.jsonl` sync with CRDT merge and signed provenance (`vos sync`).
//!
//! Every line holds one record (`Fact`, `Friction`, or `Handoff`) keyed by `(kind, id)`.
//! Two versions of the same record merge as a last-writer-wins register ordered by
//! `(updated_at, status rank, canonical JSON)`, and friction `hits_count` merges as a
//! grow-only max. The merge is commutative, associative, and idempotent, so exports,
//! imports, and the Git merge driver converge regardless of order. Archived records are
//! exported as tombstones so archiving propagates between teammates.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use rusqlite::params;
use serde::{Deserialize, Serialize};
use vos_core::compact::compact_path;
use vos_core::{
    AgentHandoff, FactKind, FactStatus, ProjectFact, ProjectFriction, SyncMergeReport,
    SyncReport, SyncSetupReport, SyncVerifyIssue, SyncVerifyReport,
};

use crate::friction::map_friction_row;
use crate::provenance::{
    Provenance, SyncSigner, sha256_hex, sign_message, signed_message, verify_signature,
};
use crate::{Store, StoreError};

/// Recent handoffs carried by an export (older ones already in the file are kept).
const EXPORT_HANDOFF_LIMIT: i64 = 50;
const GITATTRIBUTES_LINE: &str = ".vos/memory.jsonl merge=vos";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", content = "data")]
enum SyncRecord {
    Fact(ProjectFact),
    Friction(ProjectFriction),
    Handoff(AgentHandoff),
}

type RecordKey = (String, String);

impl SyncRecord {
    fn kind_str(&self) -> &'static str {
        match self {
            Self::Fact(_) => "Fact",
            Self::Friction(_) => "Friction",
            Self::Handoff(_) => "Handoff",
        }
    }

    fn id(&self) -> &str {
        match self {
            Self::Fact(f) => &f.id,
            Self::Friction(f) => &f.id,
            Self::Handoff(h) => &h.id,
        }
    }

    fn key(&self) -> RecordKey {
        (self.kind_str().to_string(), self.id().to_string())
    }

    /// Strips machine-local data: project names and absolute paths under the project root.
    fn normalized(mut self, root: Option<&str>) -> Self {
        match &mut self {
            Self::Fact(f) => {
                f.project_name = None;
                f.path = f.path.as_deref().map(|p| compact_path(p, root));
            }
            Self::Friction(f) => {
                f.project_name = None;
                f.path = f.path.as_deref().map(|p| compact_path(p, root));
            }
            Self::Handoff(h) => h.project_name = String::new(),
        }
        self
    }

    fn canonical(&self) -> Result<String, StoreError> {
        serde_json::to_string(self).map_err(json_err)
    }

    fn content_hash(&self) -> Result<String, StoreError> {
        Ok(sha256_hex(&self.canonical()?))
    }

    /// Last-writer-wins ordering key; `hits_count` is excluded because it merges as a max.
    fn lww_key(&self) -> Result<(i64, u8, String), StoreError> {
        let (time, rank) = match self {
            Self::Fact(f) => (f.updated_at, status_rank(f.status)),
            Self::Friction(f) => (f.updated_at, status_rank(f.status)),
            Self::Handoff(h) => (h.created_at, 0),
        };
        let mut body = self.clone();
        if let Self::Friction(f) = &mut body {
            f.hits_count = 0;
        }
        Ok((time, rank, body.canonical()?))
    }
}

fn status_rank(status: FactStatus) -> u8 {
    match status {
        FactStatus::Archived => 3,
        FactStatus::Stale => 2,
        FactStatus::Active => 1,
        FactStatus::Proposed => 0,
    }
}

/// Joins two versions of the same record (semilattice join).
fn merge_records(a: &SyncRecord, b: &SyncRecord) -> Result<SyncRecord, StoreError> {
    let mut out = if a.lww_key()? >= b.lww_key()? {
        a.clone()
    } else {
        b.clone()
    };
    if let (SyncRecord::Friction(x), SyncRecord::Friction(y), SyncRecord::Friction(o)) =
        (a, b, &mut out)
    {
        o.hits_count = x.hits_count.max(y.hits_count);
    }
    Ok(out)
}

#[derive(Debug, Clone)]
struct SyncEntry {
    record: SyncRecord,
    prov: Option<Provenance>,
}

/// Joins two entries; keeps the strongest provenance that still matches the merged content.
fn merge_entries(a: &SyncEntry, b: &SyncEntry) -> Result<SyncEntry, StoreError> {
    let record = merge_records(&a.record, &b.record)?;
    let hash = record.content_hash()?;
    let mut best: Option<(bool, String, Provenance)> = None;
    for prov in [&a.prov, &b.prov].into_iter().flatten() {
        if prov.content_hash != hash {
            continue;
        }
        let rank = (
            prov.sig.is_some(),
            serde_json::to_string(prov).map_err(json_err)?,
        );
        let better = match &best {
            Some((s, t, _)) => rank > (*s, t.clone()),
            None => true,
        };
        if better {
            best = Some((rank.0, rank.1, prov.clone()));
        }
    }
    Ok(SyncEntry {
        record,
        prov: best.map(|(_, _, p)| p),
    })
}

fn parse_line(line: &str) -> Result<SyncEntry, String> {
    let mut value: serde_json::Value = serde_json::from_str(line).map_err(|e| e.to_string())?;
    let prov = match value.as_object_mut().and_then(|o| o.remove("prov")) {
        Some(p) => Some(serde_json::from_value::<Provenance>(p).map_err(|e| e.to_string())?),
        None => None,
    };
    let record = serde_json::from_value::<SyncRecord>(value).map_err(|e| e.to_string())?;
    Ok(SyncEntry { record, prov })
}

fn render_line(entry: &SyncEntry) -> Result<String, StoreError> {
    let mut value = serde_json::to_value(&entry.record).map_err(json_err)?;
    if let (Some(prov), Some(obj)) = (&entry.prov, value.as_object_mut()) {
        obj.insert(
            "prov".to_string(),
            serde_json::to_value(prov).map_err(json_err)?,
        );
    }
    serde_json::to_string(&value).map_err(json_err)
}

/// Reads a sync file into `(kind, id)` order; duplicate keys are merged. Missing file: empty.
fn read_sync_file(path: &Path) -> Result<BTreeMap<RecordKey, SyncEntry>, StoreError> {
    let mut out = BTreeMap::new();
    if !path.is_file() {
        return Ok(out);
    }
    let raw = std::fs::read_to_string(path)?;
    for (idx, line) in raw.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let entry = parse_line(trimmed).map_err(|e| {
            StoreError::InvalidInput(format!(
                "invalid JSONL in {} on line {}: {e}",
                path.display(),
                idx + 1
            ))
        })?;
        insert_merged(&mut out, entry)?;
    }
    Ok(out)
}

fn insert_merged(
    map: &mut BTreeMap<RecordKey, SyncEntry>,
    entry: SyncEntry,
) -> Result<(), StoreError> {
    let key = entry.record.key();
    let merged = match map.get(&key) {
        Some(existing) => merge_entries(existing, &entry)?,
        None => entry,
    };
    map.insert(key, merged);
    Ok(())
}

fn write_sync_file(path: &Path, entries: &BTreeMap<RecordKey, SyncEntry>) -> Result<(), StoreError> {
    let mut body = String::new();
    for entry in entries.values() {
        body.push_str(&render_line(entry)?);
        body.push('\n');
    }
    std::fs::write(path, body)?;
    Ok(())
}

#[derive(Default)]
struct KindCounts {
    facts: usize,
    frictions: usize,
    handoffs: usize,
}

impl KindCounts {
    fn add(&mut self, record: &SyncRecord) {
        match record {
            SyncRecord::Fact(_) => self.facts += 1,
            SyncRecord::Friction(_) => self.frictions += 1,
            SyncRecord::Handoff(_) => self.handoffs += 1,
        }
    }
}

impl Store {
    /// Exports facts, frictions (archived ones as tombstones), and recent handoffs into
    /// `.vos/memory.jsonl`, merging with records already in the file. Changed records get
    /// fresh provenance from the Git identity; nothing is signed.
    pub fn export_project_sync(
        &self,
        project_name: &str,
        out_path: Option<&Path>,
    ) -> Result<SyncReport, StoreError> {
        let root = self
            .get_project_by_name(project_name)?
            .and_then(|p| p.root_path);
        let signer = SyncSigner::resolve(root.as_deref().map(Path::new), None, None, false)?;
        self.export_project_sync_with(project_name, out_path, &signer)
    }

    /// Like [`Store::export_project_sync`], stamping changed records with `signer` and
    /// signing them when it carries an SSH key.
    pub fn export_project_sync_with(
        &self,
        project_name: &str,
        out_path: Option<&Path>,
        signer: &SyncSigner,
    ) -> Result<SyncReport, StoreError> {
        let proj = self
            .get_project_by_name(project_name)?
            .ok_or_else(|| StoreError::NotFound("project", project_name.to_string()))?;
        let root = proj.root_path.as_deref();
        let target = resolve_sync_path(root, out_path);
        if let Some(parent) = target.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)?;
        }

        let existing = read_sync_file(&target)?;
        let mut records: BTreeMap<RecordKey, SyncRecord> = existing
            .iter()
            .map(|(k, e)| (k.clone(), e.record.clone()))
            .collect();
        for local in self.load_local_sync_records(&proj.id, root, EXPORT_HANDOFF_LIMIT)? {
            let key = local.key();
            let merged = match records.get(&key) {
                Some(current) => merge_records(current, &local)?,
                None => local,
            };
            records.insert(key, merged);
        }

        let mut counts = KindCounts::default();
        let mut updated_count = 0usize;
        let mut signed_count = 0usize;
        let mut entries = BTreeMap::new();
        for (key, record) in records {
            counts.add(&record);
            let canonical = record.canonical()?;
            let unchanged = match existing.get(&key) {
                Some(old) => old.record.canonical()? == canonical,
                None => false,
            };
            let prov = if unchanged {
                existing.get(&key).and_then(|old| old.prov.clone())
            } else {
                updated_count += 1;
                let content_hash = sha256_hex(&canonical);
                let sig = match &signer.key {
                    Some(k) => {
                        signed_count += 1;
                        Some(sign_message(
                            k,
                            &signed_message(record.kind_str(), record.id(), &content_hash),
                        )?)
                    }
                    None => None,
                };
                Some(Provenance {
                    signer: signer.signer.clone(),
                    content_hash,
                    sig,
                })
            };
            entries.insert(key, SyncEntry { record, prov });
        }
        write_sync_file(&target, &entries)?;

        Ok(SyncReport {
            project_name: proj.name,
            sync_path: compact_path(&target.to_string_lossy(), root),
            action: "export".to_string(),
            facts_count: counts.facts,
            frictions_count: counts.frictions,
            handoffs_count: counts.handoffs,
            imported_count: 0,
            skipped_count: 0,
            updated_count,
            signed_count,
        })
    }

    /// Merges `.vos/memory.jsonl` into SQLite: new records are inserted, records whose merged
    /// version differs are replaced (keeping the winner's `updated_at`), the rest are skipped.
    /// Anchors are rechecked against local file hashes, so drifted records turn stale.
    pub fn import_project_sync(
        &mut self,
        project_name: &str,
        src_path: Option<&Path>,
    ) -> Result<SyncReport, StoreError> {
        let proj = self
            .get_project_by_name(project_name)?
            .ok_or_else(|| StoreError::NotFound("project", project_name.to_string()))?;
        let root = proj.root_path.clone();
        let target = resolve_sync_path(root.as_deref(), src_path);
        if !target.is_file() {
            return Err(StoreError::NotFound(
                "sync file",
                target.display().to_string(),
            ));
        }
        let incoming = read_sync_file(&target)?;
        let local: BTreeMap<RecordKey, SyncRecord> = self
            .load_local_sync_records(&proj.id, root.as_deref(), -1)?
            .into_iter()
            .map(|r| (r.key(), r))
            .collect();

        let mut counts = KindCounts::default();
        let mut imported_count = 0usize;
        let mut skipped_count = 0usize;
        let mut updated_count = 0usize;
        for (key, entry) in incoming {
            counts.add(&entry.record);
            let current = local.get(&key);
            let merged = match current {
                Some(l) => merge_records(l, &entry.record)?,
                None => entry.record,
            };
            if let Some(l) = current
                && l.canonical()? == merged.canonical()?
            {
                skipped_count += 1;
                continue;
            }
            if self.write_sync_record(&proj.id, &proj.name, &merged)? == 0 {
                // The id belongs to another project in this database.
                skipped_count += 1;
            } else if current.is_some() {
                updated_count += 1;
            } else {
                imported_count += 1;
            }
        }

        Ok(SyncReport {
            project_name: proj.name,
            sync_path: compact_path(&target.to_string_lossy(), root.as_deref()),
            action: "import".to_string(),
            facts_count: counts.facts,
            frictions_count: counts.frictions,
            handoffs_count: counts.handoffs,
            imported_count,
            skipped_count,
            updated_count,
            signed_count: 0,
        })
    }

    /// Checks the provenance of every record in the project's sync file.
    pub fn verify_project_sync(
        &self,
        project_name: &str,
        path: Option<&Path>,
        allowed_signers: Option<&Path>,
    ) -> Result<SyncVerifyReport, StoreError> {
        let proj = self
            .get_project_by_name(project_name)?
            .ok_or_else(|| StoreError::NotFound("project", project_name.to_string()))?;
        let target = resolve_sync_path(proj.root_path.as_deref(), path);
        verify_sync_file(&target, allowed_signers)
    }

    /// Project root used by `vos sync setup`.
    pub fn project_sync_root(&self, project_name: &str) -> Result<PathBuf, StoreError> {
        let proj = self
            .get_project_by_name(project_name)?
            .ok_or_else(|| StoreError::NotFound("project", project_name.to_string()))?;
        proj.root_path.map(PathBuf::from).ok_or_else(|| {
            StoreError::InvalidInput(format!("project `{project_name}` has no root path"))
        })
    }

    /// All facts and frictions of a project (archived included) plus up to `handoff_limit`
    /// recent handoffs (`-1`: all), normalized for the sync file.
    fn load_local_sync_records(
        &self,
        project_id: &str,
        root: Option<&str>,
        handoff_limit: i64,
    ) -> Result<Vec<SyncRecord>, StoreError> {
        let mut out = Vec::new();
        let mut stmt = self.conn.prepare(
            "SELECT id, path, symbol, fact_text, anchor_hash, author, status,
                    created_at, updated_at, verified_at, verification_evidence, kind
             FROM facts WHERE project_id = ?1",
        )?;
        let facts = stmt.query_map(params![project_id], |row| {
            let status: String = row.get(6)?;
            let kind: String = row.get(11)?;
            Ok(ProjectFact {
                id: row.get(0)?,
                kind: FactKind::from_db(&kind),
                project_name: None,
                path: row.get(1)?,
                symbol: row.get(2)?,
                fact_text: row.get(3)?,
                anchor_hash: row.get(4)?,
                author: row.get(5)?,
                status: FactStatus::from_db(&status),
                created_at: row.get(7)?,
                updated_at: row.get(8)?,
                verified_at: row.get(9)?,
                evidence: row.get(10)?,
            })
        })?;
        for fact in facts {
            out.push(SyncRecord::Fact(fact?).normalized(root));
        }

        let mut stmt = self.conn.prepare(
            "SELECT f.id, p.name, f.path, f.symbol, f.symptom, f.avoid_pattern,
                    f.resolution, f.anchor_hash, f.confidence, f.hits_count, f.status,
                    f.created_at, f.updated_at
             FROM frictions f
             LEFT JOIN projects p ON p.id = f.project_id
             WHERE f.project_id = ?1",
        )?;
        for friction in stmt.query_map(params![project_id], map_friction_row)? {
            out.push(SyncRecord::Friction(friction?).normalized(root));
        }

        let mut stmt = self.conn.prepare(
            "SELECT id, from_agent, to_agent, summary, next_step, files_json, created_at
             FROM agent_handoffs WHERE project_id = ?1
             ORDER BY created_at DESC LIMIT ?2",
        )?;
        let handoffs = stmt.query_map(params![project_id, handoff_limit], |row| {
            let files_json: Option<String> = row.get(5)?;
            let files = files_json
                .as_deref()
                .and_then(|s| serde_json::from_str(s).ok())
                .unwrap_or_default();
            Ok(AgentHandoff {
                id: row.get(0)?,
                project_name: String::new(),
                from_agent: row.get(1)?,
                to_agent: row.get(2)?,
                summary: row.get(3)?,
                next_step: row.get(4)?,
                files,
                created_at: row.get(6)?,
            })
        })?;
        for handoff in handoffs {
            out.push(SyncRecord::Handoff(handoff?));
        }
        Ok(out)
    }

    /// Upserts a merged record; returns 0 when the id is owned by another project.
    fn write_sync_record(
        &self,
        project_id: &str,
        project_name: &str,
        record: &SyncRecord,
    ) -> Result<usize, StoreError> {
        let changed = match record {
            SyncRecord::Fact(f) => {
                let (obj_id, status) = self.resolve_sync_anchor(
                    project_name,
                    f.path.as_deref(),
                    f.anchor_hash.as_deref(),
                    f.status,
                );
                self.conn.execute(
                    "INSERT INTO facts (id, project_id, object_id, path, symbol, fact_text, anchor_hash, author, status, created_at, updated_at, verified_at, verification_evidence, kind)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
                     ON CONFLICT(id) DO UPDATE SET
                        object_id = excluded.object_id, path = excluded.path, symbol = excluded.symbol,
                        fact_text = excluded.fact_text, anchor_hash = excluded.anchor_hash,
                        author = excluded.author, status = excluded.status,
                        created_at = excluded.created_at, updated_at = excluded.updated_at,
                        verified_at = excluded.verified_at,
                        verification_evidence = excluded.verification_evidence, kind = excluded.kind
                     WHERE facts.project_id = excluded.project_id",
                    params![
                        f.id, project_id, obj_id, f.path, f.symbol, f.fact_text,
                        f.anchor_hash, f.author, status, f.created_at, f.updated_at,
                        f.verified_at, f.evidence, f.kind.as_str()
                    ],
                )?
            }
            SyncRecord::Friction(fr) => {
                let (obj_id, status) = self.resolve_sync_anchor(
                    project_name,
                    fr.path.as_deref(),
                    fr.anchor_hash.as_deref(),
                    fr.status,
                );
                self.conn.execute(
                    "INSERT INTO frictions (id, project_id, object_id, path, symbol, symptom, avoid_pattern, resolution, anchor_hash, confidence, hits_count, status, created_at, updated_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
                     ON CONFLICT(id) DO UPDATE SET
                        object_id = excluded.object_id, path = excluded.path, symbol = excluded.symbol,
                        symptom = excluded.symptom, avoid_pattern = excluded.avoid_pattern,
                        resolution = excluded.resolution, anchor_hash = excluded.anchor_hash,
                        confidence = excluded.confidence, hits_count = excluded.hits_count,
                        status = excluded.status, created_at = excluded.created_at,
                        updated_at = excluded.updated_at
                     WHERE frictions.project_id = excluded.project_id",
                    params![
                        fr.id, project_id, obj_id, fr.path, fr.symbol, fr.symptom,
                        fr.avoid_pattern, fr.resolution, fr.anchor_hash, fr.confidence,
                        i64::try_from(fr.hits_count).unwrap_or(i64::MAX), status,
                        fr.created_at, fr.updated_at
                    ],
                )?
            }
            SyncRecord::Handoff(h) => {
                let files_json = if h.files.is_empty() {
                    None
                } else {
                    Some(serde_json::to_string(&h.files).map_err(json_err)?)
                };
                self.conn.execute(
                    "INSERT INTO agent_handoffs (id, project_id, from_agent, to_agent, summary, next_step, files_json, created_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                     ON CONFLICT(id) DO UPDATE SET
                        from_agent = excluded.from_agent, to_agent = excluded.to_agent,
                        summary = excluded.summary, next_step = excluded.next_step,
                        files_json = excluded.files_json, created_at = excluded.created_at
                     WHERE agent_handoffs.project_id = excluded.project_id",
                    params![
                        h.id, project_id, h.from_agent, h.to_agent, h.summary,
                        h.next_step, files_json, h.created_at
                    ],
                )?
            }
        };
        Ok(changed)
    }

    /// Links a record to the local object at `rel_path`; active/proposed records whose anchor
    /// hash no longer matches turn stale. Archived records stay archived.
    fn resolve_sync_anchor(
        &self,
        project_name: &str,
        rel_path: Option<&str>,
        anchor_hash: Option<&str>,
        status: FactStatus,
    ) -> (Option<String>, &'static str) {
        let Some(p) = rel_path else {
            return (None, status.as_str());
        };
        let Ok(det) = self.show_object_scoped(p, Some(project_name)) else {
            return (None, status.as_str());
        };
        let drifted = matches!(anchor_hash, Some(h) if h != det.object.content_hash);
        let status = match status {
            FactStatus::Active | FactStatus::Proposed if drifted => FactStatus::Stale,
            other => other,
        };
        (Some(det.object.id), status.as_str())
    }
}

/// Git merge driver body: CRDT-merges `theirs` into `ours` (written in place). The common
/// ancestor is not needed because the merge is a join. Unparseable input (e.g. conflict
/// markers) is an error so Git falls back to a regular conflict.
pub fn merge_sync_files(ours: &Path, theirs: &Path) -> Result<SyncMergeReport, StoreError> {
    let mut merged = read_sync_file(ours)?;
    let other = read_sync_file(theirs)?;
    let ours_records = merged.len();
    let theirs_records = other.len();
    for entry in other.into_values() {
        insert_merged(&mut merged, entry)?;
    }
    write_sync_file(ours, &merged)?;
    Ok(SyncMergeReport {
        ours_records,
        theirs_records,
        merged_records: merged.len(),
    })
}

/// Verifies content hashes and SSH signatures of every record in `path`. Signatures are
/// checked against `allowed_signers` (default: `allowed_signers` next to the sync file).
pub fn verify_sync_file(
    path: &Path,
    allowed_signers: Option<&Path>,
) -> Result<SyncVerifyReport, StoreError> {
    if !path.is_file() {
        return Err(StoreError::NotFound("sync file", path.display().to_string()));
    }
    let signers = allowed_signers.map(Path::to_path_buf).unwrap_or_else(|| {
        path.parent()
            .unwrap_or_else(|| Path::new("."))
            .join("allowed_signers")
    });
    let signers_exist = signers.is_file();
    let raw = std::fs::read_to_string(path)?;
    let mut report = SyncVerifyReport {
        sync_path: path.display().to_string(),
        allowed_signers: signers_exist.then(|| signers.display().to_string()),
        records: 0,
        verified: 0,
        unsigned: 0,
        invalid: 0,
        issues: Vec::new(),
    };
    for (idx, line) in raw.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        report.records += 1;
        let entry = match parse_line(trimmed) {
            Ok(e) => e,
            Err(e) => {
                report.invalid += 1;
                report.issues.push(SyncVerifyIssue {
                    kind: "?".to_string(),
                    id: format!("line {}", idx + 1),
                    problem: format!("unparseable record: {e}"),
                });
                continue;
            }
        };
        let kind = entry.record.kind_str();
        let id = entry.record.id().to_string();
        let Some(prov) = entry.prov else {
            report.unsigned += 1;
            continue;
        };
        let hash = entry.record.content_hash()?;
        let problem = if prov.content_hash != hash {
            Some("content hash mismatch".to_string())
        } else if let Some(sig) = &prov.sig {
            if !signers_exist {
                Some(format!(
                    "signed by `{}` but no allowed_signers file at {}",
                    prov.signer,
                    signers.display()
                ))
            } else if verify_signature(&signers, &prov.signer, &signed_message(kind, &id, &hash), sig)? {
                report.verified += 1;
                None
            } else {
                Some(format!("signature does not verify for `{}`", prov.signer))
            }
        } else {
            report.unsigned += 1;
            None
        };
        if let Some(problem) = problem {
            report.invalid += 1;
            report.issues.push(SyncVerifyIssue {
                kind: kind.to_string(),
                id,
                problem,
            });
        }
    }
    Ok(report)
}

/// Registers the `vos` merge driver for `.vos/memory.jsonl` in `root`'s `.gitattributes`
/// and local Git config, pointing it at `exe` (the running `vos` binary).
pub fn setup_sync_git(root: &Path, exe: &Path) -> Result<SyncSetupReport, StoreError> {
    let attributes = root.join(".gitattributes");
    let existing = if attributes.is_file() {
        std::fs::read_to_string(&attributes)?
    } else {
        String::new()
    };
    let present = existing.lines().any(|l| {
        let mut parts = l.split_whitespace();
        parts.next() == Some(".vos/memory.jsonl") && parts.any(|p| p == "merge=vos")
    });
    if !present {
        let mut body = existing.clone();
        if !body.is_empty() && !body.ends_with('\n') {
            body.push('\n');
        }
        body.push_str(GITATTRIBUTES_LINE);
        body.push('\n');
        std::fs::write(&attributes, body)?;
    }

    let driver = format!(
        "\"{}\" sync merge-driver %O %A %B",
        exe.to_string_lossy().replace('\\', "/")
    );
    git_config_set(root, "merge.vos.name", "VOS memory CRDT merge")?;
    git_config_set(root, "merge.vos.driver", &driver)?;

    let ignored = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["check-ignore", "-q", ".vos/memory.jsonl"])
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    Ok(SyncSetupReport {
        root: root.display().to_string(),
        gitattributes_updated: !present,
        merge_driver: driver,
        warning: ignored.then(|| {
            ".vos/memory.jsonl is ignored by Git; add `!.vos/memory.jsonl` to .gitignore to share it"
                .to_string()
        }),
    })
}

fn git_config_set(root: &Path, key: &str, value: &str) -> Result<(), StoreError> {
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["config", key, value])
        .output()
        .map_err(|e| StoreError::InvalidInput(format!("cannot run git: {e}")))?;
    if !out.status.success() {
        return Err(StoreError::InvalidInput(format!(
            "git config {key} failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    Ok(())
}

fn resolve_sync_path(root_path: Option<&str>, custom: Option<&Path>) -> PathBuf {
    if let Some(p) = custom {
        return p.to_path_buf();
    }
    match root_path {
        Some(root) => Path::new(root).join(".vos").join("memory.jsonl"),
        None => PathBuf::from(".vos").join("memory.jsonl"),
    }
}

fn json_err(err: serde_json::Error) -> StoreError {
    StoreError::InvalidInput(format!("sync serialization error: {err}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provenance::SigningKey;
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
        assert_eq!(exp.updated_count, 3);
        assert_eq!(exp.signed_count, 0);

        // Re-export without changes rewrites nothing.
        let exp_again = s1.export_project_sync("syncapp", None).unwrap();
        assert_eq!(exp_again.updated_count, 0);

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
        assert_eq!(imp2.updated_count, 0);
        assert_eq!(imp2.skipped_count, 3);
    }

    fn fact(id: &str, text: &str, updated_at: i64, status: FactStatus) -> SyncRecord {
        SyncRecord::Fact(ProjectFact {
            id: id.into(),
            kind: FactKind::Fact,
            project_name: None,
            path: Some("src/a.rs".into()),
            symbol: None,
            fact_text: text.into(),
            anchor_hash: None,
            author: None,
            status,
            created_at: 1,
            updated_at,
            verified_at: 0,
            evidence: None,
        })
    }

    fn friction(id: &str, hits: usize, updated_at: i64, status: FactStatus) -> SyncRecord {
        SyncRecord::Friction(ProjectFriction {
            id: id.into(),
            project_name: None,
            path: None,
            symbol: None,
            symptom: "flaky".into(),
            avoid_pattern: "sleep in tests".into(),
            resolution: None,
            anchor_hash: None,
            confidence: 0.5,
            hits_count: hits,
            status,
            created_at: 1,
            updated_at,
        })
    }

    fn canon(r: &SyncRecord) -> String {
        r.canonical().unwrap()
    }

    #[test]
    fn merge_is_commutative_associative_and_idempotent() {
        let samples = [
            fact("f1", "a", 10, FactStatus::Active),
            fact("f1", "b", 10, FactStatus::Active),
            fact("f1", "c", 12, FactStatus::Proposed),
            fact("f1", "a", 10, FactStatus::Stale),
            fact("f1", "z", 12, FactStatus::Archived),
        ];
        for a in &samples {
            assert_eq!(canon(&merge_records(a, a).unwrap()), canon(a));
            for b in &samples {
                let ab = merge_records(a, b).unwrap();
                let ba = merge_records(b, a).unwrap();
                assert_eq!(canon(&ab), canon(&ba));
                for c in &samples {
                    let left = merge_records(&ab, c).unwrap();
                    let right = merge_records(a, &merge_records(b, c).unwrap()).unwrap();
                    assert_eq!(canon(&left), canon(&right));
                }
            }
        }
        let frictions = [
            friction("x", 3, 10, FactStatus::Active),
            friction("x", 7, 9, FactStatus::Active),
            friction("x", 1, 10, FactStatus::Archived),
        ];
        for a in &frictions {
            for b in &frictions {
                for c in &frictions {
                    let left = merge_records(&merge_records(a, b).unwrap(), c).unwrap();
                    let right = merge_records(a, &merge_records(b, c).unwrap()).unwrap();
                    assert_eq!(canon(&left), canon(&right));
                }
            }
        }
    }

    #[test]
    fn friction_hits_take_the_max_and_newer_content_wins() {
        let merged = merge_records(
            &friction("x", 7, 9, FactStatus::Active),
            &friction("x", 2, 11, FactStatus::Archived),
        )
        .unwrap();
        let SyncRecord::Friction(f) = merged else {
            panic!("expected friction");
        };
        assert_eq!(f.hits_count, 7);
        assert_eq!(f.status, FactStatus::Archived);
        assert_eq!(f.updated_at, 11);
    }

    fn project_with_root(store: &mut Store, name: &str, root: &Path) {
        store.create_project(name, Some(root), None).unwrap();
    }

    #[test]
    fn archive_propagates_as_tombstone_and_keeps_remote_timestamp() {
        let tmp = TempDir::new().unwrap();
        let root = PathBuf::from(vos_core::util::canonicalize_path(tmp.path()).unwrap());
        let mut a = Store::open_in_memory().unwrap();
        let mut b = Store::open_in_memory().unwrap();
        project_with_root(&mut a, "team", &root);
        project_with_root(&mut b, "team", &root);

        let fact = a.add_fact(Some("team"), "uses sqlite WAL", None, None, Some("dev")).unwrap();
        a.export_project_sync("team", None).unwrap();
        assert_eq!(b.import_project_sync("team", None).unwrap().imported_count, 1);

        // A archives later; B picks up the tombstone with A's timestamp.
        a.conn
            .execute(
                "UPDATE facts SET status = 'archived', updated_at = updated_at + 50 WHERE id = ?1",
                params![fact.id],
            )
            .unwrap();
        let exp = a.export_project_sync("team", None).unwrap();
        assert_eq!(exp.updated_count, 1);
        let imp = b.import_project_sync("team", None).unwrap();
        assert_eq!(imp.updated_count, 1);
        let got = b.list_facts(Some("team"), true, 10).unwrap();
        assert_eq!(got[0].status, FactStatus::Archived);
        assert_eq!(got[0].updated_at, fact.updated_at + 50);
    }

    #[test]
    fn export_keeps_records_that_only_exist_in_the_file() {
        let tmp = TempDir::new().unwrap();
        let root = PathBuf::from(vos_core::util::canonicalize_path(tmp.path()).unwrap());
        let mut a = Store::open_in_memory().unwrap();
        let mut b = Store::open_in_memory().unwrap();
        project_with_root(&mut a, "team", &root);
        project_with_root(&mut b, "team", &root);
        a.add_fact(Some("team"), "fact from a", None, None, None).unwrap();
        a.export_project_sync("team", None).unwrap();
        b.add_fact(Some("team"), "fact from b", None, None, None).unwrap();
        let exp = b.export_project_sync("team", None).unwrap();
        assert_eq!(exp.facts_count, 2);
        assert_eq!(exp.updated_count, 1);
    }

    fn write_lines(path: &Path, records: &[SyncRecord]) {
        let mut map = BTreeMap::new();
        for r in records {
            insert_merged(
                &mut map,
                SyncEntry {
                    record: r.clone(),
                    prov: None,
                },
            )
            .unwrap();
        }
        write_sync_file(path, &map).unwrap();
    }

    #[test]
    fn merge_driver_joins_both_sides_and_rejects_conflict_markers() {
        let tmp = TempDir::new().unwrap();
        let ours = tmp.path().join("ours.jsonl");
        let theirs = tmp.path().join("theirs.jsonl");
        write_lines(&ours, &[fact("f1", "old", 10, FactStatus::Active), fact("f2", "mine", 5, FactStatus::Active)]);
        write_lines(&theirs, &[fact("f1", "new", 20, FactStatus::Active), fact("f3", "theirs", 5, FactStatus::Active)]);
        let report = merge_sync_files(&ours, &theirs).unwrap();
        assert_eq!((report.ours_records, report.theirs_records, report.merged_records), (2, 2, 3));
        let merged = read_sync_file(&ours).unwrap();
        let SyncRecord::Fact(f1) = &merged[&("Fact".to_string(), "f1".to_string())].record else {
            panic!("expected fact");
        };
        assert_eq!(f1.fact_text, "new");

        std::fs::write(&theirs, "<<<<<<< HEAD\n{}\n=======\n").unwrap();
        assert!(merge_sync_files(&ours, &theirs).is_err());
    }

    #[test]
    fn verify_detects_tampered_content() {
        let tmp = TempDir::new().unwrap();
        let root = PathBuf::from(vos_core::util::canonicalize_path(tmp.path()).unwrap());
        let mut a = Store::open_in_memory().unwrap();
        project_with_root(&mut a, "team", &root);
        a.add_fact(Some("team"), "honest fact", None, None, None).unwrap();
        a.export_project_sync("team", None).unwrap();
        let path = root.join(".vos").join("memory.jsonl");
        let ok = verify_sync_file(&path, None).unwrap();
        assert_eq!((ok.records, ok.unsigned, ok.invalid), (1, 1, 0));

        let raw = std::fs::read_to_string(&path).unwrap();
        std::fs::write(&path, raw.replace("honest fact", "forged fact")).unwrap();
        let bad = verify_sync_file(&path, None).unwrap();
        assert_eq!(bad.invalid, 1);
        assert_eq!(bad.issues[0].problem, "content hash mismatch");
    }

    #[test]
    fn setup_registers_merge_driver_once() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path();
        let init = Command::new("git").arg("-C").arg(root).args(["init", "-q"]).status();
        if !matches!(init, Ok(s) if s.success()) {
            eprintln!("git not available; skipping");
            return;
        }
        std::fs::write(root.join(".gitattributes"), "*.rs text").unwrap();
        let exe = Path::new("C:\\tools\\vos.exe");
        let first = setup_sync_git(root, exe).unwrap();
        assert!(first.gitattributes_updated);
        assert_eq!(first.merge_driver, "\"C:/tools/vos.exe\" sync merge-driver %O %A %B");
        let second = setup_sync_git(root, exe).unwrap();
        assert!(!second.gitattributes_updated);
        let attrs = std::fs::read_to_string(root.join(".gitattributes")).unwrap();
        assert_eq!(attrs, "*.rs text\n.vos/memory.jsonl merge=vos\n");
        let out = Command::new("git")
            .arg("-C")
            .arg(root)
            .args(["config", "--get", "merge.vos.driver"])
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), first.merge_driver);
    }

    #[test]
    fn ssh_signed_export_verifies_against_allowed_signers() {
        let tmp = TempDir::new().unwrap();
        let root = PathBuf::from(vos_core::util::canonicalize_path(tmp.path()).unwrap());
        let key = root.join("id_test");
        let keygen = Command::new("ssh-keygen")
            .args(["-t", "ed25519", "-N", "", "-q", "-C", "test", "-f"])
            .arg(&key)
            .output();
        let Ok(out) = keygen else {
            eprintln!("ssh-keygen not available; skipping");
            return;
        };
        if !out.status.success() {
            eprintln!("ssh-keygen failed; skipping");
            return;
        }
        let mut a = Store::open_in_memory().unwrap();
        project_with_root(&mut a, "team", &root);
        a.add_fact(Some("team"), "signed fact", None, None, None).unwrap();
        let signer = SyncSigner {
            signer: "alice@example.com".into(),
            key: Some(SigningKey::Path(key.clone())),
        };
        let exp = a.export_project_sync_with("team", None, &signer).unwrap();
        assert_eq!(exp.signed_count, 1);

        let path = root.join(".vos").join("memory.jsonl");
        let missing = verify_sync_file(&path, None).unwrap();
        assert_eq!(missing.invalid, 1);

        let pubkey = std::fs::read_to_string(key.with_extension("pub")).unwrap();
        std::fs::write(
            root.join(".vos").join("allowed_signers"),
            format!("alice@example.com {}", pubkey.trim()),
        )
        .unwrap();
        let ok = verify_sync_file(&path, None).unwrap();
        assert_eq!((ok.verified, ok.invalid), (1, 0), "{:?}", ok.issues);

        std::fs::write(
            root.join(".vos").join("allowed_signers"),
            format!("mallory@example.com {}", pubkey.trim()),
        )
        .unwrap();
        let wrong = verify_sync_file(&path, None).unwrap();
        assert_eq!(wrong.invalid, 1);
    }
}
