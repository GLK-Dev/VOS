CREATE TABLE IF NOT EXISTS frictions (
    id TEXT PRIMARY KEY,
    project_id TEXT REFERENCES projects(id) ON DELETE CASCADE,
    object_id TEXT REFERENCES objects(id) ON DELETE SET NULL,
    path TEXT,
    symbol TEXT,
    symptom TEXT NOT NULL,
    avoid_pattern TEXT NOT NULL,
    resolution TEXT,
    anchor_hash TEXT,
    confidence REAL NOT NULL DEFAULT 0.85,
    hits_count INTEGER NOT NULL DEFAULT 1,
    status TEXT NOT NULL DEFAULT 'active',
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_frictions_project_status
    ON frictions (project_id, status, confidence DESC, updated_at DESC);

CREATE INDEX IF NOT EXISTS idx_frictions_object
    ON frictions (object_id);

CREATE VIRTUAL TABLE IF NOT EXISTS frictions_fts USING fts5(
    symptom,
    avoid_pattern,
    resolution,
    path,
    symbol,
    content='frictions',
    content_rowid='rowid',
    tokenize='porter unicode61'
);

CREATE TRIGGER IF NOT EXISTS frictions_ai AFTER INSERT ON frictions BEGIN
    INSERT INTO frictions_fts(rowid, symptom, avoid_pattern, resolution, path, symbol)
    VALUES (NEW.rowid, NEW.symptom, NEW.avoid_pattern, COALESCE(NEW.resolution, ''), COALESCE(NEW.path, ''), COALESCE(NEW.symbol, ''));
END;

CREATE TRIGGER IF NOT EXISTS frictions_ad AFTER DELETE ON frictions BEGIN
    INSERT INTO frictions_fts(frictions_fts, rowid, symptom, avoid_pattern, resolution, path, symbol)
    VALUES ('delete', OLD.rowid, OLD.symptom, OLD.avoid_pattern, COALESCE(OLD.resolution, ''), COALESCE(OLD.path, ''), COALESCE(OLD.symbol, ''));
END;

CREATE TRIGGER IF NOT EXISTS frictions_au AFTER UPDATE ON frictions BEGIN
    INSERT INTO frictions_fts(frictions_fts, rowid, symptom, avoid_pattern, resolution, path, symbol)
    VALUES ('delete', OLD.rowid, OLD.symptom, OLD.avoid_pattern, COALESCE(OLD.resolution, ''), COALESCE(OLD.path, ''), COALESCE(OLD.symbol, ''));
    INSERT INTO frictions_fts(rowid, symptom, avoid_pattern, resolution, path, symbol)
    VALUES (NEW.rowid, NEW.symptom, NEW.avoid_pattern, COALESCE(NEW.resolution, ''), COALESCE(NEW.path, ''), COALESCE(NEW.symbol, ''));
END;

ALTER TABLE area_leases ADD COLUMN worktree_path TEXT;
ALTER TABLE area_leases ADD COLUMN branch TEXT;
