CREATE TABLE IF NOT EXISTS symbol_edges (
    id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    from_object_id TEXT NOT NULL REFERENCES objects(id) ON DELETE CASCADE,
    from_symbol TEXT NOT NULL,
    to_symbol TEXT NOT NULL,
    to_object_id TEXT REFERENCES objects(id) ON DELETE SET NULL,
    edge_kind TEXT NOT NULL,
    source TEXT NOT NULL DEFAULT 'ast',
    line_no INTEGER NOT NULL DEFAULT 0
);

CREATE INDEX IF NOT EXISTS idx_symbol_edges_proj_to
    ON symbol_edges (project_id, to_symbol);

CREATE INDEX IF NOT EXISTS idx_symbol_edges_proj_from
    ON symbol_edges (project_id, from_object_id, from_symbol);
