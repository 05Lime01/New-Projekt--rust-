-- 0004: Temp voice trigger channel (Phase 6, part 2).
--
-- A guild can designate one voice channel as the "trigger" channel: whenever
-- a member joins it, the bot automatically creates a private temporary voice
-- channel for that member (spec §6, temporary voice channels).

ALTER TABLE voice_channel_config
    ADD COLUMN trigger_channel_id INTEGER;