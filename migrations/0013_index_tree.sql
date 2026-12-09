-- Phase D.1 Merkle incremental index: one node per indexed file (leaf) and
-- directory. Leaves keep a stat signature (format version, size, mtime in ns)
-- and the content hash; directories keep a hash over their sorted children.
CREATE TABLE IF NOT EXISTS index_tree (
    path       TEXT PRIMARY KEY,
    parent     TEXT,
    is_dir     INTEGER NOT NULL,
    stat_sig   TEXT,
    hash       TEXT NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_index_tree_parent ON index_tree(parent);
