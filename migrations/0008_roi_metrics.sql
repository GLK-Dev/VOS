CREATE TABLE IF NOT EXISTS roi_events (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    project_id TEXT REFERENCES projects(id) ON DELETE SET NULL,
    command TEXT NOT NULL,
    baseline_tokens INTEGER NOT NULL,
    emitted_tokens INTEGER NOT NULL,
    saved_tokens INTEGER NOT NULL,
    duration_ms INTEGER NOT NULL,
    created_at INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_roi_events_project_created
    ON roi_events (project_id, created_at DESC);
