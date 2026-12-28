-- 0002_server_name.sql
-- Human-readable server name (captured from Discord's GuildCreate event)
-- so the dashboard can show names instead of raw snowflakes.
ALTER TABLE server ADD COLUMN name TEXT;