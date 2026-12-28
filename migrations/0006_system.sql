-- 0006: Phase 7 – structured system event log (logs/notifications, spec §10/§12).
--
-- The `backup` table already exists from migration 0001 (sha256, backup_type,
-- status, error) and is reused as-is by the Phase 7 backup system.

CREATE TABLE system_event (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    level      TEXT NOT NULL CHECK (level IN ('info', 'warn', 'error', 'critical')),
    source     TEXT NOT NULL,
    message    TEXT NOT NULL,
    details    TEXT,
    guild_id   INTEGER,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ','now'))
);

CREATE INDEX idx_system_event_created ON system_event(created_at);
CREATE INDEX idx_system_event_level ON system_event(level);
