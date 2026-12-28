-- 0005: Professional temp voice system (Phase 6 extension).
--
-- Extends the basic single-trigger temp voice system (0004) into a full
-- system: multiple join-to-create channels per guild, presets, blacklists,
-- audit logging, richer config (delay, AFK, cooldown, category, control
-- panel) and statistics. All rows are guild-scoped (spec §3).

-- ---------------------------------------------------------------------------
-- Extended guild configuration (one row per guild).
-- ---------------------------------------------------------------------------
ALTER TABLE voice_channel_config
    ADD COLUMN enabled            INTEGER NOT NULL DEFAULT 1;
ALTER TABLE voice_channel_config
    ADD COLUMN category_id        INTEGER;
ALTER TABLE voice_channel_config
    ADD COLUMN delete_delay_s     INTEGER NOT NULL DEFAULT 120;
ALTER TABLE voice_channel_config
    ADD COLUMN afk_timeout_s      INTEGER NOT NULL DEFAULT 300;
ALTER TABLE voice_channel_config
    ADD COLUMN cooldown_s         INTEGER NOT NULL DEFAULT 30;
ALTER TABLE voice_channel_config
    ADD COLUMN auto_transfer      INTEGER NOT NULL DEFAULT 1;
ALTER TABLE voice_channel_config
    ADD COLUMN control_panel_channel_id INTEGER;

-- ---------------------------------------------------------------------------
-- Join-to-create trigger channels (several per guild).
-- The legacy single column voice_channel_config.trigger_channel_id stays as
-- a fallback for compatibility and is migrated into this table by the bot.
-- ---------------------------------------------------------------------------
CREATE TABLE voice_trigger_channel (
    guild_id   INTEGER NOT NULL REFERENCES server(guild_id) ON DELETE CASCADE,
    channel_id INTEGER NOT NULL,
    preset_id  INTEGER,
    sort_order INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ','now')),
    PRIMARY KEY (guild_id, channel_id)
);

CREATE INDEX idx_voice_trigger_guild ON voice_trigger_channel(guild_id);

-- ---------------------------------------------------------------------------
-- Channel presets (built-ins get preset_key set and owner_id NULL).
-- ---------------------------------------------------------------------------
CREATE TABLE voice_preset (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    guild_id      INTEGER REFERENCES server(guild_id) ON DELETE CASCADE,
    preset_key    TEXT,
    name          TEXT NOT NULL,
    template_name TEXT NOT NULL DEFAULT '🔊 %user%',
    user_limit    INTEGER NOT NULL DEFAULT 0 CHECK (user_limit BETWEEN 0 AND 99),
    category_id   INTEGER,
    visible       INTEGER NOT NULL DEFAULT 1,
    description   TEXT,
    created_at    TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ','now'))
);

CREATE INDEX idx_voice_preset_guild ON voice_preset(guild_id);

-- Built-in presets (identical for every guild, see code for keys).
INSERT INTO voice_preset (preset_key, name, template_name, user_limit, visible)
VALUES
    ('public-talk',  'Öffentlicher Talk',      '🔊 %user%', 0,  1),
    ('gaming',       'Gaming',                  '🎮 %user%', 0,  1),
    ('private-talk', 'Privater Talk',           '🔒 %user%', 2,  1),
    ('music',        'Musik',                   '🎵 %user%', 0,  1),
    ('team-meeting', 'Team-Besprechung',        '📋 %user%', 0,  1);

-- ---------------------------------------------------------------------------
-- Personal blacklist of a channel owner (per temp channel).
-- ---------------------------------------------------------------------------
CREATE TABLE voice_blacklist (
    channel_id INTEGER NOT NULL,
    guild_id   INTEGER NOT NULL REFERENCES server(guild_id) ON DELETE CASCADE,
    user_id    INTEGER NOT NULL,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ','now')),
    PRIMARY KEY (channel_id, user_id)
);

CREATE INDEX idx_voice_blacklist_user ON voice_blacklist(user_id);

-- ---------------------------------------------------------------------------
-- Audit log of temp voice actions (spec §7 Protokollierung).
-- ---------------------------------------------------------------------------
CREATE TABLE voice_log (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    guild_id   INTEGER NOT NULL REFERENCES server(guild_id) ON DELETE CASCADE,
    channel_id INTEGER NOT NULL,
    action     TEXT NOT NULL,
    actor_id   INTEGER NOT NULL,
    details    TEXT,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ','now'))
);

CREATE INDEX idx_voice_log_guild ON voice_log(guild_id, created_at);
CREATE INDEX idx_voice_log_channel ON voice_log(channel_id);

-- ---------------------------------------------------------------------------
-- Channel lifetime tracking for statistics (created/deleted events feed it;
-- a row stays open until the channel is deleted).
-- ---------------------------------------------------------------------------
CREATE TABLE voice_stat_open (
    channel_id INTEGER PRIMARY KEY,
    guild_id   INTEGER NOT NULL REFERENCES server(guild_id) ON DELETE CASCADE,
    owner_id   INTEGER NOT NULL,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ','now'))
);

CREATE TABLE voice_stat_closed (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    guild_id   INTEGER NOT NULL REFERENCES server(guild_id) ON DELETE CASCADE,
    owner_id   INTEGER NOT NULL,
    duration_s INTEGER NOT NULL,
    closed_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ','now'))
);

CREATE INDEX idx_voice_stat_closed_guild ON voice_stat_closed(guild_id);