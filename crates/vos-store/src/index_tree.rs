//! Merkle index tree: per-file leaves with stat signatures and content hashes,
//! per-directory nodes hashed over their children. The indexer uses it to skip
//! files whose stat signature is unchanged and to report which directories
//! changed since the previous run.

use std::collections::{HashMap, HashSet};

use rusqlite::{Connection, params};
use vos_core::util::is_path_within;

use crate::{IndexBatch, Store, StoreError};

/// The live (non-deleted) object stored at a tree leaf path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexedObjectState {
    pub id: String,
    pub project_id: Option<String>,
    pub content_hash: String,
    pub is_noise: bool,
}

/// A stored tree node, joined with the live object at the same path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexTreeEntry {
    pub path: String,
    pub is_dir: bool,
    /// `None` when the leaf was written too close to its mtime to trust it.
    pub stat_sig: Option<String>,
    pub hash: String,
    pub object: Option<IndexedObjectState>,
}

/// A tree node produced by an indexing run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexTreeNode {
    pub path: String,
    pub parent: Option<String>,
    pub is_dir: bool,
    pub stat_sig: Option<String>,
    pub hash: String,
}

/// What `sync_index_tree` changed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct IndexTreeSync {
    /// Directory nodes that were added, rehashed or removed.
    pub changed_dirs: usize,
    /// File leaves that were added, rehashed or removed.
    pub changed_files: usize,
}

/// A stored row: `(path, is_dir, stat_sig, hash)`.
type StoredNode = (String, bool, Option<String>, String);

/// Rows whose path starts with `root`, refined with `is_path_within`.
fn stored_nodes_within(conn: &Connection, root: &str) -> Result<Vec<StoredNode>, StoreError> {
    let mut stmt = conn.prepare_cached(
        "SELECT path, is_dir, stat_sig, hash FROM index_tree
         WHERE substr(path, 1, length(?1)) = ?1",
    )?;
    let rows = stmt.query_map(params![root], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, i64>(1)? != 0,
            row.get::<_, Option<String>>(2)?,
            row.get::<_, String>(3)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let row = row?;
        if is_path_within(&row.0, root) {
            out.push(row);
        }
    }
    Ok(out)
}

impl Store {
    /// Loads the stored index tree under `root`, keyed by path. Leaves carry
    /// the live object at the same path, if any.
    pub fn load_index_tree(&self, root: &str) -> Result<HashMap<String, IndexTreeEntry>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT t.path, t.is_dir, t.stat_sig, t.hash,
                    o.id, o.project_id, o.content_hash, o.is_noise
             FROM index_tree t
             LEFT JOIN objects o ON o.path = t.path AND o.is_deleted = 0
             WHERE substr(t.path, 1, length(?1)) = ?1",
        )?;
        let rows = stmt.query_map(params![root], |row| {
            let object = match row.get::<_, Option<String>>(4)? {
                Some(id) => Some(IndexedObjectState {
                    id,
                    project_id: row.get(5)?,
                    content_hash: row.get(6)?,
                    is_noise: row.get::<_, i64>(7)? != 0,
                }),
                None => None,
            };
            Ok(IndexTreeEntry {
                path: row.get(0)?,
                is_dir: row.get::<_, i64>(1)? != 0,
                stat_sig: row.get(2)?,
                hash: row.get(3)?,
                object,
            })
        })?;
        let mut out = HashMap::new();
        for row in rows {
            let entry = row?;
            if is_path_within(&entry.path, root) {
                out.insert(entry.path.clone(), entry);
            }
        }
        Ok(out)
    }

    /// Hash of the stored node at `path`, if indexed.
    pub fn index_tree_hash(&self, path: &str) -> Result<Option<String>, StoreError> {
        let mut stmt = self
            .conn
            .prepare_cached("SELECT hash FROM index_tree WHERE path = ?1")?;
        let mut rows = stmt.query(params![path])?;
        match rows.next()? {
            Some(row) => Ok(Some(row.get(0)?)),
            None => Ok(None),
        }
    }
}

impl IndexBatch<'_> {
    /// Number of stored outgoing relations of `object_ids` (kept for objects
    /// the indexer reused without rescanning their references).
    pub fn count_outgoing_relations(&mut self, object_ids: &[String]) -> Result<usize, StoreError> {
        let mut stmt = self
            .tx
            .prepare_cached("SELECT COUNT(*) FROM relations WHERE from_id = ?1")?;
        let mut total = 0_usize;
        for id in object_ids {
            let count: i64 = stmt.query_row(params![id], |row| row.get(0))?;
            total += usize::try_from(count).unwrap_or(0);
        }
        Ok(total)
    }

    /// Replaces the stored tree under `root` with `nodes`: unseen nodes are
    /// removed and nodes whose hash or stat signature differ are upserted.
    pub fn sync_index_tree(
        &mut self,
        root: &str,
        nodes: &[IndexTreeNode],
    ) -> Result<IndexTreeSync, StoreError> {
        let existing: HashMap<String, (bool, Option<String>, String)> =
            stored_nodes_within(&self.tx, root)?
                .into_iter()
                .map(|(path, is_dir, sig, hash)| (path, (is_dir, sig, hash)))
                .collect();
        let mut sync = IndexTreeSync::default();
        let mut seen: HashSet<&str> = HashSet::with_capacity(nodes.len());

        {
            let mut upsert = self.tx.prepare_cached(
                "INSERT INTO index_tree (path, parent, is_dir, stat_sig, hash, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(path) DO UPDATE SET
                    parent = excluded.parent,
                    is_dir = excluded.is_dir,
                    stat_sig = excluded.stat_sig,
                    hash = excluded.hash,
                    updated_at = excluded.updated_at",
            )?;
            for node in nodes {
                seen.insert(node.path.as_str());
                let hash_changed = match existing.get(&node.path) {
                    Some((is_dir, sig, hash)) => {
                        if *is_dir == node.is_dir && *sig == node.stat_sig && *hash == node.hash {
                            continue;
                        }
                        *is_dir != node.is_dir || *hash != node.hash
                    }
                    None => true,
                };
                upsert.execute(params![
                    node.path,
                    node.parent,
                    i64::from(node.is_dir),
                    node.stat_sig,
                    node.hash,
                    self.now
                ])?;
                if hash_changed {
                    if node.is_dir {
                        sync.changed_dirs += 1;
                    } else {
                        sync.changed_files += 1;
                    }
                }
            }
        }

        let mut delete = self
            .tx
            .prepare_cached("DELETE FROM index_tree WHERE path = ?1")?;
        for (path, (is_dir, _, _)) in &existing {
            if seen.contains(path.as_str()) {
                continue;
            }
            delete.execute(params![path])?;
            if *is_dir {
                sync.changed_dirs += 1;
            } else {
                sync.changed_files += 1;
            }
        }
        Ok(sync)
    }
}
