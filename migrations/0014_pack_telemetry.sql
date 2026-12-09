-- Per-item pack telemetry for learned pack utilities (`vos utility`).
CREATE TABLE IF NOT EXISTS pack_events (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    project_id TEXT REFERENCES projects(id) ON DELETE CASCADE,
    goal TEXT NOT NULL,
    task_type TEXT NOT NULL,
    created_at INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_pack_events_project_created
    ON pack_events (project_id, created_at DESC);

-- `paths` holds the newline-joined project-relative paths an item covers
-- (its own path plus file paths mentioned in its content).
CREATE TABLE IF NOT EXISTS pack_event_items (
    pack_id INTEGER NOT NULL REFERENCES pack_events(id) ON DELETE CASCADE,
    item_id TEXT NOT NULL,
    kind TEXT NOT NULL,
    paths TEXT NOT NULL,
    tokens INTEGER NOT NULL,
    value REAL NOT NULL,
    PRIMARY KEY (pack_id, item_id)
);
