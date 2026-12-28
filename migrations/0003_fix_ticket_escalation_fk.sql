-- 0003: Fix ticket_escalation foreign key.
--
-- Migration 0001 referenced a non-existent `guild(id)` table; the guild
-- table is named `server` (see 0001_init.sql). With foreign keys enforced
-- per connection, any INSERT into ticket_escalation would fail, so the
-- table is rebuilt with the correct reference. Data is preserved.

CREATE TABLE ticket_escalation_new (
    id                      INTEGER PRIMARY KEY AUTOINCREMENT,
    ticket_id               INTEGER NOT NULL REFERENCES ticket(id) ON DELETE CASCADE,
    guild_id                INTEGER NOT NULL REFERENCES server(guild_id) ON DELETE CASCADE,
    reason                  TEXT NOT NULL,
    escalated_to_team_id    INTEGER REFERENCES ticket_team(id) ON DELETE SET NULL,
    escalated_by            INTEGER NOT NULL,
    resolved_at             TEXT,
    created_at              TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ','now'))
);

INSERT INTO ticket_escalation_new (id, ticket_id, guild_id, reason, escalated_to_team_id,
                                   escalated_by, resolved_at, created_at)
SELECT id, ticket_id, guild_id, reason, escalated_to_team_id, escalated_by, resolved_at, created_at
FROM ticket_escalation;

DROP TABLE ticket_escalation;
ALTER TABLE ticket_escalation_new RENAME TO ticket_escalation;

CREATE INDEX idx_ticket_escalation_ticket ON ticket_escalation(ticket_id);
CREATE INDEX idx_ticket_escalation_open ON ticket_escalation(guild_id) WHERE resolved_at IS NULL;